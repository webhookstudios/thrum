//! Unified Sedge header bar: file/undo tools, session title, transport + LCD timecode capsule,
//! compact meters, view/inspector toggles, Export, and Main Menu.

use egui::{Align, Color32, CornerRadius, Layout, Margin, RichText, Sense, Stroke, Ui, Vec2};
use sedge_kit::{self as kit, icons};
use thrum_audio::engine::AudioEngine;
use thrum_core::model::format_time;

use crate::legal::Dialog;
use crate::state::{Action, GenerateKind, Screen, Studio, ViewMode};
use crate::ui_widgets::{cmd_key, draw_compact_meters, header_toggle_icon};

pub fn show_header(ui: &mut Ui, studio: &mut Studio) {
    let p = kit::palette(ui.ctx());
    let in_editor = studio.screen == Screen::Editor;

    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;

        if in_editor {
            if kit::icon_button(ui, icons::HOUSE, "Start screen").clicked() {
                studio.actions.push(Action::GoHome);
            }
        } else if let Some(tex) = &studio.icon {
            ui.image(egui::load::SizedTexture::new(tex.id(), Vec2::splat(24.0)));
            ui.add_space(4.0);
            ui.label(kit::display("Thrum", 17.5));
            ui.add_space(6.0);
        }

        if kit::icon_button(
            ui,
            icons::FOLDER_OPEN,
            &format!("Open project or audio ({})", cmd_key("O")),
        )
        .clicked()
        {
            studio.actions.push(Action::OpenDialog);
        }

        if in_editor {
            if kit::icon_button(
                ui,
                icons::PLUS,
                &format!("Import audio file onto track ({})", cmd_key("I")),
            )
            .clicked()
            {
                studio.actions.push(Action::ImportAudioDialog);
            }
            if kit::icon_button(
                ui,
                icons::FLOPPY_DISK,
                &format!("Save project ({})", cmd_key("S")),
            )
            .clicked()
            {
                studio.actions.push(Action::Save);
            }

            ui.separator();

            let undo_tip = studio
                .history
                .undo_label()
                .map(|l| format!("Undo {l} ({})", cmd_key("Z")))
                .unwrap_or_else(|| "Undo".into());
            if kit::icon_button_sized(
                ui,
                icons::ARROW_COUNTER_CLOCKWISE,
                &undo_tip,
                18.0,
                studio.history.can_undo(),
                Some("make an edit first"),
            )
            .clicked()
            {
                studio.actions.push(Action::Undo);
            }

            let redo_tip = studio
                .history
                .redo_label()
                .map(|l| format!("Redo {l} ({})", cmd_key("Shift+Z")))
                .unwrap_or_else(|| "Redo".into());
            if kit::icon_button_sized(
                ui,
                icons::ARROW_CLOCKWISE,
                &redo_tip,
                18.0,
                studio.history.can_redo(),
                Some("undo something first"),
            )
            .clicked()
            {
                studio.actions.push(Action::Redo);
            }

            ui.separator();

            // Click-to-rename session title (single-color Young Serif typography by default)
            if studio.renaming_title {
                let te = ui.add(
                    egui::TextEdit::singleline(&mut studio.project.title)
                        .desired_width(148.0)
                        .hint_text("Untitled session"),
                );
                if te.changed() {
                    studio.dirty = true;
                }
                if te.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    if studio.project.title.trim().is_empty() {
                        studio.project.title = "Untitled session".into();
                    }
                    studio.renaming_title = false;
                }
            } else {
                let title = if studio.dirty {
                    format!("{} •", studio.project.title)
                } else {
                    studio.project.title.clone()
                };
                let resp = ui
                    .add(
                        egui::Label::new(kit::display(title, 15.5))
                            .truncate()
                            .sense(Sense::click()),
                    )
                    .on_hover_text("Click to rename session");
                if resp.clicked() {
                    studio.renaming_title = true;
                }
            }

            ui.separator();

            // Transport controls
            if kit::icon_button(ui, icons::SKIP_BACK, "Return to start (Home)").clicked() {
                studio.actions.push(Action::Rewind);
            }

            let play_icon = if studio.snap.playing {
                icons::PAUSE
            } else {
                icons::PLAY
            };
            let play_tip = if studio.snap.playing {
                "Pause (Space)"
            } else {
                "Play (Space)"
            };
            if kit::accent_button(ui, play_icon, play_tip, 32.0).clicked() {
                studio.actions.push(Action::TogglePlay);
            }

            if kit::icon_button(ui, icons::STOP, "Stop and return to start").clicked() {
                studio.actions.push(Action::Stop);
            }

            // Record button
            let rec_active = studio.snap.recording;
            let has_in = studio.engine.has_input();
            let rec_tip = if rec_active {
                "Stop recording (R)"
            } else if has_in {
                "Record onto armed track (R)"
            } else {
                "Record — connect a microphone input device first"
            };
            let (rec_rect, rec_resp) = ui.allocate_exact_size(
                Vec2::splat(30.0),
                if has_in || rec_active {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            if ui.is_rect_visible(rec_rect) {
                let red = Color32::from_rgb(0xD9, 0x45, 0x45);
                if rec_active {
                    ui.painter().circle_filled(rec_rect.center(), 14.0, red);
                } else if rec_resp.hovered() && has_in {
                    ui.painter().circle_filled(rec_rect.center(), 14.0, p.hover);
                }
                let dot_col = if !has_in && !rec_active {
                    p.muted
                } else if rec_active {
                    Color32::WHITE
                } else {
                    red
                };
                ui.painter().circle_filled(rec_rect.center(), 6.0, dot_col);
            }
            if rec_resp.on_hover_text(rec_tip).clicked() {
                studio.actions.push(Action::ToggleRecord);
            }

            if header_toggle_icon(
                ui,
                icons::REPEAT,
                studio.project.loop_enabled,
                if studio.project.loop_enabled {
                    "Loop playback: On (L)"
                } else {
                    "Loop playback: Off (L)"
                },
            )
            .clicked()
            {
                studio.actions.push(Action::ToggleLoop);
            }

            if header_toggle_icon(
                ui,
                icons::HEADPHONES,
                studio.settings.overdub_monitor,
                if studio.settings.overdub_monitor {
                    "Play existing tracks while recording: On"
                } else {
                    "Play existing tracks while recording: Off"
                },
            )
            .clicked()
            {
                studio.settings.overdub_monitor = !studio.settings.overdub_monitor;
                studio.settings.save(&studio.paths.config);
            }

            // Unmistakable labeled Split action pill
            let has_clip = studio.active_target_clip_id().is_some();
            let has_sel = studio.selection.is_some_and(|s| s.is_active());
            let split_tip = if !has_clip {
                "Split — load or record audio first"
            } else if has_sel {
                "Split out selected range into its own clip (S)"
            } else {
                "Split clip at playhead (S)"
            };
            let split_fg = if has_clip { p.fg } else { p.muted };
            let split_fill = kit::mix(p.header_bg, p.fg, if p.dark { 0.08 } else { 0.05 });
            let split_btn = egui::Button::new(
                RichText::new(format!("{} Split", icons::SCISSORS))
                    .size(12.5)
                    .strong()
                    .color(split_fg),
            )
            .fill(split_fill)
            .stroke(Stroke::new(1.0, p.line))
            .corner_radius(CornerRadius::same(8))
            .min_size(Vec2::new(64.0, 28.0));
            if ui
                .add_enabled(has_clip, split_btn)
                .on_hover_text(split_tip)
                .on_disabled_hover_text(split_tip)
                .clicked()
            {
                if has_sel {
                    studio.actions.push(Action::SplitSelection);
                } else {
                    studio.actions.push(Action::SplitAtPlayhead);
                }
            }

            // LCD Timecode Capsule
            egui::Frame::new()
                .fill(p.view_bg)
                .corner_radius(CornerRadius::same(10))
                .stroke(Stroke::new(1.0, p.line))
                .inner_margin(Margin::symmetric(9, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(
                            RichText::new(format_time(studio.snap.playhead_secs))
                                .monospace()
                                .strong()
                                .size(13.5),
                        );
                        if let Some(sel) = studio.selection.filter(|s| s.is_active()) {
                            ui.label(
                                RichText::new(format!("· {:.2}s", sel.len_secs()))
                                    .monospace()
                                    .size(12.0)
                                    .color(p.accent),
                            )
                            .on_hover_text("Selected range duration");
                        }
                        ui.label(
                            RichText::new(format!("{}k", studio.project.sample_rate / 1000))
                                .monospace()
                                .size(11.5)
                                .color(p.muted),
                        )
                        .on_hover_text("Session sample rate");
                    });
                });

            draw_compact_meters(ui, studio.snap.master_peaks, studio.snap.mic_peak);

            let dev_btn = kit::icon_button(ui, icons::SPEAKER_HIGH, "Audio output & microphone devices");
            show_device_menu(&dev_btn, studio);
        }

        // Right-aligned controls
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let menu = kit::icon_button(ui, icons::LIST, "Main menu");
            show_main_menu(&menu, studio);

            if in_editor {
                if kit::suggested_button(ui, "Export…").clicked() {
                    studio.actions.push(Action::OpenExport);
                }

                ui.add_space(2.0);
                if header_toggle_icon(
                    ui,
                    icons::SLIDERS_HORIZONTAL,
                    studio.show_inspector,
                    if studio.show_inspector {
                        "Hide Effects & Spectrum inspector"
                    } else {
                        "Show Effects & Spectrum inspector"
                    },
                )
                .clicked()
                {
                    studio.show_inspector = !studio.show_inspector;
                }

                let is_spec = studio.view_mode == ViewMode::Spectrogram;
                if header_toggle_icon(
                    ui,
                    if is_spec {
                        icons::WAVEFORM
                    } else {
                        icons::CHART_BAR
                    },
                    is_spec,
                    if is_spec {
                        "Switch to waveform view"
                    } else {
                        "Switch to spectrogram view"
                    },
                )
                .clicked()
                {
                    studio.view_mode = if is_spec {
                        ViewMode::Waveform
                    } else {
                        ViewMode::Spectrogram
                    };
                }

                if header_toggle_icon(
                    ui,
                    icons::MAGNET_STRAIGHT,
                    studio.project.snap_enabled,
                    if studio.project.snap_enabled {
                        "Snap to markers & clips: On"
                    } else {
                        "Snap to markers & clips: Off"
                    },
                )
                .clicked()
                {
                    studio.project.snap_enabled = !studio.project.snap_enabled;
                }
            }
        });
    });
}

