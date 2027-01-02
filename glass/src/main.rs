mod actions;
mod activity;
mod cache_actions;
mod data;
mod files;
mod indicator;
mod motion;
mod policy;
mod review;
mod sky;
mod tray;
use aurora::human;
use rust_glass::{accessibility::Role, prelude::*};
use std::f32::consts::{PI, TAU};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

const WHITE: Color = Color::WHITE;
const MINT: Color = Color::hex(0x74ffe2);
const SOFT: Color = Color::hex(0xd0e2f4);
const TABS: [(Icon, &str); 7] = [
    (Icon::Home, "Overview"),
    (Icon::Grid, "Packages"),
    (Icon::Layers, "Caches"),
    (Icon::Window, "App data"),
    (Icon::Folder, "Files"),
    (Icon::Flash, "Activity"),
    (Icon::Gear, "Settings"),
];
const COLORS: [Color; 3] = [Color::hex(0x92c9ff), MINT, Color::hex(0xd4b2ff)];

struct Aurora {
    demo: bool,
    tray_window: bool,
    commands: Option<Receiver<tray::Action>>,
    sky: ImageId,
    tab: usize,
    query: String,
    orphans: bool,
    suggested: bool,
    updates_only: bool,
    resources_only: bool,
    cache_actions: cache_actions::CacheActions,
    disk: Option<(u64, u64)>,
    scan: Option<data::Scan>,
    entries: [Vec<review::Entry>; 3],
    pending: Option<Receiver<Result<data::Scan, String>>>,
    error: Option<String>,
    began: f64,
    entered: f64,
    detail: Option<usize>,
    reduced: bool,
    solid: bool,
    policy: policy::Policy,
    files: files::Files,
    activity: activity::Activity,
    actions: actions::Actions,
}
impl Aurora {
    fn new(demo: bool) -> Self {
        let prefs = if demo {
            Default::default()
        } else {
            aurora::preferences::settings().unwrap_or_default()
        };
        Self {
            demo,
            tray_window: false,
            commands: None,
            sky: ImageId(0),
            tab: 0,
            query: String::new(),
            orphans: false,
            suggested: false,
            updates_only: false,
            resources_only: false,
            cache_actions: Default::default(),
            disk: data::disk(demo),
            scan: None,
            entries: Default::default(),
            pending: None,
            error: None,
            began: 0.,
            entered: -1.,
            detail: None,
            reduced: !prefs.motion,
            solid: !prefs.glass,
            policy: Default::default(),
            files: Default::default(),
            activity: Default::default(),
            actions: Default::default(),
        }
    }
    fn start(&mut self, time: f64) {
        if self.pending.is_some() || self.actions.busy() {
            return;
        }
        self.error = None;
        self.began = time;
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let demo = self.demo;
        std::thread::spawn(move || {
            let _ = tx.send(data::scan(demo));
        });
    }
    fn poll(&mut self, ctx: &mut Context) {
        let Some(rx) = &self.pending else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(40));
        if self.demo && !self.reduced && ctx.time - self.began < 1.6 {
            return;
        }
        match rx.try_recv() {
            Ok(Ok(scan)) => {
                self.actions.reset();
                self.disk = data::disk(self.demo);
                self.entries = review::index(&scan);
                self.scan = Some(scan);
                self.detail = None;
            }
            Ok(Err(e)) => self.error = Some(e),
            Err(TryRecvError::Disconnected) => {
                self.error = Some("The scan stopped unexpectedly. Try again.".to_string())
            }
            Err(TryRecvError::Empty) => return,
        }
        self.pending = None;
    }
    fn navigate(&mut self, tab: usize, time: f64) {
        if tab == 6 {
            self.policy = Default::default();
        }
        self.entered = time;
        self.tab = tab;
        self.query.clear();
        self.orphans = false;
        self.suggested = false;
        self.updates_only = false;
        self.resources_only = false;
        self.detail = None;
        if (1..=3).contains(&tab) && self.scan.is_none() {
            self.start(time);
        }
    }
}

