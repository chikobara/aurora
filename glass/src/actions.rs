use super::*;
use crate::review::note;
use aurora::{
    preferences::{self, Rule},
    transaction::{self, Plan},
};
use std::collections::BTreeSet;

enum ResultMsg {
    Preview(Result<Plan, String>, bool),
    Changed(Result<(), String>),
}

#[derive(Default)]
pub(super) struct Actions {
    selected: BTreeSet<String>,
    optional: BTreeSet<String>,
    plan: Option<Plan>,
    base: Option<Plan>,
    pub(super) by_inactivity: bool,
    confirmed: bool,
    rx: Option<Receiver<ResultMsg>>,
    message: Option<String>,
    dirty: bool,
}
impl Actions {
    pub(super) fn reset(&mut self) {
        self.selected.clear();
        self.optional.clear();
        self.plan = None;
        self.base = None;
        self.confirmed = false;
        self.dirty = false;
    }
    pub(super) fn busy(&self) -> bool {
        self.rx.is_some()
    }
    pub(super) fn poll(&mut self, ctx: &mut Context) -> bool {
        let Some(rx) = &self.rx else { return false };
        ctx.request_repaint_after(Duration::from_millis(50));
        let result = match rx.try_recv() {
            Ok(msg) => msg,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                self.rx = None;
                self.message =
                    Some("The action stopped unexpectedly. Refresh before retrying.".into());
                return true;
            }
        };
        self.rx = None;
        match result {
            ResultMsg::Preview(Ok(plan), with_optional) => {
                if !with_optional {
                    self.base = Some(plan.clone());
                }
                self.plan = Some(plan);
                self.dirty = false;
                self.message = None;
                false
            }
            ResultMsg::Preview(Err(e), _) => {
                self.plan = None;
                self.message = Some(format!("Preview failed: {e}"));
                false
            }
            ResultMsg::Changed(result) => {
                self.reset();
                self.message = Some(match result {
                    Ok(()) => "Action completed. Refreshing inventory.".into(),
                    Err(e) => format!(
                        "Action failed: {e}. Refreshing inventory to check for partial changes."
                    ),
                });
                true
            }
        }
    }
    fn invalidate(&mut self) {
        self.plan = None;
        self.base = None;
        self.optional.clear();
        self.confirmed = false;
        self.dirty = false;
    }
    pub(super) fn selected(&self, name: &str) -> bool {
        self.selected.contains(name)
    }
    pub(super) fn select(&mut self, name: &str) {
        if self.busy() {
            return;
        }
        if !self.selected.remove(name) {
            if self.selected.len() >= 128 {
                self.message = Some("Select up to 128 packages.".into());
                return;
            }
            self.selected.insert(name.into());
        }
        self.invalidate();
        self.message = None;
    }
    pub(super) fn clear_selection(&mut self) {
        if !self.busy() {
            self.reset();
            self.message = None;
        }
    }
    fn preview(&mut self, demo: bool, include_optional: bool) {
        if self.busy() {
            return;
        }
        if demo {
            self.message =
                Some("Demo mode has no live Pacman inventory. No changes were made.".into());
            return;
        }
        let mut names: BTreeSet<_> = self.selected.clone();
        if include_optional {
            names.extend(self.optional.iter().cloned());
        }
        let names = names.into_iter().collect::<Vec<_>>();
        if names.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.confirmed = false;
        self.message = None;
        self.plan = None;
        if !include_optional {
            self.base = None;
            self.optional.clear();
        }
        crate::tray::spawn_job(move || {
            let result = transaction::preview(&names).map_err(|e| format!("{e:#}"));
            let _ = tx.send(ResultMsg::Preview(result, include_optional));
        });
    }
    fn rule(&mut self, demo: bool, name: String, rule: Rule) {
        if self.busy() {
            return;
        }
        if demo {
            self.message = Some("Demo mode leaves saved rules unchanged.".into());
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.confirmed = false;
        crate::tray::spawn_job(move || {
            let result = preferences::set_rule(&name, rule, 30).map_err(|e| format!("{e:#}"));
            let _ = tx.send(ResultMsg::Changed(result));
        });
    }
    fn execute(&mut self, demo: bool) {
        if demo || self.busy() || !self.confirmed || self.dirty || !transaction::helper_installed()
        {
            return;
        }
        let Some(plan) = self.plan.take() else { return };
        if plan.selected.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.confirmed = false;
        crate::tray::spawn_job(move || {
            let result = transaction::execute(&plan, false).map_err(|e| format!("{e:#}"));
            let _ = tx.send(ResultMsg::Changed(result));
        });
    }
    pub(super) fn package(&mut self, ui: &mut Ui, p: &aurora::Package, demo: bool) {
        ui.separator();
        ui.heading("Package actions");
        let busy = self.busy();
        ui.add_enabled(!busy && !p.protected && p.source == "pacman", |ui| {
            let selected = self.selected(&p.name);
            if ui
                .button(if selected {
                    "Remove from selection"
                } else {
                    "Add to removal selection"
                })
                .clicked()
            {
                self.select(&p.name);
            }
        });
        if p.protected || p.source != "pacman" {
            note(
                ui,
                "Protected or non-Pacman packages cannot be selected for removal.",
                14.,
                SOFT,
            );
        }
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
            ui.add_enabled(!busy && allowed, |ui| {
                if ui.button(text).clicked() {
                    self.rule(demo, p.name.clone(), rule);
                }
            });
        }
        note(
            ui,
            "Rules apply to this package name across sources.",
            14.,
            SOFT,
        );
    }
    pub(super) fn summary(&mut self, ui: &mut Ui, demo: bool) {
        if self.selected.is_empty() && !self.busy() {
            return;
        }
        ui.heading("Removal selection");
        motion::feedback(
            ui,
            Id::new("selection-count"),
            &format!("{} selected", self.selected.len()),
            15.,
            WHITE,
        );
        for name in self.selected.clone() {
            note(ui, &name, 14., SOFT);
        }
        let busy = self.busy();
        ui.add_enabled(!busy && !self.selected.is_empty(), |ui| {
            if ui.button("Clear selection").clicked() {
                self.clear_selection();
            }
            if ui.button("Preview exact removal").clicked() {
                self.preview(demo, false);
            }
        });
        if let Some(plan) = self.plan.clone() {
            ui.heading("Pacman preview");
            note(
                ui,
                "Only the listed targets will be removed. Configuration files are retained by Pacman.",
                14.,
                SOFT,
            );
            for p in &plan.selected {
                note(
                    ui,
                    &format!("{}  {}  ·  {}", p.name, p.version, human(p.size)),
                    15.,
                    WHITE,
                );
            }
            for e in &plan.excluded {
                note(ui, &format!("Excluded · {e}"), 14., Color::ORANGE);
            }
            for n in &plan.notes {
                note(ui, n, 14., Color::ORANGE);
            }
            let optional = self
                .base
                .as_ref()
                .map(|p| p.optional.clone())
                .unwrap_or_default();
            if !optional.is_empty() {
                ui.heading("Optional dependencies");
                note(
                    ui,
                    "Kept by default. Choose individually and preview again.",
                    14.,
                    SOFT,
                );
                for p in &optional {
                    let mut checked = self.optional.contains(&p.name);
                    if ui
                        .add_enabled(!busy, |ui| {
                            ui.checkbox(&mut checked, &format!("{}  {}", p.name, p.version))
                        })
                        .changed
                    {
                        if checked {
                            self.optional.insert(p.name.clone());
                        } else {
                            self.optional.remove(&p.name);
                        }
                        self.dirty = true;
                        self.confirmed = false;
                    }
                }
            }
            if self.dirty {
                ui.add_enabled(!busy, |ui| {
                    if ui.button("Preview with chosen dependencies").clicked() {
                        self.preview(demo, true);
                    }
                });
            }
            let installed = !demo && transaction::helper_installed();
            if !installed {
                note(
                    ui,
                    "Install the matching Arch Core package to authorize removal.",
                    14.,
                    Color::ORANGE,
                );
            }
            if !self.confirmed {
                ui.add_enabled(
                    !busy && !self.dirty && !plan.selected.is_empty() && installed,
                    |ui| {
                        if ui.button("Review final confirmation").clicked() {
                            self.confirmed = true;
                        }
                    },
                );
            } else {
                note(
                    ui,
                    "Confirm removal of every package in the Pacman preview above. Administrator authorization will be requested.",
                    15.,
                    Color::ORANGE,
                );
                ui.add_enabled(!busy && installed && !self.dirty, |ui| {
                    if ui.button("Confirm and remove listed packages").clicked() {
                        self.execute(demo);
                    }
                });
                if ui.button("Cancel confirmation").clicked() {
                    self.confirmed = false;
                }
            }
        }
    }
    pub(super) fn status(&self, ui: &mut Ui) {
        if self.busy() {
            note(ui, "Working…", 15., SOFT);
        }
        if let Some(msg) = &self.message {
            motion::feedback(ui, Id::new("package-message"), msg, 14., Color::ORANGE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_changes_invalidate_confirmation() {
        let mut actions = Actions::default();
        actions.select("example");
        actions.plan = Some(Plan::default());
        actions.confirmed = true;
        actions.select("other");
        assert!(actions.plan.is_none());
        assert!(!actions.confirmed);
        assert!(actions.selected("example"));
        actions.clear_selection();
        assert!(!actions.selected("example"));
    }

    #[test]
    fn selection_is_bounded() {
        let mut actions = Actions::default();
        for i in 0..129 {
            actions.select(&format!("package-{i}"));
        }
        assert_eq!(actions.selected.len(), 128);
        assert!(!actions.selected("package-128"));
    }
}
