//! The tools Slipway's hub opens. Each one is self-contained and plugs into the shell through
//! [`Tool`]; the shell owns everything they share ([`Shared`]).

pub mod collection;

use crate::core::esi::SyncResult;
use crate::core::settings::Settings;
use crate::core::shared::Shared;
use eframe::egui::{self, Ui};

/// What a tool's hub tile shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    /// Progress dial: (outer ring, inner ring), each 0..=1. The centre shows the outer ring as a %.
    pub dial: Option<(f32, f32)>,
    /// Stat lines beside the dial, each made of styled pieces.
    pub lines: Vec<Vec<(String, Tone)>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tone {
    Muted,
    Bold,
    Gold,
    Pale,
}

pub trait Tool {
    /// Stable ID, saved as `last_tool` in settings.json.
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    /// One line for the hub tile.
    fn tagline(&self) -> &'static str;
    /// Runs every frame, whether or not the tool is showing: pick up shared changes, autosave.
    fn tick(&mut self, sh: &mut Shared);
    /// Draws the tool: its side panels and central panel.
    fn ui(&mut self, ui: &mut Ui, sh: &mut Shared);
    /// The tool's own menu, shown after File, Characters and Help while it's open.
    fn menu(&mut self, ui: &mut Ui, sh: &mut Shared);
    /// Stats for the hub tile.
    fn summary(&self, sh: &Shared) -> Summary;
    /// Apply a finished EVE sync. Returns a short description of what changed, for the status line.
    fn apply_sync(&mut self, _r: &SyncResult) -> Option<String> {
        None
    }
    /// One of the tool's own dialogs is open (so the shell holds back its shortcuts).
    fn modal_open(&self) -> bool {
        false
    }
    /// Write the tool's keys into settings. Called when [`Tool::settings_changed`] says so.
    fn store_settings(&self, _s: &mut Settings) {}
    /// True once after the tool changed something it keeps in settings.json.
    fn settings_changed(&mut self) -> bool {
        false
    }
    /// Save the tool's data now (closing, or about to update).
    fn save(&mut self) {}
    /// Something to draw over everything (the tool's dialogs). Only called while it's showing.
    fn dialogs(&mut self, _ctx: &egui::Context, _sh: &mut Shared) {}
}

/// Tools that aren't built yet, shown on the hub as "Coming soon".
pub struct Planned {
    pub name: &'static str,
    pub tagline: &'static str,
    pub blurb: [&'static str; 2],
    pub icon: Icon,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Icon {
    Blueprint,
    Industry,
    Planet,
    Mining,
}

pub const PLANNED: [Planned; 3] = [
    Planned {
        name: "Industry Planner",
        tagline: "Full build chains for anything you can make",
        blurb: ["Click a ship, see every input down to minerals.", "Costs, materials and job planning."],
        icon: Icon::Industry,
    },
    Planned {
        name: "Planetary Interaction",
        tagline: "Colonies, extractors and production",
        blurb: ["Your PI setups across characters.", "Extractor timers and output at a glance."],
        icon: Icon::Planet,
    },
    Planned {
        name: "Fleet Planner",
        tagline: "Mining fleet output from fits, skills and pilots",
        blurb: ["Pick your pilots and their fits.", "See yield per hour, per ship and fleet-wide."],
        icon: Icon::Mining,
    },
];
