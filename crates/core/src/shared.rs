//! State every tool can see: game data, EVE characters and their synced blueprints and jobs,
//! settings, and the update check. The shell owns it and hands it to the tools each frame.

use super::esi::{self, Account, Job, SyncedCopy, SyncedOriginal};
use super::gamedata::{self, Entry};
use super::recipes::Recipes;
use super::settings::Settings;
use super::theme::*;
use super::updater::{self, UpdateInfo};
use eframe::egui::{self, Align, Layout, RichText, Stroke, Ui};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

/// Something a tool (or a shared widget) asks the shell to do.
pub enum Request {
    /// Go back to the hub.
    Home,
    /// Show a release's notes.
    ReleaseNotes(String, String),
    /// Save everything now (an update is about to install).
    SaveAll,
    /// Switch to another tool, by its ID (e.g. "collection").
    OpenTool(&'static str),
    /// Download and rebuild the game data (File › Download / update game data).
    BuildGameData,
    /// Open the Industry Planner on a new plan for this blueprint.
    StartPlan(u32),
    /// Open the Industry Planner on this saved plan.
    OpenPlan(u64),
}

impl Request {
    /// The tool a hand-off request is for: the shell opens it and passes the request on
    /// ([`crate::tool::Tool::receive`]).
    pub fn target(&self) -> Option<&'static str> {
        match self {
            Request::StartPlan(_) | Request::OpenPlan(_) => Some("industry"),
            _ => None,
        }
    }
}

/// What Blueprint Collection shares with the other tools, so they can use it without depending on
/// that tool. Published by the collection whenever it changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CollectionView {
    /// Blueprints starred as favourites.
    pub favourites: BTreeSet<u32>,
    /// Originals you own (ticked by hand or synced): blueprint type → (ME, TE).
    pub originals: HashMap<u32, (u8, u8)>,
}

/// A saved plan that uses a blueprint, as listed in Blueprint Collection's inspector.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanRef {
    pub id: u64,
    pub name: String,
    /// The blueprint makes the plan's final product (otherwise it makes a built stage).
    pub final_product: bool,
    /// Unix time of the plan's last change.
    pub edited: i64,
}

/// What Industry Planner shares with the other tools: which saved plans use each blueprint.
/// Published by the planner whenever its plans (or the recipes) change.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlansView {
    /// Blueprint type → plans that build with it: final product first, then most recently edited.
    pub by_blueprint: HashMap<u32, Vec<PlanRef>>,
}

#[derive(Default)]
pub struct Updates {
    pub check: Option<updater::Shared>,
    /// The running check was started from the menu, so report "up to date" and errors.
    pub manual: bool,
    pub avail: Option<UpdateInfo>,
    /// "Later" was clicked: hide the banner until the next check.
    pub hidden: bool,
    pub install: Option<updater::Shared>,
    /// The exe renamed itself from this old name at start-up (e.g. "Slipway.exe"): show a one-time
    /// notice on the hub until dismissed.
    pub renamed_from: Option<String>,
}

pub struct Shared {
    pub dir: PathBuf,
    pub ctx: egui::Context,
    /// Game data. Shared behind `Arc` so tools can keep a cheap copy; replace it, don't edit it.
    pub entries: Arc<Vec<Entry>>,
    /// Manufacturing and reaction recipes. Empty until the game data is rebuilt by a version that
    /// saves them (`recipes.json`).
    pub recipes: Arc<Recipes>,
    pub accounts: Arc<Vec<Account>>,
    pub details: Arc<HashMap<u32, Vec<SyncedOriginal>>>,
    /// Favourites and owned originals, from Blueprint Collection.
    pub collection: Arc<CollectionView>,
    /// Which saved plans use each blueprint, from Industry Planner.
    pub plans: Arc<PlansView>,
    /// Blueprint copies from the last sync, by blueprint type.
    pub copies: Arc<HashMap<u32, Vec<SyncedCopy>>>,
    pub jobs: Arc<Vec<Job>>,
    /// Bumped whenever `entries`, `recipes`, `accounts`, `details` or `jobs` change, so tools know to refresh.
    pub rev: u64,
    pub settings: Settings,
    // EVE login + sync
    pub login: Option<esi::Login>,
    pub sync: Option<esi::Sync>,
    pub sync_manual: bool,
    pub sync_status: String,
    /// Longer explanation, shown when hovering the status.
    pub sync_detail: String,
    pub sync_failed: bool,
    /// EVE time of the last successful sync this session, e.g. "21:58".
    pub last_synced: Option<String>,
    pub updates: Updates,
    pub requests: Vec<Request>,
    /// Automated screenshot run (BPO_SCREENSHOT): no network, deterministic animation.
    pub test: bool,
}

