use super::*;
use aurora::{cleanup, photos, storage};
use std::collections::BTreeSet;
use std::path::PathBuf;

const FILE_TINT: Color = Color::hex(0x9bd5ff);

enum ResultData {
    Storage(storage::StorageReport),
    Photos(photos::PhotoReport),
    Preview([photos::Preview; 2]),
    Sessions(Vec<String>),
    Entries(Vec<cleanup::Trashed>),
    MovePlan(cleanup::Plan),
    PersonalPlan(cleanup::CachePlan),
    TrashPlan(cleanup::SessionPlan, bool),
    Done(String),
}

#[derive(Default)]
pub(super) struct Files {
    root: String,
    page: usize,
    storage: Option<storage::StorageReport>,
    photos: Option<photos::PhotoReport>,
    sessions: Vec<String>,
    session: Option<String>,
    entries: Vec<cleanup::Trashed>,
    selected: BTreeSet<PathBuf>,
    ids: BTreeSet<String>,
    move_plan: Option<cleanup::Plan>,
    personal_plan: Option<cleanup::CachePlan>,
    personal_selected: BTreeSet<PathBuf>,
    demo_personal: bool,
    trash_plan: Option<(cleanup::SessionPlan, bool)>,
    demo_plan: Option<bool>,
    demo_move: bool,
    confirm: String,
    pending: Option<Receiver<Result<ResultData, String>>>,
    message: Option<String>,
    folder: Option<PathBuf>,
    demo_initialized: bool,
    photo_index: Option<usize>,
    preview: Option<[photos::Preview; 2]>,
    preview_ids: Option<[ImageId; 2]>,
    preview_dirty: bool,
}

fn fixture_storage() -> storage::StorageReport {
    let root = PathBuf::from("/demo/Files");
    let paths = vec![
        root.join("Pictures/trip.jpg"),
        root.join("Archive/trip.jpg"),
    ];
    storage::StorageReport {
        root: root.clone(),
        total_bytes: 82_000_000,
        files: 12,
        directories: 4,
        skipped_symlinks: 0,
        skipped_special: 0,
        skipped_mounts: 0,
        hard_links_skipped: 0,
        entries_examined: 15,
        hash_bytes: 12_000_000,
        verify_bytes: 12_000_000,
        limited: false,
        limits: vec![],
        issue_count: 0,
        issues: vec![],
        folders: vec![
            storage::FolderSize {
                path: root.join("Pictures"),
                bytes: 42_000_000,
            },
            storage::FolderSize {
                path: root.join("Archive"),
                bytes: 31_000_000,
            },
            storage::FolderSize {
                path: root.join("Documents"),
                bytes: 9_000_000,
            },
        ],
        old_files: vec![storage::FileSize {
            path: root.join("Documents/report.pdf"),
            bytes: 2_000_000,
        }],
        large_files: vec![
            storage::FileSize {
                path: root.join("Pictures/video.mp4"),
                bytes: 30_000_000,
            },
            storage::FileSize {
                path: paths[0].clone(),
                bytes: 6_000_000,
            },
            storage::FileSize {
                path: paths[1].clone(),
                bytes: 6_000_000,
            },
        ],
        duplicates: vec![storage::DuplicateGroup {
            bytes_per_file: 6_000_000,
            paths,
            redundant_bytes: 6_000_000,
        }],
        cleanup: vec![],
    }
}
fn fixture_photos() -> photos::PhotoReport {
    photos::PhotoReport {
        pairs: vec![photos::Pair {
            left: "/demo/Files/Pictures/trip.jpg".into(),
            right: "/demo/Files/Pictures/trip-edited.jpg".into(),
            distance: 3,
        }],
        scanned: 4,
        skipped: 0,
        limited: false,
    }
}
fn fixture_entries() -> Vec<cleanup::Trashed> {
    vec![cleanup::Trashed {
        original: "/demo/Files/Archive/old-copy.jpg".into(),
        bytes: 6_000_000,
        id: "demo-copy".into(),
    }]
}

