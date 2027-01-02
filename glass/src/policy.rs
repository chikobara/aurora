use super::review::note;
use super::*;
use aurora::{
    preferences::{self, Rule, Settings, ThresholdKind},
    state::{CATEGORY_DEFAULTS, Rules},
};

#[derive(Default)]
pub(super) struct Policy {
    loaded: bool,
    demo: bool,
    settings: Option<Settings>,
    rules: Option<Rules>,
    tracking: bool,
    interval: String,
    retention: String,
    category: usize,
    category_days: String,
    package: String,
    package_days: String,
    message: Option<String>,
}

enum Edit {
    Settings(bool, u64, u64),
    Threshold(ThresholdKind, String, Option<u64>),
    Rule(String, Rule),
}

fn number(text: &str, min: u64, max: u64) -> Result<u64, String> {
    text.trim()
        .parse::<u64>()
        .ok()
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| format!("Enter a whole number between {min} and {max}."))
}

impl Policy {
    fn load(&mut self, demo: bool) {
        self.loaded = true;
        self.demo = demo;
        let result = if demo {
            Ok((Settings::default(), Rules::default()))
        } else {
            preferences::settings()
                .and_then(|settings| preferences::rules().map(|rules| (settings, rules)))
        };
        match result {
            Ok((settings, rules)) => {
                self.tracking = settings.tracking;
                self.interval = settings.interval_seconds.to_string();
                self.retention = settings.retention_days.to_string();
                self.settings = Some(settings);
                self.rules = Some(rules);
                self.load_category();
            }
            Err(e) => {
                self.settings = None;
                self.rules = None;
                self.message = Some(format!("Cannot read settings: {e:#}"));
            }
        }
    }
    fn load_category(&mut self) {
        let name = CATEGORY_DEFAULTS[self.category].0;
        self.category_days = self
            .rules
            .as_ref()
            .and_then(|r| r.category_days.get(name))
            .map(ToString::to_string)
            .unwrap_or_default();
    }
    fn apply(&mut self, edit: Edit, demo: bool) -> bool {
        if demo {
            self.message = Some("Demo mode leaves saved settings unchanged.".into());
            return false;
        }
        let result = match edit {
            Edit::Settings(enabled, interval, retention) => {
                preferences::set_tracking_settings(enabled, interval, retention)
            }
            Edit::Threshold(kind, name, days) => preferences::set_threshold(kind, &name, days),
            Edit::Rule(name, rule) => preferences::set_rule(&name, rule, 30),
        };
        match result {
            Ok(()) => {
                self.load(false);
                self.message = Some(if self.settings.is_some() {
                    "Settings saved. Scan results will refresh.".into()
                } else {
                    "Settings saved, but reloading failed. Reopen Settings to retry.".into()
                });
                true
            }
            Err(e) => {
                self.message = Some(format!("Could not save: {e:#}"));
                false
            }
        }
    }
    /// Returns true after a successful write so the caller can refresh the scan.
    pub(super) fn show(
        &mut self,
        ctx: &mut Context,
        area: Rect,
        demo: bool,
        solid: &mut bool,
        reduced: &mut bool,
    ) -> bool {
        if !self.loaded || self.demo != demo {
            self.load(demo);
        }
        let mut edit = None;
        let mut reload = false;
        Panel::new("policy", area).padding(25.).show(ctx, |ui| {
            ScrollArea::new().id("policy-scroll").height(area.height() - 52.).show(ui, |ui| {
                ui.spacing = 12.;
                ui.heading("Settings");
                ui.heading("Appearance");
                let (mut glass, mut motion) = (!*solid, !*reduced);
                ui.horizontal(|ui| {
                    ui.toggle(&mut glass, "Glass");
                    ui.space(30.);
                    ui.toggle(&mut motion, "Motion");
                });
                if (glass, motion) != (!*solid, !*reduced) {
                    *solid = !glass;
                    *reduced = !motion;
                    if !demo && let Err(e) = preferences::set_appearance(glass, motion) {
                        self.message = Some(format!("Appearance changed for this session only. {e:#}"));
                    }
                    ui.ctx.request_repaint();
                }
                note(ui, "Turn off Glass for solid panels or Motion to reduce animation.", 14., SOFT);
                if let Some(msg) = &self.message {
                    let reveal = motion::reveal(ui, Id::new("policy-message"), msg, 0.4);
                    note(ui, msg, 15., WHITE.lerp(Color::ORANGE, reveal));
                }
                if demo { note(ui, "Demo appearance changes last for this session. Other settings are read-only.", 14., SOFT); }
                let Some(settings) = &self.settings else {
                    if ui.button("Retry loading settings").clicked() { reload = true; }
                    return;
                };
                let saved_tracking = settings.tracking;
                ui.separator();
                ui.heading("Activity tracking");
                note(ui, "Tracking is opt-in. The activity service samples running applications while enabled. Short-lived applications may be missed.", 15., SOFT);
                ui.checkbox(&mut self.tracking, "Enable activity tracking");
                let tracking_reveal = motion::reveal(
                    ui, Id::new("policy-tracking-state"), self.tracking, 0.3,
                );
                let tracking_color = if self.tracking { MINT } else { SOFT };
                let tracking_status = match (self.tracking, self.tracking == saved_tracking) {
                    (true, true) => "Tracking enabled",
                    (false, true) => "Tracking disabled",
                    (true, false) => "Tracking on selected · Unsaved",
                    (false, false) => "Tracking off selected · Unsaved",
                };
                note(ui, tracking_status, 14., WHITE.lerp(tracking_color, tracking_reveal));
                ui.horizontal(|ui| {
                    ui.label("Sampling interval (seconds)");
                    ui.add(TextEdit::new(&mut self.interval).width(92.));
                });
                ui.horizontal(|ui| {
                    ui.label("Retention (days)");
                    ui.add(TextEdit::new(&mut self.retention).width(92.));
                });
                note(ui, "Interval 15–3600 seconds. Retention 1–3650 days. Shorter retention removes older observations during maintenance.", 14., SOFT);
                ui.add_enabled(!demo, |ui| {
                    if ui.button("Save tracking settings").clicked() {
                        match (number(&self.interval, 15, 3600), number(&self.retention, 1, 3650)) {
                            (Ok(i), Ok(r)) => edit = Some(Edit::Settings(self.tracking, i, r)),
                            (Err(e), _) | (_, Err(e)) => self.message = Some(e),
                        }
                    }
                });
                ui.separator();
                ui.heading("Category review periods");
                note(ui, "A review period flags observations for review. Missing observations cannot establish inactivity. System components and libraries are excluded.", 15., SOFT);
                ui.horizontal(|ui| {
                    ui.label("Category");
                    if ui.button("Previous").clicked() {
                        self.category = (self.category + CATEGORY_DEFAULTS.len() - 1) % CATEGORY_DEFAULTS.len();
                        self.load_category();
                    }
                    if ui.button("Next").clicked() {
                        self.category = (self.category + 1) % CATEGORY_DEFAULTS.len();
                        self.load_category();
                    }
                });
                let (category, default_days) = CATEGORY_DEFAULTS[self.category];
                let category_reveal = motion::reveal(
                    ui, Id::new("policy-category"), self.category, 0.32,
                );
                note(ui, &format!("{category} · Default {default_days} days"), 17., MINT.lerp(WHITE, category_reveal));
                ui.horizontal(|ui| {
                    ui.label("Override (days)");
                    ui.add(TextEdit::new(&mut self.category_days).hint("Default").width(92.));
                    ui.add_enabled(!demo, |ui| {
                        if ui.button("Save period").clicked() {
                            match number(&self.category_days, 1, 3650) {
                                Ok(days) => edit = Some(Edit::Threshold(ThresholdKind::Category, category.into(), Some(days))),
                                Err(e) => self.message = Some(e),
                            }
                        }
                        if ui.button("Restore default").clicked() {
                            edit = Some(Edit::Threshold(ThresholdKind::Category, category.into(), None));
                        }
                    });
                });
                ui.separator();
                ui.heading("Package review period");
                note(ui, "A package override takes precedence over its category.", 15., SOFT);
                ui.horizontal(|ui| {
                    ui.label("Package name");
                    ui.add(TextEdit::new(&mut self.package).hint("Package").width(200.));
                    ui.label("Days");
                    ui.add(TextEdit::new(&mut self.package_days).width(80.));
                    ui.add_enabled(!demo, |ui| {
                        if ui.button("Save override").clicked() {
                            match number(&self.package_days, 1, 3650) {
                                Ok(days) if !self.package.trim().is_empty() =>
                                    edit = Some(Edit::Threshold(ThresholdKind::Package, self.package.trim().into(), Some(days))),
                                Ok(_) => self.message = Some("Enter a package name.".into()),
                                Err(e) => self.message = Some(e),
                            }
                        }
                    });
                });
                ui.separator();
                ui.heading("Saved exceptions");
                if let Some(rules) = &self.rules {
                    let mut any = false;
                    for (names, label, rule) in [
                        (&rules.protect, "Protected", Rule::Unprotect),
                        (&rules.ignore, "Ignored", Rule::Unignore),
                    ] {
                        for name in names {
                            any = true;
                            ui.horizontal(|ui| {
                                ui.label(&format!("{label} · {name}"));
                                ui.add_enabled(!demo, |ui| {
                                    if ui.button("Remove exception").clicked() {
                                        edit = Some(Edit::Rule(name.clone(), rule));
                                    }
                                });
                            });
                        }
                    }
                    for (name, until) in &rules.snooze_until {
                        any = true;
                        ui.horizontal(|ui| {
                            ui.label(&format!("Snoozed · {name} · Unix time {until}"));
                            ui.add_enabled(!demo, |ui| {
                                if ui.button("Wake").clicked() { edit = Some(Edit::Rule(name.clone(), Rule::Wake)); }
                            });
                        });
                    }
                    for (kind, label, map) in [
                        (ThresholdKind::Category, "Category", &rules.category_days),
                        (ThresholdKind::Package, "Package", &rules.package_days),
                    ] {
                        for (name, days) in map {
                            any = true;
                            ui.horizontal(|ui| {
                                ui.label(&format!("{label} · {name} · {days} days"));
                                ui.add_enabled(!demo, |ui| {
                                    if ui.button("Remove override").clicked() {
                                        edit = Some(Edit::Threshold(kind, name.clone(), None));
                                    }
                                });
                            });
                        }
                    }
                    if !any { note(ui, "No saved exceptions.", 15., SOFT); }
                }
                ui.separator();
                if ui.button("Reload saved settings").clicked() { reload = true; }
            });
        });
        if reload {
            self.message = None;
            self.load(demo);
        }
        edit.is_some_and(|e| self.apply(e, demo))
    }
}