fn show_device_menu(button: &egui::Response, studio: &mut Studio) {
    let p = kit::palette(&button.ctx);
    egui::Popup::menu(button).show(|ui| {
        ui.set_width(280.0);
        ui.label(RichText::new("Output device").small().color(p.muted));
        let cur_out = studio
            .snap
            .output_device_name
            .as_deref()
            .unwrap_or("System default");
        if ui
            .selectable_label(studio.settings.output_device.is_none(), "System default")
            .clicked()
        {
            studio.actions.push(Action::SwitchOutputDevice(None));
            ui.close();
        }
        for name in AudioEngine::list_output_devices() {
            let sel = studio.settings.output_device.as_deref() == Some(name.as_str())
                || cur_out == name;
            if ui.selectable_label(sel, &name).clicked() {
                studio.actions.push(Action::SwitchOutputDevice(Some(name)));
                ui.close();
            }
        }
        ui.separator();
        ui.label(RichText::new("Microphone input").small().color(p.muted));
        let cur_in = studio
            .snap
            .input_device_name
            .as_deref()
            .unwrap_or("System default");
        if ui
            .selectable_label(studio.settings.input_device.is_none(), "System default")
            .clicked()
        {
            studio.actions.push(Action::SwitchInputDevice(None));
            ui.close();
        }
        for name in AudioEngine::list_input_devices() {
            let sel = studio.settings.input_device.as_deref() == Some(name.as_str())
                || cur_in == name;
            if ui.selectable_label(sel, &name).clicked() {
                studio.actions.push(Action::SwitchInputDevice(Some(name)));
                ui.close();
            }
        }
        if let Some(err) = &studio.snap.output_error {
            ui.separator();
            ui.label(
                RichText::new(err)
                    .small()
                    .color(Color32::from_rgb(0xD9, 0x45, 0x45)),
            );
        }
    });
}

