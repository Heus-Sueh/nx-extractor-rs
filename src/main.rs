#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use eframe::egui;
use nx_extractor::ui::NxApp;

const WINDOW_ICON_PNG: &[u8] = include_bytes!("../docs/icon.png");

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    match nx_extractor::cli::try_run_cli(&args) {
        Ok(true) => return Ok(()),
        Ok(false) => {}
        Err(err) => {
            eprintln!("ERROR: {err}");
            std::process::exit(1);
        }
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(format!(
            "NX Extractor v{} — NSP / NSZ / XCI / NUP / NX",
            env!("CARGO_PKG_VERSION")
        ))
        .with_inner_size([960.0, 740.0])
        .with_min_inner_size([640.0, 540.0])
        .with_drag_and_drop(true);

    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "NX Extractor",
        options,
        Box::new(|cc| Ok(Box::new(NxApp::new(cc)))),
    )
}

fn load_window_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(WINDOW_ICON_PNG).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}
