//! Shared session service. No commands or caller-provided paths cross this interface.
use crate::Report;
use anyhow::{Context, Result, bail};
use std::process::{Command, Stdio};
use std::time::Duration;
use zbus::blocking::{Connection, Proxy};

pub const BUS: &str = "io.github.chikobara.Aurora";
pub const PATH: &str = "/io/github/chikobara/Aurora";
fn running(bus: &Connection) -> Result<bool> {
    Ok(Proxy::new(
        bus,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    )?
    .call("NameHasOwner", &(BUS,))?)
}
fn request(method: &str) -> Result<String> {
    let bus = Connection::session()
        .context("No session bus. Run aurora scan --direct for standalone review")?;
    if !running(&bus)? {
        let path = std::env::current_exe()?.with_file_name("aurorad");
        let mut daemon = Command::new(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("Build the aurorad binary alongside this client")?;
        std::thread::spawn(move || {
            let _ = daemon.wait();
        });
        for _ in 0..60 {
            if running(&bus)? {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if !running(&bus)? {
            bail!("Aurora service did not start. Run aurorad in the foreground for details")
        }
    }
    let proxy = Proxy::new(&bus, BUS, PATH, BUS)?;
    Ok(proxy.call(method, &())?)
}
pub fn scan() -> Result<Report> {
    Ok(serde_json::from_str(&request("Scan")?)?)
}
pub fn latest() -> Result<Report> {
    Ok(serde_json::from_str(&request("Latest")?)?)
}
pub fn status() -> Result<String> {
    request("Status")
}

pub fn monitoring() -> Result<String> {
    request("Monitoring")
}
