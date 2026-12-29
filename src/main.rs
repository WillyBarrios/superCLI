#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod editor;
mod platform;
mod project;
mod terminal;

use std::env;
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;

const APP_ICON_RGBA: &[u8] = include_bytes!("../assets/icon_64.rgba");

fn main() -> eframe::Result<()> {
    let root_dir = env::args()
        .nth(1)
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));

    let icon = Arc::new(egui::IconData {
        rgba: APP_ICON_RGBA.to_vec(),
        width: 64,
        height: 64,
    });

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("superCLI")
            .with_icon(icon)
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([720.0, 480.0])
            .with_maximized(true),
        centered: true,
        ..Default::default()
    };

    eframe::run_native(
        "superCLI",
        native_options,
        Box::new(move |cc| Ok(Box::new(app::SuperCliApp::new(cc, root_dir)))),
    )
}
