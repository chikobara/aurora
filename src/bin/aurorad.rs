use aurora::{
    client::{BUS, PATH},
    state,
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use zbus::{blocking::connection::Builder, fdo};

#[derive(Clone)]
struct Service {
    monitor: Arc<Mutex<String>>,
    last: Arc<Mutex<Instant>>,
    pending: Arc<AtomicUsize>,
    result: Arc<Mutex<Option<(Instant, String)>>>,
}
fn failure(e: anyhow::Error) -> fdo::Error {
    fdo::Error::Failed(format!("{e:#}"))
}
impl Service {
    fn touch(&self) {
        *self.last.lock().unwrap() = Instant::now();
    }
}
#[zbus::interface(name = "io.github.chikobara.Aurora")]
impl Service {
    fn scan(&self) -> fdo::Result<String> {
        self.pending.fetch_add(1, Ordering::SeqCst);
        let start = Instant::now();
        let data = (|| {
            let mut last = self.result.lock().unwrap();
            if let Some((_, data)) = last.as_ref().filter(|(end, _)| *end >= start) {
                return Ok(data.clone());
            }
            let report = state::live_scan().map_err(failure)?;
            let data = state::save(&report).map_err(failure)?;
            *last = Some((Instant::now(), data.clone()));
            Ok(data)
        })();
        self.touch();
        self.pending.fetch_sub(1, Ordering::SeqCst);
        data
    }
    fn monitoring(&self) -> String {
        self.touch();
        self.monitor.lock().unwrap().clone()
    }
    fn latest(&self) -> fdo::Result<String> {
        self.touch();
        state::latest().map_err(failure)
    }
    fn status(&self) -> String {
        self.touch();
        if self.pending.load(Ordering::SeqCst) > 0 {
            "Scanning".into()
        } else {
            "Idle".into()
        }
    }
}
fn main() -> anyhow::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--if-enabled") {
        let settings = aurora::preferences::settings()?;
        if !settings.tracking && settings.sync_history.is_none() {
            return Ok(());
        }
    }
    let service = Service {
        monitor: Arc::new(Mutex::new("Starting".to_owned())),
        last: Arc::new(Mutex::new(Instant::now())),
        pending: Arc::new(AtomicUsize::new(0)),
        result: Arc::new(Mutex::new(None)),
    };
    let conn = Builder::session()?
        .serve_at(PATH, service.clone())?
        .name(BUS)?
        .build()?;
    let mut next = Instant::now();
    let mut last_settings = None;
    let mut last_import = None;
    loop {
        let config = aurora::preferences::settings();
        let enabled = config
            .as_ref()
            .is_ok_and(|s| s.tracking || s.sync_history.is_some());
        if let Ok(settings) = config {
            if last_settings.as_ref() != Some(&settings) {
                last_import = None;
                next = Instant::now();
                last_settings = Some(settings.clone());
            }
            if enabled && Instant::now() >= next {
                let mut status = Vec::new();
                if settings.tracking {
                    status.push(match aurora::usage::sample() {
                        Ok(n) => format!("Observed {n} packages"),
                        Err(_) => "Sampling unavailable. Coverage is incomplete".to_owned(),
                    });
                }
                if let Some(path) = settings.sync_history {
                    let stamp = path
                        .symlink_metadata()
                        .ok()
                        .filter(|m| m.is_file())
                        .and_then(|m| m.modified().ok());
                    let ok = stamp.is_some()
                        && (stamp == last_import
                            || aurora::packages::scan()
                                .and_then(|r| aurora::history::import(&path, &r.packages))
                                .is_ok());
                    if ok {
                        last_import = stamp;
                    }
                    status.push(
                        if ok {
                            "History sync active"
                        } else {
                            "History sync failed"
                        }
                        .into(),
                    );
                }
                *service.monitor.lock().unwrap() = status.join(" · ");
                next = Instant::now() + Duration::from_secs(settings.interval_seconds);
            } else if !enabled {
                *service.monitor.lock().unwrap() = "Tracking and sync off".to_owned();
            }
        } else {
            *service.monitor.lock().unwrap() =
                "Invalid config. Tracking and sync paused".to_owned();
            last_settings = None;
        }
        std::thread::sleep(Duration::from_secs(1));
        if enabled {
            continue;
        }
        if service.pending.load(Ordering::SeqCst) == 0
            && service.last.lock().unwrap().elapsed() >= Duration::from_secs(60)
        {
            break;
        }
    }
    drop(conn);
    Ok(())
}