fn label(ui: &mut Ui, at: Vec2, text: &str, px: f32, weight: Weight, color: Color, max: f32) {
    let layout = ui.layout_text(text, &TextStyle::new(px).weight(weight).truncate(max));
    ui.painter().text(at, &layout, color);
}
fn hit(ui: &mut Ui, id: Id, bounds: Rect, title: &str) -> Response {
    let resp = ui.interact(id, bounds, Sense::Click);
    if let Some(node) = ui.access(id, Role::Button, bounds) {
        node.label(title);
    }
    if resp.hovered {
        ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
    }
    ui.focus_ring(id, bounds, 24.);
    resp
}

fn logo(ui: &mut Ui, at: Vec2) {
    for (i, tint) in [MINT, Color::hex(0x85d5ff), Color::hex(0xb7a3ff)]
        .into_iter()
        .enumerate()
    {
        let a = at + vec2(i as f32 * 9., if i == 0 { 6. } else { 0. });
        ui.painter()
            .line(a + vec2(0., 20.), a + vec2(9., 0.), 5.6, tint);
    }
    label(
        ui,
        at + vec2(43., -4.),
        "Aurora",
        24.,
        Weight::Bold,
        WHITE,
        120.,
    );
}

fn scanner(ui: &mut Ui, c: Vec2, r: f32, busy: bool, done: bool, reduced: bool) -> bool {
    let id = ui.make_id("lens");
    let bounds = Rect::from_center_size(c, Vec2::splat(1.70 * r));
    let resp = hit(
        ui,
        id,
        bounds,
        if busy { "Scanning" } else { "Run system scan" },
    );
    let k = if reduced {
        1.
    } else {
        ui.ctx.animate(
            id.with("zoom"),
            if resp.held {
                0.95
            } else if resp.hovered {
                1.05
            } else {
                1.
            },
            Tuning::PRESS,
        )
    };
    let reveal = motion::reveal(ui, id.with("outcome"), (busy, done), 0.46);
    let pulse = (reveal * PI).sin();
    let r = r * k * (1. + 0.032 * pulse);
    let t = if reduced { 0. } else { ui.ctx.time as f32 };
    let phase = if busy { t * 3.1 } else { 0. };
    let lens = Rect::from_center_size(c, Vec2::splat(1.54 * r));
    let mut material = ui.ctx.theme.clear;
    material.depth = 19.;
    material.refraction = 1.24;
    material.dispersion = 0.13;
    ui.glass(id.with("crystal"), lens, Corner::Capsule, material, false);
    let mut p = ui.painter();
    p.gradient(
        lens,
        Corner::Capsule,
        Color::hex(0xa6fff6).fade(0.10),
        Color::hex(0x1b2470).fade(0.51),
        vec2(0.2, 0.8),
    );
    for n in 0..96 {
        let a = n as f32 * TAU / 96.;
        let dir = vec2(a.cos(), a.sin());
        let len = if n % 8 == 0 { 0.085 } else { 0.037 };
        let alpha = if busy {
            0.22 + 0.74 * ((a - phase).cos().max(0.)).powi(5)
        } else if n % 8 == 0 {
            0.95
        } else {
            0.48
        };
        p.line(
            c + dir * r * 0.94,
            c + dir * r * (0.94 + len),
            1.45,
            Color::white(alpha),
        );
    }
    for (i, (a, b)) in [
        (MINT, Color::hex(0x91b3ff)),
        (Color::hex(0x91b3ff), Color::hex(0xefbdff)),
        (Color::hex(0xefbdff), MINT),
    ]
    .into_iter()
    .enumerate()
    {
        let start = phase + i as f32 * TAU / 3.;
        p.arc(c, r * 0.857, 3.8, start, TAU / 3. + 0.005, a, b);
    }
    if busy {
        p.arc(c, r * 0.72, 3., phase, PI * 1.35, Color::white(0.), WHITE);
    }
    if done && !busy {
        p.icon(c, 0.73 * r, Icon::Check, WHITE);
    } else {
        for (x, y, size) in [
            (-0.06, 0.04, 0.32),
            (0.22, -0.23, 0.135),
            (0.23, 0.23, 0.07),
        ] {
            let at = c + vec2(x, y) * r;
            for step in 0..45 {
                let k = step as f32 / 45.;
                let l = size * r * k;
                let half = size * r * (1. - k.sqrt()).powi(2);
                for sign in [-1., 1.] {
                    p.line(
                        at + vec2(-half, l * sign),
                        at + vec2(half, l * sign),
                        2.1,
                        WHITE,
                    );
                }
            }
        }
    }
    resp.clicked() && !busy
}

