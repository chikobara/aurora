use super::*;
use aurora::{cache, cleanup};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

enum Job {
    Listed(Vec<cache::Thumbnail>),
    Planned(cleanup::CachePlan),
    Complete(String),
}

#[derive(Default)]
pub(super) struct CacheActions {
    path: Option<PathBuf>,
    files: Option<Vec<cache::Thumbnail>>,
    selected: BTreeSet<PathBuf>,
    plan: Option<cleanup::CachePlan>,
    demo_plan: bool,
    permanent: bool,
    confirmation: String,
    pending: Option<Receiver<Result<Job, String>>>,
    message: Option<String>,
    page: usize,
}

impl CacheActions {
    fn launch(&mut self, work: impl FnOnce() -> Result<Job, String> + Send + 'static) {
        if self.pending.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.message = None;
        crate::tray::spawn_job(move || {
            let _ = tx.send(work());
        });
    }

    fn poll(&mut self, ui: &mut Ui) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        ui.ctx.request_repaint_after(Duration::from_millis(40));
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("Background task stopped. Try again.".into()),
        };
        self.pending = None;
        match result {
            Ok(Job::Listed(files)) => {
                self.files = Some(files);
                self.selected.clear();
                self.page = 0;
            }
            Ok(Job::Planned(plan)) => self.plan = Some(plan),
            Ok(Job::Complete(message)) => {
                self.files = None;
                self.selected.clear();
                self.message = Some(message);
                return true;
            }
            Err(error) => {
                self.message = Some(error);
                self.plan = None;
            }
        }
        false
    }

    pub(super) fn show(&mut self, ui: &mut Ui, demo: bool, path: &Path) -> bool {
        let changed = self.poll(ui);
        if self.pending.is_some() {
            ui.styled_text("Working…", TextStyle::new(15.), MINT);
            return changed;
        }
        if self.path.as_deref() != Some(path) {
            self.path = Some(path.to_owned());
            self.files = None;
            self.selected.clear();
            self.plan = None;
            self.demo_plan = false;
            self.message = None;
            self.page = 0;
        }
        ui.separator();
        ui.styled_text(
            "Smart cleanup",
            TextStyle::new(21.).weight(Weight::Semibold),
            WHITE,
        );
        let note = |ui: &mut Ui, text: &str| {
            ui.styled_text(text, TextStyle::new(14.).wrap(ui.available_width()), SOFT);
        };
        if let Some(message) = &self.message {
            ui.styled_text(
                message,
                TextStyle::new(14.).wrap(ui.available_width()),
                Color::ORANGE,
            );
        }
        if path.file_name() != Some(std::ffi::OsStr::new("thumbnails")) {
            note(
                ui,
                "Cleanup is available for standard user thumbnail PNGs. Other caches remain read-only.",
            );
            return changed;
        }
        note(
            ui,
            "Review standard thumbnail files. Images may be regenerated when viewed.",
        );
        if self.plan.is_some() || self.demo_plan {
            ui.separator();
            ui.styled_text(
                "Review selected thumbnails",
                TextStyle::new(18.).weight(Weight::Semibold),
                MINT,
            );
            let bytes = self
                .files
                .iter()
                .flatten()
                .filter(|f| self.selected.contains(&f.path))
                .map(|f| f.bytes)
                .sum::<u64>();
            ui.checkbox(&mut self.permanent, "Delete permanently");
            if self.permanent {
                note(
                    ui,
                    &format!(
                        "Up to {} may be freed. This cannot be undone. Type DELETE to confirm.",
                        human(bytes)
                    ),
                );
                ui.add(
                    TextEdit::new(&mut self.confirmation)
                        .hint("DELETE")
                        .width(134.),
                );
            } else {
                self.confirmation.clear();
                note(
                    ui,
                    &format!(
                        "Move {} to Trash. No space is freed immediately.",
                        human(bytes)
                    ),
                );
            }
            if demo {
                note(ui, "Demo mode · No files will be changed.");
            }
            if let Some(plan) = &self.plan {
                for item in &plan.items {
                    note(
                        ui,
                        &format!("{} · {}", item.path.display(), human(item.bytes)),
                    );
                }
            } else if let Some(files) = &self.files {
                for item in files.iter().filter(|f| self.selected.contains(&f.path)) {
                    note(
                        ui,
                        &format!("{} · {}", item.path.display(), human(item.bytes)),
                    );
                }
            }
            if ui.add(Button::new("Cancel")).clicked() {
                self.plan = None;
                self.demo_plan = false;
            } else if ui
                .add_enabled(!self.permanent || self.confirmation == "DELETE", |ui| {
                    ui.add(Button::new(if self.permanent {
                        "Delete verified thumbnails"
                    } else {
                        "Move to Trash"
                    }))
                })
                .clicked()
            {
                if demo {
                    self.demo_plan = false;
                    self.files = None;
                    self.selected.clear();
                    self.message = Some("Demo action completed. No files were changed.".into());
                    return true;
                }
                if let Some(plan) = self.plan.take() {
                    if self.permanent {
                        self.launch(move || {
                            cleanup::purge_cache(&plan)
                                .map(|n| Job::Complete(format!("Deleted {n} verified thumbnails.")))
                                .map_err(|e| format!("{e:#}"))
                        });
                        return changed;
                    }
                    self.launch(move || cleanup::commit_cache(&plan).map(|o| Job::Complete(format!(
                        "Moved {} thumbnails to Trash · session {}. {} skipped, {} warnings. {}",
                        o.moved.len(), o.session, o.skipped.len(), o.warnings.len(),
                        o.skipped.iter().chain(o.warnings.iter()).take(3).cloned().collect::<Vec<_>>().join(" · ")
                    ))).map_err(|e| format!("{e:#}")));
                }
            }
            return changed;
        }
        if ui
            .add(Button::new(if self.files.is_some() {
                "Refresh candidates"
            } else {
                "Find thumbnails"
            }))
            .clicked()
        {
            self.selected.clear();
            if demo {
                self.files = Some(
                    (0..4)
                        .map(|i| cache::Thumbnail {
                            path: path.join("normal").join(format!("{i:032x}.png")),
                            bytes: 42_000 + i * 1000,
                        })
                        .collect(),
                );
                self.page = 0;
                self.message = None;
            } else {
                let root = path.to_owned();
                self.launch(move || {
                    cache::cleanup_thumbnails(&root)
                        .map(Job::Listed)
                        .map_err(|e| format!("{e:#}"))
                });
            }
            return changed;
        }
        let Some(files) = &self.files else {
            return changed;
        };
        motion::feedback(
            ui,
            Id::new("thumbnail-count"),
            &format!(
                "{} candidates · {} selected · up to 1,000 shown",
                files.len(),
                self.selected.len()
            ),
            14.,
            SOFT,
        );
        let mut toggle = None;
        for file in files.iter().skip(self.page * 20).take(20) {
            let mut selected = self.selected.contains(&file.path);
            ui.scope_id(Id::new(&file.path), |ui| {
                if ui
                    .toggle(
                        &mut selected,
                        &format!(
                            "{} · {}",
                            file.path.file_name().unwrap_or_default().to_string_lossy(),
                            human(file.bytes)
                        ),
                    )
                    .changed
                {
                    toggle = Some(file.path.clone());
                }
            });
        }
        if let Some(path) = toggle
            && !self.selected.remove(&path)
        {
            self.selected.insert(path);
        }
        if self.page > 0 && ui.add(Button::new("Previous")).clicked() {
            self.page -= 1;
        }
        if (self.page + 1) * 20 < files.len() && ui.add(Button::new("Next")).clicked() {
            self.page += 1;
        }
        if !self.selected.is_empty() && ui.add(Button::new("Prepare review")).clicked() {
            self.permanent = false;
            self.confirmation.clear();
            if demo {
                self.demo_plan = true;
            } else {
                let paths = self.selected.iter().cloned().collect::<Vec<_>>();
                self.launch(move || {
                    cleanup::prepare_cache(&paths)
                        .map(Job::Planned)
                        .map_err(|e| format!("{e:#}"))
                });
            }
        }
        changed
    }
}
