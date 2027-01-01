use gtk::cairo::{Context, LinearGradient, RadialGradient};
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::f64::consts::PI;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;

const CSS: &str = include_str!("../aurora.css");

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Overview,
    Applications,
    Storage,
    Activity,
    Review,
}
struct State {
    page: Page,
    report: Option<aurora::Report>,
    selected: HashSet<usize>,
    expanded: HashSet<usize>,
    query: String,
    orphans: bool,
    limit: usize,
    storage: Option<String>,
    storage_path: Option<PathBuf>,
    folders: Vec<aurora::storage::FolderSize>,
    total_bytes: u64,
    busy: bool,
    error: Option<String>,
    demo: bool,
}
struct Ui {
    root: gtk::Box,
    stage: gtk::Box,
    title: gtk::Label,
    nav: Vec<(Page, gtk::Button)>,
    glass: gtk::Button,
    state: RefCell<State>,
    glass_on: Rc<Cell<bool>>,
    meters: RefCell<Option<gtk::Box>>,
}
type AppUi = Rc<Ui>;

fn label(s: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(s));
    l.set_xalign(0.0);
    if !class.is_empty() {
        l.add_css_class(class);
    }
    l
}
fn centered(s: &str, class: &str) -> gtk::Label {
    let l = label(s, class);
    l.set_xalign(0.5);
    l
}
fn box_v(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}
fn box_h(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}
fn button(text: &str, class: &str) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    b.add_css_class(class);
    b
}
fn rounded(cr: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, 3.0 * PI / 2.0);
    cr.close_path();
}
fn star(cr: &Context, x: f64, y: f64, r: f64) {
    cr.move_to(x, y - r);
    cr.curve_to(
        x + r * 0.10,
        y - r * 0.25,
        x + r * 0.25,
        y - r * 0.10,
        x + r,
        y,
    );
    cr.curve_to(
        x + r * 0.25,
        y + r * 0.10,
        x + r * 0.10,
        y + r * 0.25,
        x,
        y + r,
    );
    cr.curve_to(
        x - r * 0.10,
        y + r * 0.25,
        x - r * 0.25,
        y + r * 0.10,
        x - r,
        y,
    );
    cr.curve_to(
        x - r * 0.25,
        y - r * 0.10,
        x - r * 0.10,
        y - r * 0.25,
        x,
        y - r,
    );
    cr.close_path();
    let _ = cr.fill();
}
fn icon(kind: &str, size: i32) -> gtk::DrawingArea {
    let a = gtk::DrawingArea::new();
    a.set_content_width(size);
    a.set_content_height(size);
    let kind = kind.to_owned();
    a.set_draw_func(move |_, cr, w, h| {
        let s = f64::from(w.min(h)) / 24.0;
        cr.scale(s, s);
        if kind == "brand" {
            let g = LinearGradient::new(2.0, 2.0, 23.0, 23.0);
            g.add_color_stop_rgb(0.0, 0.30, 0.91, 0.94);
            g.add_color_stop_rgb(0.52, 0.59, 0.48, 1.0);
            g.add_color_stop_rgb(1.0, 0.94, 0.43, 0.71);
            let _ = cr.set_source(&g);
            cr.move_to(1.0, 20.0);
            cr.line_to(9.0, 3.0);
            cr.curve_to(10.5, 0.0, 13.5, 0.0, 15.0, 3.0);
            cr.line_to(23.0, 20.0);
            cr.curve_to(19.0, 24.0, 15.0, 17.0, 12.0, 11.0);
            cr.line_to(8.0, 20.0);
            cr.curve_to(5.0, 24.0, 3.0, 23.0, 1.0, 20.0);
            let _ = cr.fill();
            cr.arc(12.0, 20.0, 2.1, 0.0, 2.0 * PI);
            let _ = cr.fill();
            return;
        }
        let (r, g, b) = match kind.as_str() {
            "overview" => (0.50, 0.32, 0.94),
            "apps" => (0.91, 0.46, 0.14),
            "storage" => (0.40, 0.32, 0.89),
            _ => (0.04, 0.63, 0.61),
        };
        let grad = LinearGradient::new(1.0, 0.0, 18.0, 24.0);
        grad.add_color_stop_rgb(
            0.0,
            (r + 0.32_f64).min(1.0),
            (g + 0.32_f64).min(1.0),
            (b + 0.32_f64).min(1.0),
        );
        grad.add_color_stop_rgb(0.48, r, g, b);
        grad.add_color_stop_rgb(1.0, r * 0.65, g * 0.65, b * 0.76);
        rounded(cr, 0.5, 0.5, 23.0, 23.0, 6.5);
        let _ = cr.set_source(&grad);
        let _ = cr.fill_preserve();
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.32);
        cr.set_line_width(0.8);
        let _ = cr.stroke();
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.set_line_width(1.7);
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        cr.set_line_join(gtk::cairo::LineJoin::Round);
        match kind.as_str() {
            "overview" => {
                star(cr, 10.5, 13.0, 6.2);
                star(cr, 17.8, 6.8, 3.1);
            }
            "apps" => {
                for (x, y) in [(5.0, 5.0), (13.5, 5.0), (5.0, 13.5), (13.5, 13.5)] {
                    rounded(cr, x, y, 5.5, 5.5, 1.3);
                    let _ = cr.stroke();
                }
            }
            "storage" => {
                cr.arc(11.0, 13.0, 7.0, 0.0, 2.0 * PI);
                let _ = cr.stroke();
                cr.move_to(11.0, 6.0);
                cr.line_to(11.0, 13.0);
                cr.line_to(18.0, 13.0);
                let _ = cr.stroke();
                cr.move_to(15.0, 4.0);
                cr.line_to(15.0, 9.0);
                cr.line_to(20.0, 9.0);
                let _ = cr.stroke();
            }
            _ => {
                cr.move_to(3.0, 12.0);
                for (x, y) in [
                    (8.0, 12.0),
                    (10.0, 6.0),
                    (13.0, 18.0),
                    (16.0, 10.0),
                    (21.0, 10.0),
                ] {
                    cr.line_to(x, y);
                }
                let _ = cr.stroke();
            }
        }
    });
    a
}
fn backdrop(glass: Rc<Cell<bool>>) -> gtk::DrawingArea {
    let a = gtk::DrawingArea::new();
    a.set_hexpand(true);
    a.set_vexpand(true);
    a.set_draw_func(move |_, cr, w, h| {
        if !glass.get() {
            cr.set_source_rgb(0.08, 0.08, 0.17);
            let _ = cr.paint();
            return;
        }
        let (w, h) = (f64::from(w), f64::from(h));
        let base = LinearGradient::new(0.0, 0.0, w * 0.75, h);
        base.add_color_stop_rgb(0.0, 0.29, 0.20, 0.64);
        base.add_color_stop_rgb(0.49, 0.16, 0.14, 0.37);
        base.add_color_stop_rgb(1.0, 0.12, 0.33, 0.52);
        let _ = cr.set_source(&base);
        let _ = cr.paint();
        for (x, y, r, red, green, blue, alpha) in [
            (0.94, 0.54, 0.55, 0.68, 0.16, 0.58, 0.8),
            (0.13, 0.93, 0.50, 0.13, 0.53, 0.66, 0.65),
            (0.25, 0.05, 0.53, 0.39, 0.29, 0.81, 0.6),
        ] {
            let grad = RadialGradient::new(w * x, h * y, 0.0, w * x, h * y, w.max(h) * r);
            grad.add_color_stop_rgba(0.0, red, green, blue, alpha);
            grad.add_color_stop_rgba(1.0, red, green, blue, 0.0);
            let _ = cr.set_source(&grad);
            let _ = cr.paint();
        }
        for i in 0..3 {
            let y = h * (0.43 + f64::from(i) * 0.19);
            cr.move_to(-20.0, y);
            cr.curve_to(
                w * 0.32,
                y - h * 0.10,
                w * 0.63,
                y + h * 0.10,
                w + 20.0,
                y + h * 0.40,
            );
            cr.line_to(w + 20.0, h + 20.0);
            cr.line_to(-20.0, h + 20.0);
            cr.close_path();
            let ribbon = LinearGradient::new(0.0, y, w * 0.2, h);
            ribbon.add_color_stop_rgba(0.0, 0.80, 0.69, 1.0, 0.13);
            ribbon.add_color_stop_rgba(0.10, 0.51, 0.58, 1.0, 0.09);
            ribbon.add_color_stop_rgba(1.0, 0.35, 0.55, 1.0, 0.01);
            let _ = cr.set_source(&ribbon);
            let _ = cr.fill();
        }
    });
    a
}
fn hero_art(glass: Rc<Cell<bool>>) -> gtk::DrawingArea {
    let a = gtk::DrawingArea::new();
    a.set_content_height(330);
    a.set_hexpand(true);
    a.set_draw_func(move |_, cr, w, h| {
        let w = f64::from(w);
        rounded(cr, 0.0, 0.0, w, f64::from(h), 16.0);
        cr.clip();
        let bg = LinearGradient::new(0.0, 0.0, w, 320.0);
        bg.add_color_stop_rgb(0.0, 0.08, 0.24, 0.40);
        bg.add_color_stop_rgb(0.46, 0.19, 0.13, 0.45);
        bg.add_color_stop_rgb(1.0, 0.37, 0.11, 0.38);
        let _ = cr.set_source(&bg);
        let _ = cr.paint();
        if glass.get() {
            let glow = RadialGradient::new(w * 0.47, 66.0, 0.0, w * 0.47, 66.0, w * 0.58);
            glow.add_color_stop_rgba(0.0, 0.49, 0.36, 0.93, 0.82);
            glow.add_color_stop_rgba(1.0, 0.35, 0.22, 0.72, 0.0);
            let _ = cr.set_source(&glow);
            let _ = cr.paint();
            let wave = LinearGradient::new(0.0, 0.0, w, 0.0);
            wave.add_color_stop_rgba(0.0, 0.12, 0.95, 1.0, 0.38);
            wave.add_color_stop_rgba(0.38, 0.36, 0.64, 1.0, 0.12);
            wave.add_color_stop_rgba(0.70, 0.84, 0.52, 1.0, 0.21);
            wave.add_color_stop_rgba(1.0, 1.0, 0.53, 0.84, 0.37);
            let _ = cr.set_source(&wave);
            cr.set_line_width(1.15);
            for i in 0..42 {
                let t = f64::from(i);
                cr.move_to(0.0, 95.0 + t * 2.7);
                cr.curve_to(
                    w * 0.24,
                    245.0 - t * 1.1,
                    w * 0.40,
                    142.0 + t * 1.8,
                    w * 0.57,
                    157.0 + t * 0.9,
                );
                cr.curve_to(
                    w * 0.73,
                    176.0 + t * 0.5,
                    w * 0.85,
                    72.0 + t * 2.4,
                    w,
                    120.0 + t * 2.9,
                );
                let _ = cr.stroke();
            }
            for i in 0..44 {
                let x = f64::from((i * 179 + 5) % 700) / 700.0 * w;
                let y = f64::from(9 + (i * 53) % 213);
                cr.set_source_rgba(0.9, 0.94, 1.0, 0.24 + f64::from(i % 5) * 0.08);
                cr.arc(x, y, if i % 7 == 0 { 1.5 } else { 0.7 }, 0.0, 2.0 * PI);
                let _ = cr.fill();
            }
        }
        let cx = w / 2.0;
        let cy = 96.0;
        let halo = RadialGradient::new(cx, cy, 57.0, cx, cy, 90.0);
        halo.add_color_stop_rgba(0.0, 0.61, 0.59, 1.0, 0.35);
        halo.add_color_stop_rgba(1.0, 0.61, 0.59, 1.0, 0.0);
        cr.arc(cx, cy, 90.0, 0.0, 2.0 * PI);
        let _ = cr.set_source(&halo);
        let _ = cr.fill();
        let rim = LinearGradient::new(cx - 60.0, cy - 65.0, cx + 50.0, cy + 70.0);
        rim.add_color_stop_rgb(0.0, 0.74, 0.86, 1.0);
        rim.add_color_stop_rgb(0.30, 0.65, 0.52, 1.0);
        rim.add_color_stop_rgb(0.68, 0.49, 0.33, 0.91);
        rim.add_color_stop_rgb(1.0, 0.28, 0.86, 1.0);
        cr.arc(cx, cy, 74.0, 0.0, 2.0 * PI);
        let _ = cr.set_source(&rim);
        let _ = cr.fill();
        cr.arc(cx, cy, 68.0, 0.0, 2.0 * PI);
        let sphere = RadialGradient::new(cx - 26.0, cy - 38.0, 1.0, cx + 12.0, cy + 18.0, 94.0);
        sphere.add_color_stop_rgb(0.0, 0.91, 0.96, 1.0);
        sphere.add_color_stop_rgb(0.13, 0.69, 0.73, 1.0);
        sphere.add_color_stop_rgb(0.40, 0.49, 0.39, 0.95);
        sphere.add_color_stop_rgb(0.73, 0.27, 0.13, 0.69);
        sphere.add_color_stop_rgb(1.0, 0.82, 0.42, 0.95);
        let _ = cr.set_source(&sphere);
        let _ = cr.fill_preserve();
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.28);
        cr.set_line_width(1.2);
        let _ = cr.stroke();
        cr.set_source_rgb(0.97, 0.97, 1.0);
        star(cr, cx - 5.0, cy + 3.0, 31.0);
        star(cr, cx + 23.0, cy - 21.0, 13.0);
    });
    a
}