impl Files {
    fn launch(&mut self, work: impl FnOnce() -> Result<ResultData, String> + Send + 'static) {
        if self.pending.is_some() {
            return;
        }
        self.message = None;
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        crate::tray::spawn_job(move || {
            let _ = tx.send(work());
        });
    }
    fn poll(&mut self, ctx: &mut Context) {
        let Some(rx) = &self.pending else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(40));
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Background task stopped. Try again.".into()),
        };
        self.pending = None;
        match result {
            Err(e) => {
                self.message = Some(e);
                self.move_plan = None;
                self.trash_plan = None;
            }
            Ok(ResultData::Storage(r)) => {
                self.storage = Some(r);
                self.selected.clear();
                self.personal_selected.clear();
                self.folder = None;
            }
            Ok(ResultData::Photos(r)) => {
                self.photos = Some(r);
                self.photo_index = None;
                self.preview = None;
                self.preview_dirty = true;
            }
            Ok(ResultData::Preview(p)) => {
                self.preview = Some(p);
                self.preview_dirty = true;
            }
            Ok(ResultData::Sessions(s)) => {
                self.sessions = s;
                self.session = None;
                self.entries.clear();
                self.ids.clear();
            }
            Ok(ResultData::Entries(e)) => {
                self.entries = e;
                self.ids.clear();
            }
            Ok(ResultData::MovePlan(p)) => self.move_plan = Some(p),
            Ok(ResultData::PersonalPlan(p)) => self.personal_plan = Some(p),
            Ok(ResultData::TrashPlan(p, purge)) => self.trash_plan = Some((p, purge)),
            Ok(ResultData::Done(s)) => {
                self.message = Some(s);
                self.selected.clear();
                self.ids.clear();
                self.move_plan = None;
                self.personal_plan = None;
                self.personal_selected.clear();
                self.demo_personal = false;
                self.trash_plan = None;
                self.demo_plan = None;
                self.demo_move = false;
                // Results from before the operation must not be used for another action.
                self.storage = None;
                self.entries.clear();
                self.sessions.clear();
                self.session = None;
            }
        }
    }
    fn scan(&mut self, demo: bool, photo: bool) {
        if self.pending.is_some() {
            return;
        }
        self.move_plan = None;
        self.personal_plan = None;
        self.demo_personal = false;
        self.trash_plan = None;
        self.demo_plan = None;
        self.demo_move = false;
        if demo {
            self.message = None;
            if photo {
                self.photos = Some(fixture_photos());
            } else {
                self.storage = Some(fixture_storage());
                self.selected.clear();
                self.folder = None;
            }
            return;
        }
        let root = PathBuf::from(self.root.trim());
        if !root.is_absolute() {
            self.message = Some("Enter an absolute directory path.".into());
            return;
        }
        self.launch(move || {
            if photo {
                photos::review(&root)
                    .map(ResultData::Photos)
                    .map_err(|e| format!("{e:#}"))
            } else {
                storage::scan(&root)
                    .map(ResultData::Storage)
                    .map_err(|e| format!("{e:#}"))
            }
        });
    }
    fn load_sessions(&mut self, demo: bool) {
        if demo {
            self.sessions = vec!["demo-session".into()];
            self.session = None;
            self.entries.clear();
            self.ids.clear();
        } else {
            self.launch(|| {
                cleanup::sessions()
                    .map(ResultData::Sessions)
                    .map_err(|e| format!("{e:#}"))
            });
        }
    }
    fn load_entries(&mut self, id: String, demo: bool) {
        self.session = Some(id.clone());
        self.entries.clear();
        self.ids.clear();
        if demo {
            self.entries = fixture_entries();
        } else {
            self.launch(move || {
                cleanup::review_session(&id)
                    .map(ResultData::Entries)
                    .map_err(|e| format!("{e:#}"))
            });
        }
    }
    fn plan_move(&mut self, demo: bool) {
        if self.selected.is_empty() {
            return;
        }
        if demo {
            self.demo_move = true;
            return;
        }
        let Some(r) = &self.storage else {
            return;
        };
        let root = r.root.clone();
        let paths = self.selected.iter().cloned().collect::<Vec<_>>();
        self.launch(move || {
            cleanup::prepare(&root, &paths)
                .map(ResultData::MovePlan)
                .map_err(|e| format!("{e:#}"))
        });
    }
    fn plan_personal(&mut self, demo: bool) {
        if self.personal_selected.is_empty() {
            return;
        }
        if demo {
            self.demo_personal = true;
            return;
        }
        let paths = self.personal_selected.iter().cloned().collect::<Vec<_>>();
        self.launch(move || {
            cleanup::prepare_personal(&paths)
                .map(ResultData::PersonalPlan)
                .map_err(|e| format!("{e:#}"))
        });
    }
    fn plan_trash(&mut self, demo: bool, purge: bool) {
        if self.ids.is_empty() {
            return;
        }
        if demo {
            self.demo_plan = Some(purge);
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        let ids = self.ids.iter().cloned().collect::<Vec<_>>();
        self.launch(move || {
            cleanup::prepare_session(&session, &ids)
                .map(|p| ResultData::TrashPlan(p, purge))
                .map_err(|e| format!("{e:#}"))
        });
    }
    fn cancel(&mut self) {
        self.move_plan = None;
        self.personal_plan = None;
        self.demo_personal = false;
        self.trash_plan = None;
        self.demo_plan = None;
        self.demo_move = false;
        self.confirm.clear();
    }
    fn execute(&mut self, demo: bool) {
        if demo {
            // Demo confirmations only modify fixture state. No filesystem API is called.
            self.cancel();
            self.selected.clear();
            self.personal_selected.clear();
            self.ids.clear();
            self.message = Some("Demo action completed. No files were changed.".into());
            if self.page == 3 {
                self.entries.clear();
            }
            return;
        }
        if let Some(plan) = self.personal_plan.take() {
            self.launch(move || cleanup::commit_personal(&plan).map(|o| ResultData::Done(format!(
                "Moved {} personal files to Trash · session {}. {} skipped, {} warnings. {}",
                o.moved.len(), o.session, o.skipped.len(), o.warnings.len(),
                o.skipped.iter().chain(o.warnings.iter()).take(3).cloned().collect::<Vec<_>>().join(" · ")
            ))).map_err(|e| format!("{e:#}")));
        } else if let Some(plan) = self.move_plan.take() {
            self.launch(move || {
                cleanup::commit(&plan)
                    .map(|o| {
                        ResultData::Done(format!(
                            "Moved {} to Trash · session {}. {} skipped, {} warnings. {}",
                            o.moved.len(),
                            o.session,
                            o.skipped.len(),
                            o.warnings.len(),
                            o.warnings.join(" · ")
                        ))
                    })
                    .map_err(|e| format!("{e:#}"))
            });
        } else if let Some((plan, purge)) = self.trash_plan.take() {
            self.launch(move || {
                let r = if purge {
                    cleanup::purge(&plan)
                } else {
                    cleanup::restore(&plan)
                };
                r.map(|n| {
                    ResultData::Done(format!(
                        "{} {n} entries.",
                        if purge {
                            "Permanently deleted"
                        } else {
                            "Restored"
                        }
                    ))
                })
                .map_err(|e| format!("{e:#}"))
            });
        }
        self.confirm.clear();
    }
    pub(super) fn show(&mut self, ctx: &mut Context, area: Rect, demo: bool) {
        self.poll(ctx);
        if demo && !self.demo_initialized {
            self.demo_initialized = true;
            self.root = "/demo/Files".into();
            self.storage = Some(fixture_storage());
            self.photos = Some(fixture_photos());
            self.sessions = vec!["demo-session".into()];
            self.session = Some("demo-session".into());
            self.entries = fixture_entries();
        }
        let busy = self.pending.is_some();
        let planning = self.personal_plan.is_some()
            || self.demo_personal
            || self.move_plan.is_some()
            || self.trash_plan.is_some()
            || self.demo_plan.is_some()
            || self.demo_move;
        let mut page = self.page;
        let mut scan = false;
        let mut load = false;
        region(ctx, "files-head", area, |ui| {
            label(ui, area.min, "Files", 35., Weight::Bold, WHITE, 100.);
            // Keep the entire control on the title row, aligned to the
            // panel's right edge. The path field starts 14 points below it.
            let modes = rect(area.max.x - 368., area.min.y + 2., 368., 38.);
            ui.in_rect("files-tabs", modes, |ui| {
                ui.add_enabled(!busy && !planning, |ui| {
                    ui.add(
                        Segmented::new(&mut page, &["Storage", "Copies", "Photos", "Trash"])
                            .width(modes.width())
                            .scale(modes.height() / 34.)
                            .track_color(Color::hex(0x101f40).fade(0.82))
                            .thumb_color(Color::hex(0x2266a7)),
                    );
                });
            });
            if busy || planning {
                page = self.page;
            }
            if page != 3 {
                if !demo {
                    ui.in_rect(
                        "quick-folders",
                        rect(area.min.x + 104., area.min.y + 3., 280., 44.),
                        |ui| {
                            ui.horizontal(|ui| {
                                for name in ["Downloads", "Backups"] {
                                    if ui.button(name).clicked()
                                        && !planning
                                        && !busy
                                        && let Some(home) = std::env::var_os("HOME")
                                    {
                                        self.root =
                                            PathBuf::from(home).join(name).display().to_string();
                                        scan = true;
                                    }
                                }
                            });
                        },
                    );
                }
                ui.in_rect(
                    "root",
                    rect(area.min.x, area.min.y + 54., area.width() - 112., 44.),
                    |ui| {
                        ui.add(
                            TextEdit::new(&mut self.root)
                                .hint("Absolute folder path")
                                .width(area.width() - 112.),
                        );
                    },
                );
                ui.in_rect(
                    "scan",
                    rect(area.max.x - 101., area.min.y + 54., 101., 44.),
                    |ui| {
                        scan |= ui
                            .add(Button::new(if busy { "Working…" } else { "Review" }).width(100.))
                            .clicked();
                    },
                );
            } else {
                ui.in_rect(
                    "sessions",
                    rect(area.min.x, area.min.y + 54., 162., 44.),
                    |ui| {
                        load = ui.add(Button::new("Load sessions").width(155.)).clicked();
                    },
                );
                label(
                    ui,
                    area.min + vec2(180., 65.),
                    "Aurora-managed Trash sessions only",
                    15.,
                    Weight::Medium,
                    SOFT,
                    area.width() - 180.,
                );
            }
        });
        if page != self.page {
            self.page = page;
            self.message = None;
        }
        if scan && !busy && !planning {
            if demo && self.root.is_empty() {
                self.root = "/demo/Files".into();
            }
            self.scan(demo, self.page == 2);
        }
        if load && !busy && !planning {
            self.load_sessions(demo);
        }
        let body = rect(
            area.min.x,
            area.min.y + 109.,
            area.width(),
            area.height() - 109.,
        );
        Panel::new("files-body", body).padding(20.).show(ctx, |ui| {
            // The accent stays inside the panel, leaving every control in place.
            let progress = crate::motion::reveal(
                ui,
                Id::new("files-view-reveal"),
                (self.page, planning, busy),
                0.24,
            );
            let accent = rect(
                body.min.x + 20.,
                body.min.y + 5.,
                (body.width() - 40.).max(0.) * progress,
                2.,
            );
            ui.painter()
                .fill(accent, 1., FILE_TINT.fade(0.65 * (1. - progress)));
            if planning {
                self.plan_view(ui, demo, busy);
                return;
            }
            if let Some(msg) = self.message.clone() {
                ui.styled_text(
                    &msg,
                    TextStyle::new(15.).wrap(ui.available_width()),
                    Color::ORANGE,
                );
                ui.separator();
            }
            if busy {
                ui.styled_text("Reading local data…", TextStyle::new(17.), FILE_TINT);
                return;
            }
            ScrollArea::new()
                .id("files-scroll")
                .height(ui.available_height())
                .show(ui, |ui| {
                    ui.spacing = 9.;
                    match self.page {
                        0 => self.storage_view(ui, demo),
                        1 => self.copies_view(ui, demo),
                        2 => self.photos_view(ui, demo),
                        _ => self.trash_view(ui, demo),
                    }
                });
        });
    }
    fn storage_view(&mut self, ui: &mut Ui, demo: bool) {
        let Some(report) = &self.storage else {
            hint(
                ui,
                "Enter a folder path and review its storage. The scan is read-only.",
            );
            return;
        };
        let root = report.root.clone();
        let folder = self.folder.clone().unwrap_or_else(|| root.clone());
        title(
            ui,
            &format!("{} · {} files", human(report.total_bytes), report.files),
        );
        hint(
            ui,
            "Logical sizes · hard links counted once · symlinks and other mounts skipped",
        );
        if report.limited || report.issue_count > 0 {
            hint(
                ui,
                &format!(
                    "Partial scan · {} issues · {}",
                    report.issue_count,
                    report.limits.join(" · ")
                ),
            );
        }
        ui.separator();
        hint(ui, &folder.display().to_string());
        let dirs: Vec<_> = report
            .folders
            .iter()
            .filter(|d| d.path.parent() == Some(folder.as_path()))
            .collect();
        let total = if folder == root {
            report.total_bytes
        } else {
            report
                .folders
                .iter()
                .find(|f| f.path == folder)
                .map_or(0, |f| f.bytes)
        };
        let palette = [
            Color::hex(0x74ffe2),
            Color::hex(0x92c9ff),
            Color::hex(0xd4b2ff),
            Color::hex(0xffbf93),
            Color::hex(0x82a1ff),
        ];
        let frame = ui.allocate(vec2(ui.available_width(), 22.));
        let progress = crate::motion::reveal(ui, Id::new("files-storage-map"), &folder, 0.32);
        ui.painter().fill(frame, 10., Color::white(0.13));
        if total > 0 {
            let mut used = 0u64;
            for (i, d) in dirs.iter().take(5).enumerate() {
                let start = used as f64 / total as f64;
                used = used.saturating_add(d.bytes).min(total);
                let end = used as f64 / total as f64;
                let end = end.min(progress as f64);
                if end > start {
                    let segment = rect(
                        frame.min.x + frame.width() * start as f32,
                        frame.min.y,
                        frame.width() * (end - start) as f32,
                        frame.height(),
                    );
                    ui.painter().fill(segment, 2., palette[i]);
                }
            }
        }
        hint(
            ui,
            "Storage map · colored sections are the five largest folders. Gray includes remaining files and folders.",
        );
        if folder != root && ui.add(Button::new("Up one folder")).clicked() {
            self.folder = folder.parent().map(|p| p.to_owned());
        }
        if !dirs.is_empty() {
            title(ui, "Folders");
        }
        let mut next = None;
        for (i, d) in dirs.iter().take(200).enumerate() {
            let name = d.path.file_name().unwrap_or_default().to_string_lossy();
            let caption = format!("{}     ·     {}", name, human(d.bytes));
            ui.scope_id(Id::new(&d.path), |ui| {
                ui.horizontal(|ui| {
                    if i < 5 {
                        let space = ui.allocate(vec2(12., 36.));
                        let swatch = Rect::from_center_size(space.center(), Vec2::splat(12.));
                        ui.painter().fill(swatch, 4., palette[i]);
                    }
                    if ui.add(Button::new(&caption).icon(Icon::Folder)).clicked() {
                        next = Some(d.path.clone());
                    }
                });
            });
        }
        if dirs.len() > 200 {
            hint(ui, "Showing the largest 200 folders here.");
        }
        title(ui, "Largest files in scan");
        for f in &report.large_files {
            hint(ui, &format!("{} · {}", human(f.bytes), f.path.display()));
        }
        if !report.old_files.is_empty() {
            title(ui, "Unchanged for a year or longer");
            hint(
                ui,
                "An older modification date does not tell you when a file was last used.",
            );
            for f in &report.old_files {
                hint(ui, &format!("{} · {}", human(f.bytes), f.path.display()));
            }
        }
        title(ui, "Personal files");
        hint(
            ui,
            "Select ordinary files you recognize for a recoverable Trash move. Hidden, sensitive, linked and unsupported files are protected. The plan checks each selection.",
        );
        let mut candidates = BTreeSet::new();
        for f in report.old_files.iter().chain(report.large_files.iter()) {
            if !candidates.insert(f.path.clone()) {
                continue;
            }
            let selected = self.personal_selected.contains(&f.path);
            if choice_row(
                ui,
                ("personal", &f.path),
                &f.path,
                selected,
                &human(f.bytes),
            ) {
                if selected {
                    self.personal_selected.remove(&f.path);
                } else if self.personal_selected.len() < 1000 {
                    self.personal_selected.insert(f.path.clone());
                }
            }
        }
        let review_personal = ui
            .add(Button::new(&format!(
                "Review personal files ({})",
                self.personal_selected.len()
            )))
            .clicked();
        if report.issue_count > 0 {
            title(ui, "Scan issues");
            for issue in report.issues.iter().take(20) {
                hint(ui, issue);
            }
        }
        if review_personal {
            self.plan_personal(demo);
        }
        if let Some(p) = next {
            self.folder = Some(p);
        }
    }
    fn copies_view(&mut self, ui: &mut Ui, demo: bool) {
        let Some(report) = &self.storage else {
            hint(ui, "Review a folder to find byte-verified copies.");
            return;
        };
        title(ui, &format!("{} verified groups", report.duplicates.len()));
        hint(ui, &format!("Scan root · {}", report.root.display()));
        hint(
            ui,
            "Select copies to move. Keep at least one independent copy per group. Preparing a plan rechecks files.",
        );
        if report.limited {
            hint(ui, &format!("Partial scan · {}", report.limits.join(" · ")));
        }
        if ui
            .add(Button::new(&format!(
                "Review selected ({})",
                self.selected.len()
            )))
            .clicked()
        {
            self.plan_move(demo);
            return;
        }
        let mut shown = 0usize;
        'groups: for g in report.duplicates.iter().take(200) {
            ui.separator();
            title(
                ui,
                &format!(
                    "{} copies · {} each",
                    g.paths.len(),
                    human(g.bytes_per_file)
                ),
            );
            for p in &g.paths {
                if shown >= 300 {
                    break 'groups;
                }
                shown += 1;
                let selected = self.selected.contains(p);
                if choice_row(ui, ("copy", p), p, selected, &human(g.bytes_per_file)) {
                    if selected {
                        self.selected.remove(p);
                    } else if self.selected.len() < 1000 {
                        self.selected.insert(p.clone());
                    }
                }
            }
        }
        if report.duplicates.len() > 200 || shown >= 300 {
            hint(
                ui,
                "Showing up to 200 groups and 300 paths, largest groups first.",
            );
        }
    }
    pub(super) fn images_lost(&mut self) {
        self.preview_ids = None;
        self.preview_dirty = true;
    }
    fn load_preview(&mut self, index: usize, demo: bool) {
        let Some(pair) = self.photos.as_ref().and_then(|r| r.pairs.get(index)) else {
            return;
        };
        let (left, right) = (pair.left.clone(), pair.right.clone());
        self.photo_index = Some(index);
        self.preview = None;
        self.preview_dirty = true;
        if demo {
            self.preview = Some([demo_preview(false), demo_preview(true)]);
        } else {
            self.launch(move || {
                let left = photos::preview(&left).map_err(|e| format!("Left preview: {e:#}"))?;
                let right = photos::preview(&right).map_err(|e| format!("Right preview: {e:#}"))?;
                Ok(ResultData::Preview([left, right]))
            });
        }
    }
    fn photos_view(&mut self, ui: &mut Ui, demo: bool) {
        let Some(r) = &self.photos else {
            hint(
                ui,
                "Enter a folder and review visually similar JPEG and PNG images.",
            );
            return;
        };
        title(
            ui,
            &format!(
                "{} similar {} · {} images",
                r.pairs.len(),
                if r.pairs.len() == 1 { "pair" } else { "pairs" },
                r.scanned
            ),
        );
        hint(
            ui,
            "Similarity is a visual hint. Review the originals before deciding what to keep.",
        );
        hint(
            ui,
            &format!(
                "{} skipped{}",
                r.skipped,
                if r.limited {
                    " · Review limits reached"
                } else {
                    ""
                }
            ),
        );
        if r.pairs.is_empty() {
            return;
        }
        if self.photo_index.is_none() {
            self.load_preview(0, demo);
        }
        if self.preview_dirty {
            if let Some(ids) = self.preview_ids.take() {
                for id in ids {
                    ui.ctx.remove_image(id);
                }
            }
            if let Some(previews) = &self.preview {
                self.preview_ids = Some(std::array::from_fn(|i| {
                    let p = &previews[i];
                    ui.ctx.add_image(p.width, p.height, p.rgba.clone())
                }));
            }
            self.preview_dirty = false;
        }
        let index = self.photo_index.unwrap_or(0);
        let Some(r) = &self.photos else {
            return;
        };
        if let Some(pair) = r.pairs.get(index) {
            ui.separator();
            title(
                ui,
                &format!(
                    "Pair {} of {} · distance {}",
                    index + 1,
                    r.pairs.len(),
                    pair.distance
                ),
            );
            if let (Some(ids), Some(previews)) = (self.preview_ids, self.preview.as_ref()) {
                let progress =
                    crate::motion::reveal(ui, Id::new("files-photo-reveal"), index, 0.28);
                let width = (ui.available_width() - 12.) / 2.;
                let frame = ui.allocate(vec2(ui.available_width(), 170.));
                for i in 0..2 {
                    let card = rect(
                        frame.min.x + i as f32 * (width + 12.),
                        frame.min.y,
                        width,
                        166.,
                    );
                    ui.painter().fill(card, 14., Color::hex(0x101b32));
                    let p = &previews[i];
                    let scale = ((width - 12.) / p.width as f32).min(154. / p.height as f32);
                    let size = vec2(p.width as f32 * scale, p.height as f32 * scale);
                    ui.painter().image(
                        Rect::from_center_size(card.center(), size * (0.97 + 0.03 * progress)),
                        6.,
                        ids[i],
                        rect(0., 0., 1., 1.),
                        WHITE.fade(progress),
                    );
                }
            } else {
                hint(
                    ui,
                    "Preview unavailable or loading. Select the pair to retry.",
                );
            }
            hint(ui, &format!("A · {}", pair.left.display()));
            hint(ui, &format!("B · {}", pair.right.display()));
        }
        let count = r.pairs.len();
        if count > 1 {
            let mut next = None;
            if index > 0 && ui.add(Button::new("Previous pair")).clicked() {
                next = Some(index - 1);
            }
            if index + 1 < count && ui.add(Button::new("Next pair")).clicked() {
                next = Some(index + 1);
            }
            if let Some(n) = next {
                self.load_preview(n, demo);
            }
        }
        if self.preview.is_none() && ui.add(Button::new("Retry preview")).clicked() {
            self.load_preview(index, demo);
        }
    }
    fn trash_view(&mut self, ui: &mut Ui, demo: bool) {
        title(ui, "Managed sessions");
        if self.sessions.is_empty() {
            hint(ui, "Load sessions to see Aurora-managed entries.");
        }
        let mut next = None;
        for session in &self.sessions {
            ui.scope_id(Id::new(session), |ui| {
                if ui.add(Button::new(session)).clicked() {
                    next = Some(session.clone());
                }
            });
        }
        if let Some(s) = next {
            self.load_entries(s, demo);
            return;
        }
        if let Some(s) = &self.session {
            hint(ui, &format!("Session {s}"));
        }
        if self.entries.is_empty() {
            hint(ui, "No entries in the selected session.");
        }
        let mut action = None;
        for item in &self.entries {
            let selected = self.ids.contains(&item.id);
            if choice_row(
                ui,
                ("trash", &item.id),
                &item.original,
                selected,
                &human(item.bytes),
            ) {
                if selected {
                    self.ids.remove(&item.id);
                } else if self.ids.len() < 1000 {
                    self.ids.insert(item.id.clone());
                }
            }
        }
        if !self.ids.is_empty() {
            ui.separator();
            if ui.add(Button::new("Review restore")).clicked() {
                action = Some(false);
            }
            if ui.add(Button::new("Review permanent deletion")).clicked() {
                action = Some(true);
            }
        }
        if let Some(purge) = action {
            self.plan_trash(demo, purge);
        }
    }
    #[cfg(test)]
    pub(super) fn selected_page(&self) -> usize {
        self.page
    }
    #[cfg(test)]
    pub(super) fn demo_state(&self) -> (usize, Option<bool>, usize) {
        (self.ids.len(), self.demo_plan, self.entries.len())
    }
    fn plan_view(&mut self, ui: &mut Ui, demo: bool, busy: bool) {
        let purge = self
            .trash_plan
            .as_ref()
            .map(|(_, p)| *p)
            .or(self.demo_plan)
            .unwrap_or(false);
        let personal = self.personal_plan.is_some() || self.demo_personal;
        let moving = personal || self.move_plan.is_some() || self.demo_move;
        title(
            ui,
            if moving {
                "Review Trash move"
            } else if purge {
                "Review permanent deletion"
            } else {
                "Review restore"
            },
        );
        hint(
            ui,
            if personal {
                "Only the listed personal files will move. They can be restored from the managed Trash session."
            } else if moving {
                "Only the listed copies will move. Trash retains their space until emptied."
            } else if purge {
                "These selected Aurora Trash entries will be permanently deleted. This cannot be undone."
            } else {
                "Selected entries will return to their original paths. Existing files will never be overwritten."
            },
        );
        if demo {
            hint(ui, "Demo mode · No files will be changed.");
        }
        let mut lines = vec![];
        if let Some(p) = &self.personal_plan {
            for item in &p.items {
                lines.push(format!(
                    "Move {} · {}",
                    item.path.display(),
                    human(item.bytes)
                ));
            }
        } else if self.demo_personal {
            if let Some(r) = &self.storage {
                for f in r
                    .old_files
                    .iter()
                    .chain(r.large_files.iter())
                    .filter(|f| self.personal_selected.contains(&f.path))
                {
                    lines.push(format!("Move {} · {}", f.path.display(), human(f.bytes)));
                }
            }
        } else if let Some(p) = &self.move_plan {
            for item in &p.items {
                lines.push(format!(
                    "Move {} · {}\nKeep {}",
                    item.path.display(),
                    human(item.bytes),
                    item.keep.display()
                ));
            }
        } else if let Some((p, _)) = &self.trash_plan {
            for item in &p.items {
                lines.push(format!(
                    "{} · {}",
                    item.original.display(),
                    human(item.bytes)
                ));
            }
        } else if self.demo_move {
            let keep = self
                .storage
                .as_ref()
                .and_then(|r| r.duplicates.first())
                .and_then(|g| g.paths.iter().find(|p| !self.selected.contains(*p)));
            for p in &self.selected {
                lines.push(format!(
                    "Move {}\nKeep {}",
                    p.display(),
                    keep.map(|p| p.display().to_string())
                        .unwrap_or_else(|| "No retained copy".into())
                ));
            }
        } else {
            for item in self.entries.iter().filter(|e| self.ids.contains(&e.id)) {
                lines.push(format!(
                    "{} · {}",
                    item.original.display(),
                    human(item.bytes)
                ));
            }
        }
        let height = (ui.available_height() - if purge { 154. } else { 80. }).max(60.);
        ScrollArea::new()
            .id("plan-items")
            .height(height)
            .show(ui, |ui| {
                for line in &lines {
                    hint(ui, line);
                    ui.separator();
                }
            });
        if purge {
            hint(ui, "Type PURGE to confirm permanent deletion.");
            ui.add(TextEdit::new(&mut self.confirm).hint("PURGE").width(200.));
        }
        let confirm = if moving {
            "Move to Trash"
        } else if purge {
            "Permanently delete"
        } else {
            "Restore selected"
        };
        let mut apply = false;
        ui.horizontal(|ui| {
            if ui.add(Button::new("Cancel")).clicked() {
                self.cancel();
                return;
            }
            ui.add_enabled(!busy && (!purge || self.confirm == "PURGE"), |ui| {
                apply = ui
                    .add(Button::new(confirm).tinted(if purge {
                        Color::hex(0xb22f48)
                    } else {
                        Color::hex(0x1762ba)
                    }))
                    .clicked();
            });
        });
        if apply {
            if demo && moving && !personal {
                // A fixture cannot retain zero copies.
                let valid = self.storage.as_ref().is_some_and(|r| {
                    r.duplicates
                        .iter()
                        .all(|g| g.paths.iter().any(|p| !self.selected.contains(p)))
                });
                if !valid {
                    self.message = Some("Keep at least one copy in each group.".into());
                    self.cancel();
                    return;
                }
            }
            self.execute(demo);
        }
    }
}

