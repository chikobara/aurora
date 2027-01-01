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
    let service = Service {
        last: Arc::new(Mutex::new(Instant::now())),
        pending: Arc::new(AtomicUsize::new(0)),
        result: Arc::new(Mutex::new(None)),
    };
    let conn = Builder::session()?
        .serve_at(PATH, service.clone())?
        .name(BUS)?
        .build()?;
    loop {
        std::thread::sleep(Duration::from_secs(1));
        if service.pending.load(Ordering::SeqCst) == 0
            && service.last.lock().unwrap().elapsed() >= Duration::from_secs(60)
        {
            break;
        }
    }
    drop(conn);
    Ok(())
}