impl App for Aurora {
    fn setup(&mut self, ctx: &mut Context) {
        if self.tray_window {
            self.commands = ctx.waker().map(tray::listen);
        }
        ctx.theme.dark = true;
        ctx.theme.accent = Color::hex(0x82ffed);
        self.sky = sky::bake(ctx);
    }
    fn images_lost(&mut self, ctx: &mut Context) {
        self.files.images_lost();
        self.sky = sky::bake(ctx);
    }
    fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
        use tray::Action;
        while let Some(action) = self.commands.as_ref().and_then(|rx| rx.try_recv().ok()) {
            if action == Action::Quit {
                ctx.host_commands
                    .push(rust_glass::context::HostCommand::Close);
                return;
            }
            ctx.show_window();
            match action {
                Action::Open => (),
                Action::Scan => {
                    self.navigate(0, ctx.time);
                    self.start(ctx.time);
                }
                Action::Packages => self.navigate(1, ctx.time),
                Action::Files => self.navigate(4, ctx.time),
                Action::Activity => self.navigate(5, ctx.time),
                Action::Quit => unreachable!(),
            }
        }
        self.poll(ctx);
        if self.actions.poll(ctx) {
            self.start(ctx.time);
        }
        ctx.theme.reduce_transparency = self.solid;
        ctx.theme.reduce_motion = self.reduced;
        let screen = ctx.screen;
        let (w, h) = (screen.width(), screen.height());
        ctx.background().image(
            screen.expand(18.),
            0.,
            self.sky,
            rect(0., 0., 1., 1.),
            WHITE,
        );
        if self.tab != 0 {
            ctx.background()
                .fill(screen.expand(18.), 0., Color::hex(0x06102a).fade(0.52));
        }
        let x = (w * 0.062).max((w - 1220.) * 0.5);
        let width = w - x * 2.;
        let old = self.tab;
        if ctx.input.modifiers.ctrl {
            if ctx.input.key_once(rust_glass::input::Key::Enter) && self.tab == 0
                || ctx.input.key_once(rust_glass::input::Key::Char('r')) && self.tab <= 3
            {
                self.start(ctx.time);
            }
            for (i, key) in "1234567".chars().enumerate() {
                if ctx.input.key_once(rust_glass::input::Key::Char(key)) {
                    self.tab = i;
                }
            }
        }
        TabBar::new(&mut self.tab, &TABS)
            .max_width((width - 318.).clamp(462., 620.))
            .show_at(ctx, Id::new("tools"), vec2(w / 2., 54.));
        if old != self.tab {
            self.navigate(self.tab, ctx.time);
        }
        region(ctx, "aurora", screen, |ui| {
            logo(ui, vec2(x, 43.));
            if self.demo {
                label(ui, vec2(x + 44., 73.), "DEMO", 10., Weight::Bold, MINT, 78.);
            }
            if self.tab == 0 {
                self.home(ui, x, width, h);
            }
        });
        // Move the entire interactive region with its painted surface.
        let progress = ((ctx.time - self.entered) / 0.26).clamp(0., 1.) as f32;
        let offset = if !self.reduced && self.tab != 0 && progress < 1. {
            ctx.request_repaint_after(Duration::from_millis(16));
            14. * (1. - progress).powi(3)
        } else {
            0.
        };
        let area = rect(x, 116. + offset, width, h - 151.);
        match self.tab {
            1..=3 => self.review(ctx, area),
            4 => self.files.show(ctx, area, self.demo),
            5 => self.activity.show(ctx, area, self.demo),
            6 if self
                .policy
                .show(ctx, area, self.demo, &mut self.solid, &mut self.reduced) =>
            {
                self.start(ctx.time)
            }
            _ => {}
        }
    }
}

