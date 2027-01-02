use super::{label, motion};
use rust_glass::prelude::*;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

const INK: Color = Color::hex(0xffffff);
const ACCENT: Color = Color::hex(0x74ffe2);
const WARN: Color = Color::hex(0xffcf88);

struct SettingsView {
    settings: aurora::preferences::Settings,
    coverage: aurora::usage::Coverage,
    service: String,
}
enum Message {
    Snapshot(aurora::performance::Snapshot),
    Settings(SettingsView),
    Paths(Vec<aurora::commands::Installation>),
    Done(String),
}
type ResultMessage = Result<Message, String>;
fn settings_view() -> ResultMessage {
    let settings = aurora::preferences::settings().map_err(|e| format!("{e:#}"))?;
    let coverage = aurora::usage::coverage().map_err(|e| format!("{e:#}"))?;
    let service = if settings.tracking || settings.sync_history.is_some() {
        aurora::client::monitoring()
            .unwrap_or_else(|e| format!("Service status unavailable: {e:#}"))
    } else {
        "Process tracking and history sync are off".into()
    };
    Ok(Message::Settings(SettingsView {
        settings,
        coverage,
        service,
    }))
}

#[derive(Default)]
pub(super) struct Activity {
    page: usize,
    snapshot: Option<aurora::performance::Snapshot>,
    cpu_history: Vec<f64>,
    settings: Option<SettingsView>,
    paths: Vec<aurora::commands::Installation>,
    command: String,
    history: String,
    pending: Option<Receiver<ResultMessage>>,
    last_read: Option<Instant>,
    message: Option<String>,
    error: Option<String>,
    started: bool,
    demo_mode: bool,
}
impl Activity {
    fn task(&mut self, f: impl FnOnce() -> ResultMessage + Send + 'static) {
        if self.pending.is_some() || self.demo_mode {
            return;
        }
        self.error = None;
        self.message = None;
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        crate::tray::spawn_job(move || {
            let _ = tx.send(f());
        });
    }
    fn refresh(&mut self) {
        self.last_read = Some(Instant::now());
        self.task(|| {
            let snap = aurora::performance::snapshot().map_err(|e| format!("{e:#}"))?;
            Ok(Message::Snapshot(snap))
        });
    }
    fn poll(&mut self, ctx: &mut Context) {
        let Some(rx) = &self.pending else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(100));
        match rx.try_recv() {
            Ok(Ok(Message::Snapshot(s))) => {
                if let Some(cpu) = s.cpu_percent {
                    self.cpu_history.push(cpu);
                } else {
                    self.cpu_history.clear();
                }
                self.snapshot = Some(s);
                if self.cpu_history.len() > 32 {
                    self.cpu_history.remove(0);
                }
            }
            Ok(Ok(Message::Settings(s))) => {
                self.settings = Some(s);
            }
            Ok(Ok(Message::Paths(p))) => {
                if p.is_empty() {
                    self.message = Some("No matching entries in PATH.".into());
                }
                self.paths = p;
            }
            Ok(Ok(Message::Done(s))) => {
                self.message = Some(s);
                self.last_read = None;
            }
            Ok(Err(e)) => {
                self.error = Some(e);
            }
            Err(TryRecvError::Disconnected) => {
                self.error = Some("The activity worker stopped. Try again.".into());
            }
            Err(TryRecvError::Empty) => return,
        }
        self.pending = None;
    }
    fn fixture(&mut self) {
        self.snapshot = Some(aurora::performance::Snapshot {
            processes: vec![
                aurora::performance::Process {
                    name: "Firefox".into(),
                    pid: 2401,
                    bytes: 1_420_000_000,
                    memory_heavy: true,
                    ..Default::default()
                },
                aurora::performance::Process {
                    name: "Code".into(),
                    pid: 3512,
                    bytes: 840_000_000,
                    ..Default::default()
                },
                aurora::performance::Process {
                    name: "Syncthing".into(),
                    pid: 1872,
                    bytes: 120_000_000,
                    ..Default::default()
                },
            ],
            startup: vec![
                "Network manager".into(),
                "Syncthing".into(),
                "Desktop settings".into(),
            ],
            battery_percent: Some(82),
            network_rx: 3_900_000_000,
            network_tx: 620_000_000,
            network_available: true,
            processes_available: true,
            io_wait: vec![aurora::performance::Process {
                name: "backup".into(),
                pid: 4901,
                bytes: 42 * 1024 * 1024,
                persistent_io_wait: true,
                ..Default::default()
            }],
            cpu_percent: Some(31.),
            load_1m: Some(0.83),
            memory_used_bytes: Some((9.2 * 1073741824.) as u64),
            memory_total_bytes: Some(16 * 1073741824),
            user_services: Some(aurora::performance::UserServices {
                active: 12,
                failed: 1,
                failed_names: vec!["example.service".into()],
            }),
        });
        if self.cpu_history.is_empty() {
            self.cpu_history = vec![18., 24., 21., 28., 25., 34., 27., 36., 29., 31.];
        }
        self.settings = Some(SettingsView {
            settings: Default::default(),
            coverage: Default::default(),
            service: "Demo · tracking and sync off".into(),
        });
        self.paths.clear();
        self.last_read = Some(Instant::now());
    }
    pub(super) fn show(&mut self, ctx: &mut Context, area: Rect, demo: bool) {
        if !self.started || self.demo_mode != demo {
            self.started = true;
            self.demo_mode = demo;
            self.pending = None;
            self.error = None;
            self.message = None;
            self.last_read = None;
            self.snapshot = None;
            self.cpu_history.clear();
            self.settings = None;
            self.paths.clear();
            if demo {
                self.fixture();
            } else {
                self.refresh();
            }
        }
        self.poll(ctx);
        if !demo && self.page == 0 {
            let elapsed = self
                .last_read
                .map_or(Duration::from_secs(10), |t| t.elapsed());
            if elapsed >= Duration::from_secs(5) && self.pending.is_none() {
                self.refresh();
            }
            ctx.request_repaint_after(
                Duration::from_secs(5)
                    .saturating_sub(elapsed)
                    .max(Duration::from_millis(100)),
            );
        }
        let top = area.min.y;
        region(
            ctx,
            "activity-header",
            rect(area.min.x, top, area.width(), 65.),
            |ui| {
                label(
                    ui,
                    area.min + vec2(0., 1.),
                    "System activity",
                    35.,
                    Weight::Bold,
                    INK,
                    330.,
                );
                let mut selected = self.page;
                ui.in_rect(
                    "activity-pages",
                    rect(area.max.x - 365., top + 5., 365., 44.),
                    |ui| {
                        ui.horizontal(|ui| {
                            for (i, title) in
                                ["Live", "Tracking", "PATH review"].into_iter().enumerate()
                            {
                                if ui
                                    .add(
                                        Button::new(title)
                                            .selected(i == self.page)
                                            .width([78., 112., 151.][i]),
                                    )
                                    .clicked()
                                {
                                    selected = i;
                                }
                            }
                        });
                    },
                );
                if selected != self.page {
                    self.page = selected;
                    self.message = None;
                    self.error = None;
                    if selected == 1 && !demo {
                        self.task(settings_view);
                    }
                }
            },
        );
        let body = rect(area.min.x, top + 65., area.width(), area.height() - 65.);
        Panel::new("activity-body", body)
            .padding(19.)
            .show(ctx, |ui| {
                let page_reveal =
                    motion::reveal(ui, Id::new("activity-page-reveal"), self.page, 0.32);
                // Keep the content and its hit targets fixed while the tab accent settles.
                let accent = rect(
                    body.min.x + 19.,
                    body.min.y + 5.,
                    (body.width() - 38.) * page_reveal,
                    2.,
                );
                ui.painter().fill(
                    accent,
                    Corner::Capsule,
                    ACCENT.fade(0.65 * (1. - page_reveal)),
                );
                let height = ui.available_height();
                ScrollArea::new()
                    .id(match self.page {
                        0 => "activity-live",
                        1 => "activity-tracking",
                        _ => "activity-path",
                    })
                    .height(height)
                    .show(ui, |ui| {
                        if let Some(e) = &self.error {
                            let reveal = motion::reveal(ui, Id::new("activity-error"), e, 0.35);
                            ui.styled_text(e, TextStyle::new(15.), Color::WHITE.lerp(WARN, reveal));
                            ui.space(8.);
                        }
                        if let Some(m) = &self.message {
                            let reveal = motion::reveal(ui, Id::new("activity-message"), m, 0.35);
                            ui.styled_text(
                                m,
                                TextStyle::new(15.),
                                Color::WHITE.lerp(ACCENT, reveal),
                            );
                            ui.space(8.);
                        }
                        match self.page {
                            0 => self.live(ui),
                            1 => self.tracking(ui),
                            _ => self.path_review(ui),
                        }
                    });
            });
    }
    fn resource_cards(&self, ui: &mut Ui) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let cpu = snapshot.cpu_percent;
        let memory = snapshot.memory_used_bytes.zip(snapshot.memory_total_bytes);
        let ratio =
            memory.and_then(|(used, total)| (total > 0).then_some(used as f64 / total as f64));
        let width = ui.available_width();
        let row = ui.allocate(vec2(width, 124.));
        let gap = 10.;
        let cw = (width - gap * 2.) / 3.;
        let cards = [0, 1, 2].map(|i| rect(row.min.x + (cw + gap) * i as f32, row.min.y, cw, 124.));
        for card in cards {
            ui.painter().fill(card, 17., Color::white(0.065));
            ui.painter().fill(
                rect(card.min.x + 12., card.min.y + 10., 23., 3.),
                Corner::Capsule,
                ACCENT,
            );
        }
        let [a, b, c] = cards;
        label(
            ui,
            a.min + vec2(13., 19.),
            "CPU utilization",
            14.,
            Weight::Medium,
            INK,
            cw - 26.,
        );
        let cpu_text = cpu
            .map(|n| format!("{n:.0}%"))
            .unwrap_or_else(|| "Unavailable".into());
        let cpu_reveal = motion::reveal(ui, Id::new("activity-cpu-reading"), &cpu_text, 0.35);
        label(
            ui,
            a.min + vec2(13., 39.),
            &cpu_text,
            23.,
            Weight::Semibold,
            ACCENT.lerp(INK, cpu_reveal),
            cw - 26.,
        );
        let plot = rect(a.min.x + 14., a.min.y + 77., cw - 28., 30.);
        let max = 100.0;
        ui.painter().line(
            plot.min + vec2(0., plot.height()),
            plot.max,
            1.,
            Color::white(0.18),
        );
        let n = self.cpu_history.len();
        if n > 1 {
            let points: Vec<_> = (0..n)
                .map(|i| {
                    let target = (self.cpu_history[i].clamp(0., max) / max) as f32;
                    let value = motion::value(
                        ui,
                        Id::new(("activity-cpu-point", i)),
                        target,
                        Tuning::SMOOTH,
                    )
                    .clamp(0., 1.);
                    plot.min
                        + vec2(
                            plot.width() * i as f32 / (n - 1) as f32,
                            plot.height() * (1. - value),
                        )
                })
                .collect();
            for pair in points.windows(2) {
                ui.painter().line(pair[0], pair[1], 2., ACCENT);
            }
            ui.painter().fill(
                rect(points[n - 1].x - 2., points[n - 1].y - 2., 4., 4.),
                Corner::Capsule,
                ACCENT,
            );
        } else {
            label(
                ui,
                plot.min,
                "Collecting readings",
                12.,
                Weight::Regular,
                Color::white(0.65),
                plot.width(),
            );
        }
        label(
            ui,
            b.min + vec2(13., 19.),
            "Memory",
            14.,
            Weight::Medium,
            INK,
            cw - 26.,
        );
        let memory_text = ratio
            .map(|r| format!("{:.0}%", 100. * r))
            .unwrap_or_else(|| "Unavailable".into());
        let memory_reveal =
            motion::reveal(ui, Id::new("activity-memory-reading"), &memory_text, 0.35);
        label(
            ui,
            b.min + vec2(13., 39.),
            &memory_text,
            23.,
            Weight::Semibold,
            ACCENT.lerp(INK, memory_reveal),
            cw - 26.,
        );
        let bar = rect(b.min.x + 14., b.min.y + 80., cw - 28., 7.);
        ui.painter().fill(bar, Corner::Capsule, Color::white(0.16));
        let ratio = ratio.unwrap_or(0.).clamp(0., 1.) as f32;
        let fill =
            motion::value(ui, Id::new("activity-memory-bar"), ratio, Tuning::SMOOTH).clamp(0., 1.);
        if fill > 0. {
            ui.painter().fill(
                rect(bar.min.x, bar.min.y, bar.width() * fill, 7.),
                Corner::Capsule,
                if ratio >= 0.9 { WARN } else { ACCENT },
            );
        }
        label(
            ui,
            b.min + vec2(13., 94.),
            &memory
                .map(|(used, total)| {
                    format!(
                        "{:.1} / {:.1} GiB",
                        used as f64 / 1073741824.,
                        total as f64 / 1073741824.
                    )
                })
                .unwrap_or_else(|| "Reading unavailable".into()),
            13.,
            Weight::Regular,
            Color::white(0.7),
            cw - 26.,
        );
        let battery = self.snapshot.as_ref().and_then(|s| s.battery_percent);
        label(
            ui,
            c.min + vec2(13., 19.),
            "Battery",
            14.,
            Weight::Medium,
            INK,
            cw - 26.,
        );
        let battery_text = battery
            .map(|n| format!("{n}%"))
            .unwrap_or_else(|| "Unavailable".into());
        let battery_reveal =
            motion::reveal(ui, Id::new("activity-battery-reading"), &battery_text, 0.35);
        label(
            ui,
            c.min + vec2(13., 39.),
            &battery_text,
            23.,
            Weight::Semibold,
            ACCENT.lerp(INK, battery_reveal),
            cw - 26.,
        );
        let bar = rect(c.min.x + 14., c.min.y + 80., cw - 28., 7.);
        ui.painter().fill(bar, Corner::Capsule, Color::white(0.16));
        let fill = motion::value(
            ui,
            Id::new("activity-battery-bar"),
            battery.unwrap_or(0) as f32 / 100.,
            Tuning::SMOOTH,
        )
        .clamp(0., 1.);
        if fill > 0. {
            ui.painter().fill(
                rect(bar.min.x, bar.min.y, bar.width() * fill, 7.),
                Corner::Capsule,
                ACCENT,
            );
        }
        label(
            ui,
            c.min + vec2(13., 94.),
            "Reported capacity",
            13.,
            Weight::Regular,
            Color::white(0.7),
            cw - 26.,
        );
    }
    fn live(&mut self, ui: &mut Ui) {
        let busy = self.pending.is_some();
        ui.horizontal(|ui| {
            ui.styled_text(
                "Resource snapshot",
                TextStyle::new(21.).weight(Weight::Semibold),
                INK,
            );
            if ui.add(Button::new("Refresh").small()).clicked() && !busy {
                if self.demo_mode {
                    self.fixture();
                } else {
                    self.refresh();
                }
            }
        });
        ui.caption(if self.demo_mode {
            "Sample readings · illustrative data"
        } else {
            "Live readings · refreshes every 5 seconds"
        });
        ui.space(12.);
        if self.snapshot.is_some() {
            self.resource_cards(ui);
            ui.caption("CPU chart shows recent utilization samples across all cores.");
            if let Some(s) = &self.snapshot
                && let Some(load) = s.load_1m
            {
                ui.caption(&format!("One-minute load average · {load:.2}"));
            }
            if let Some(s) = &self.snapshot
                && let Some((used, total)) = s.memory_used_bytes.zip(s.memory_total_bytes)
                && total > 0
                && used as f64 / total as f64 >= 0.9
            {
                ui.styled_text(
                    "Memory usage is at least 90%. Review the processes below.",
                    TextStyle::new(15.),
                    WARN,
                );
            }
            ui.space(12.);
        }
        let Some(s) = &self.snapshot else {
            ui.label(if busy {
                "Reading system activity…"
            } else {
                "Snapshot unavailable. Try Refresh."
            });
            return;
        };
        if s.network_available {
            ui.horizontal(|ui| {
                ui.strong(&format!("Received  {}", aurora::human(s.network_rx)));
                ui.strong(&format!("Sent  {}", aurora::human(s.network_tx)));
            });
            ui.caption("Network totals since interface start, excluding loopback.");
        } else {
            ui.caption("Network totals unavailable.");
        }
        ui.space(14.);
        ui.subheading("Top processes");
        ui.caption("Current user · resident memory");
        if !s.processes_available {
            ui.secondary("Process information unavailable.");
        } else if s.processes.is_empty() {
            ui.secondary("No readable processes found.");
        }
        for p in &s.processes {
            ui.horizontal(|ui| {
                ui.label(&format!("{}  ·  PID {}", p.name, p.pid));
                ui.caption(&aurora::human(p.bytes));
                if p.memory_heavy {
                    ui.styled_text("High memory", TextStyle::new(13.), WARN);
                }
            });
        }
        ui.caption("High memory indicates at least 1 GiB resident memory.");
        ui.space(14.);
        ui.subheading("Possible I/O waits");
        ui.caption(
            "Processes in uninterruptible sleep in two readings 150 ms apart. This can be normal.",
        );
        if !s.processes_available {
            ui.secondary("Process state unavailable.");
        } else if s.io_wait.is_empty() {
            ui.secondary("No persistent waits observed in this sample.");
        } else {
            for p in &s.io_wait {
                ui.label(&format!("{} · PID {}", p.name, p.pid));
            }
        }
        ui.space(14.);
        ui.subheading("User services");
        if let Some(services) = &s.user_services {
            ui.label(&format!(
                "{} active · {} failed",
                services.active, services.failed
            ));
            for name in &services.failed_names {
                ui.styled_text(name, TextStyle::new(15.), WARN);
            }
            if services.failed > services.failed_names.len() {
                ui.caption("Additional failed services are omitted.");
            }
        } else {
            ui.secondary("User service status unavailable.");
        }
        ui.space(14.);
        ui.subheading("Startup review");
        ui.caption(
            "Enabled desktop autostart entries. Review these in your desktop startup settings.",
        );
        if s.startup.is_empty() {
            ui.secondary("No enabled entries found.");
        }
        for name in &s.startup {
            ui.label(name);
        }
    }
    fn tracking(&mut self, ui: &mut Ui) {
        if self.settings.is_none()
            && self.pending.is_none()
            && self.error.is_none()
            && !self.demo_mode
        {
            self.task(settings_view);
        }
        let busy = self.pending.is_some();
        ui.subheading("Process tracking");
        ui.caption("Opt in to periodic process snapshots. Short runs and gaps may be missed.");
        if ui.add(Button::new("Reload status").small()).clicked() && !busy {
            if self.demo_mode {
                self.fixture();
            } else {
                self.task(settings_view);
            }
        }
        if let Some(view) = &self.settings {
            let enabled = view.settings.tracking;
            let interval = view.settings.interval_seconds;
            let retention = view.settings.retention_days;
            let status = view.service.clone();
            let samples = view.coverage.samples;
            let days = view.coverage.sampled_days;
            ui.styled_text(
                if enabled { "Enabled" } else { "Off" },
                TextStyle::new(17.).weight(Weight::Semibold),
                ACCENT,
            );
            ui.caption(&format!(
                "{samples} samples on {days} days · every {interval}s · {retention} day retention"
            ));
            ui.caption(&status);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        Button::new(if enabled {
                            "Disable tracking"
                        } else {
                            "Enable tracking"
                        })
                        .width(145.),
                    )
                    .clicked()
                    && !busy
                {
                    if self.demo_mode {
                        self.message = Some("Demo mode leaves preferences unchanged.".into());
                    } else {
                        self.task(move || {
                            aurora::preferences::set_tracking(!enabled)
                                .map_err(|e| format!("{e:#}"))?;
                            settings_view()
                        });
                    }
                }
                if ui.add(Button::new("Observe once").width(125.)).clicked() && !busy {
                    if self.demo_mode {
                        self.message = Some("Demo observation · 12 packages.".into());
                    } else {
                        self.task(|| {
                            let n = aurora::usage::sample().map_err(|e| format!("{e:#}"))?;
                            Ok(Message::Done(format!(
                                "Observed {n} packages. One sample was recorded."
                            )))
                        });
                    }
                }
            });
        } else {
            ui.label(if busy {
                "Checking settings…"
            } else {
                "Settings unavailable."
            });
            if ui.add(Button::new("Check status")).clicked() && !busy {
                self.task(settings_view);
            }
        }
        ui.space(18.);
        ui.subheading("Shell history");
        ui.caption("Import a timestamped history file once, or independently enable periodic synchronization. Only package hints and timestamps are saved. History is unconfirmed evidence.");
        ui.add(
            TextEdit::new(&mut self.history)
                .hint("/absolute/path/to/shell_history")
                .width(ui.available_width().min(540.)),
        );
        let sync = self
            .settings
            .as_ref()
            .and_then(|v| v.settings.sync_history.clone());
        if let Some(p) = &sync {
            ui.caption(&format!("Sync enabled · {}", p.display()));
        } else {
            ui.caption("History sync is off.");
        }
        ui.horizontal(|ui| {
            if ui.add(Button::new("Import once").width(119.)).clicked() && !busy {
                if self.demo_mode {
                    self.message = Some("Demo mode leaves history untouched.".into());
                } else {
                    let path = PathBuf::from(self.history.trim());
                    self.task(move || {
                        if !path.is_absolute() || !path.is_file() {
                            return Err("Enter an absolute path to a regular history file.".into());
                        }
                        let inventory = aurora::packages::scan().map_err(|e| format!("{e:#}"))?;
                        let n = aurora::history::import(&path, &inventory.packages)
                            .map_err(|e| format!("{e:#}"))?;
                        Ok(Message::Done(format!(
                            "Updated {n} unconfirmed package hints."
                        )))
                    });
                }
            }
            if ui.add(Button::new("Enable sync").width(119.)).clicked() && !busy {
                if self.demo_mode {
                    self.message = Some("Demo mode leaves preferences unchanged.".into());
                } else {
                    let path = PathBuf::from(self.history.trim());
                    self.task(move || {
                        if !path.is_absolute() {
                            return Err("Enter an absolute history path.".into());
                        }
                        aurora::preferences::set_history(Some(&path))
                            .map_err(|e| format!("{e:#}"))?;
                        settings_view()
                    });
                }
            }
            if sync.is_some() && ui.add(Button::new("Stop sync").width(105.)).clicked() && !busy {
                if self.demo_mode {
                    self.message = Some("Demo mode leaves preferences unchanged.".into());
                } else {
                    self.task(|| {
                        aurora::preferences::set_history(None).map_err(|e| format!("{e:#}"))?;
                        settings_view()
                    });
                }
            }
        });
        if busy {
            ui.caption("Working…");
        }
    }
    fn path_review(&mut self, ui: &mut Ui) {
        ui.subheading("Command locations");
        ui.caption("Inspect PATH order without executing the command. The first executable is normally selected by the shell.");
        ui.add(
            TextEdit::new(&mut self.command)
                .hint("Command name, e.g. python")
                .width(ui.available_width().min(500.)),
        );
        let busy = self.pending.is_some();
        if ui.add(Button::new("Inspect PATH").width(135.)).clicked() && !busy {
            let command = self.command.trim().to_owned();
            self.paths.clear();
            if command.is_empty()
                || command.contains('/')
                || command.contains('\0')
                || command == "."
                || command == ".."
            {
                self.error = Some("Enter a command name without a path.".into());
            } else if self.demo_mode {
                self.error = None;
                self.paths = vec![
                    aurora::commands::Installation {
                        path: format!("/usr/local/bin/{command}").into(),
                        target: Some(format!("/usr/local/bin/{command}").into()),
                        executable: true,
                        first: true,
                        owner: None,
                    },
                    aurora::commands::Installation {
                        path: format!("/usr/bin/{command}").into(),
                        target: Some(format!("/usr/bin/{command}").into()),
                        executable: true,
                        first: false,
                        owner: Some("example-package".into()),
                    },
                ];
                self.message = Some("Illustrative PATH results.".into());
            } else {
                self.task(move || {
                    let paths =
                        aurora::commands::inspect(&command).map_err(|e| format!("{e:#}"))?;
                    Ok(Message::Paths(paths))
                });
            }
        }
        if busy {
            ui.caption("Inspecting…");
        }
        ui.space(12.);
        if !self.paths.is_empty() {
            ui.subheading("Matches in PATH order");
            for item in &self.paths {
                let status = if item.first {
                    "First executable"
                } else if item.executable {
                    "Shadowed"
                } else {
                    "Unavailable"
                };
                ui.styled_text(status, TextStyle::new(15.).weight(Weight::Semibold), ACCENT);
                ui.label(&item.path.display().to_string());
                if let Some(target) = &item.target
                    && target != &item.path
                {
                    ui.caption(&format!("Target · {}", target.display()));
                }
                ui.caption(&format!(
                    "Owner · {}",
                    item.owner.as_deref().unwrap_or("Unknown")
                ));
                ui.space(9.);
            }
            ui.caption("Review package ownership and PATH order before changing anything. Shell aliases and functions can take precedence.");
        }
    }
}
