use super::*;
use std::path::Path;

pub(crate) struct Entry {
    pub(super) name: String,
    subtitle: String,
    evidence: String,
    bytes: u64,
    orphan: bool,
    suggested: bool,
    update: bool,
    resource: bool,
    path: Option<std::path::PathBuf>,
    search: String,
    last_seen: Option<u64>,
    package_index: Option<usize>,
}
impl Entry {
    fn file(path: &Path, bytes: u64, reason: &str) -> Self {
        let subtitle = path.display().to_string();
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        Self {
            name,
            search: subtitle.to_lowercase(),
            subtitle,
            evidence: reason.into(),
            bytes,
            orphan: false,
            suggested: false,
            update: false,
            resource: false,
            path: Some(path.to_owned()),
            last_seen: None,
            package_index: None,
        }
    }
}
pub(crate) fn index(s: &data::Scan) -> [Vec<Entry>; 3] {
    let versions: std::collections::HashMap<_, _> = s
        .updates
        .entries
        .iter()
        .map(|u| {
            (
                (
                    if u.source == "apt" {
                        "dpkg"
                    } else {
                        u.source.as_str()
                    },
                    u.name.as_str(),
                ),
                u.available.as_str(),
            )
        })
        .collect();
    let mut groups: [Vec<Entry>; 3] = [
        s.packages
            .packages
            .iter()
            .enumerate()
            .map(|(index, p)| {
                let available = versions
                    .get(&(p.source.as_str(), p.name.as_str()))
                    .or_else(|| {
                        if p.source != "dpkg" {
                            return None;
                        }
                        p.name
                            .split_once(':')
                            .and_then(|(name, _)| versions.get(&("dpkg", name)))
                    });
                let flag = if p.protected {
                    "Protected"
                } else if p.orphan {
                    "Orphan"
                } else if p.suggested {
                    "Review"
                } else if available.is_some() {
                    "Update"
                } else if p.explicit {
                    "Explicit"
                } else {
                    "Installed"
                };
                Entry {
                    name: p.name.clone(),
                    subtitle: format!("{}  ·  {}  ·  {}", p.source, p.version, flag),
                    evidence: format!(
                        "{}{}\n\n{}",
                        p.category,
                        available.map_or(String::new(), |v| format!(
                            "\nCached update · {v}. Check with the package manager."
                        )),
                        p.reason
                    ),
                    update: available.is_some(),
                    resource: false,
                    bytes: p.size,
                    orphan: p.orphan,
                    suggested: p.suggested,
                    path: None,
                    last_seen: p.last_seen,
                    package_index: Some(index),
                    search: format!("{} {}", p.name, p.source).to_lowercase(),
                }
            })
            .collect(),
        s.cache
            .entries
            .iter()
            .map(|e| Entry::file(&e.path, e.bytes, &e.reason))
            .collect(),
        s.leftovers
            .iter()
            .map(|e| Entry::file(&e.path, e.bytes, &e.reason))
            .chain(s.resources.entries.iter().map(|e| {
                let mut item = Entry::file(&e.path, e.bytes, &e.reason);
                item.resource = true;
                item
            }))
            .collect(),
    ];
    for rows in &mut groups {
        rows.sort_by_key(|r: &Entry| (std::cmp::Reverse(r.orphan), std::cmp::Reverse(r.bytes)));
    }
    groups
}

pub(super) fn note(ui: &mut Ui, body: &str, size: f32, color: Color) {
    ui.styled_text(body, TextStyle::new(size).wrap(ui.available_width()), color);
}