fn clear_box(b: &gtk::Box) {
    while let Some(child) = b.first_child() {
        b.remove(&child);
    }
}
fn section(title: &str, note: &str) -> gtk::Box {
    let line = box_h(8);
    line.set_margin_top(13);
    line.set_margin_bottom(2);
    let heading = label(title, "section-title");
    heading.set_hexpand(true);
    line.append(&heading);
    if !note.is_empty() {
        line.append(&label(note, "muted"));
    }
    line
}
fn action_button(text: &str) -> gtk::Button {
    button(text, "action")
}
fn page_title(title: &str, description: &str) -> gtk::Box {
    let b = box_v(5);
    b.append(&label(title, "page-title"));
    let sub = label(description, "muted");
    sub.set_wrap(true);
    b.append(&sub);
    b
}
fn disk_info() -> Option<(u64, u64)> {
    let home = std::env::var_os("HOME").unwrap_or_else(|| "/".into());
    let out = std::process::Command::new("/usr/bin/df")
        .arg("-Pk")
        .arg(home)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let fields: Vec<&str> = text.lines().last()?.split_whitespace().collect();
    let total = fields.get(1)?.parse::<u64>().ok()?.saturating_mul(1024);
    let free = fields.get(3)?.parse::<u64>().ok()?.saturating_mul(1024);
    Some((total, free))
}
fn meter_card(name: &str, value: &str, fraction: f64, accent: &str) -> gtk::Box {
    let card = box_v(6);
    card.add_css_class("panel");
    card.add_css_class("meter-card");
    card.set_hexpand(true);
    card.append(&label(name, "muted"));
    card.append(&label(value, "meter-value"));
    let bar = gtk::ProgressBar::new();
    bar.set_fraction(fraction.clamp(0.0, 1.0));
    bar.add_css_class(accent);
    card.append(&bar);
    card
}
fn activity_cards(demo: bool) -> gtk::Box {
    let (load, used, total) = if demo {
        (0.83, 9.2, 16.0)
    } else {
        aurora::metrics()
    };
    let cards = box_h(10);
    if let Some((capacity, free)) = if demo {
        Some((256u64 << 30, 103u64 << 30))
    } else {
        disk_info()
    } {
        cards.append(&meter_card(
            "Home storage",
            &format!("{} free", aurora::human(free)),
            if capacity > 0 {
                1.0 - free as f64 / capacity as f64
            } else {
                0.0
            },
            "cyan",
        ));
    } else {
        cards.append(&meter_card("Home storage", "Unavailable", 0.0, "cyan"));
    }
    cards.append(&meter_card(
        "Memory",
        &format!("{used:.1} / {total:.1} GiB"),
        if total > 0.0 { used / total } else { 0.0 },
        "purple",
    ));
    cards.append(&meter_card(
        "CPU load",
        &format!("{load:.2} avg"),
        (load
            / std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1) as f64)
            .min(1.0),
        "purple",
    ));
    cards
}
fn overview(ui: &AppUi) {
    let hero = gtk::Overlay::new();
    hero.add_css_class("hero");
    hero.set_overflow(gtk::Overflow::Hidden);
    hero.set_child(Some(&hero_art(ui.glass_on.clone())));
    let copy = box_v(8);
    copy.set_halign(gtk::Align::Center);
    copy.set_valign(gtk::Align::End);
    copy.set_margin_bottom(22);
    copy.set_margin_start(10);
    copy.set_margin_end(10);
    copy.append(&centered("Ready for a checkup?", "hero-title"));
    copy.append(&centered(
        "Review package dependencies and local storage.",
        "hero-sub",
    ));
    let scan = button(
        if ui.state.borrow().busy {
            "Scanning…"
        } else if ui.state.borrow().demo {
            "Run demo scan"
        } else {
            "Run package scan"
        },
        "hero-action",
    );
    scan.set_halign(gtk::Align::Center);
    scan.set_margin_top(5);
    scan.set_sensitive(!ui.state.borrow().busy);
    let u = ui.clone();
    scan.connect_clicked(move |_| start_packages(&u));
    copy.append(&scan);
    hero.add_overlay(&copy);
    ui.stage.append(&hero);
    ui.stage.append(&section(
        "System activity",
        if ui.state.borrow().demo {
            "Sample readings"
        } else {
            "Local readings"
        },
    ));
    let meters = box_v(0);
    meters.append(&activity_cards(ui.state.borrow().demo));
    ui.meters.replace(Some(meters.clone()));
    ui.stage.append(&meters);
    ui.stage.append(&section("Quick tools", ""));
    let shortcuts = box_h(10);
    for (name, kind, page) in [
        ("Review packages", "apps", Page::Applications),
        ("Explore storage", "storage", Page::Storage),
        ("System activity", "activity", Page::Activity),
    ] {
        let b = gtk::Button::new();
        b.add_css_class("panel");
        b.add_css_class("shortcut");
        b.set_hexpand(true);
        let row = box_h(9);
        row.append(&icon(kind, 25));
        row.append(&label(name, "shortcut-text"));
        b.set_child(Some(&row));
        let u = ui.clone();
        b.connect_clicked(move |_| go(&u, page));
        shortcuts.append(&b);
    }
    ui.stage.append(&shortcuts);
}
fn go(ui: &AppUi, page: Page) {
    ui.state.borrow_mut().page = page;
    render(ui);
}
fn render(ui: &AppUi) {
    let page = ui.state.borrow().page;
    ui.meters.replace(None);
    clear_box(&ui.stage);
    ui.title.set_text(match page {
        Page::Overview => "Overview",
        Page::Applications => "Applications",
        Page::Storage => "Storage map",
        Page::Activity => "System activity",
        Page::Review => "Review selection",
    });
    for (p, b) in &ui.nav {
        if *p == page || (*p == Page::Applications && page == Page::Review) {
            b.add_css_class("active");
        } else {
            b.remove_css_class("active");
        }
    }
    if ui.state.borrow().busy {
        let progress = box_h(10);
        progress.add_css_class("panel");
        progress.add_css_class("scan-progress");
        let spinner = gtk::Spinner::new();
        spinner.set_size_request(20, 20);
        spinner.start();
        progress.append(&spinner);
        progress.append(&label("Scanning local data…", "muted"));
        ui.stage.append(&progress);
    }
    let error = ui.state.borrow().error.clone();
    if let Some(e) = error {
        let l = label(&format!("Scan failed · {e}"), "error");
        l.set_wrap(true);
        ui.stage.append(&l);
    }
    match page {
        Page::Overview => overview(ui),
        Page::Applications => packages(ui),
        Page::Storage => storage_page(ui),
        Page::Activity => activity_page(ui),
        Page::Review => review(ui),
    }
}
enum ScanData {
    Packages(aurora::Report),
    Storage(String, PathBuf, Vec<aurora::storage::FolderSize>, u64),
}
fn receive_scan(ui: &AppUi, rx: mpsc::Receiver<Result<ScanData, String>>) {
    let u = ui.clone();
    glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
        match rx.try_recv() {
            Ok(result) => {
                let mut s = u.state.borrow_mut();
                s.busy = false;
                match result {
                    Ok(ScanData::Packages(report)) => {
                        s.report = Some(report);
                        s.selected.clear();
                        s.expanded.clear();
                        s.query.clear();
                        s.orphans = false;
                        s.limit = 75;
                        if s.page == Page::Overview || s.page == Page::Applications {
                            s.page = Page::Applications;
                        }
                    }
                    Ok(ScanData::Storage(summary, path, folders, total)) => {
                        s.folders = folders;
                        s.total_bytes = total;
                        s.storage = Some(summary);
                        s.storage_path = Some(path);
                    }
                    Err(e) => s.error = Some(e),
                }
                drop(s);
                render(&u);
                glib::ControlFlow::Break
            }
            Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
            Err(mpsc::TryRecvError::Disconnected) => {
                let mut s = u.state.borrow_mut();
                s.busy = false;
                s.error = Some("The scan worker stopped unexpectedly.".into());
                drop(s);
                render(&u);
                glib::ControlFlow::Break
            }
        }
    });
}
fn start_packages(ui: &AppUi) {
    {
        let mut s = ui.state.borrow_mut();
        if s.busy {
            return;
        }
        s.busy = true;
        s.error = None;
    }
    let demo = ui.state.borrow().demo;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = if demo {
            Ok(aurora::packages::demo())
        } else {
            aurora::client::scan()
        };
        let _ = tx.send(result.map(ScanData::Packages).map_err(|e| format!("{e:#}")));
    });
    render(ui);
    receive_scan(ui, rx);
}
fn start_storage(ui: &AppUi, path: PathBuf) {
    {
        let mut s = ui.state.borrow_mut();
        if s.busy {
            return;
        }
        s.busy = true;
        s.error = None;
        s.page = Page::Storage;
    }
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = aurora::storage::scan(&path)
            .map(|report| {
                let mut summary = aurora::storage::summary(&report);
                if let Some((pos, _)) = summary.char_indices().nth(50_000) {
                    summary.truncate(pos);
                    summary.push_str(
                        "\nReport shortened. Run aurora storage with --json for all results.",
                    );
                }
                let folders = report
                    .folders
                    .into_iter()
                    .filter(|f| f.path.parent() == Some(report.root.as_path()))
                    .take(8)
                    .collect();
                ScanData::Storage(summary, report.root, folders, report.total_bytes)
            })
            .map_err(|e| format!("{e:#}"));
        let _ = tx.send(result);
    });
    render(ui);
    receive_scan(ui, rx);
}
fn packages(ui: &AppUi) {
    let heading = box_h(12);
    let title = page_title(
        "Installed packages",
        "Search the local inventory and inspect the evidence behind each finding.",
    );
    title.set_hexpand(true);
    heading.append(&title);
    if ui.state.borrow().report.is_some() {
        let refresh = button("Refresh", "quiet");
        refresh.set_valign(gtk::Align::Center);
        refresh.set_sensitive(!ui.state.borrow().busy);
        let u = ui.clone();
        refresh.connect_clicked(move |_| start_packages(&u));
        heading.append(&refresh);
    }
    ui.stage.append(&heading);
    let has_report = ui.state.borrow().report.is_some();
    if !has_report {
        let empty = box_v(12);
        empty.add_css_class("panel");
        empty.add_css_class("padded");
        empty.append(&label("No inventory yet", "section-title"));
        empty.append(&label(
            "Run a package scan to populate the guided review.",
            "muted",
        ));
        let b = action_button(if ui.state.borrow().busy {
            "Scanning…"
        } else {
            "Scan packages"
        });
        b.set_halign(gtk::Align::Start);
        b.set_sensitive(!ui.state.borrow().busy);
        let u = ui.clone();
        b.connect_clicked(move |_| start_packages(&u));
        empty.append(&b);
        ui.stage.append(&empty);
        return;
    }
    let warnings = ui
        .state
        .borrow()
        .report
        .as_ref()
        .map(|r| r.warnings.clone())
        .unwrap_or_default();
    if !warnings.is_empty() {
        let warning = label(&format!("Scan notes · {}", warnings.join(" · ")), "notice");
        warning.set_wrap(true);
        ui.stage.append(&warning);
    }
    let controls = box_h(10);
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search packages or sources"));
    search.set_hexpand(true);
    search.set_text(&ui.state.borrow().query);
    controls.append(&search);
    let filter = gtk::CheckButton::with_label("Orphans only");
    filter.set_active(ui.state.borrow().orphans);
    controls.append(&filter);
    ui.stage.append(&controls);
    let count = label("", "muted");
    ui.stage.append(&count);
    let list = box_v(0);
    list.add_css_class("list-panel");
    let footer = box_h(10);
    ui.stage.append(&footer);
    ui.stage.append(&list);
    package_rows(ui, &list, &footer, &count);
    let u = ui.clone();
    let l = list.clone();
    let f = footer.clone();
    let c = count.clone();
    search.connect_search_changed(move |entry| {
        {
            let mut s = u.state.borrow_mut();
            s.query = entry.text().to_string();
            s.limit = 75;
        }
        package_rows(&u, &l, &f, &c);
    });
    let u = ui.clone();
    let l = list.clone();
    let f = footer.clone();
    let c = count.clone();
    filter.connect_toggled(move |check| {
        {
            let mut s = u.state.borrow_mut();
            s.orphans = check.is_active();
            s.limit = 75;
        }
        package_rows(&u, &l, &f, &c);
    });
}
fn update_footer(ui: &AppUi, footer: &gtk::Box) {
    clear_box(footer);
    let s = ui.state.borrow();
    let size: u64 = s
        .report
        .as_ref()
        .map(|r| {
            r.packages
                .iter()
                .enumerate()
                .filter(|(index, _)| s.selected.contains(index))
                .fold(0u64, |total, (_, p)| total.saturating_add(p.size))
        })
        .unwrap_or(0);
    let total = label(
        &format!("{} selected · {}", s.selected.len(), aurora::human(size)),
        "section-title",
    );
    total.set_hexpand(true);
    footer.append(&total);
    let b = action_button("Review selection");
    b.set_sensitive(!s.selected.is_empty());
    drop(s);
    let u = ui.clone();
    b.connect_clicked(move |_| go(&u, Page::Review));
    footer.append(&b);
}
// The inventory uses booleans for marks. Only display a negative when the
// source actually supplies that mark.
fn evidence_text(p: &aurora::Package, orphan_check_failed: bool) -> String {
    let explicit = if p.explicit {
        "Yes"
    } else if p.source == "demo"
        || p.reason.contains("install reason: dependency")
        || p.reason.contains("APT automatic installation mark")
    {
        "No"
    } else {
        "Unknown"
    };
    let orphan = if p.orphan {
        "Yes"
    } else if p.source == "demo" || (p.source == "pacman" && !orphan_check_failed) {
        "No"
    } else {
        "Unknown"
    };
    let last_seen = p
        .last_seen
        .map(|t| format!("Unix {t}"))
        .unwrap_or_else(|| "Unknown".into());
    format!(
        "{}\nCategory · {}  |  Explicit · {}  |  Orphan · {}\nLast seen · {}",
        p.reason, p.category, explicit, orphan, last_seen
    )
}
fn package_rows(ui: &AppUi, list: &gtk::Box, footer: &gtk::Box, count: &gtk::Label) {
    clear_box(list);
    let s = ui.state.borrow();
    let q = s.query.to_lowercase();
    let all = s
        .report
        .as_ref()
        .map(|r| r.packages.clone())
        .unwrap_or_default();
    let filtered: Vec<_> = all
        .into_iter()
        .enumerate()
        .filter(|(_, p)| {
            (!s.orphans || p.orphan)
                && (q.is_empty()
                    || p.name.to_lowercase().contains(&q)
                    || p.source.to_lowercase().contains(&q))
        })
        .collect();
    let limit = s.limit;
    let total_count = filtered.len();
    let selected = s.selected.clone();
    let expanded = s.expanded.clone();
    let orphan_check_failed = s.report.as_ref().is_some_and(|r| {
        r.warnings.iter().any(|w| {
            w.contains("Cannot verify Pacman orphans") || w.contains("pacman orphan query failed")
        })
    });
    drop(s);
    count.set_text(&format!(
        "{} of {} packages shown",
        total_count.min(limit),
        total_count
    ));
    if filtered.is_empty() {
        let empty = label("No packages match this filter.", "muted");
        empty.set_margin_top(18);
        empty.set_margin_bottom(18);
        empty.set_margin_start(15);
        list.append(&empty);
    }
    for (index, p) in filtered.into_iter().take(limit) {
        let outer = box_v(6);
        outer.add_css_class("package-row");
        let row = box_h(10);
        let check = gtk::CheckButton::new();
        check.set_active(selected.contains(&index));
        check.set_sensitive(!p.protected);
        check.set_tooltip_text(Some(if p.protected {
            "Protected package"
        } else {
            "Select for review"
        }));
        let u = ui.clone();
        let f = footer.clone();
        check.connect_toggled(move |b| {
            let mut s = u.state.borrow_mut();
            if b.is_active() {
                s.selected.insert(index);
            } else {
                s.selected.remove(&index);
            }
            drop(s);
            update_footer(&u, &f);
        });
        row.append(&check);
        let info = box_v(3);
        info.set_hexpand(true);
        let name_label = label(&p.name, "package-name");
        name_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        name_label.set_max_width_chars(30);
        name_label.set_tooltip_text(Some(&p.name));
        info.append(&name_label);
        let source_label = label(&format!("{} · {}", p.version, p.source), "muted");
        source_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        source_label.set_max_width_chars(30);
        info.append(&source_label);
        row.append(&info);
        if p.protected {
            row.append(&label("Protected", "badge"));
        } else if p.orphan {
            row.append(&label("Orphan", "badge"));
        }
        row.append(&label(&aurora::human(p.size), "amount"));
        let detail = gtk::Button::with_label(if expanded.contains(&index) {
            "Hide evidence"
        } else {
            "Evidence"
        });
        detail.add_css_class("quiet");
        let u = ui.clone();
        let l = list.downgrade();
        let f = footer.clone();
        let c = count.clone();
        detail.connect_clicked(move |_| {
            let mut s = u.state.borrow_mut();
            if !s.expanded.remove(&index) {
                s.expanded.insert(index);
            }
            drop(s);
            if let Some(l) = l.upgrade() {
                package_rows(&u, &l, &f, &c);
            }
        });
        row.append(&detail);
        outer.append(&row);
        if expanded.contains(&index) {
            let evidence = label(&evidence_text(&p, orphan_check_failed), "evidence");
            evidence.set_wrap(true);
            evidence.set_margin_start(32);
            outer.append(&evidence);
        }
        list.append(&outer);
    }
    if total_count > limit {
        let more = button("Show more packages", "quiet");
        more.set_margin_top(10);
        more.set_margin_bottom(10);
        more.set_halign(gtk::Align::Center);
        let u = ui.clone();
        let l = list.downgrade();
        let f = footer.clone();
        let c = count.clone();
        more.connect_clicked(move |_| {
            u.state.borrow_mut().limit += 75;
            if let Some(l) = l.upgrade() {
                package_rows(&u, &l, &f, &c);
            }
        });
        list.append(&more);
    }
    update_footer(ui, footer);
}
fn review(ui: &AppUi) {
    ui.stage.append(&page_title(
        "Review selection",
        "Review the selected packages and their evidence. This view makes no changes.",
    ));
    let s = ui.state.borrow();
    let selected: Vec<_> = s
        .report
        .as_ref()
        .map(|r| {
            r.packages
                .iter()
                .enumerate()
                .filter(|(index, _)| s.selected.contains(index))
                .map(|(_, p)| p.clone())
                .collect()
        })
        .unwrap_or_default();
    drop(s);
    let list = box_v(0);
    list.add_css_class("list-panel");
    let mut total = 0u64;
    for p in selected {
        total = total.saturating_add(p.size);
        let row = box_v(4);
        row.add_css_class("package-row");
        row.append(&label(
            &format!("{}  ·  {}", p.name, aurora::human(p.size)),
            "package-name",
        ));
        let why = label(&format!("{} · {}", p.source, p.reason), "muted");
        why.set_wrap(true);
        row.append(&why);
        list.append(&row);
    }
    ui.stage.append(&list);
    ui.stage.append(&label(
        &format!("Selected package size · {}", aurora::human(total)),
        "section-title",
    ));
    let back = button("Back to packages", "quiet");
    back.set_halign(gtk::Align::Start);
    let u = ui.clone();
    back.connect_clicked(move |_| go(&u, Page::Applications));
    ui.stage.append(&back);
}
fn storage_page(ui: &AppUi) {
    ui.stage.append(&page_title(
        "Storage map",
        "Inspect a folder and review its local storage usage.",
    ));
    if ui.state.borrow().demo {
        ui.stage.append(&label(
            "Folder scans use real files. Restart without --demo to choose a folder.",
            "notice",
        ));
        return;
    }
    let panel = box_v(12);
    panel.add_css_class("panel");
    panel.add_css_class("padded");
    panel.append(&label("Choose a location", "section-title"));
    let controls = box_h(10);
    let home = action_button(if ui.state.borrow().busy {
        "Scanning…"
    } else {
        "Scan home folder"
    });
    home.set_sensitive(!ui.state.borrow().busy);
    let u = ui.clone();
    home.connect_clicked(move |_| {
        if let Some(path) = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        {
            start_storage(&u, path);
        } else {
            u.state.borrow_mut().error = Some("Home folder unavailable".into());
            render(&u);
        }
    });
    controls.append(&home);
    let choose = button("Choose folder…", "quiet");
    choose.set_sensitive(!ui.state.borrow().busy);
    let u = ui.clone();
    choose.connect_clicked(move |_| {
        let parent = u.root.root().and_then(|r| r.downcast::<gtk::Window>().ok());
        let dialog = gtk::FileChooserNative::new(
            Some("Select a folder"),
            parent.as_ref(),
            gtk::FileChooserAction::SelectFolder,
            Some("Scan folder"),
            Some("Cancel"),
        );
        let u = u.clone();
        dialog.connect_response(move |d, response| {
            if response == gtk::ResponseType::Accept
                && let Some(path) = d.file().and_then(|f| f.path())
            {
                start_storage(&u, path);
            }
            d.hide();
        });
        dialog.show();
    });
    controls.append(&choose);
    panel.append(&controls);
    ui.stage.append(&panel);
    let s = ui.state.borrow();
    if let Some(summary) = &s.storage {
        ui.stage.append(&section("Storage report", "Local scan"));
        if let Some(path) = &s.storage_path {
            let path_label = label(&path.display().to_string(), "muted");
            path_label.set_selectable(true);
            path_label.set_wrap(true);
            ui.stage.append(&path_label);
        }
        if !s.folders.is_empty() {
            let chart = box_v(10);
            chart.add_css_class("panel");
            chart.add_css_class("padded");
            chart.append(&label(
                "Largest subfolders · select a folder to scan inside",
                "muted",
            ));
            for folder in &s.folders {
                let line = box_h(8);
                let name = folder
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy();
                let child = gtk::Button::new();
                let title = label(&name, "package-name");
                title.set_ellipsize(gtk::pango::EllipsizeMode::End);
                title.set_width_chars(17);
                title.set_max_width_chars(17);
                child.set_child(Some(&title));
                child.set_sensitive(!s.busy);
                child.set_tooltip_text(Some(&name));
                let u = ui.clone();
                let path = folder.path.clone();
                child.connect_clicked(move |_| start_storage(&u, path.clone()));
                let bar = gtk::ProgressBar::new();
                bar.set_hexpand(true);
                bar.set_valign(gtk::Align::Center);
                bar.add_css_class("cyan");
                bar.set_fraction(folder.bytes as f64 / s.total_bytes.max(1) as f64);
                line.append(&child);
                line.append(&bar);
                line.append(&label(&aurora::human(folder.bytes), "amount"));
                chart.append(&line);
            }
            ui.stage.append(&chart);
        }
        let report = gtk::TextView::new();
        report.set_editable(false);
        report.set_cursor_visible(false);
        report.set_monospace(true);
        report.set_wrap_mode(gtk::WrapMode::WordChar);
        report.add_css_class("report-text");
        report.buffer().set_text(summary);
        ui.stage.append(&report);
    } else {
        let hint = label(
            "The scan reads the selected folder and displays a storage summary here.",
            "muted",
        );
        hint.set_wrap(true);
        ui.stage.append(&hint);
    }
}
fn activity_page(ui: &AppUi) {
    ui.stage.append(&page_title(
        "System activity",
        if ui.state.borrow().demo {
            "Sample readings for the demo."
        } else {
            "Live readings from this device. CPU shows the one-minute load average."
        },
    ));
    let meters = box_v(0);
    meters.append(&activity_cards(ui.state.borrow().demo));
    ui.meters.replace(Some(meters.clone()));
    ui.stage.append(&meters);
    let panel = box_v(6);
    panel.add_css_class("panel");
    panel.add_css_class("padded");
    panel.append(&label("Reading these values", "section-title"));
    let description = label(
        "Memory shows used and total physical memory. CPU load is the average number of runnable or waiting tasks over the past minute. Home storage shows available space on the home filesystem.",
        "muted",
    );
    description.set_wrap(true);
    panel.append(&description);
    ui.stage.append(&panel);
}
fn build(app: &gtk::Application, demo: bool) {
    let provider = gtk::CssProvider::new();
    provider.load_from_data(CSS);
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("Aurora")
        .default_width(1000)
        .default_height(700)
        .build();
    let glass_on = Rc::new(Cell::new(true));
    let background = backdrop(glass_on.clone());
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&background));
    let root = box_h(0);
    root.add_css_class("aurora-app");
    overlay.add_overlay(&root);
    let rail = box_v(4);
    rail.add_css_class("rail");
    rail.set_size_request(188, -1);
    let brand = box_h(8);
    brand.add_css_class("brand");
    brand.append(&icon("brand", 32));
    brand.append(&label("Aurora", "wordmark"));
    rail.append(&brand);
    let mut nav = Vec::new();
    for (page, name, kind, group) in [
        (Page::Overview, "Overview", "overview", ""),
        (Page::Applications, "Applications", "apps", "Maintenance"),
        (Page::Storage, "Storage map", "storage", "Files"),
        (Page::Activity, "Activity", "activity", "System"),
    ] {
        if !group.is_empty() {
            let section = label(group, "rail-heading");
            rail.append(&section);
        }
        let b = gtk::Button::new();
        b.add_css_class("nav-button");
        let row = box_h(10);
        row.append(&icon(kind, 25));
        row.append(&label(name, "nav-text"));
        b.set_child(Some(&row));
        rail.append(&b);
        nav.push((page, b));
    }
    let main = box_v(0);
    main.set_hexpand(true);
    main.set_vexpand(true);
    let header = box_h(10);
    header.add_css_class("topbar");
    let title = label("Overview", "header-title");
    title.set_hexpand(true);
    title.set_valign(gtk::Align::Center);
    header.append(&title);
    let status = label(
        if demo {
            "Simulated data"
        } else {
            "Local device"
        },
        "header-note",
    );
    status.set_valign(gtk::Align::Center);
    header.append(&status);
    let glass = button("◉  Glass on", "glass-toggle");
    glass.set_valign(gtk::Align::Center);
    glass.set_tooltip_text(Some("Toggle glass effects"));
    header.append(&glass);
    main.append(&header);
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_vexpand(true);
    let stage = box_v(14);
    stage.add_css_class("stage");
    scroll.set_child(Some(&stage));
    main.append(&scroll);
    root.append(&rail);
    root.append(&main);
    window.set_child(Some(&overlay));
    let ui = Rc::new(Ui {
        root: root.clone(),
        stage,
        title,
        nav,
        glass: glass.clone(),
        glass_on,
        meters: RefCell::new(None),
        state: RefCell::new(State {
            page: Page::Overview,
            report: None,
            selected: HashSet::new(),
            expanded: HashSet::new(),
            query: String::new(),
            orphans: false,
            limit: 75,
            storage: None,
            storage_path: None,
            folders: vec![],
            total_bytes: 0,
            busy: false,
            error: None,
            demo,
        }),
    });
    for (page, b) in &ui.nav {
        let u = ui.clone();
        let p = *page;
        b.connect_clicked(move |_| go(&u, p));
    }
    let u = ui.clone();
    glass.connect_clicked(move |_| {
        let on = !u.glass_on.get();
        u.glass_on.set(on);
        if on {
            u.root.remove_css_class("solid");
        } else {
            u.root.add_css_class("solid");
        }
        u.glass.set_label(if on {
            "◉  Glass on"
        } else {
            "◉  Glass off"
        });
        background.queue_draw();
        render(&u);
    });
    let weak = Rc::downgrade(&ui);
    glib::timeout_add_seconds_local(10, move || {
        let Some(u) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if let Some(meters) = u.meters.borrow().as_ref() {
            clear_box(meters);
            meters.append(&activity_cards(u.state.borrow().demo));
        }
        glib::ControlFlow::Continue
    });
    render(&ui);
    window.present();
}
fn main() -> glib::ExitCode {
    let demo = std::env::args().any(|arg| arg == "--demo");
    let app = gtk::Application::builder()
        .application_id("io.github.chikobara.Aurora.Desktop")
        .build();
    app.connect_activate(move |app| build(app, demo));
    app.run_with_args(&["aurora-gtk"])
}