impl Aurora {
    fn home(&mut self, ui: &mut Ui, x: f32, width: f32, h: f32) {
        let busy = self.pending.is_some();
        let scanned = self.scan.is_some();
        let row_y = h - 227.;
        let cy = (row_y + 100.) / 2.;
        let r = ((row_y - 116.) * 0.39).clamp(83., 146.).min(width * 0.158);
        let center = vec2(x + width * 0.766, cy);
        if scanner(ui, center, r, busy, scanned, self.reduced) {
            self.start(ui.ctx.time);
        }
        let at = vec2(x + 4., cy - 111.);
        let title = if busy {
            "Scanning…"
        } else if scanned {
            "Scan complete"
        } else {
            "System checkup"
        };
        let partial = self.scan.as_ref().is_some_and(|s| !s.warnings.is_empty());
        let suggested = self.scan.as_ref().map_or(0, |s| {
            s.packages.packages.iter().filter(|p| p.suggested).count()
        });
        label(
            ui,
            at,
            if busy {
                "SCAN IN PROGRESS"
            } else if partial {
                "PARTIAL RESULTS"
            } else if scanned {
                "REVIEW RESULTS"
            } else {
                "SMART SCAN"
            },
            12.,
            Weight::Bold,
            MINT,
            300.,
        );
        label(
            ui,
            at + vec2(-2., 24.),
            title,
            (width * 0.059).clamp(39., 63.),
            Weight::Bold,
            WHITE,
            width * 0.61,
        );
        let hint = if busy {
            "Reading package and file metadata…"
        } else if partial {
            "Some checks were incomplete. See the review notes."
        } else if scanned {
            "Open a category to review your results."
        } else {
            "Check packages, caches and leftover app data."
        };
        label(
            ui,
            at + vec2(0., 106.),
            hint,
            16.,
            Weight::Regular,
            SOFT,
            width * 0.56,
        );
        ui.in_rect(
            "cta",
            Rect::from_min_size(at + vec2(0., 157.), vec2(220., 62.)),
            |ui| {
                if busy {
                    if self.reduced {
                        ui.label("Please wait…");
                    } else {
                        ui.add(Spinner::new());
                    }
                } else if ui
                    .add(
                        Button::new(if scanned { "Scan again" } else { "Start scan" })
                            .icon(Icon::Search)
                            .large()
                            .tinted(Color::hex(0x1762ba))
                            .width(169.),
                    )
                    .clicked()
                {
                    self.start(ui.ctx.time);
                }
            },
        );
        let orphans = self.scan.as_ref().map_or(0, |s| {
            s.packages.packages.iter().filter(|p| p.orphan).count()
        });
        if scanned && !busy && (suggested > 0 || orphans > 0) {
            let action = match suggested {
                0 if orphans == 1 => "View 1 orphan".to_owned(),
                0 => format!("View {orphans} orphans"),
                1 => "Review 1 suggestion".to_owned(),
                n => format!("Review {n} suggestions"),
            };
            ui.in_rect(
                "suggestions",
                Rect::from_min_size(at + vec2(180., 157.), vec2(220., 62.)),
                |ui| {
                    if ui.add(Button::new(&action).large().width(205.)).clicked() {
                        self.navigate(1, ui.ctx.time);
                        self.suggested = suggested > 0;
                        self.orphans = suggested == 0;
                    }
                },
            );
        }
        let gap = 16.;
        let cw = (width - gap * 2.) / 3.;
        for i in 0..3 {
            let card = rect(x + (cw + gap) * i as f32, row_y, cw, 134.);
            let id = ui.make_id(("category", i));
            let (icon, title) = TABS[i + 1];
            let sub = match &self.scan {
                Some(s) => match i {
                    0 => format!(
                        "{} installed · {} orphans · {} updates",
                        s.packages.packages.len(),
                        orphans,
                        s.updates.entries.len()
                    ),
                    1 => format!(
                        "{} in {} locations",
                        human(
                            s.cache
                                .entries
                                .iter()
                                .fold(0u64, |sum, e| sum.saturating_add(e.bytes))
                        ),
                        s.cache.entries.len()
                    ),
                    _ => format!(
                        "{} · {} locations",
                        match s.leftovers.len() {
                            1 => "1 possible leftover".into(),
                            n => format!("{n} possible leftovers"),
                        },
                        s.resources.entries.len()
                    ),
                },
                None => [
                    "Installed and orphaned",
                    "User and system caches",
                    "Possible leftovers",
                ][i]
                    .to_owned(),
            };
            let resp = hit(ui, id, card, &format!("{title}, {sub}"));
            let lift = if self.reduced {
                0.
            } else {
                ui.ctx.animate(
                    id.with("lift"),
                    if resp.hovered { 5. } else { 0. },
                    Tuning::PRESS,
                )
            };
            let phase = motion::reveal(
                ui,
                id.with("summary"),
                (scanned, busy),
                0.30 + 0.07 * i as f32,
            );
            let press = motion::value(ui, id.with("press"), resp.held as u8 as f32, Tuning::PRESS);
            let card = card.shrink(2. * press).translate(vec2(0., -lift));
            ui.glass(id.with("panel"), card, 25., ui.ctx.theme.regular, false);
            let start = card.min + vec2(21., 18.);
            let color = COLORS[i];
            let icon_size = 28. + 4. * (PI * phase).sin() + 0.4 * lift;
            ui.painter()
                .icon(start + vec2(13., 13.), icon_size, icon, color);
            ui.painter().icon(
                vec2(card.max.x - 28. + 0.75 * lift, start.y + 12.),
                18.,
                Icon::ChevronRight,
                SOFT,
            );
            label(
                ui,
                start + vec2(0., 41.),
                title,
                21.,
                Weight::Semibold,
                WHITE,
                cw - 40.,
            );
            label(
                ui,
                start + vec2(0., 73. + 6. * (1. - phase)),
                &sub,
                14.,
                Weight::Regular,
                SOFT.fade(0.55 + 0.45 * phase),
                cw - 34.,
            );
            if resp.clicked() {
                self.navigate(i + 1, ui.ctx.time);
            }
        }
        let y = h - 51.;
        if let Some((total, free)) = self.disk {
            let info = format!("{} free of {}", human(free), human(total));
            label(ui, vec2(x, y), &info, 13., Weight::Medium, SOFT, 210.);
            let bar = rect(x + 196., y + 6., width * 0.19, 6.);
            ui.painter().fill(bar, Corner::Capsule, Color::white(0.18));
            let used = total.saturating_sub(free) as f32 / total.max(1) as f32;
            let fill = motion::value(ui, Id::new("space-used"), used, Tuning::SMOOTH)
                * motion::reveal(ui, Id::new("space-in"), (), 0.48);
            ui.painter().gradient(
                Rect::from_min_size(bar.min, vec2(bar.width() * fill.clamp(0., 1.), 6.)),
                Corner::Capsule,
                MINT,
                COLORS[0],
                vec2(1., 0.),
            );
        }
        label(
            ui,
            vec2(x + width - 235., y),
            self.error
                .as_deref()
                .unwrap_or("Changes require your review"),
            13.,
            Weight::Medium,
            SOFT,
            235.,
        );
    }
}
fn main() -> Result<(), String> {
    let demo = std::env::args().any(|a| a == "--demo");
    let flag = |name| std::env::args().any(|a| a == name);
    let managed = flag("--tray-window");
    let scan = flag("--scan");
    if !demo && !managed && !flag("--no-tray") {
        let initial = if scan {
            Some(tray::Action::Scan)
        } else if flag("--tray") {
            None
        } else {
            Some(tray::Action::Open)
        };
        match tray::run(initial) {
            Ok(true) => return Ok(()),
            Ok(false) => eprintln!("No system tray available. Opening a standalone window."),
            Err(e) => eprintln!("Tray unavailable: {e}. Opening a standalone window."),
        }
    }
    let mut app = Aurora::new(demo);
    app.tray_window = managed;
    if scan {
        app.start(0.);
    }
    run(
        Options {
            title: "Aurora Glass".into(),
            size: (1120., 760.),
            min_size: Some((920., 680.)),
            ..Default::default()
        },
        app,
    )
}
#[cfg(test)]
mod tests;
