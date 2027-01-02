//! Keep the indicator alive independently of a window. Closing the window
//! releases the GPU even on Wayland, where hiding a window is not portable.
use super::indicator::Indicator;
use ksni::blocking::TrayMethods;
use std::{
    io::{Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    time::Duration,
};
use zbus::blocking::{Connection, Proxy};

// A compositor can suspend frame callbacks on hidden workspaces. In that
// case a window-close request queued for the next frame may never run.
// Coordinate shutdown with file and package jobs independently of redraws.
static JOBS: std::sync::RwLock<()> = std::sync::RwLock::new(());

pub(super) fn spawn_job(work: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        let _active = JOBS.read().unwrap_or_else(|e| e.into_inner());
        work();
    });
}

const NAME: &str = "io.github.chikobara.Aurora.Tray";
const PATH: &str = "/io/github/chikobara/Aurora/Tray";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(super) enum Action {
    Open,
    Scan,
    Packages,
    Files,
    Activity,
    Quit,
}

struct Launcher(Sender<Action>);
#[zbus::interface(name = "io.github.chikobara.Aurora.Tray")]
impl Launcher {
    // Limit requests from other clients to showing the app and read-only scans.
    fn open(&self, scan: bool) -> bool {
        self.0
            .send(if scan { Action::Scan } else { Action::Open })
            .is_ok()
    }
}

fn launch(action: Action) -> std::io::Result<Child> {
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--tray-window")
        .stdin(Stdio::piped())
        .spawn()?;
    send(&mut child, action)?;
    Ok(child)
}

fn send(child: &mut Child, action: Action) -> std::io::Result<()> {
    child
        .stdin
        .as_mut()
        .expect("piped tray input")
        .write_all(&[action as u8])
}

// Returns false if the desktop has no tray. Fall back to a normal window.
pub(super) fn run(initial: Option<Action>) -> Result<bool, String> {
    let Ok(bus) = Connection::session() else {
        return Ok(false);
    };
    let (tx, rx) = mpsc::channel();
    bus.object_server()
        .at(PATH, Launcher(tx.clone()))
        .map_err(|e| e.to_string())?;
    match bus.request_name_with_flags(NAME, zbus::fdo::RequestNameFlags::DoNotQueue.into()) {
        Err(zbus::Error::NameTaken) => {
            if let Some(action) = initial {
                let launcher = Proxy::new(&bus, NAME, PATH, NAME).map_err(|e| e.to_string())?;
                return launcher
                    .call("Open", &(action == Action::Scan,))
                    .map_err(|e| e.to_string());
            }
            return Ok(true);
        }
        Err(_) => return Ok(false),
        Ok(_) => {}
    }
    let Ok(handle) = (Indicator { tx }).spawn() else {
        return Ok(false);
    };
    let mut window = initial.map(launch).transpose().map_err(|e| e.to_string())?;
    loop {
        if let Some(child) = window.as_mut()
            && let Some(status) = child.try_wait().map_err(|e| e.to_string())?
        {
            window = None;
            if !status.success() {
                eprintln!("Aurora window exited with {status}");
            }
        }
        let action = match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(action) => action,
            Err(_) if handle.is_closed() => break,
            Err(_) => continue,
        };
        if action == Action::Quit {
            if let Some(mut child) = window {
                let _ = send(&mut child, Action::Quit);
                let _ = child.wait();
            }
            break;
        }
        if let Some(child) = window.as_mut() {
            if send(child, action).is_ok() {
                continue;
            }
            let _ = child.wait();
        }
        window = Some(launch(action).map_err(|e| e.to_string())?);
    }
    handle.shutdown().wait();
    Ok(true)
}

pub(super) fn listen(waker: rust_glass::context::Waker) -> Receiver<Action> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut input = std::io::stdin().lock();
        let mut byte = [0];
        while input.read_exact(&mut byte).is_ok() {
            let Some(action) = [
                Action::Open,
                Action::Scan,
                Action::Packages,
                Action::Files,
                Action::Activity,
                Action::Quit,
            ]
            .into_iter()
            .find(|action| *action as u8 == byte[0]) else {
                continue;
            };
            if action == Action::Quit {
                let _idle = JOBS.write().unwrap_or_else(|e| e.into_inner());
                if tx.send(action).is_ok() {
                    waker.wake();
                    // Prefer a graceful window close. If the compositor won't
                    // deliver a frame, exit only this idle client process.
                    std::thread::sleep(Duration::from_secs(2));
                    std::process::exit(0);
                }
                break;
            }
            if tx.send(action).is_err() {
                break;
            }
            waker.wake();
        }
    });
    rx
}
