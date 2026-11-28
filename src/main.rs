// No console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod core;
mod shell;
mod tools;

use crate::core::{gamedata as data, instance, theme, updater};
use eframe::egui;
use std::sync::Arc;

fn window_icon() -> egui::IconData {
    match image::load_from_memory(include_bytes!("../assets/icon.png")) {
        Ok(img) => {
            let img = img.to_rgba8();
            egui::IconData { width: img.width(), height: img.height(), rgba: img.into_raw() }
        }
        Err(_) => egui::IconData::default(),
    }
}

fn main() -> eframe::Result {
    // One copy at a time: launching again brings the open window to the front instead.
    // Automated screenshot runs skip this so they work while the app is open.
    let primary = if std::env::var_os("BPO_SCREENSHOT").is_some() {
        None
    } else {
        match instance::claim() {
            instance::Claim::Primary(p) => Some(p),
            instance::Claim::HandedOff => return Ok(()),
            instance::Claim::Unavailable => None,
        }
    };
    // Only after the check above: a second copy mustn't delete an update the open one is downloading.
    updater::clean_up_old(); // remove the copy left behind by the last in-app update
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("{} - {} v{}", data::APP_NAME, data::APP_TAGLINE, data::VERSION))
            .with_inner_size([1500.0, 900.0])
            .with_min_inner_size([760.0, 520.0])
            .with_icon(Arc::new(window_icon())),
        ..Default::default()
    };
    eframe::run_native(
        data::APP_NAME,
        options,
        Box::new(|cc| {
            theme::install(&cc.egui_ctx);
            if let Some(p) = primary {
                p.listen(cc);
            }
            Ok(Box::new(shell::SlipwayApp::new(cc.egui_ctx.clone())))
        }),
    )
}
