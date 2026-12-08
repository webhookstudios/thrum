//! Sedge Start Screen: Quick record/open actions, starter template cards with icon tiles,
//! and clean full-row recent sessions.

use egui::{Align, CornerRadius, FontId, Layout, Margin, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, Ui, Vec2};
use sedge_kit::{self as kit, icons};
use thrum_core::templates::TEMPLATES;

use crate::state::{Action, Screen, Studio};

pub fn show_home(ui: &mut Ui, studio: &mut Studio) {
    let ctx = ui.ctx().clone();
    let p = kit::palette(&ctx);

    ScrollArea::vertical().show(ui, |ui| {
        ui.add_space(32.0);
        let avail = ui.available_width();
        let col_w = avail.clamp(520.0, 980.0);
        let pad = ((avail - col_w) * 0.5).max(20.0);

        ui.horizontal(|ui| {
            ui.add_space(pad);
            ui.vertical(|ui| {
                ui.set_width(col_w);

                // Hero row
                ui.horizontal(|ui| {
                    if let Some(icon) = &studio.icon {
                        ui.image(egui::load::SizedTexture::new(icon.id(), Vec2::splat(54.0)));
                        ui.add_space(12.0);
                    }
                    ui.vertical(|ui| {
                        ui.label(kit::display("Thrum", 34.0));
                        ui.label(
                            RichText::new("Record, clean up, and edit sound on your own computer.")
                                .color(p.muted),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if kit::suggested_button(ui, &format!("{}  Record now", icons::MICROPHONE))
                            .clicked()
                        {
                            studio.actions.push(Action::NewAndRecord);
                        }
                        if ui
                            .button(format!("{}  Open file…", icons::FOLDER_OPEN))
                            .clicked()
                        {
                            studio.actions.push(Action::OpenDialog);
                        }
                        if !studio.project.tracks.is_empty()
                            && studio.project.tracks.iter().any(|t| !t.clips.is_empty())
                            && ui.button("Back to studio").clicked()
                        {
                            studio.screen = Screen::Editor;
                        }
                    });
                });

                ui.add_space(28.0);

                // Templates
                ui.label(kit::display("Start a session", 22.0));
                ui.add_space(10.0);
                let cols = if col_w >= 760.0 { 2 } else { 1 };
                let card_w = (col_w - (cols as f32 - 1.0) * 12.0) / cols as f32;

                egui::Grid::new("home-templates")
                    .spacing(Vec2::splat(12.0))
                    .show(ui, |ui| {
                        for (i, tmpl) in TEMPLATES.iter().enumerate() {
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::new(card_w, 86.0), Sense::click());
                            let fill = if resp.hovered() { p.hover } else { p.card_bg };
                            let stroke_col = if resp.hovered() { p.accent } else { p.line };
                            ui.painter().rect_filled(rect, CornerRadius::same(12), fill);
                            ui.painter().rect_stroke(
                                rect,
                                CornerRadius::same(12),
                                Stroke::new(1.0, stroke_col),
                                egui::StrokeKind::Inside,
                            );

                            let tile_r = Rect::from_min_size(
                                Pos2::new(rect.left() + 16.0, rect.center().y - 21.0),
                                Vec2::splat(42.0),
                            );
                            ui.painter().rect_filled(
                                tile_r,
                                CornerRadius::same(10),
                                kit::mix(p.card_bg, p.accent_bg, if p.dark { 0.24 } else { 0.14 }),
                            );

                            let icon = match tmpl.id {
                                "voice" => icons::MICROPHONE_STAGE,
                                "interview" => icons::USERS,
                                "demo" => icons::WAVEFORM,
                                _ => icons::SLIDERS_HORIZONTAL,
                            };
                            ui.painter().text(
                                tile_r.center(),
                                egui::Align2::CENTER_CENTER,
                                icon,
                                FontId::proportional(20.0),
                                p.accent,
                            );

                            ui.painter().text(
                                Pos2::new(tile_r.right() + 14.0, rect.top() + 30.0),
                                egui::Align2::LEFT_CENTER,
                                tmpl.name,
                                FontId::proportional(15.5),
                                p.fg,
                            );
                            ui.painter().text(
                                Pos2::new(tile_r.right() + 14.0, rect.top() + 55.0),
                                egui::Align2::LEFT_CENTER,
                                tmpl.subtitle,
                                FontId::proportional(12.5),
                                p.muted,
                            );

                            if resp.clicked() {
                                studio.actions.push(Action::NewTemplate(tmpl.id));
                            }
                            if i % cols == cols - 1 {
                                ui.end_row();
                            }
                        }
                    });

                ui.add_space(26.0);

                // Recent files
                ui.label(kit::display("Recent files", 22.0));
                ui.add_space(10.0);
                if studio.settings.recent_files.is_empty() {
                    kit::card(ui).inner_margin(Margin::same(18)).show(ui, |ui| {
                        ui.label(
                            RichText::new("No recent sessions yet. Drop any WAV, MP3, FLAC, OGG, M4A, or .thrum file anywhere to open it.")
                                .color(p.muted),
                        );
                    });
                } else {
                    let recents = studio.settings.recent_files.clone();
                    kit::card(ui).inner_margin(Margin::same(6)).show(ui, |ui| {
                        for path in recents {
                            let name = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("File");
                            let dir = path
                                .parent()
                                .map(|d| d.display().to_string())
                                .unwrap_or_default();
                            let row_w = ui.available_width();
                            let (r, resp) =
                                ui.allocate_exact_size(Vec2::new(row_w, 34.0), Sense::click());
                            if resp.hovered() {
                                ui.painter().rect_filled(r, CornerRadius::same(8), p.hover);
                            }
                            ui.painter().text(
                                Pos2::new(r.left() + 12.0, r.center().y),
                                egui::Align2::LEFT_CENTER,
                                icons::MUSIC_NOTES,
                                FontId::proportional(15.0),
                                p.accent,
                            );
                            ui.painter().text(
                                Pos2::new(r.left() + 36.0, r.center().y),
                                egui::Align2::LEFT_CENTER,
                                name,
                                FontId::proportional(13.5),
                                p.fg,
                            );
                            ui.painter().text(
                                Pos2::new(r.right() - 12.0, r.center().y),
                                egui::Align2::RIGHT_CENTER,
                                dir,
                                FontId::proportional(11.5),
                                p.muted,
                            );
                            if resp.clicked() {
                                studio.actions.push(Action::OpenPath(path));
                            }
                        }
                    });
                }

                ui.add_space(28.0);
            });
        });
    });
}
