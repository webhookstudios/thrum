//! Thrum: multi-track audio recording and editing studio for Windows, Mac, and Linux.

#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod app;
mod check;
mod export_dialog;
mod header;
mod home;
mod inspector;
mod legal;
#[cfg(target_os = "macos")]
mod mac_open;
mod state;
mod timeline;
mod ui_widgets;
#[cfg(target_os = "linux")]
mod wayland_dnd;

use std::path::PathBuf;

use app::ThrumApp;
use thrum_core::settings::{Paths, Settings};

const HELP: &str = "Thrum — record, clean up, and edit sound

Usage: thrum [FILE]

  --self-check [FILE]   verify project saving, DSP, and WAV/FLAC/OGG/MP3 export
  --help                show this help
  --version             show the version

Environment:
  THRUM_PROFILE_DIR     keep settings in this folder";

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

    let mut initial_file: Option<PathBuf> = None;
    for (i, a) in args.iter().enumerate() {
        match a.as_str() {
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(());
            }
            "--version" | "-V" => {
                println!("Thrum {}", thrum_core::VERSION);
                return Ok(());
            }
            "--self-check" => {
                let report = args
                    .get(i + 1)
                    .filter(|f| !f.starts_with("--"))
                    .map(PathBuf::from);
                std::process::exit(check::run(report));
            }
            s if s.starts_with('-') => {}
            s => {
                if initial_file.is_none() {
                    initial_file = Some(PathBuf::from(s));
                }
            }
        }
    }

    let paths = Paths::get();
    let crash_log = paths.config.with_file_name("last-crash.log");
    std::panic::set_hook(Box::new(move |info| {
        let msg = format!("{info}\n");
        eprintln!("thrum panic: {msg}");
        if let Some(parent) = crash_log.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&crash_log, msg);
    }));

    let settings = Settings::load(&paths.config);

    #[allow(unused_mut)]
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Thrum")
        .with_app_id(app::APP_ID)
        .with_inner_size([settings.width.max(780.0), settings.height.max(540.0)])
        .with_min_inner_size([740.0, 500.0])
        .with_drag_and_drop(true);

    #[cfg(not(target_os = "linux"))]
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/thrum-256.png")) {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    let creator: eframe::AppCreator<'_> = Box::new(move |cc| {
        #[cfg(target_os = "macos")]
        {
            let ctx = cc.egui_ctx.clone();
            mac_open::on_open(move || ctx.request_repaint());
        }
        Ok(Box::new(ThrumApp::new(cc, initial_file)))
    });

    run(options, creator)
}

#[cfg(not(target_os = "macos"))]
fn run(options: eframe::NativeOptions, app: eframe::AppCreator<'_>) -> eframe::Result {
    eframe::run_native("Thrum", options, app)
}

#[cfg(target_os = "macos")]
fn run(options: eframe::NativeOptions, app: eframe::AppCreator<'_>) -> eframe::Result {
    let event_loop = winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event().build()?;
    if !mac_open::install() {
        eprintln!("thrum: opening files from the Finder isn't available");
    }
    let mut window = eframe::create_native("Thrum", options, app, &event_loop);
    event_loop.run_app(&mut window)?;
    Ok(())
}
