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
    TransactionConfirm,
    Photos,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum StorageView {
    Overview,
    Folders,
    Files,
    Duplicates,
    Group(usize),
    TrashReview,
    Maintenance,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum PackageSort {
    Name,
    Size,
    Source,
}
struct MaintenanceView {
    cache: Result<aurora::cache::CacheReport, String>,
    leftovers: Result<Vec<aurora::leftovers::Leftover>, String>,
    inventory_notes: Vec<String>,
}
struct PerformanceView {
    processes: Vec<(String, u32, u64)>,
    startup: Vec<String>,
    battery: Option<u8>,
    rx: u64,
    tx: u64,
}
struct State {
    page: Page,
    report: Option<aurora::Report>,
    selected: HashSet<usize>,
    transaction_plan: Option<aurora::transaction::Plan>,
    transaction_names: Vec<String>,
    transaction_extra: HashSet<String>,
    transaction_dirty: bool,
    helper_ready: bool,
    expanded: HashSet<usize>,
    query: String,
    orphans: bool,
    hide_protected: bool,
    sort: PackageSort,
    limit: usize,
    storage: Option<aurora::storage::StorageReport>,
    storage_history: Vec<aurora::storage::StorageReport>,
    storage_view: StorageView,
    maintenance: Option<MaintenanceView>,
    trash_selected: HashSet<PathBuf>,
    trash_plan: Option<aurora::cleanup::Plan>,
    photos: Option<aurora::photos::PhotoReport>,
    photo_limit: usize,
    photo_root: Option<PathBuf>,
    photo_error: Option<String>,
    action_busy: bool,
    action_message: Option<String>,
    tracking: Option<bool>,
    tracking_status: Option<String>,
    performance: Option<PerformanceView>,
    performance_error: Option<String>,
    performance_busy: bool,
    show_startup: bool,
    reduced_motion: bool,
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
    search: RefCell<Option<gtk::SearchEntry>>,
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
            "photos" => (0.76, 0.27, 0.58),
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
            "photos" => {
                rounded(cr, 4.0, 5.0, 16.0, 14.0, 2.0);
                let _ = cr.stroke();
                cr.arc(15.5, 9.0, 1.5, 0.0, 2.0 * PI);
                let _ = cr.fill();
                cr.move_to(5.5, 17.0);
                cr.line_to(10.0, 11.5);
                cr.line_to(15.0, 17.0);
                let _ = cr.stroke();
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
    if page == Page::Activity
        && ui.state.borrow().performance.is_none()
        && !ui.state.borrow().performance_busy
    {
        start_performance(ui);
    } else {
        render(ui);
    }
}
fn render(ui: &AppUi) {
    let page = ui.state.borrow().page;
    ui.meters.replace(None);
    ui.search.replace(None);
    clear_box(&ui.stage);
    ui.title.set_text(match page {
        Page::Overview => "Overview",
        Page::Applications => "Applications",
        Page::Storage => "Storage map",
        Page::Activity => "System activity",
        Page::Review => "Review selection",
        Page::TransactionConfirm => "Confirm package removal",
        Page::Photos => "Photo review",
    });
    for (p, b) in &ui.nav {
        if *p == page
            || (*p == Page::Applications && matches!(page, Page::Review | Page::TransactionConfirm))
        {
            b.add_css_class("active");
        } else {
            b.remove_css_class("active");
        }
    }
    if ui.state.borrow().busy || ui.state.borrow().action_busy {
        let progress = box_h(10);
        progress.add_css_class("panel");
        progress.add_css_class("scan-progress");
        let spinner = gtk::Spinner::new();
        spinner.set_size_request(20, 20);
        if !ui.state.borrow().reduced_motion {
            spinner.start();
        }
        progress.append(&spinner);
        progress.append(&label(
            if ui.state.borrow().action_busy {
                "Working…"
            } else {
                "Scanning local data…"
            },
            "muted",
        ));
        ui.stage.append(&progress);
    }
    let message = ui.state.borrow().action_message.clone();
    if let Some(message) = message {
        let row = box_h(10);
        row.add_css_class("notice");
        let text = label(&message, "evidence");
        text.set_wrap(true);
        text.set_selectable(true);
        text.set_hexpand(true);
        row.append(&text);
        let dismiss = button("Dismiss", "quiet");
        let u = ui.clone();
        dismiss.connect_clicked(move |_| {
            u.state.borrow_mut().action_message = None;
            render(&u);
        });
        row.append(&dismiss);
        ui.stage.append(&row);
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
        Page::TransactionConfirm => transaction_confirm_page(ui),
        Page::Photos => photos_page(ui),
    }
}
fn run_action<T, F, C>(ui: &AppUi, work: F, done: C)
where
    T: Send + 'static,
    F: FnOnce() -> anyhow::Result<T> + Send + 'static,
    C: FnOnce(&AppUi, Result<T, String>) + 'static,
{
    {
        let mut s = ui.state.borrow_mut();
        if s.action_busy || s.busy || s.demo {
            return;
        }
        s.action_busy = true;
        s.action_message = None;
    }
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work().map_err(|e| format!("{e:#}")));
    });
    let u = ui.clone();
    let mut done = Some(done);
    render(ui);
    glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
            Err(mpsc::TryRecvError::Disconnected) => Err("The worker stopped unexpectedly.".into()),
        };
        u.state.borrow_mut().action_busy = false;
        if let Some(done) = done.take() {
            done(&u, result);
        }
        render(&u);
        glib::ControlFlow::Break
    });
}
fn package_rule(ui: &AppUi, name: String, rule: aurora::preferences::Rule) {
    run_action(
        ui,
        move || aurora::preferences::set_rule(&name, rule, 30),
        |u, result| match result {
            Ok(()) => {
                u.state.borrow_mut().action_message =
                    Some("Package rule saved. Refreshing inventory.".into());
                start_packages(u);
            }
            Err(e) => {
                u.state.borrow_mut().action_message = Some(format!("Could not save rule · {e}"))
            }
        },
    );
}
fn prepare_trash(ui: &AppUi) {
    let (root, selected) = {
        let s = ui.state.borrow();
        let Some(report) = &s.storage else {
            return;
        };
        (
            report.root.clone(),
            s.trash_selected.iter().cloned().collect::<Vec<_>>(),
        )
    };
    if selected.is_empty() {
        return;
    }
    run_action(
        ui,
        move || aurora::cleanup::prepare(&root, &selected),
        |u, result| {
            let mut s = u.state.borrow_mut();
            match result {
                Ok(plan) => {
                    s.trash_plan = Some(plan);
                    s.storage_view = StorageView::TrashReview;
                }
                Err(e) => s.action_message = Some(format!("Could not prepare Trash review · {e}")),
            }
        },
    );
}
fn commit_trash(ui: &AppUi) {
    let (plan, root) = {
        let s = ui.state.borrow();
        let (Some(plan), Some(report)) = (&s.trash_plan, &s.storage) else {
            return;
        };
        (plan.clone(), report.root.clone())
    };
    run_action(
        ui,
        move || aurora::cleanup::commit(&plan),
        move |u, result| {
            {
                let mut s = u.state.borrow_mut();
                s.trash_plan = None;
                s.trash_selected.clear();
                s.storage_view = StorageView::Overview;
                s.action_message = Some(match result {
                    Ok(outcome) => format!(
                        "Trash session {} · {} moved · {} skipped · {} warnings. No immediate disk space is freed. {} {}",
                        outcome.session,
                        outcome.moved.len(),
                        outcome.skipped.len(),
                        outcome.warnings.len(),
                        outcome.skipped.join(" · "),
                        outcome.warnings.join(" · ")
                    ),
                    Err(e) => format!("Trash move failed · {e}"),
                });
            }
            start_storage(u, root);
        },
    );
}
enum ScanData {
    Packages(aurora::Report),
    Storage(Box<aurora::storage::StorageReport>),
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
                        s.transaction_plan = None;
                        s.transaction_names.clear();
                        s.transaction_extra.clear();
                        s.transaction_dirty = false;
                        s.helper_ready = false;
                        s.expanded.clear();
                        s.query.clear();
                        s.orphans = false;
                        s.hide_protected = false;
                        s.limit = 75;
                        if s.page == Page::Overview || s.page == Page::Applications {
                            s.page = Page::Applications;
                        }
                    }
                    Ok(ScanData::Storage(report)) => {
                        let report = *report;
                        if let Some(previous) = s.storage.take()
                            && previous.root != report.root
                        {
                            s.storage_history.push(previous);
                        }
                        s.storage = Some(report);
                        s.storage_view = StorageView::Overview;
                        s.trash_selected.clear();
                        s.trash_plan = None;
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
        if s.busy || s.action_busy {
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
        if s.busy || s.action_busy {
            return;
        }
        s.busy = true;
        s.error = None;
        s.page = Page::Storage;
    }
    if ui.state.borrow().demo {
        let report = demo_storage(path);
        let mut s = ui.state.borrow_mut();
        if let Some(previous) = s.storage.take()
            && previous.root != report.root
        {
            s.storage_history.push(previous);
        }
        s.storage = Some(report);
        s.storage_view = StorageView::Overview;
        s.busy = false;
        drop(s);
        render(ui);
        return;
    }
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = aurora::storage::scan(&path)
            .map(|mut report| {
                // Keep immediate children for navigation and bound the UI's memory use.
                report
                    .folders
                    .retain(|f| f.path.parent() == Some(report.root.as_path()));
                report.folders.truncate(100);
                ScanData::Storage(Box::new(report))
            })
            .map_err(|e| format!("{e:#}"));
        let _ = tx.send(result);
    });
    render(ui);
    receive_scan(ui, rx);
}
fn demo_storage(root: PathBuf) -> aurora::storage::StorageReport {
    use aurora::storage::{DuplicateGroup, FileSize, FolderSize, StorageReport};
    let gib = 1u64 << 30;
    let top = root == std::path::Path::new("/home/demo");
    let folders = if top {
        [
            ("Documents", 34),
            ("Pictures", 22),
            ("Downloads", 12),
            (".cache", 5),
        ]
        .into_iter()
        .map(|(name, n)| FolderSize {
            path: root.join(name),
            bytes: n * gib,
        })
        .collect()
    } else {
        vec![]
    };
    let paths = vec![root.join("archive.tar"), root.join("archive copy.tar")];
    StorageReport {
        root: root.clone(),
        total_bytes: if top { 74 * gib } else { 2 * gib },
        files: 1240,
        directories: 96,
        skipped_symlinks: 2,
        skipped_special: 0,
        skipped_mounts: 0,
        hard_links_skipped: 0,
        entries_examined: 1336,
        hash_bytes: 2 * gib,
        verify_bytes: 2 * gib,
        limited: false,
        limits: vec![],
        issue_count: 0,
        issues: vec![],
        folders,
        large_files: vec![FileSize {
            path: paths[0].clone(),
            bytes: gib,
        }],
        duplicates: vec![DuplicateGroup {
            bytes_per_file: gib,
            paths,
            redundant_bytes: gib,
        }],
        cleanup: vec![],
    }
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
    {
        let s = ui.state.borrow();
        let r = s.report.as_ref().unwrap();
        let total = r
            .packages
            .iter()
            .fold(0u64, |n, p| n.saturating_add(p.size));
        let orphans = r.packages.iter().filter(|p| p.orphan).count();
        let protected = r.packages.iter().filter(|p| p.protected).count();
        let cards = box_h(10);
        for (title, value, note) in [
            (
                "Inventory",
                r.packages.len().to_string(),
                aurora::human(total),
            ),
            ("Orphans", orphans.to_string(), "Verified findings".into()),
            (
                "Protected",
                protected.to_string(),
                "Excluded from selection".into(),
            ),
        ] {
            let card = box_v(3);
            card.add_css_class("panel");
            card.add_css_class("stat-card");
            card.set_hexpand(true);
            card.append(&label(title, "muted"));
            card.append(&label(&value, "stat-value"));
            card.append(&label(&note, "muted"));
            cards.append(&card);
        }
        ui.stage.append(&cards);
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
    ui.search.replace(Some(search.clone()));
    let filter = gtk::CheckButton::with_label("Orphans only");
    filter.set_active(ui.state.borrow().orphans);
    controls.append(&filter);
    let protected = gtk::CheckButton::with_label("Hide protected");
    protected.set_active(ui.state.borrow().hide_protected);
    controls.append(&protected);
    ui.stage.append(&controls);
    let sort_line = box_h(8);
    sort_line.append(&label("Sort by", "muted"));
    let sort = gtk::DropDown::from_strings(&["Name", "Size", "Source"]);
    sort.set_selected(match ui.state.borrow().sort {
        PackageSort::Name => 0,
        PackageSort::Size => 1,
        PackageSort::Source => 2,
    });
    sort_line.append(&sort);
    ui.stage.append(&sort_line);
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
    let u = ui.clone();
    let l = list.clone();
    let f = footer.clone();
    let c = count.clone();
    protected.connect_toggled(move |check| {
        {
            let mut s = u.state.borrow_mut();
            s.hide_protected = check.is_active();
            s.limit = 75;
        }
        package_rows(&u, &l, &f, &c);
    });
    let u = ui.clone();
    let l = list.clone();
    let f = footer.clone();
    let c = count.clone();
    sort.connect_selected_notify(move |dropdown| {
        {
            let mut s = u.state.borrow_mut();
            s.sort = match dropdown.selected() {
                1 => PackageSort::Size,
                2 => PackageSort::Source,
                _ => PackageSort::Name,
            };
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
    let mut filtered: Vec<_> = all
        .into_iter()
        .enumerate()
        .filter(|(_, p)| {
            (!s.orphans || p.orphan)
                && (!s.hide_protected || !p.protected)
                && (q.is_empty()
                    || p.name.to_lowercase().contains(&q)
                    || p.source.to_lowercase().contains(&q))
        })
        .collect();
    filtered.sort_by(|(_, a), (_, b)| {
        let name = || a.name.to_lowercase().cmp(&b.name.to_lowercase());
        match s.sort {
            PackageSort::Name => name(),
            PackageSort::Size => b.size.cmp(&a.size).then_with(name),
            PackageSort::Source => a.source.cmp(&b.source).then_with(name),
        }
    });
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
            s.transaction_plan = None;
            s.transaction_names.clear();
            s.transaction_extra.clear();
            s.transaction_dirty = false;
            s.helper_ready = false;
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
            let rules = box_h(8);
            rules.set_margin_start(32);
            use aurora::preferences::Rule;
            let user_protected = p.reason.contains("Protected by user");
            let ignored = p.reason.contains(" · Ignored");
            let snoozed = p.reason.contains(" · Snoozed until");
            for (text, rule, allowed) in [
                (
                    if user_protected {
                        "Remove user protection"
                    } else {
                        "Protect"
                    },
                    if user_protected {
                        Rule::Unprotect
                    } else {
                        Rule::Protect
                    },
                    !p.protected || user_protected,
                ),
                (
                    if ignored { "Unignore" } else { "Ignore" },
                    if ignored {
                        Rule::Unignore
                    } else {
                        Rule::Ignore
                    },
                    true,
                ),
                (
                    if snoozed { "Wake" } else { "Snooze 30 days" },
                    if snoozed { Rule::Wake } else { Rule::Snooze },
                    true,
                ),
            ] {
                let b = button(text, "quiet");
                let state = ui.state.borrow();
                b.set_sensitive(allowed && !state.demo && !state.action_busy && !state.busy);
                drop(state);
                if !allowed {
                    b.set_tooltip_text(Some("This package has built-in protection."));
                }
                let u = ui.clone();
                let name = p.name.clone();
                b.connect_clicked(move |_| package_rule(&u, name.clone(), rule));
                rules.append(&b);
            }
            outer.append(&rules);
            let hint = label("Rules apply to this package name across sources.", "muted");
            hint.set_margin_start(32);
            outer.append(&hint);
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
fn transaction_selection(s: &State) -> Vec<String> {
    let mut names: Vec<_> = s
        .report
        .as_ref()
        .map(|report| {
            report
                .packages
                .iter()
                .enumerate()
                .filter(|(i, p)| s.selected.contains(i) && p.source == "pacman")
                .map(|(_, p)| p.name.clone())
                .collect()
        })
        .unwrap_or_default();
    names.extend(s.transaction_extra.iter().cloned());
    names.sort();
    names.dedup();
    names
}
fn preview_transaction(ui: &AppUi) {
    let names = transaction_selection(&ui.state.borrow());
    if names.is_empty() || names.len() > 128 {
        return;
    }
    let query = names.clone();
    run_action(
        ui,
        move || {
            let plan = aurora::transaction::preview(&query)?;
            Ok((plan, aurora::transaction::helper_installed()))
        },
        move |u, result| {
            let mut s = u.state.borrow_mut();
            if transaction_selection(&s) != names {
                s.transaction_plan = None;
                s.action_message =
                    Some("Selection changed. Preview again before continuing.".into());
                return;
            }
            match result {
                Ok((plan, helper)) => {
                    s.transaction_plan = Some(plan);
                    s.transaction_names = names;
                    s.transaction_dirty = false;
                    s.helper_ready = helper;
                }
                Err(e) => {
                    s.transaction_plan = None;
                    s.helper_ready = false;
                    s.action_message = Some(format!("Pacman preview failed · {e}"));
                }
            }
        },
    );
}
fn transaction_is_current(s: &State) -> bool {
    !s.demo
        && !s.busy
        && !s.action_busy
        && !s.transaction_dirty
        && s.helper_ready
        && s.transaction_plan
            .as_ref()
            .is_some_and(|p| !p.selected.is_empty())
        && s.transaction_names == transaction_selection(s)
}
fn execute_transaction(ui: &AppUi) {
    let plan = {
        let s = ui.state.borrow();
        if !transaction_is_current(&s) || s.page != Page::TransactionConfirm {
            return;
        }
        let Some(plan) = s.transaction_plan.clone() else {
            return;
        };
        plan
    };
    run_action(
        ui,
        move || aurora::transaction::execute(&plan, false),
        |u, result| {
            {
                let mut s = u.state.borrow_mut();
                s.transaction_plan = None;
                s.transaction_names.clear();
                s.transaction_extra.clear();
                s.transaction_dirty = false;
                s.helper_ready = false;
                s.selected.clear();
                s.page = Page::Applications;
                s.action_message = Some(match result {
                    Ok(()) => "Pacman transaction completed. Refreshing inventory.".into(),
                    Err(e) => format!(
                        "Package removal was cancelled or failed · {e}. Refreshing inventory."
                    ),
                });
            }
            start_packages(u);
        },
    );
}
fn review(ui: &AppUi) {
    ui.stage.append(&page_title(
        "Review selection",
        "Inspect selected packages. Only Pacman packages can enter a removal preview.",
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
    let pacman = selected.iter().filter(|p| p.source == "pacman").count();
    let list = box_v(0);
    list.add_css_class("list-panel");
    let mut total = 0u64;
    for p in &selected {
        total = total.saturating_add(p.size);
        let row = box_v(4);
        row.add_css_class("package-row");
        row.append(&label(
            &format!("{}  ·  {}", p.name, aurora::human(p.size)),
            "package-name",
        ));
        let why = label(
            &format!(
                "{} · {} · {}",
                p.source,
                if p.source == "pacman" {
                    "Pacman preview eligible"
                } else {
                    "Review only"
                },
                p.reason
            ),
            "muted",
        );
        why.set_wrap(true);
        row.append(&why);
        list.append(&row);
    }
    ui.stage.append(&list);
    ui.stage.append(&label(
        &format!("Selected package size · {}", aurora::human(total)),
        "section-title",
    ));
    let preview = action_button(if s.transaction_dirty {
        "Re-preview selection"
    } else {
        "Preview Pacman removal"
    });
    preview.set_sensitive(pacman > 0 && pacman <= 128 && !s.demo && !s.action_busy && !s.busy);
    let u = ui.clone();
    preview.connect_clicked(move |_| preview_transaction(&u));
    let buttons = box_h(10);
    buttons.append(&preview);
    let back = button("Back to packages", "quiet");
    let u = ui.clone();
    back.connect_clicked(move |_| go(&u, Page::Applications));
    buttons.append(&back);
    ui.stage.append(&buttons);
    if s.demo {
        ui.stage.append(&label(
            "Demo mode cannot preview or remove system packages.",
            "muted",
        ));
    }
    if pacman > 128 {
        ui.stage.append(&label(
            "Select at most 128 Pacman packages for one preview.",
            "notice",
        ));
    }
    if pacman == 0 {
        ui.stage.append(&label(
            "No Pacman packages selected. Other sources remain review only.",
            "muted",
        ));
    }
    let Some(plan) = &s.transaction_plan else {
        return;
    };
    ui.stage
        .append(&section("Pacman transaction preview", "No changes made"));
    let targets = box_v(0);
    targets.add_css_class("list-panel");
    for target in &plan.selected {
        let row = box_h(10);
        row.add_css_class("data-row");
        if s.transaction_extra.contains(&target.name) {
            let check = gtk::CheckButton::new();
            check.set_active(true);
            let u = ui.clone();
            let name = target.name.clone();
            check.connect_toggled(move |b| {
                let mut s = u.state.borrow_mut();
                if b.is_active() {
                    s.transaction_extra.insert(name.clone());
                } else {
                    s.transaction_extra.remove(&name);
                }
                s.transaction_dirty = true;
                drop(s);
                render(&u);
            });
            row.append(&check);
        }
        let text = label(
            &format!(
                "{} · {} · {}",
                target.name,
                target.version,
                aurora::human(target.size)
            ),
            "package-name",
        );
        text.set_wrap(true);
        row.append(&text);
        targets.append(&row);
    }
    if plan.selected.is_empty() {
        targets.append(&label("No safe targets remain.", "muted"));
    }
    ui.stage.append(&targets);
    if !plan.excluded.is_empty() {
        ui.stage.append(&section("Excluded packages", "Kept"));
        for reason in &plan.excluded {
            let line = label(reason, "notice");
            line.set_wrap(true);
            ui.stage.append(&line);
        }
    }
    if !plan.optional.is_empty() {
        ui.stage
            .append(&section("Optional dependencies", "Unchecked by default"));
        let optional = box_v(0);
        optional.add_css_class("list-panel");
        for target in &plan.optional {
            let check = gtk::CheckButton::with_label(&format!(
                "{} · {} · {}",
                target.name,
                target.version,
                aurora::human(target.size)
            ));
            check.add_css_class("data-row");
            check.set_active(s.transaction_extra.contains(&target.name));
            let u = ui.clone();
            let name = target.name.clone();
            check.connect_toggled(move |b| {
                let mut s = u.state.borrow_mut();
                if b.is_active() {
                    s.transaction_extra.insert(name.clone());
                } else {
                    s.transaction_extra.remove(&name);
                }
                s.transaction_dirty = true;
                drop(s);
                render(&u);
            });
            optional.append(&check);
        }
        ui.stage.append(&optional);
    }
    for note in &plan.notes {
        let line = label(note, "notice");
        line.set_wrap(true);
        ui.stage.append(&line);
    }
    if s.transaction_dirty {
        ui.stage.append(&label(
            "Selection changed. Re-preview before continuing.",
            "notice",
        ));
    }
    if !s.helper_ready {
        let note = label(
            "Authorization helper unavailable. Install the matching Aurora Core package to enable removal.",
            "notice",
        );
        note.set_wrap(true);
        ui.stage.append(&note);
    }
    let next = action_button("Continue to confirmation");
    next.set_sensitive(transaction_is_current(&s));
    next.set_halign(gtk::Align::Start);
    let u = ui.clone();
    next.connect_clicked(move |_| {
        if transaction_is_current(&u.state.borrow()) {
            go(&u, Page::TransactionConfirm);
        }
    });
    ui.stage.append(&next);
}
fn transaction_confirm_page(ui: &AppUi) {
    ui.stage.append(&page_title(
        "Confirm package removal",
        "Administrator authorization is required to remove the listed packages.",
    ));
    let s = ui.state.borrow();
    let Some(plan) = &s.transaction_plan else {
        ui.stage
            .append(&label("Preview unavailable. Return to review.", "notice"));
        let back = button("Back to review", "quiet");
        let u = ui.clone();
        back.connect_clicked(move |_| go(&u, Page::Review));
        ui.stage.append(&back);
        return;
    };
    let warning = label(
        "This removes installed packages from the system. Package removal can affect applications and dependent software. Optional dependencies remain installed unless explicitly selected.",
        "notice",
    );
    warning.set_wrap(true);
    ui.stage.append(&warning);
    let list = box_v(0);
    list.add_css_class("list-panel");
    for p in &plan.selected {
        let line = label(
            &format!("{} · {} · {}", p.name, p.version, aurora::human(p.size)),
            "data-row",
        );
        line.set_wrap(true);
        list.append(&line);
    }
    ui.stage.append(&list);
    let actions = box_h(10);
    let cancel = button("Cancel", "quiet");
    let u = ui.clone();
    cancel.connect_clicked(move |_| go(&u, Page::Review));
    actions.append(&cancel);
    let confirm = action_button("Authorize and remove");
    confirm.add_css_class("destructive");
    confirm.set_sensitive(transaction_is_current(&s));
    let u = ui.clone();
    confirm.connect_clicked(move |_| execute_transaction(&u));
    actions.append(&confirm);
    ui.stage.append(&actions);
}
fn set_storage_view(ui: &AppUi, view: StorageView) {
    ui.state.borrow_mut().storage_view = view;
    render(ui);
}
fn storage_link(ui: &AppUi, text: &str, view: StorageView) -> gtk::Button {
    let b = button(text, "quiet");
    let u = ui.clone();
    b.connect_clicked(move |_| set_storage_view(&u, view));
    b
}
fn storage_metric(title: &str, value: &str, note: &str) -> gtk::Box {
    let card = box_v(4);
    card.add_css_class("panel");
    card.add_css_class("stat-card");
    card.set_hexpand(true);
    card.append(&label(title, "muted"));
    card.append(&label(value, "stat-value"));
    card.append(&label(note, "muted"));
    card
}
fn path_line(path: &std::path::Path, tag: &str, size: Option<u64>) -> gtk::Box {
    let row = box_h(10);
    row.add_css_class("data-row");
    if !tag.is_empty() {
        row.append(&label(tag, "badge"));
    }
    let text = label(&path.display().to_string(), "data-path");
    text.set_hexpand(true);
    text.set_selectable(true);
    text.set_wrap(true);
    row.append(&text);
    if let Some(size) = size {
        row.append(&label(&aurora::human(size), "amount"));
    }
    row
}
fn trash_review_button(ui: &AppUi) -> gtk::Button {
    let count = ui.state.borrow().trash_selected.len();
    let b = action_button(&format!("Review selected copies ({count})"));
    let s = ui.state.borrow();
    b.set_sensitive(count > 0 && !s.demo && !s.busy && !s.action_busy);
    drop(s);
    let u = ui.clone();
    b.connect_clicked(move |_| prepare_trash(&u));
    b
}
fn trash_review_page(ui: &AppUi) {
    ui.stage.append(&page_title(
        "Review Trash move",
        "Confirm the exact copies to move and the files that will remain.",
    ));
    let s = ui.state.borrow();
    let Some(plan) = &s.trash_plan else {
        return;
    };
    let list = box_v(0);
    list.add_css_class("list-panel");
    for item in &plan.items {
        let row = box_v(5);
        row.add_css_class("data-row");
        row.append(&label(
            &format!("Move · {}", aurora::human(item.bytes)),
            "package-name",
        ));
        let path = label(&item.path.display().to_string(), "data-path");
        path.set_selectable(true);
        path.set_wrap(true);
        row.append(&path);
        row.append(&label("Keep", "badge"));
        let keep = label(&item.keep.display().to_string(), "data-path");
        keep.set_selectable(true);
        keep.set_wrap(true);
        row.append(&keep);
        list.append(&row);
    }
    ui.stage.append(&list);
    let note = label(
        "Files will move to your Trash. This frees no disk space immediately. The retained copies are checked again before the move.",
        "notice",
    );
    note.set_wrap(true);
    ui.stage.append(&note);
    let actions = box_h(10);
    let cancel = button("Cancel", "quiet");
    let u = ui.clone();
    cancel.connect_clicked(move |_| {
        let mut s = u.state.borrow_mut();
        s.trash_plan = None;
        s.storage_view = StorageView::Duplicates;
        drop(s);
        render(&u);
    });
    let confirm = action_button("Confirm move to Trash");
    confirm.set_sensitive(!s.demo && !s.action_busy && !s.busy && !plan.items.is_empty());
    let u = ui.clone();
    confirm.connect_clicked(move |_| commit_trash(&u));
    actions.append(&cancel);
    actions.append(&confirm);
    ui.stage.append(&actions);
}
fn start_maintenance(ui: &AppUi) {
    if ui.state.borrow().busy || ui.state.borrow().action_busy {
        return;
    }
    if ui.state.borrow().demo {
        let view = MaintenanceView {
            cache: Ok(aurora::cache::CacheReport {
                entries: vec![
                    aurora::cache::CacheEntry {
                        path: PathBuf::from("/home/demo/.cache/uv"), bytes: 3 << 30,
                        reason: "uv package cache, may require downloads to rebuild".into(),
                    },
                    aurora::cache::CacheEntry {
                        path: PathBuf::from("/home/demo/.cache/thumbnails"), bytes: 180 << 20,
                        reason: "Thumbnail cache, regenerated when images are viewed".into(),
                    },
                ],
                warnings: vec![],
            }),
            leftovers: Ok(vec![aurora::leftovers::Leftover {
                path: PathBuf::from("/home/demo/.config/vlc"), bytes: 24 << 20,
                reason: "VLC data location; no matching package or Flatpak ID in the sample inventory. It may contain personal data.".into(),
            }]),
            inventory_notes: vec![],
        };
        ui.state.borrow_mut().maintenance = Some(view);
        render(ui);
        return;
    }
    run_action(
        ui,
        || {
            let cache = aurora::cache::review().map_err(|e| format!("{e:#}"));
            let mut inventory_notes = vec![];
            let leftovers = (|| -> Result<Vec<aurora::leftovers::Leftover>, String> {
                let home = std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .ok_or_else(|| "Home directory unavailable".to_owned())?;
                let report =
                    aurora::client::scan().map_err(|e| format!("Inventory unavailable · {e:#}"))?;
                inventory_notes = report.warnings;
                aurora::leftovers::review(&home, &report.packages).map_err(|e| format!("{e:#}"))
            })();
            Ok(MaintenanceView {
                cache,
                leftovers,
                inventory_notes,
            })
        },
        |u, result| {
            let mut s = u.state.borrow_mut();
            match result {
                Ok(view) => s.maintenance = Some(view),
                Err(e) => s.action_message = Some(format!("Maintenance review failed · {e}")),
            }
        },
    );
}
fn maintenance_entry(path: &std::path::Path, bytes: u64, reason: &str) -> gtk::Box {
    let row = box_v(5);
    row.add_css_class("maintenance-entry");
    let heading = box_h(8);
    let name = label(&path.display().to_string(), "data-path");
    name.set_hexpand(true);
    name.set_selectable(true);
    name.set_wrap(true);
    heading.append(&name);
    heading.append(&label(&aurora::human(bytes), "amount"));
    row.append(&heading);
    let explanation = label(reason, "muted");
    explanation.set_wrap(true);
    row.append(&explanation);
    row
}
fn maintenance_page(ui: &AppUi) {
    ui.stage.append(&page_title(
        "Maintenance review",
        "Inspect known caches and possible application leftovers. All results are read-only.",
    ));
    let controls = box_h(10);
    let back = button("‹ Storage map", "quiet");
    let u = ui.clone();
    back.connect_clicked(move |_| set_storage_view(&u, StorageView::Overview));
    controls.append(&back);
    let scan = action_button(if ui.state.borrow().demo {
        "Review sample data"
    } else {
        "Run maintenance review"
    });
    scan.set_sensitive(!ui.state.borrow().busy && !ui.state.borrow().action_busy);
    let u = ui.clone();
    scan.connect_clicked(move |_| start_maintenance(&u));
    controls.append(&scan);
    ui.stage.append(&controls);
    let s = ui.state.borrow();
    let Some(view) = &s.maintenance else {
        let hint = label(
            "Review scans known cache locations and compares selected application data with the installed package inventory.",
            "muted",
        );
        hint.set_wrap(true);
        ui.stage.append(&hint);
        return;
    };
    match &view.cache {
        Ok(report) => {
            let total = report
                .entries
                .iter()
                .fold(0u64, |n, e| n.saturating_add(e.bytes));
            let card = box_v(9);
            card.add_css_class("panel");
            card.add_css_class("padded");
            card.append(&label("Known caches", "section-title"));
            card.append(&label(
                &format!(
                    "{} locations · {} logical size",
                    report.entries.len(),
                    aurora::human(total)
                ),
                "amount",
            ));
            let note = label(
                "Package archives can support offline reinstalls and rollbacks. Sizes are estimates of observed regular files.",
                "muted",
            );
            note.set_wrap(true);
            card.append(&note);
            let details = gtk::Expander::new(Some("Location details"));
            let list = box_v(0);
            for entry in &report.entries {
                list.append(&maintenance_entry(&entry.path, entry.bytes, &entry.reason));
            }
            if report.entries.is_empty() {
                list.append(&label("No nonempty known caches found.", "muted"));
            }
            details.set_child(Some(&list));
            card.append(&details);
            for warning in &report.warnings {
                let line = label(warning, "notice");
                line.set_wrap(true);
                card.append(&line);
            }
            ui.stage.append(&card);
        }
        Err(e) => {
            let l = label(&format!("Cache review unavailable · {e}"), "error");
            l.set_wrap(true);
            ui.stage.append(&l);
        }
    }
    match &view.leftovers {
        Ok(entries) => {
            let total = entries.iter().fold(0u64, |n, e| n.saturating_add(e.bytes));
            let card = box_v(9);
            card.add_css_class("panel");
            card.add_css_class("padded");
            card.append(&label("Possible app leftovers", "section-title"));
            card.append(&label(
                &format!(
                    "{} locations · {} observed",
                    entries.len(),
                    aurora::human(total)
                ),
                "amount",
            ));
            let note = label(
                "An absent package can indicate a manual installation or personal data. Inspect each location before taking any action.",
                "muted",
            );
            note.set_wrap(true);
            card.append(&note);
            let details = gtk::Expander::new(Some("Location details"));
            let list = box_v(0);
            for entry in entries {
                list.append(&maintenance_entry(&entry.path, entry.bytes, &entry.reason));
            }
            if entries.is_empty() {
                list.append(&label("No matching leftover locations found.", "muted"));
            }
            details.set_child(Some(&list));
            card.append(&details);
            for warning in &view.inventory_notes {
                let line = label(&format!("Inventory note · {warning}"), "notice");
                line.set_wrap(true);
                card.append(&line);
            }
            ui.stage.append(&card);
        }
        Err(e) => {
            let l = label(&format!("Leftover review unavailable · {e}"), "error");
            l.set_wrap(true);
            ui.stage.append(&l);
        }
    }
}
fn storage_page(ui: &AppUi) {
    if ui.state.borrow().storage_view == StorageView::Maintenance {
        maintenance_page(ui);
        return;
    }
    if ui.state.borrow().storage_view == StorageView::TrashReview {
        trash_review_page(ui);
        return;
    }
    ui.stage.append(&page_title(
        "Storage map",
        "Explore folder sizes and byte-verified duplicate groups.",
    ));
    let panel = box_v(10);
    panel.add_css_class("panel");
    panel.add_css_class("padded");
    panel.append(&label("Choose a location", "section-title"));
    let controls = box_h(10);
    let demo = ui.state.borrow().demo;
    let home = action_button(if demo {
        "Explore sample storage"
    } else {
        "Scan home folder"
    });
    home.set_sensitive(!ui.state.borrow().busy);
    let u = ui.clone();
    home.connect_clicked(move |_| {
        let path = if demo {
            Some(PathBuf::from("/home/demo"))
        } else {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        if let Some(path) = path {
            start_storage(&u, path);
        } else {
            u.state.borrow_mut().error = Some("Home folder unavailable".into());
            render(&u);
        }
    });
    controls.append(&home);
    if !demo {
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
    }
    panel.append(&controls);
    ui.stage.append(&panel);
    let maintenance = gtk::Button::new();
    maintenance.add_css_class("maintenance-link");
    let row = box_v(3);
    row.append(&label("Maintenance review", "package-name"));
    row.append(&label(
        "Inspect known caches and possible leftover app data",
        "muted",
    ));
    maintenance.set_child(Some(&row));
    let u = ui.clone();
    maintenance.connect_clicked(move |_| set_storage_view(&u, StorageView::Maintenance));
    ui.stage.append(&maintenance);
    let s = ui.state.borrow();
    let Some(report) = s.storage.as_ref() else {
        ui.stage.append(&label(
            "Choose a folder to see its storage report. Scans are read-only.",
            "muted",
        ));
        return;
    };
    let view = s.storage_view;
    let has_history = !s.storage_history.is_empty();
    if view != StorageView::Overview || has_history {
        let back = button("‹ Back", "quiet");
        back.set_halign(gtk::Align::Start);
        let u = ui.clone();
        back.connect_clicked(move |_| {
            let mut s = u.state.borrow_mut();
            match s.storage_view {
                StorageView::Group(_) | StorageView::TrashReview => {
                    s.trash_plan = None;
                    s.storage_view = StorageView::Duplicates;
                }
                StorageView::Overview => {
                    if let Some(previous) = s.storage_history.pop() {
                        s.storage = Some(previous);
                    }
                }
                _ => s.storage_view = StorageView::Overview,
            }
            drop(s);
            render(&u);
        });
        ui.stage.append(&back);
    }
    let path = label(&report.root.display().to_string(), "path-heading");
    path.set_wrap(true);
    path.set_selectable(true);
    ui.stage.append(&path);
    match view {
        StorageView::Overview => {
            let cards = box_h(10);
            cards.append(&storage_metric(
                "Logical size",
                &aurora::human(report.total_bytes),
                "Unique regular files",
            ));
            cards.append(&storage_metric(
                "Files",
                &report.files.to_string(),
                &format!("{} folders", report.directories),
            ));
            cards.append(&storage_metric(
                "Duplicates",
                &report.duplicates.len().to_string(),
                "Verified groups",
            ));
            ui.stage.append(&cards);
            if report.limited || report.issue_count > 0 {
                let message = format!(
                    "Partial scan · {} issues. {} {}",
                    report.issue_count,
                    report.limits.join(" · "),
                    report.issues.first().map(String::as_str).unwrap_or("")
                );
                let warning = label(&message, "notice");
                warning.set_wrap(true);
                ui.stage.append(&warning);
            }
            ui.stage.append(&section("Explore results", "Read-only"));
            let links = box_h(10);
            links.append(&storage_link(ui, "Folders", StorageView::Folders));
            links.append(&storage_link(ui, "Large files", StorageView::Files));
            links.append(&storage_link(
                ui,
                "Duplicate groups",
                StorageView::Duplicates,
            ));
            ui.stage.append(&links);
            if !report.folders.is_empty() {
                ui.stage.append(&section("Largest subfolders", ""));
                let chart = box_v(10);
                chart.add_css_class("panel");
                chart.add_css_class("padded");
                for folder in report.folders.iter().take(5) {
                    let line = box_h(8);
                    let name = folder
                        .path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy();
                    let b = button(&name, "quiet");
                    b.set_hexpand(true);
                    b.set_halign(gtk::Align::Start);
                    let path = folder.path.clone();
                    let u = ui.clone();
                    b.connect_clicked(move |_| start_storage(&u, path.clone()));
                    line.append(&b);
                    line.append(&label(&aurora::human(folder.bytes), "amount"));
                    chart.append(&line);
                    let bar = gtk::ProgressBar::new();
                    bar.add_css_class("cyan");
                    bar.set_fraction(folder.bytes as f64 / report.total_bytes.max(1) as f64);
                    chart.append(&bar);
                }
                ui.stage.append(&chart);
            }
            let note = label(
                &format!(
                    "Examined {} entries · skipped {} symlinks, {} special files, {} mounts and {} hard links.",
                    report.entries_examined,
                    report.skipped_symlinks,
                    report.skipped_special,
                    report.skipped_mounts,
                    report.hard_links_skipped
                ),
                "muted",
            );
            note.set_wrap(true);
            ui.stage.append(&note);
        }
        StorageView::Folders => {
            ui.stage
                .append(&section("Subfolders", "Select to scan inside"));
            let list = box_v(0);
            list.add_css_class("list-panel");
            for folder in &report.folders {
                let row = box_h(10);
                row.add_css_class("data-row");
                let name = folder.path.display().to_string();
                let text = label(&name, "data-path");
                text.set_wrap(true);
                text.set_hexpand(true);
                row.append(&text);
                row.append(&label(&aurora::human(folder.bytes), "amount"));
                let b = button("Explore", "quiet");
                let u = ui.clone();
                let path = folder.path.clone();
                b.connect_clicked(move |_| start_storage(&u, path.clone()));
                row.append(&b);
                list.append(&row);
            }
            if report.folders.is_empty() {
                list.append(&label("No subfolders found.", "muted"));
            }
            ui.stage.append(&list);
        }
        StorageView::Files => {
            ui.stage.append(&section("Largest files", "Up to 30"));
            let list = box_v(0);
            list.add_css_class("list-panel");
            for file in &report.large_files {
                list.append(&path_line(&file.path, "", Some(file.bytes)));
            }
            if report.large_files.is_empty() {
                list.append(&label("No regular files found.", "muted"));
            }
            ui.stage.append(&list);
        }
        StorageView::Duplicates => {
            ui.stage
                .append(&section("Verified duplicate groups", "Select a group"));
            let list = box_v(0);
            list.add_css_class("list-panel");
            for (i, group) in report.duplicates.iter().enumerate() {
                let b = gtk::Button::new();
                b.add_css_class("data-row");
                let row = box_h(10);
                let name = label(
                    &format!("Group {} · {} copies", i + 1, group.paths.len()),
                    "package-name",
                );
                name.set_hexpand(true);
                row.append(&name);
                row.append(&label(
                    &format!("{} redundant", aurora::human(group.redundant_bytes)),
                    "amount",
                ));
                b.set_child(Some(&row));
                let u = ui.clone();
                b.connect_clicked(move |_| set_storage_view(&u, StorageView::Group(i)));
                list.append(&b);
            }
            if report.duplicates.is_empty() {
                list.append(&label(
                    "No byte-verified duplicate groups found within the scan limits.",
                    "muted",
                ));
            }
            ui.stage.append(&list);
        }
        StorageView::Group(i) => {
            if let Some(group) = report.duplicates.get(i) {
                ui.stage.append(&section(
                    &format!("Duplicate group {}", i + 1),
                    &aurora::human(group.bytes_per_file),
                ));
                let review = trash_review_button(ui);
                review.set_halign(gtk::Align::Start);
                ui.stage.append(&review);
                let list = box_v(0);
                list.add_css_class("list-panel");
                for (n, path) in group.paths.iter().enumerate() {
                    let row = box_h(10);
                    row.add_css_class("data-row");
                    if n > 0 {
                        let check = gtk::CheckButton::new();
                        check.set_active(s.trash_selected.contains(path));
                        check.set_sensitive(!s.demo && !s.action_busy && !s.busy);
                        check.set_tooltip_text(Some("Select this copy for Trash review"));
                        let u = ui.clone();
                        let path = path.clone();
                        let review = review.clone();
                        check.connect_toggled(move |check| {
                            let mut s = u.state.borrow_mut();
                            if check.is_active() {
                                s.trash_selected.insert(path.clone());
                            } else {
                                s.trash_selected.remove(&path);
                            }
                            review.set_label(&format!(
                                "Review selected copies ({})",
                                s.trash_selected.len()
                            ));
                            review.set_sensitive(
                                !s.trash_selected.is_empty()
                                    && !s.demo
                                    && !s.action_busy
                                    && !s.busy,
                            );
                        });
                        row.append(&check);
                    }
                    row.append(&label(if n == 0 { "Keep" } else { "Review" }, "badge"));
                    let text = label(&path.display().to_string(), "data-path");
                    text.set_wrap(true);
                    text.set_selectable(true);
                    text.set_hexpand(true);
                    row.append(&text);
                    row.append(&label(&aurora::human(group.bytes_per_file), "amount"));
                    list.append(&row);
                }
                ui.stage.append(&list);
                ui.stage.append(&label(
                    if s.demo {
                        "Demo mode keeps all files unchanged."
                    } else {
                        "Select copies to review. The first copy is the suggested keeper."
                    },
                    "muted",
                ));
            }
        }
        StorageView::TrashReview | StorageView::Maintenance => (),
    }
}
fn tracking_status(ui: &AppUi, change: Option<bool>) {
    if ui.state.borrow().demo {
        return;
    }
    run_action(
        ui,
        move || {
            if let Some(enabled) = change {
                aurora::preferences::set_tracking(enabled)?;
            }
            let settings = aurora::preferences::settings()?;
            let status = if settings.tracking {
                aurora::client::monitoring()
                    .unwrap_or_else(|e| format!("Enabled · status unavailable: {e:#}"))
            } else {
                "Process tracking is off".into()
            };
            Ok((settings.tracking, status))
        },
        |u, result| {
            let mut s = u.state.borrow_mut();
            match result {
                Ok((enabled, status)) => {
                    s.tracking = Some(enabled);
                    s.tracking_status = Some(status);
                }
                Err(e) => {
                    s.tracking = None;
                    s.tracking_status = Some(format!("Tracking status unavailable · {e}"));
                }
            }
        },
    );
}
fn tracking_panel(ui: &AppUi) {
    let s = ui.state.borrow();
    let panel = box_v(9);
    panel.add_css_class("panel");
    panel.add_css_class("padded");
    panel.append(&label("Process tracking", "section-title"));
    let description = label(
        "Opt in to periodic snapshots of running processes for usage evidence. Snapshots can miss short runs. Enabling starts the local Aurora service. You can stop tracking at any time.",
        "muted",
    );
    description.set_wrap(true);
    panel.append(&description);
    let status = label(
        if s.demo {
            "Demo mode · tracking is off"
        } else {
            s.tracking_status.as_deref().unwrap_or("Status not checked")
        },
        "evidence",
    );
    status.set_wrap(true);
    panel.append(&status);
    let controls = box_h(8);
    if let Some(enabled) = s.tracking {
        let b = button(
            if enabled {
                "Disable tracking"
            } else {
                "Enable tracking"
            },
            "quiet",
        );
        b.set_sensitive(!s.demo && !s.action_busy && !s.busy);
        let u = ui.clone();
        b.connect_clicked(move |_| tracking_status(&u, Some(!enabled)));
        controls.append(&b);
    } else {
        let b = button("Check tracking status", "quiet");
        b.set_sensitive(!s.demo && !s.action_busy && !s.busy);
        let u = ui.clone();
        b.connect_clicked(move |_| tracking_status(&u, None));
        controls.append(&b);
    }
    panel.append(&controls);
    ui.stage.append(&panel);
}
fn start_photo_review(ui: &AppUi, root: PathBuf) {
    if ui.state.borrow().action_busy || ui.state.borrow().busy {
        return;
    }
    if ui.state.borrow().demo {
        let mut s = ui.state.borrow_mut();
        s.photo_limit = 50;
        s.photos = Some(aurora::photos::PhotoReport {
            pairs: vec![aurora::photos::Pair {
                left: root.join("mountain.jpg"),
                right: root.join("mountain edit.jpg"),
                distance: 3,
            }],
            scanned: 24,
            skipped: 0,
            limited: false,
        });
        s.photo_root = Some(root);
        s.photo_error = None;
        drop(s);
        render(ui);
        return;
    }
    let query = root.clone();
    run_action(
        ui,
        move || aurora::photos::review(&query),
        move |u, result| {
            let mut s = u.state.borrow_mut();
            match result {
                Ok(report) => {
                    s.photo_limit = 50;
                    s.photos = Some(report);
                    s.photo_root = Some(root);
                    s.photo_error = None;
                }
                Err(e) => {
                    s.photo_error = Some(format!("Photo review failed · {e}"));
                }
            }
        },
    );
}
fn photos_page(ui: &AppUi) {
    ui.stage.append(&page_title(
        "Photo review",
        "Compare local JPEG and PNG images for visual similarity.",
    ));
    let panel = box_v(10);
    panel.add_css_class("panel");
    panel.add_css_class("padded");
    panel.append(&label("Choose a photo folder", "section-title"));
    let controls = box_h(10);
    let demo = ui.state.borrow().demo;
    let choose = action_button(if demo {
        "Explore sample photos"
    } else {
        "Choose folder…"
    });
    choose.set_sensitive(!ui.state.borrow().action_busy && !ui.state.borrow().busy);
    let u = ui.clone();
    choose.connect_clicked(move |_| {
        if demo {
            start_photo_review(&u, PathBuf::from("/home/demo/Pictures"));
            return;
        }
        let parent = u.root.root().and_then(|r| r.downcast::<gtk::Window>().ok());
        let dialog = gtk::FileChooserNative::new(
            Some("Select a photo folder"),
            parent.as_ref(),
            gtk::FileChooserAction::SelectFolder,
            Some("Review photos"),
            Some("Cancel"),
        );
        let u = u.clone();
        dialog.connect_response(move |d, response| {
            if response == gtk::ResponseType::Accept
                && let Some(path) = d.file().and_then(|f| f.path())
            {
                start_photo_review(&u, path);
            }
            d.hide();
        });
        dialog.show();
    });
    controls.append(&choose);
    panel.append(&controls);
    let warning = label(
        "Similarity is a visual hint. Review the images yourself. Photo matches cannot be selected for deletion.",
        "muted",
    );
    warning.set_wrap(true);
    panel.append(&warning);
    ui.stage.append(&panel);
    let s = ui.state.borrow();
    if let Some(error) = &s.photo_error {
        let line = label(error, "error");
        line.set_wrap(true);
        ui.stage.append(&line);
    }
    let Some(report) = &s.photos else {
        return;
    };
    if let Some(root) = &s.photo_root {
        let line = label(&root.display().to_string(), "path-heading");
        line.set_wrap(true);
        line.set_selectable(true);
        ui.stage.append(&line);
    }
    ui.stage.append(&section("Visual matches", "Read-only"));
    let cards = box_h(10);
    cards.append(&storage_metric(
        "Images reviewed",
        &report.scanned.to_string(),
        "Decoded locally",
    ));
    cards.append(&storage_metric(
        "Possible matches",
        &report.pairs.len().to_string(),
        "Visual hints",
    ));
    cards.append(&storage_metric(
        "Skipped",
        &report.skipped.to_string(),
        "Errors or limits",
    ));
    ui.stage.append(&cards);
    if report.limited {
        ui.stage.append(&label(
            "Review reached a scan limit. Choose a smaller folder for more coverage.",
            "notice",
        ));
    }
    let list = box_v(0);
    list.add_css_class("list-panel");
    for (i, pair) in report.pairs.iter().take(s.photo_limit).enumerate() {
        let row = box_v(5);
        row.add_css_class("data-row");
        row.append(&label(
            &format!("Match {} · similarity distance {}", i + 1, pair.distance),
            "package-name",
        ));
        for path in [&pair.left, &pair.right] {
            let line = label(&path.display().to_string(), "data-path");
            line.set_wrap(true);
            line.set_selectable(true);
            row.append(&line);
        }
        list.append(&row);
    }
    if report.pairs.is_empty() {
        list.append(&label(
            "No visual matches found within the scan limits.",
            "muted",
        ));
    }
    ui.stage.append(&list);
    if report.pairs.len() > s.photo_limit {
        let more = button("Show more matches", "quiet");
        more.set_halign(gtk::Align::Start);
        let u = ui.clone();
        more.connect_clicked(move |_| {
            u.state.borrow_mut().photo_limit += 50;
            render(&u);
        });
        ui.stage.append(&more);
    }
}
fn start_performance(ui: &AppUi) {
    {
        let mut s = ui.state.borrow_mut();
        if s.performance_busy {
            return;
        }
        s.performance_busy = true;
        s.performance_error = None;
    }
    if ui.state.borrow().demo {
        let mut s = ui.state.borrow_mut();
        s.performance = Some(PerformanceView {
            processes: vec![
                ("Firefox".into(), 2401, 1_420_000_000),
                ("Code".into(), 3512, 840_000_000),
                ("Syncthing".into(), 1872, 120_000_000),
            ],
            startup: vec![
                "Network manager".into(),
                "Syncthing".into(),
                "Desktop settings".into(),
            ],
            battery: Some(82),
            rx: 3_900_000_000,
            tx: 620_000_000,
        });
        s.performance_busy = false;
        drop(s);
        render(ui);
        return;
    }
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = aurora::performance::snapshot()
            .map(|snap| PerformanceView {
                processes: snap
                    .processes
                    .into_iter()
                    .map(|p| (p.name, p.pid, p.bytes))
                    .collect(),
                startup: snap.startup,
                battery: snap.battery_percent,
                rx: snap.network_rx,
                tx: snap.network_tx,
            })
            .map_err(|e| format!("{e:#}"));
        let _ = tx.send(result);
    });
    let u = ui.clone();
    render(ui);
    glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
        match rx.try_recv() {
            Ok(result) => {
                let mut s = u.state.borrow_mut();
                s.performance_busy = false;
                match result {
                    Ok(view) => s.performance = Some(view),
                    Err(e) => s.performance_error = Some(e),
                }
                let visible = s.page == Page::Activity;
                drop(s);
                if visible {
                    render(&u);
                }
                glib::ControlFlow::Break
            }
            Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
            Err(mpsc::TryRecvError::Disconnected) => {
                let mut s = u.state.borrow_mut();
                s.performance_busy = false;
                s.performance_error = Some("Activity worker stopped.".into());
                let visible = s.page == Page::Activity;
                drop(s);
                if visible {
                    render(&u);
                }
                glib::ControlFlow::Break
            }
        }
    });
}
fn activity_page(ui: &AppUi) {
    ui.stage.append(&page_title(
        "System activity",
        if ui.state.borrow().demo {
            "Sample readings for the demo."
        } else {
            "Local activity and resource usage. CPU shows the one-minute load average."
        },
    ));
    let meters = box_v(0);
    meters.append(&activity_cards(ui.state.borrow().demo));
    ui.meters.replace(Some(meters.clone()));
    ui.stage.append(&meters);
    let (_, used, total) = if ui.state.borrow().demo {
        (0.83, 9.2, 16.0)
    } else {
        aurora::metrics()
    };
    if total > 0.0 && used / total >= 0.9 {
        let alert = label(
            "Memory usage is at least 90%. Review the top processes below.",
            "notice",
        );
        alert.set_wrap(true);
        ui.stage.append(&alert);
    }
    tracking_panel(ui);
    let heading = section("Performance snapshot", "On demand");
    ui.stage.append(&heading);
    let refresh = button(
        if ui.state.borrow().performance_busy {
            "Reading…"
        } else {
            "Refresh snapshot"
        },
        "quiet",
    );
    refresh.set_halign(gtk::Align::Start);
    refresh.set_sensitive(!ui.state.borrow().performance_busy);
    let u = ui.clone();
    refresh.connect_clicked(move |_| start_performance(&u));
    ui.stage.append(&refresh);
    let s = ui.state.borrow();
    if let Some(error) = &s.performance_error {
        let l = label(&format!("Snapshot unavailable · {error}"), "error");
        l.set_wrap(true);
        ui.stage.append(&l);
    }
    let Some(perf) = s.performance.as_ref() else {
        return;
    };
    let cards = box_h(10);
    cards.append(&storage_metric(
        "Battery",
        &perf
            .battery
            .map(|n| format!("{n}%"))
            .unwrap_or_else(|| "Unavailable".into()),
        "Reported capacity",
    ));
    cards.append(&storage_metric(
        "Network received",
        &aurora::human(perf.rx),
        "Since interface start",
    ));
    cards.append(&storage_metric(
        "Network sent",
        &aurora::human(perf.tx),
        "Since interface start",
    ));
    ui.stage.append(&cards);
    ui.stage
        .append(&section("Top processes", "Memory · current user"));
    let list = box_v(0);
    list.add_css_class("list-panel");
    for (name, pid, bytes) in &perf.processes {
        let row = box_h(10);
        row.add_css_class("data-row");
        let text = label(&format!("{name} · PID {pid}"), "package-name");
        text.set_hexpand(true);
        row.append(&text);
        row.append(&label(&aurora::human(*bytes), "amount"));
        list.append(&row);
    }
    if perf.processes.is_empty() {
        list.append(&label("No readable processes found.", "muted"));
    }
    ui.stage.append(&list);
    let startup = button(
        &format!(
            "{} startup apps ({})",
            if s.show_startup { "Hide" } else { "Review" },
            perf.startup.len()
        ),
        "quiet",
    );
    startup.set_halign(gtk::Align::Start);
    let u = ui.clone();
    startup.connect_clicked(move |_| {
        let mut s = u.state.borrow_mut();
        s.show_startup = !s.show_startup;
        drop(s);
        render(&u);
    });
    ui.stage.append(&startup);
    if s.show_startup {
        let list = box_v(0);
        list.add_css_class("list-panel");
        for name in &perf.startup {
            let item = label(name, "data-row");
            list.append(&item);
        }
        if perf.startup.is_empty() {
            list.append(&label("No enabled startup entries found.", "muted"));
        }
        ui.stage.append(&list);
    }
    let note = label(
        "Startup entries are read from desktop autostart settings. Process memory is resident memory and may include shared pages.",
        "muted",
    );
    note.set_wrap(true);
    ui.stage.append(&note);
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
        .default_width(1070)
        .default_height(780)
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
    rail.set_size_request(164, -1);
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
        (Page::Photos, "Photo review", "photos", ""),
        (Page::Activity, "Activity", "activity", "System"),
    ] {
        if !group.is_empty() {
            let section = label(group, "rail-heading");
            rail.append(&section);
        }
        let b = gtk::Button::new();
        b.add_css_class("nav-button");
        b.set_tooltip_text(Some(match page {
            Page::Overview => "Overview · Ctrl+1",
            Page::Applications => "Applications · Ctrl+2",
            Page::Storage => "Storage map · Ctrl+3",
            Page::Activity => "Activity · Ctrl+4",
            Page::Review => "Review selection",
            Page::TransactionConfirm => "Confirm package removal",
            Page::Photos => "Photo review · Ctrl+5",
        }));
        let row = box_h(10);
        row.append(&icon(kind, 25));
        row.append(&label(name, "nav-text"));
        b.set_child(Some(&row));
        rail.append(&b);
        nav.push((page, b));
    }
    let spacer = box_v(0);
    spacer.set_vexpand(true);
    rail.append(&spacer);
    let hint = label("Ctrl+1–5 · Navigate\nCtrl+F · Search", "rail-hint");
    hint.set_margin_start(9);
    rail.append(&hint);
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
    let motion = button("Motion on", "glass-toggle");
    motion.set_valign(gtk::Align::Center);
    motion.set_tooltip_text(Some("Toggle reduced motion"));
    header.append(&motion);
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
        search: RefCell::new(None),
        state: RefCell::new(State {
            page: Page::Overview,
            report: None,
            selected: HashSet::new(),
            transaction_plan: None,
            transaction_names: vec![],
            transaction_extra: HashSet::new(),
            transaction_dirty: false,
            helper_ready: false,
            expanded: HashSet::new(),
            query: String::new(),
            orphans: false,
            hide_protected: false,
            sort: PackageSort::Name,
            limit: 75,
            storage: None,
            storage_history: vec![],
            storage_view: StorageView::Overview,
            maintenance: None,
            trash_selected: HashSet::new(),
            trash_plan: None,
            photos: None,
            photo_limit: 50,
            photo_root: None,
            photo_error: None,
            action_busy: false,
            action_message: None,
            tracking: None,
            tracking_status: None,
            performance: None,
            performance_error: None,
            performance_busy: false,
            show_startup: false,
            reduced_motion: false,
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
    let u = ui.clone();
    motion.connect_clicked(move |b| {
        let reduced = !u.state.borrow().reduced_motion;
        u.state.borrow_mut().reduced_motion = reduced;
        if reduced {
            u.root.add_css_class("reduced-motion");
        } else {
            u.root.remove_css_class("reduced-motion");
        }
        b.set_label(if reduced { "Motion off" } else { "Motion on" });
        render(&u);
    });
    let keys = gtk::EventControllerKey::new();
    let u = ui.clone();
    keys.connect_key_pressed(move |_, key, _, mods| {
        let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
        let alt = mods.contains(gdk::ModifierType::ALT_MASK);
        if ctrl {
            let page = match key.to_unicode() {
                Some('1') => Some(Page::Overview),
                Some('2') => Some(Page::Applications),
                Some('3') => Some(Page::Storage),
                Some('4') => Some(Page::Activity),
                Some('5') => Some(Page::Photos),
                _ => None,
            };
            if let Some(page) = page {
                go(&u, page);
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::f || key == gdk::Key::F {
                go(&u, Page::Applications);
                if let Some(search) = u.search.borrow().as_ref() {
                    search.grab_focus();
                }
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::r || key == gdk::Key::R {
                let page = u.state.borrow().page;
                if page == Page::Applications {
                    start_packages(&u);
                    return glib::Propagation::Stop;
                }
                if page == Page::Activity {
                    start_performance(&u);
                    return glib::Propagation::Stop;
                }
            }
        }
        if key == gdk::Key::Escape || (alt && key == gdk::Key::Left) {
            let mut s = u.state.borrow_mut();
            if s.page == Page::TransactionConfirm {
                s.page = Page::Review;
            } else if s.page == Page::Review {
                s.page = Page::Applications;
            } else if s.page == Page::Storage && s.storage_view != StorageView::Overview {
                s.storage_view = if matches!(
                    s.storage_view,
                    StorageView::Group(_) | StorageView::TrashReview
                ) {
                    s.trash_plan = None;
                    StorageView::Duplicates
                } else {
                    StorageView::Overview
                };
            } else if s.page == Page::Storage && !s.storage_history.is_empty() {
                s.storage = s.storage_history.pop();
            } else {
                return glib::Propagation::Proceed;
            }
            drop(s);
            render(&u);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);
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
