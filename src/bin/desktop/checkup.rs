use super::*;

pub(super) fn reveal(widget: &impl IsA<gtk::Widget>, delay: i64, reduced: bool) {
    if reduced {
        return;
    }
    widget.set_opacity(0.0);
    let start = Cell::new(None);
    widget.add_tick_callback(move |w, clock| {
        let now = clock.frame_time();
        let origin = start.get().unwrap_or(now);
        start.set(Some(origin));
        let progress = ((now - origin - delay * 1000) as f64 / 310000.).clamp(0., 1.);
        w.set_opacity(1. - (1. - progress).powi(3));
        if progress >= 1. {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

fn result_card(
    ui: &AppUi,
    kind: &str,
    title: &str,
    value: &str,
    detail: &str,
    delay: i64,
) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("finding");
    b.add_css_class(kind);
    b.set_hexpand(true);
    let column = box_v(6);
    let row = box_h(8);
    let heading = label(title, "result-heading");
    heading.set_hexpand(true);
    row.append(&heading);
    row.append(&icon(kind, 48));
    column.append(&row);
    column.append(&label(value, "result-value"));
    let bottom = box_h(6);
    let hint = label(detail, "muted");
    hint.set_hexpand(true);
    hint.set_wrap(true);
    bottom.append(&hint);
    bottom.append(&label("Review  ›", "review-link"));
    column.append(&bottom);
    b.set_child(Some(&column));
    let u = ui.clone();
    let is_package = matches!(kind, "apps" | "overview");
    let orphan = kind == "overview";
    b.connect_clicked(move |_| {
        let mut s = u.state.borrow_mut();
        if is_package {
            s.orphans = orphan;
            s.hide_protected = false;
            s.query.clear();
            s.page = Page::Applications;
        } else {
            s.page = Page::Storage;
            s.storage_view = StorageView::Maintenance;
        }
        drop(s);
        render(&u);
    });
    reveal(&b, delay, ui.state.borrow().reduced_motion);
    b
}

pub(super) fn start(ui: &AppUi) {
    let mut s = ui.state.borrow_mut();
    if s.busy || s.action_busy {
        return;
    }
    s.busy = true;
    s.checking = true;
    s.error = None;
    s.has_checkup = false;
    let demo = s.demo;
    let reduced = s.reduced_motion;
    drop(s);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = if demo {
            if !reduced {
                std::thread::sleep(std::time::Duration::from_millis(2200));
            }
            Ok((aurora::packages::demo(), sample_maintenance()))
        } else {
            aurora::client::scan().map(|report| {
                let cache = aurora::cache::review().map_err(|e| format!("{e:#}"));
                let leftovers = std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .ok_or_else(|| "Home directory unavailable".to_string())
                    .and_then(|home| {
                        aurora::leftovers::review(&home, &report.packages)
                            .map_err(|e| format!("{e:#}"))
                    });
                let inventory_notes = report.warnings.clone();
                (
                    report,
                    MaintenanceView {
                        cache,
                        leftovers,
                        inventory_notes,
                    },
                )
            })
        };
        let _ = tx.send(
            result
                .map(|(report, view)| ScanData::Packages(report, Some(Box::new(view))))
                .map_err(|e| format!("{e:#}")),
        );
    });
    render(ui);
    receive_scan(ui, rx);
}

pub(super) fn overview(ui: &AppUi) {
    let s = ui.state.borrow();
    let body = box_v(10);
    body.add_css_class("checkup");
    let results = s.has_checkup && !s.checking;
    if results && let (Some(report), Some(view)) = (&s.report, &s.maintenance) {
        body.append(&centered("Your checkup is ready", "hero-title"));
        let partial = (!s.demo && !report.warnings.is_empty())
            || !view.cache.as_ref().is_ok_and(|r| r.warnings.is_empty())
            || view.leftovers.is_err();
        body.append(&centered(
            if partial {
                "Some checks were incomplete. Review the details below."
            } else {
                "Choose a finding to inspect. Nothing has been removed."
            },
            "hero-sub",
        ));
        let grid = gtk::Grid::builder()
            .column_homogeneous(true)
            .column_spacing(14)
            .row_spacing(14)
            .margin_top(12)
            .build();
        let orphans = report.packages.iter().filter(|p| p.orphan).count();
        let cache = view
            .cache
            .as_ref()
            .map(|r| {
                aurora::human(
                    r.entries
                        .iter()
                        .fold(0u64, |a, e| a.saturating_add(e.bytes)),
                )
            })
            .unwrap_or_else(|_| "Unavailable".into());
        let leftovers = view
            .leftovers
            .as_ref()
            .map(|r| r.len().to_string())
            .unwrap_or_else(|_| "Unavailable".into());
        grid.attach(
            &result_card(
                ui,
                "apps",
                "Applications",
                &report.packages.len().to_string(),
                "Installed packages",
                30,
            ),
            0,
            0,
            1,
            1,
        );
        grid.attach(
            &result_card(
                ui,
                "overview",
                "Dependencies",
                &orphans.to_string(),
                "Orphan candidates",
                100,
            ),
            1,
            0,
            1,
            1,
        );
        grid.attach(
            &result_card(ui, "storage", "Caches", &cache, "Observed size", 170),
            0,
            1,
            1,
            1,
        );
        grid.attach(
            &result_card(
                ui,
                "data",
                "App data",
                &leftovers,
                "Possible leftovers",
                240,
            ),
            1,
            1,
            1,
            1,
        );
        body.append(&grid);
    } else {
        let art = scanner::artwork(s.checking, s.reduced_motion, ui.glass_on.get());
        body.append(&art);
        body.append(&centered(
            if s.checking {
                "Checking your system…"
            } else {
                "Welcome to Aurora"
            },
            "hero-title",
        ));
        let hint = centered(
            if s.checking {
                "Reviewing packages, caches and application data"
            } else {
                "Find unused dependencies, caches and leftover app data."
            },
            "hero-sub",
        );
        hint.set_wrap(true);
        body.append(&hint);
    }
    let scan = button(
        if s.checking {
            "Scanning"
        } else if results {
            "Rescan"
        } else {
            "Scan"
        },
        "scan-orb",
    );
    if s.checking && !s.reduced_motion {
        scan.add_css_class("scanning");
    }
    scan.set_halign(gtk::Align::Center);
    scan.set_margin_top(15);
    scan.set_margin_bottom(12);
    scan.set_sensitive(!s.busy && !s.action_busy);
    scan.set_tooltip_text(Some(if s.demo {
        "Run a simulated checkup · Ctrl+Enter"
    } else {
        "Inspect installed packages, known caches and possible leftovers · Ctrl+Enter"
    }));
    let u = ui.clone();
    scan.connect_clicked(move |_| start(&u));
    body.append(&scan);
    if !results {
        let meters = box_v(0);
        meters.set_margin_top(14);
        meters.append(&activity_cards(s.demo));
        ui.meters.replace(Some(meters.clone()));
        body.append(&meters);
        reveal(&body, 0, s.reduced_motion);
    }
    ui.stage.append(&body);
}
