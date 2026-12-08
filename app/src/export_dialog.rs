//! Export modal for WAV (16/24/32f), FLAC, OGG, and MP3 mixdowns.

use egui::{Align, CornerRadius, Layout, Margin, RichText, Stroke, Vec2};
use sedge_kit::{self as kit};
use thrum_audio::export::{ExportFormat, ExportRange, ffmpeg_available};

use crate::state::{Action, Studio};

pub fn show_export_dialog(ctx: &egui::Context, studio: &mut Studio) {
    if !studio.export_open {
        return;
    }
    let p = kit::palette(ctx);
    let mut open = true;
    let has_sel = studio.selection.is_some_and(|s| s.is_active());
    let has_ffmpeg = ffmpeg_available();

    egui::Window::new("Export audio")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .default_width(440.0)
        .frame(
            egui::Frame::window(&ctx.global_style())
                .fill(p.popover_bg)
                .stroke(Stroke::new(1.0, p.line))
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::same(20)),
        )
        .show(ctx, |ui| {
            ui.label(RichText::new("Format").small().color(p.muted));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for fmt in ExportFormat::ALL {
                    let selected = studio.export_opts.format == fmt;
                    if ui.selectable_label(selected, fmt.label()).clicked() {
                        studio.export_opts.format = fmt;
                    }
                }
            });

            if studio.export_opts.format.needs_ffmpeg() && !has_ffmpeg {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("FFmpeg was not found on this system. Choose WAV, or install FFmpeg to enable FLAC, OGG, and MP3 export.")
                        .small()
                        .color(p.accent),
                );
            }

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label("Range:");
                ui.selectable_value(
                    &mut studio.export_opts.range,
                    ExportRange::WholeProject,
                    "Whole project",
                );
                ui.add_enabled_ui(has_sel, |ui| {
                    ui.selectable_value(
                        &mut studio.export_opts.range,
                        ExportRange::Selection,
                        "Selection",
                    )
                    .on_disabled_hover_text("Drag a time selection on the timeline first");
                });
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Sample rate:");
                for sr in [44_100u32, 48_000] {
                    ui.selectable_value(
                        &mut studio.export_opts.sample_rate,
                        sr,
                        format!("{:.1} kHz", sr as f32 / 1000.0),
                    );
                }
                ui.separator();
                ui.checkbox(&mut studio.export_opts.mono, "Mono mixdown");
            });

            ui.add_space(6.0);
            let mut norm_on = studio.export_opts.normalize_db.is_some();
            if ui.checkbox(&mut norm_on, "Normalize peak to -1.0 dBFS").changed() {
                studio.export_opts.normalize_db = if norm_on { Some(-1.0) } else { None };
            }

            ui.add_space(10.0);
            ui.label(RichText::new("Metadata (optional)").small().color(p.muted));
            ui.add_space(4.0);
            egui::Grid::new("export-meta").num_columns(2).spacing(Vec2::new(8.0, 6.0)).show(ui, |ui| {
                ui.label("Title");
                ui.add(egui::TextEdit::singleline(&mut studio.export_opts.title).desired_width(280.0));
                ui.end_row();
                ui.label("Artist");
                ui.add(egui::TextEdit::singleline(&mut studio.export_opts.artist).desired_width(280.0));
                ui.end_row();
                ui.label("Album");
                ui.add(egui::TextEdit::singleline(&mut studio.export_opts.album).desired_width(280.0));
                ui.end_row();
            });

            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let can_export = !studio.export_opts.format.needs_ffmpeg() || has_ffmpeg;
                    ui.add_enabled_ui(can_export, |ui| {
                        if kit::suggested_button(ui, "Export…")
                            .on_disabled_hover_text("Install FFmpeg or switch format to WAV")
                            .clicked()
                        {
                            studio.actions.push(Action::RunExport);
                        }
                    });
                    if ui.button("Cancel").clicked() {
                        studio.export_open = false;
                    }
                });
            });
        });

    if !open {
        studio.export_open = false;
    }
}