impl Aurora {
    pub(super) fn review(&mut self, ctx: &mut Context, area: Rect) {
        let tab = self.tab;
        let (icon, title) = TABS[tab];
        let tint = COLORS[tab - 1];
        let w = area.width();
        let split = w * 0.594;
        let top = area.min.y;
        let left = area.min.x;
        let busy = self.pending.is_some() || self.actions.busy();
        let list = &self.entries[tab - 1];
        let mut refresh = false;
        let mut reset = false;
        region(ctx, "list-title", area, |ui| {
            label(ui, area.min, title, 35., Weight::Bold, WHITE, 260.);
            let filter_w = if tab == 1 { 170. } else { 0. };
            let search_w = (w - filter_w - 340.).clamp(170., 326.);
            let search = rect(
                area.max.x - 122. - filter_w - search_w,
                top + 3.,
                search_w,
                44.,
            );
            ui.in_rect("search", search, |ui| {
                reset |= ui
                    .add(
                        TextEdit::new(&mut self.query)
                            .hint("Search")
                            .search()
                            .width(search_w),
                    )
                    .changed;
            });
            if tab == 1 {
                ui.in_rect(
                    "orphans",
                    rect(area.max.x - 277., top + 6., 156., 44.),
                    |ui| {
                        reset |= ui.toggle(&mut self.orphans, "Orphans").changed;
                    },
                );
            }
            ui.in_rect(
                "refresh",
                rect(area.max.x - 101., top + 3., 101., 45.),
                |ui| {
                    if busy {
                        if self.reduced {
                            ui.label("Scanning…");
                        } else {
                            ui.add(Spinner::new());
                        }
                    } else {
                        refresh = ui.add(Button::new("Refresh").width(100.)).clicked();
                    }
                },
            );
        });
        if reset {
            self.detail = None;
        }
        let needle = self.query.trim().to_lowercase();
        let mut matches: Vec<_> = list
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                (tab != 3 || self.resources_only == r.resource)
                    && (!self.updates_only || r.update)
                    && (!self.orphans || r.orphan)
                    && (!self.suggested || r.suggested)
                    && r.search.contains(&needle)
            })
            .map(|(i, _)| i)
            .collect();
        if tab == 1 && !self.actions.by_inactivity {
            matches.sort_by_key(|&i| (std::cmp::Reverse(list[i].bytes), &list[i].name));
        }
        if tab == 1 && self.actions.by_inactivity {
            matches.sort_by_key(|&i| {
                (
                    list[i].last_seen.is_none(),
                    list[i].last_seen,
                    std::cmp::Reverse(list[i].bytes),
                )
            });
        }
        let rects = [
            rect(left, top + 68., split - 8., area.height() - 68.),
            rect(
                left + split + 8.,
                top + 68.,
                w - split - 8.,
                area.height() - 68.,
            ),
        ];
        Panel::new(("list", tab), rects[0])
            .padding(16.)
            .show(ctx, |ui| {
                let total = matches
                    .iter()
                    .fold(0u64, |sum, &i| sum.saturating_add(list[i].bytes));
                let header = ui.allocate(vec2(ui.available_width(), 31.));
                label(
                    ui,
                    header.min + vec2(8., 3.),
                    &format!(
                        "{} results   ·   {}   ·   {}",
                        matches.len(),
                        human(total),
                        if tab == 1 && self.actions.by_inactivity {
                            "Oldest observed first"
                        } else {
                            "Largest first"
                        }
                    ),
                    14.,
                    Weight::Medium,
                    SOFT,
                    header.width(),
                );
                if tab == 1 {
                    ui.horizontal(|ui| {
                        if ui
                            .add(Button::new("Updates").selected(self.updates_only))
                            .clicked()
                        {
                            self.updates_only = !self.updates_only;
                            self.suggested = false;
                            self.detail = None;
                            reset = true;
                        }
                        if ui
                            .add(Button::new("Suggested").selected(self.suggested))
                            .clicked()
                        {
                            self.suggested = !self.suggested;
                            self.updates_only = false;
                            self.detail = None;
                            reset = true;
                        }
                        if ui
                            .button(if self.actions.by_inactivity {
                                "Sort by size"
                            } else {
                                "Sort by last observed"
                            })
                            .clicked()
                        {
                            self.actions.by_inactivity = !self.actions.by_inactivity;
                            self.detail = None;
                            reset = true;
                        }
                    });
                }
                if tab == 3 {
                    ui.horizontal(|ui| {
                        for (resources, title) in
                            [(false, "Possible leftovers"), (true, "Storage locations")]
                        {
                            if ui
                                .add(Button::new(title).selected(self.resources_only))
                                .clicked()
                            {
                                self.resources_only = resources;
                                self.detail = None;
                                reset = true;
                            }
                        }
                    });
                }
                if reset {
                    rust_glass::widgets::scroll::set_scroll_offset(ui, "items", vec2(0., 0.));
                }
                let list_phase = motion::reveal(
                    ui,
                    ui.make_id("results-change"),
                    (
                        tab,
                        &needle,
                        self.orphans,
                        self.suggested,
                        self.updates_only,
                        self.resources_only,
                        self.actions.by_inactivity,
                        matches.len(),
                    ),
                    0.24,
                );
                if matches.is_empty() {
                    note(
                        ui,
                        if busy {
                            "Scanning…"
                        } else if self.suggested && self.query.is_empty() && !self.orphans && !list.iter().any(|r| r.suggested) {
                            "No inactivity suggestions. Orphan status alone is not enough. See Activity for sampling coverage."
                        } else if self.scan.as_ref().is_some_and(|s| !s.warnings.is_empty()) {
                            "No results. Check the scan notes."
                        } else {
                            "No matches for this view."
                        },
                        16.,
                        SOFT,
                    );
                }
                ScrollArea::new()
                    .id("items")
                    .height(ui.available_height())
                    .show_rows(ui, 62., matches.len(), |ui, range| {
                        let first = range.start;
                        for n in range {
                            let i = matches[n];
                            let row = &list[i];
                            let r = ui.allocate(vec2(ui.available_width() - 5., 62.));
                            let id = ui.make_id(("item", i));
                            let response =
                                hit(ui, id, r, &format!("{} {}", row.name, row.subtitle));
                            if response.clicked() {
                                self.detail = Some(i);
                            }
                            let active =
                                Some(i) == self.detail.or_else(|| matches.first().copied());
                            // Leave the entire row clickable while only its paint moves.
                            let selected = motion::value(
                                ui,
                                id.with("active"),
                                active as u8 as f32,
                                Tuning::SMOOTH,
                            )
                            .clamp(0., 1.);
                            let hover = motion::value(
                                ui,
                                id.with("hover"),
                                response.hovered as u8 as f32,
                                Tuning::SNAP,
                            );
                            let press = motion::value(
                                ui,
                                id.with("press"),
                                response.held as u8 as f32,
                                Tuning::PRESS,
                            );
                            let queued = tab == 1 && self.actions.selected(&row.name);
                            let tick = motion::value(
                                ui,
                                id.with("queued"),
                                queued as u8 as f32,
                                Tuning::PRESS,
                            )
                            .max(0.);
                            let delay = 0.06 * (n - first).min(5) as f32;
                            let enter = ((list_phase - delay) / (1. - delay)).clamp(0., 1.);
                            let r = r.shrink2(vec2(3. * press, 1. + 1.5 * press));
                            let opacity = ui.opacity;
                            ui.opacity *= 0.5 + 0.5 * enter;
                            if selected > 0.001 || hover > 0.001 {
                                let mut paint = ui.painter();
                                paint.gradient(
                                    r,
                                    15.,
                                    tint.fade(0.25 * selected + 0.085 * hover),
                                    tint.fade(0.11 * selected + 0.045 * hover),
                                    vec2(1., 0.),
                                );
                                if selected > 0.001 {
                                    let marker = Rect::from_center_size(
                                        vec2(r.min.x + 3., r.center().y),
                                        vec2(3., 29. * selected),
                                    );
                                    paint.fill(marker, Corner::Capsule, MINT.fade(selected));
                                }
                            }
                            let r = r.translate(vec2(
                                4. * selected + 2. * hover - 2. * press,
                                6. * (1. - enter),
                            ));
                            let (symbol, color) = if row.orphan {
                                (Icon::Layers, COLORS[2])
                            } else if row.suggested {
                                (Icon::Clock, MINT)
                            } else {
                                (icon, tint)
                            };
                            let center = r.min + vec2(25., 31.);
                            if tick < 1. {
                                ui.painter().icon(
                                    center,
                                    (21. + 2. * selected) * (1. - 0.25 * tick),
                                    symbol,
                                    color.fade(1. - tick),
                                );
                            }
                            if tick > 0.001 {
                                let circle =
                                    Rect::from_center_size(center, Vec2::splat(25. * tick));
                                let mut painter = ui.painter();
                                painter.fill(circle, Corner::Capsule, MINT.fade(tick.min(1.)));
                                painter.icon(center, 16. * tick, Icon::Check, Color::hex(0x062233));
                            }
                            label(
                                ui,
                                r.min + vec2(48., 9.),
                                &row.name,
                                16.,
                                Weight::Semibold,
                                WHITE,
                                r.width() - 166.,
                            );
                            label(
                                ui,
                                r.min + vec2(48., 32.),
                                &row.subtitle,
                                13.,
                                Weight::Regular,
                                SOFT,
                                r.width() - 134.,
                            );
                            label(
                                ui,
                                vec2(r.max.x - 94., r.min.y + 20.),
                                &human(row.bytes),
                                14.,
                                Weight::Medium,
                                WHITE,
                                88.,
                            );
                            ui.opacity = opacity;
                        }
                    });
            });
        let chosen = self.detail.or_else(|| matches.first().copied());
        Panel::new(("evidence", tab), rects[1])
            .padding(25.)
            .show(ctx, |ui| {
                let phase = motion::reveal(ui, Id::new("evidence-change"), (tab, chosen), 0.30);
                ui.scope_id(Id::new((tab, chosen)), |ui| {
                    ScrollArea::new()
                        .height(rects[1].height() - 52.)
                        .show(ui, |ui| {
                            ui.spacing = 10.;
                            self.actions.status(ui);
                            if tab == 1 {
                                self.actions.summary(ui, self.demo);
                            }
                            if let Some(error) = &self.error {
                                note(ui, error, 14., Color::ORANGE);
                            }
                            if let Some(s) = &self.scan {
                                let notes = match tab {
                                    1 => [
                                        s.packages.warnings.as_slice(),
                                        s.updates.warnings.as_slice(),
                                    ]
                                    .concat(),
                                    2 => s.cache.warnings.clone(),
                                    _ if self.resources_only => s.resources.warnings.clone(),
                                    _ => s
                                        .warnings
                                        .iter()
                                        .filter(|w| w.starts_with("App data"))
                                        .cloned()
                                        .collect(),
                                };
                                if !notes.is_empty() {
                                    ui.heading("Scan notes");
                                    for msg in &notes {
                                        note(ui, msg, 14., Color::ORANGE);
                                    }
                                    ui.separator();
                                }
                            }
                            if let Some(row) = chosen.and_then(|i| list.get(i)) {
                                evidence(ui, row, tab, icon, tint, phase);
                                if tab == 2
                                    && self.pending.is_none()
                                    && let Some(path) = row.path.as_deref()
                                {
                                    refresh |= self.cache_actions.show(ui, self.demo, path);
                                }
                                if tab == 1
                                    && self.pending.is_none()
                                    && let Some(p) = self.scan.as_ref().and_then(|s| {
                                        row.package_index.and_then(|i| s.packages.packages.get(i))
                                    })
                                {
                                    self.actions.package(ui, p, self.demo);
                                }
                            }
                        });
                });
            });
        if refresh {
            self.start(ctx.time);
        }
    }
}

