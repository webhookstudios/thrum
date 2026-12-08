//! About, Keyboard Shortcuts, and Legal & Privacy dialogs in the Sedge style.

use egui::{Align, CornerRadius, Layout, Margin, RichText, ScrollArea, Stroke, Ui, Vec2};
use sedge_kit::{self as kit, icons};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dialog {
    About,
    Shortcuts,
    Legal,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum LegalTab {
    #[default]
    Privacy,
    License,
    Credits,
}

pub fn show_dialog(
    ctx: &egui::Context,
    dialog: &mut Option<Dialog>,
    legal_tab: &mut LegalTab,
    icon: Option<&egui::TextureHandle>,
) {
    let Some(active) = *dialog else {
        return;
    };
    let p = kit::palette(ctx);
    let title = match active {
        Dialog::About => "About Thrum",
        Dialog::Shortcuts => "Keyboard shortcuts",
        Dialog::Legal => "Legal & privacy",
    };

    let mut open = true;
    egui::Window::new(title)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .default_width(match active {
            Dialog::About => 380.0,
            Dialog::Shortcuts => 470.0,
            Dialog::Legal => 520.0,
        })
        .frame(
            egui::Frame::window(&ctx.global_style())
                .fill(p.popover_bg)
                .stroke(Stroke::new(1.0, p.line))
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::same(20)),
        )
        .show(ctx, |ui| match active {
            Dialog::About => about_ui(ui, icon),
            Dialog::Shortcuts => shortcuts_ui(ui),
            Dialog::Legal => legal_ui(ui, legal_tab),
        });

    if !open {
        *dialog = None;
    }
}

fn about_ui(ui: &mut Ui, icon: Option<&egui::TextureHandle>) {
    let p = kit::palette(ui.ctx());
    ui.vertical_centered(|ui| {
        if let Some(tex) = icon {
            ui.image(egui::load::SizedTexture::new(tex.id(), Vec2::splat(72.0)));
            ui.add_space(8.0);
        }
        ui.label(kit::display("Thrum", 28.0));
        ui.label(RichText::new(format!("Version {}", thrum_core::VERSION)).color(p.muted));
        ui.add_space(8.0);
        ui.label("Record, clean up, and edit sound in one calm multi-track audio studio on your own computer.");
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.button("Website").clicked() {
                let _ = open::that_detached("https://webhookstudioapps.netlify.app");
            }
            if ui.button("Source & issues").clicked() {
                let _ = open::that_detached("https://github.com/webhookstudios/thrum");
            }
        });
        ui.add_space(8.0);
        ui.label(
            RichText::new("Part of the Sedge family by webhookstudios · MIT License")
                .small()
                .color(p.muted),
        );
    });
}

fn shortcuts_ui(ui: &mut Ui) {
    let p = kit::palette(ui.ctx());
    let sections = [
        (
            "Transport & Tools",
            vec![
                ("Space", "Play or pause"),
                ("R", "Start or stop recording"),
                ("Home", "Return playhead to start"),
                ("Left / Right", "Nudge playhead 1.0s (Shift: 0.1s)"),
                ("L", "Toggle loop playback"),
                ("V", "Select & range tool"),
                ("B / C", "Split / blade tool (click to cut)"),
                ("M", "Drop marker at playhead"),
                ("H", "Hand / pan timeline"),
            ],
        ),
        (
            "Editing & Project",
            vec![
                ("Ctrl+S / Ctrl+Shift+S", "Save / Save As .thrum project"),
                ("Ctrl+O", "Open project or audio file"),
                ("Ctrl+I", "Import audio onto track"),
                ("Ctrl+E", "Export audio mix"),
                ("Ctrl+Z / Ctrl+Shift+Z", "Undo / Redo"),
                ("S", "Split at playhead (or selection edges)"),
                ("Ctrl+X / Ctrl+C / Ctrl+V", "Cut / Copy / Paste selection"),
                ("Ctrl+D / Ctrl+A", "Duplicate clip / Select all"),
                ("Delete / Shift+Delete", "Delete / Ripple delete"),
                ("Ctrl++ / Ctrl+- / Ctrl+0", "Zoom in / out / fit"),
            ],
        ),
    ];

    ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
        for (heading, rows) in sections {
            ui.label(RichText::new(heading).strong().color(p.accent));
            ui.add_space(4.0);
            for (key, desc) in rows {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(key).monospace().strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(desc).color(p.muted));
                    });
                });
            }
            ui.add_space(10.0);
        }
    });
}

fn legal_ui(ui: &mut Ui, tab: &mut LegalTab) {
    let p = kit::palette(ui.ctx());
    ui.horizontal(|ui| {
        for (t, label) in [
            (LegalTab::Privacy, "Privacy"),
            (LegalTab::License, "License"),
            (LegalTab::Credits, "Credits"),
        ] {
            if ui.selectable_label(*tab == t, label).clicked() {
                *tab = t;
            }
        }
    });
    ui.separator();
    ScrollArea::vertical().max_height(320.0).show(ui, |ui| match *tab {
        LegalTab::Privacy => {
            ui.label(RichText::new("Everything stays on your computer").strong());
            ui.add_space(6.0);
            ui.label("Thrum works offline. Recordings, audio files, noise profiles, and exports are never uploaded, tracked, or sent to any server.");
            ui.add_space(8.0);
            ui.label(RichText::new("Settings stored locally").strong());
            ui.label("Window size, your chosen theme, audio device names, and recent file paths are saved in your user configuration folder.");
        }
        LegalTab::License => {
            ui.label(RichText::new("MIT License — Copyright (c) 2026 webhookstudios").strong());
            ui.add_space(6.0);
            ui.label(RichText::new(include_str!("../../LICENSE")).small().color(p.muted));
        }
        LegalTab::Credits => {
            ui.label(RichText::new("Built in Rust with open-source libraries").strong());
            ui.add_space(6.0);
            for (name, desc) in [
                ("egui & eframe", "Cross-platform immediate-mode UI and windowing"),
                ("cpal", "Cross-platform real-time audio playback and microphone capture"),
                ("Symphonia", "Pure-Rust decoding for WAV, MP3, FLAC, OGG, AAC, and M4A"),
                ("RustFFT", "Spectral noise reduction, spectrogram, and frequency analyzer"),
                ("zip", "Self-contained .thrum project archives"),
                ("Young Serif & Public Sans", "SIL Open Font License 1.1 typefaces"),
                ("Phosphor Icons", "Interface icons (MIT)"),
                ("FFmpeg (optional)", "System encoder used when exporting FLAC, OGG, or MP3"),
            ] {
                ui.horizontal(|ui| {
                    ui.label(format!("{}  ", icons::CHECK_CIRCLE));
                    ui.label(RichText::new(name).strong());
                    ui.label(RichText::new(format!("— {desc}")).color(p.muted));
                });
            }
        }
    });
}