fn show_main_menu(button: &egui::Response, studio: &mut Studio) {
    let in_editor = studio.screen == Screen::Editor;
    egui::Popup::menu(button).show(|ui| {
        if kit::theme_picker(
            ui,
            &mut studio.settings.theme,
            &mut studio.settings.scheme,
            &mut studio.settings.accent,
        )
        .changed
        {
            studio.settings.save(&studio.paths.config);
        }

        ui.separator();
        if in_editor {
            if ui
                .button(format!("{}  Save as…", icons::FLOPPY_DISK_BACK))
                .clicked()
            {
                studio.actions.push(Action::SaveAs);
                ui.close();
            }
            if ui
                .button(format!("{}  Import audio…", icons::MUSIC_NOTES_PLUS))
                .clicked()
            {
                studio.actions.push(Action::ImportAudioDialog);
                ui.close();
            }
            if ui
                .button(format!("{}  Export audio…", icons::EXPORT))
                .clicked()
            {
                studio.actions.push(Action::OpenExport);
                ui.close();
            }
            ui.menu_button(format!("{}  Generate", icons::WAVE_SINE), |ui| {
                if ui.button("Tone (440 Hz)").clicked() {
                    studio.actions.push(Action::GenerateAudio(GenerateKind::Tone));
                    ui.close();
                }
                if ui.button("Pink noise").clicked() {
                    studio.actions.push(Action::GenerateAudio(GenerateKind::Noise));
                    ui.close();
                }
                if ui.button("Silence").clicked() {
                    studio.actions.push(Action::GenerateAudio(GenerateKind::Silence));
                    ui.close();
                }
                if ui.button("Click track").clicked() {
                    studio.actions.push(Action::GenerateAudio(GenerateKind::Click));
                    ui.close();
                }
            });
            ui.separator();
        }

        if ui
            .button(format!("{}  Keyboard shortcuts", icons::KEYBOARD))
            .clicked()
        {
            studio.dialog = Some(Dialog::Shortcuts);
            ui.close();
        }
        if ui
            .button(format!("{}  Legal & privacy", icons::SHIELD_CHECK))
            .clicked()
        {
            studio.dialog = Some(Dialog::Legal);
            ui.close();
        }
        if ui
            .button(format!("{}  About Thrum", icons::INFO))
            .clicked()
        {
            studio.dialog = Some(Dialog::About);
            ui.close();
        }
        #[cfg(not(target_os = "macos"))]
        {
            ui.separator();
            if ui.button(format!("{}  Quit", icons::SIGN_OUT)).clicked() {
                studio.actions.push(Action::Quit);
            }
        }
    });
}