fn evidence(ui: &mut Ui, row: &Entry, tab: usize, icon: Icon, tint: Color, phase: f32) {
    let opacity = ui.opacity;
    ui.opacity *= 0.42 + 0.58 * phase;
    let badge = ui.allocate(vec2(53., 53.)).shrink(6. * (1. - phase));
    let mut paint = ui.painter();
    paint.fill(badge, 16., tint.fade(0.18));
    paint.stroke(
        badge.expand(6. * phase),
        17.,
        1.5,
        tint.fade(0.6 * (1. - phase)),
    );
    paint.icon(badge.center(), 20. + 8. * phase, icon, tint);
    let name_style = TextStyle::new(23.)
        .weight(Weight::Bold)
        .wrap(ui.available_width());
    ui.styled_text(&row.name, name_style, WHITE);
    note(ui, &row.subtitle, 14., SOFT);
    ui.styled_text(
        &human(row.bytes),
        TextStyle::new(28.).weight(Weight::Semibold),
        tint,
    );
    ui.separator();
    ui.heading("Why it’s listed");
    note(ui, &row.evidence, 15., WHITE);
    ui.space(8.);
    let hint = match tab {
        1 if row.orphan => "An orphan may still be useful. Check what calls it before removing it.",
        1 => "Installed size is an estimate. A missing observation cannot prove inactivity.",
        2 => "Cache files can still be in use. Rebuilding them may require downloads.",
        _ => "This folder may contain personal data. Other installations may use it.",
    };
    note(ui, hint, 14., SOFT);
    ui.opacity = opacity;
}