impl Shared {
    pub fn new(ctx: egui::Context) -> Self {
        let dir = gamedata::data_dir();
        let entries = gamedata::load_entries(&dir.join("bpos.json")).unwrap_or_default();
        Self {
            entries: Arc::new(entries),
            recipes: Arc::new(Recipes::load(&dir.join("recipes.json")).unwrap_or_default()),
            accounts: Arc::new(esi::load_accounts(&esi::accounts_path(&dir))),
            details: Arc::new(esi::load_details(&esi::details_path(&dir))),
            copies: Arc::new(esi::load_copies(&esi::copies_path(&dir))),
            collection: Arc::new(CollectionView::default()),
            plans: Arc::new(PlansView::default()),
            jobs: Arc::new(esi::load_jobs(&esi::jobs_path(&dir))),
            rev: 1,
            settings: Settings::load(&dir),
            dir,
            ctx,
            login: None,
            sync: None,
            sync_manual: false,
            sync_status: String::new(),
            sync_detail: String::new(),
            sync_failed: false,
            last_synced: None,
            updates: Updates::default(),
            requests: Vec::new(),
            test: std::env::var_os("BPO_SCREENSHOT").is_some(),
        }
    }

    pub fn bump(&mut self) {
        self.rev += 1;
    }

    pub fn start_login(&mut self) {
        if self.login.is_none() {
            self.login = Some(esi::start_login(self.ctx.clone()));
        }
    }

    pub fn start_sync(&mut self, manual: bool) {
        if self.sync.is_some() || self.accounts.is_empty() {
            return;
        }
        self.sync = Some(esi::start_sync(self.accounts.to_vec(), self.ctx.clone()));
        self.sync_manual = manual;
        self.sync_status = "Syncing with EVE…".into();
        self.sync_detail.clear();
        self.sync_failed = false;
    }

    pub fn check_for_updates(&mut self, manual: bool) {
        if self.updates.check.is_some() || self.updates.install.is_some() {
            return;
        }
        self.updates.check = Some(updater::spawn_check(self.ctx.clone()));
        self.updates.manual = manual;
    }

    pub fn open_data_folder(&self) {
        let cmd = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        let _ = std::process::Command::new(cmd).arg(&self.dir).spawn();
    }

    /// The gold-edged strip that offers a new version. Drawn at the top of whatever screen is showing.
    /// One-time notice after the exe renamed itself (`updater::rename_legacy_exe`).
    pub fn rename_notice(&mut self, ui: &mut Ui) {
        let Some(old) = self.updates.renamed_from.clone() else { return };
        egui::Frame::new()
            .fill(CHARCOAL)
            .stroke(Stroke::new(1.0, pale_gold_a(140)))
            .corner_radius(frame_radius(8))
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{old} is now {}", updater::ASSET_NAME)).font(font_bold(13.5)).color(GOLD));
                    ui.label(
                        RichText::new("If you pinned it to the taskbar or made a shortcut, re-pin it or make a new one.")
                            .color(MUTED),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Dismiss").clicked() {
                            self.updates.renamed_from = None;
                        }
                    });
                });
            });
        ui.add_space(6.0);
    }

    pub fn update_banner(&mut self, ui: &mut Ui) {
        let Some(info) = self.updates.avail.clone() else { return };
        if self.updates.hidden && self.updates.install.is_none() {
            return;
        }
        egui::Frame::new()
            .fill(CHARCOAL)
            .stroke(Stroke::new(1.0, pale_gold_a(140)))
            .corner_radius(frame_radius(8))
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    if let Some(st) = &self.updates.install {
                        let (done, total) = st.lock().map(|g| (g.downloaded, g.total)).unwrap_or_default();
                        ui.spinner();
                        ui.label(RichText::new(format!("Downloading version {}…", info.version)).color(GOLD_PALE));
                        let frac = if total > 0 { done as f32 / total as f32 } else { 0.0 };
                        ui.add(egui::ProgressBar::new(frac).fill(GOLD).desired_width(220.0).desired_height(6.0));
                        ui.label(
                            RichText::new(format!("{:.1} / {:.1} MB", done as f64 / 1e6, total as f64 / 1e6))
                                .color(MUTED),
                        );
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                    } else {
                        ui.label(RichText::new(format!("Version {} is available", info.version)).font(font_bold(13.5)).color(GOLD));
                        ui.label(RichText::new(format!("(you have {})", gamedata::VERSION)).color(MUTED));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Later").clicked() {
                                self.updates.hidden = true;
                            }
                            if ui.button("What's new").clicked() {
                                self.requests.push(Request::ReleaseNotes(info.version.clone(), info.notes.clone()));
                            }
                            let btn = egui::Button::new(RichText::new("Update and restart").color(GROUND).font(font_bold(13.5)))
                                .fill(GOLD);
                            if ui.add(btn).clicked() {
                                self.requests.push(Request::SaveAll);
                                self.updates.install = Some(updater::spawn_install(info.clone(), self.ctx.clone()));
                            }
                        });
                    }
                });
            });
        ui.add_space(6.0);
    }
}
