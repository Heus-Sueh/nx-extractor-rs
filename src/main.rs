#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use nx_extractor_rs::ui::NxApp;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    match nx_extractor_rs::cli::try_run_cli(&args) {
        Ok(true) => return Ok(()),
        Ok(false) => {}
        Err(err) => {
            eprintln!("ERROR: {err}");
            std::process::exit(1);
        }
    }

    let viewport = egui::ViewportBuilder::default()
        .with_title(format!(
            "nx-extractor-rs v{} — NSP / NSZ / XCI / NUP / NX",
            env!("CARGO_PKG_VERSION")
        ))
        .with_inner_size([960.0, 740.0])
        .with_min_inner_size([640.0, 540.0])
        .with_drag_and_drop(true);

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "nx-extractor-rs",
        options,
        Box::new(|cc| Ok(Box::new(NxApp::new(cc)))),
    )
}