fn title(ui: &mut Ui, s: &str) {
    ui.styled_text(
        s,
        TextStyle::new(22.)
            .weight(Weight::Semibold)
            .wrap(ui.available_width()),
        WHITE,
    );
}
fn hint(ui: &mut Ui, s: &str) {
    ui.styled_text(s, TextStyle::new(15.).wrap(ui.available_width()), SOFT);
}

fn choice_row(
    ui: &mut Ui,
    key: impl std::hash::Hash,
    path: &std::path::Path,
    selected: bool,
    size: &str,
) -> bool {
    let r = ui.allocate(vec2(ui.available_width() - 4., 58.));
    let id = ui.make_id(key);
    let response = hit(
        ui,
        id,
        r,
        &format!(
            "{} · {} · {}",
            if selected { "Selected" } else { "Select" },
            path.display(),
            size
        ),
    );
    let selection = crate::motion::value(
        ui,
        id.with("selection"),
        if selected { 1. } else { 0. },
        Tuning::PRESS,
    )
    .clamp(0., 1.);
    let hover = crate::motion::value(
        ui,
        id.with("hover"),
        if response.hovered { 1. } else { 0. },
        Tuning::PRESS,
    );
    if hover > 0.001 {
        ui.painter().fill(r, 14., Color::white(0.065 * hover));
    }
    if selection > 0.001 {
        ui.painter().fill(r, 14., FILE_TINT.fade(0.19 * selection));
    }
    ui.painter().icon(
        r.min + vec2(22., 29.),
        21.,
        Icon::Folder,
        FILE_TINT.fade(1. - selection),
    );
    ui.painter().icon(
        r.min + vec2(22., 29.),
        19. + 3. * selection,
        Icon::Check,
        FILE_TINT.fade(selection),
    );
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    label(
        ui,
        r.min + vec2(43., 7.),
        &name,
        16.,
        Weight::Semibold,
        WHITE,
        r.width() - 140.,
    );
    label(
        ui,
        r.min + vec2(43., 32.),
        &path.display().to_string(),
        13.,
        Weight::Regular,
        SOFT,
        r.width() - 53.,
    );
    label(
        ui,
        vec2(r.max.x - 87., r.min.y + 9.),
        size,
        14.,
        Weight::Medium,
        SOFT,
        84.,
    );
    response.clicked()
}

fn demo_preview(variant: bool) -> photos::Preview {
    let (width, height) = (240u32, 150u32);
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let u = x as f32 / width as f32;
            let v = y as f32 / height as f32;
            let mut rgb = [35. + 55. * v, 80. + 45. * v, 133. + 35. * v];
            let sun = ((u - if variant { 0.72 } else { 0.70 }).powi(2) + (v - 0.27).powi(2)).sqrt();
            if sun < 0.095 {
                rgb = [255., 210., 146.];
            }
            for (layer, color) in [[82., 105., 141.], [49., 78., 108.], [23., 49., 76.]]
                .into_iter()
                .enumerate()
            {
                let l = layer as f32;
                let edge = 0.48
                    + 0.15 * l
                    + 0.09 * (u * (11. + 4. * l) + l * 2.).sin()
                    + 0.035 * (u * 37. + l).sin();
                if v > edge {
                    rgb = color;
                }
            }
            if variant {
                rgb = [rgb[0] * 0.91, rgb[1] * 0.96, rgb[2]];
            }
            rgba.extend(rgb.map(|c| c.clamp(0., 255.) as u8));
            rgba.push(255);
        }
    }
    photos::Preview {
        width,
        height,
        rgba,
    }
}
