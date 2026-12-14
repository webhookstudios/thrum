//! Unified Sedge header bar: file/undo tools, session title, transport + LCD timecode capsule,
//! compact meters, view/inspector toggles, Export, and Main Menu.

use std::time::{Duration, Instant};

use egui::{
    Align, Color32, CornerRadius, Layout, Margin, Pos2, Rect, RichText, ScrollArea, Sense, Stroke,
    Ui, Vec2,
};
use sedge_kit::{self as kit, icons};
use thrum_audio::engine::AudioEngine;
use thrum_core::model::{format_time, linear_to_db};

use crate::legal::Dialog;
use crate::state::{Action, GenerateKind, Screen, Studio, ViewMode};
use crate::ui_widgets::{cmd_key, draw_compact_meters, header_toggle_icon};

pub const COMPACT_HEADER_BREAKPOINT: f32 = 1260.0;

pub fn header_height(in_editor: bool, window_width: f32) -> f32 {
    if !in_editor {
        48.0
    } else if window_width < COMPACT_HEADER_BREAKPOINT {
        94.0
    } else {
        52.0
    }
}

fn header_sides(
    ui: &mut Ui,
    studio: &mut Studio,
    height: f32,
    spacing: f32,
    truncate_left: bool,
    add_left: impl FnOnce(&mut Ui, &mut Studio),
    add_right: impl FnOnce(&mut Ui, &mut Studio),
) {
    let mut top_rect = ui.available_rect_before_wrap();
    top_rect.max.y = top_rect.min.y + height;

    let mut right_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(top_rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    right_ui.spacing_mut().item_spacing.x = 4.0;
    add_right(&mut right_ui, studio);
    let right_rect = right_ui.min_rect();

    let available_width = (top_rect.width() - right_rect.width() - spacing).max(0.0);
    let left_rect_constraint = top_rect.with_max_x(top_rect.min.x + available_width);
    let mut left_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(left_rect_constraint)
            .layout(Layout::left_to_right(Align::Center)),
    );
    left_ui.spacing_mut().item_spacing.x = 4.0;
    if truncate_left {
        left_ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
    }
    let mut clip = left_ui.clip_rect();
    clip.max.x = clip.max.x.min(left_rect_constraint.max.x);
    left_ui.set_clip_rect(clip);
    add_left(&mut left_ui, studio);
    let left_rect = left_ui.min_rect();

    ui.advance_cursor_after_rect(left_rect | right_rect);
}

pub fn show_header(ui: &mut Ui, studio: &mut Studio, compact: bool) {
    let p = kit::palette(ui.ctx());
    let in_editor = studio.screen == Screen::Editor;
    let avail_w = ui.available_width();

    if !in_editor {
        header_sides(
            ui,
            studio,
            36.0,
            8.0,
            true,
            |ui, studio| {
                if let Some(tex) = &studio.icon {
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
            },
            |ui, studio| {
                show_right_controls(ui, studio, false, &p, false);
            },
        );
        return;
    }

    if !compact {
        let title_cap = (avail_w - 1140.0).clamp(80.0, 200.0);
        header_sides(
            ui,
            studio,
            40.0,
            8.0,
            true,
            |ui, studio| {
                show_file_and_title(ui, studio, Some(title_cap));
                ui.separator();
                show_transport_and_split(ui, studio, &p);
                show_timecode_capsule(ui, studio, &p, true);
                draw_compact_meters(ui, studio.snap.master_peaks, studio.snap.mic_peak);
                let dev_btn = kit::icon_button(
                    ui,
                    icons::SPEAKER_HIGH,
                    "Audio output & microphone devices",
                );
                show_device_menu(&dev_btn, studio);
            },
            |ui, studio| {
                show_right_controls(ui, studio, true, &p, false);
            },
        );
        return;
    }

    // Compact two-row header for narrower windows so no buttons or pills ever overlap.
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;

        header_sides(
            ui,
            studio,
            36.0,
            8.0,
            true,
            |ui, studio| {
                show_file_and_title(ui, studio, None);
            },
            |ui, studio| {
                show_right_controls(ui, studio, true, &p, avail_w < 640.0);
            },
        );

        let (div_rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
        ui.painter()
            .hline(div_rect.x_range(), div_rect.center().y, Stroke::new(1.0, p.line));

        header_sides(
            ui,
            studio,
            36.0,
            8.0,
            false,
            |ui, studio| {
                show_transport_and_split(ui, studio, &p);
            },
            |ui, studio| {
                let dev_btn = kit::icon_button(
                    ui,
                    icons::SPEAKER_HIGH,
                    "Audio output & microphone devices",
                );
                show_device_menu(&dev_btn, studio);
                if avail_w >= 540.0 {
                    draw_compact_meters(ui, studio.snap.master_peaks, studio.snap.mic_peak);
                }
                show_timecode_capsule(ui, studio, &p, avail_w >= 590.0);
            },
        );
    });
}

fn show_file_and_title(ui: &mut Ui, studio: &mut Studio, max_title_w: Option<f32>) {
    if kit::icon_button(ui, icons::HOUSE, "Start screen").clicked() {
        studio.actions.push(Action::GoHome);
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
        let desired_w = ui.available_width().clamp(64.0, 148.0);
        let te = ui.add(
            egui::TextEdit::singleline(&mut studio.project.title)
                .desired_width(desired_w)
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
        let tip = format!("{} — click to rename session", studio.project.title);
        let draw_title = |ui: &mut Ui| {
            let resp = ui
                .add(
                    egui::Label::new(kit::display(title, 15.5))
                        .truncate()
                        .sense(Sense::click()),
                )
                .on_hover_text(tip);
            if resp.clicked() {
                studio.renaming_title = true;
            }
        };
        if let Some(cap) = max_title_w {
            let max_w = cap.min(ui.available_width().max(40.0));
            ui.scope(|ui| {
                ui.set_max_width(max_w);
                draw_title(ui);
            });
        } else if ui.available_width() >= 36.0 {
            draw_title(ui);
        }
    }
}

fn show_transport_and_split(ui: &mut Ui, studio: &mut Studio, p: &kit::Palette) {
    if kit::icon_button(ui, icons::SKIP_BACK, "Return to start (Home)").clicked() {
        studio.actions.push(Action::Rewind);
    }

    let rec_active = studio.snap.recording;
    let rec_paused = studio.snap.recording_paused;
    let rec_capturing = rec_active && !rec_paused;
    let show_play_pause = studio.snap.playing && !rec_capturing;
    let play_icon = if show_play_pause {
        icons::PAUSE
    } else {
        icons::PLAY
    };
    let play_tip = if rec_capturing {
        "Recording in progress"
    } else if show_play_pause {
        "Pause (Space)"
    } else if rec_paused {
        "Play back recorded take so far (Space)"
    } else {
        "Play (Space)"
    };
    ui.add_enabled_ui(!rec_capturing, |ui| {
        if kit::accent_button(ui, play_icon, play_tip, 32.0).clicked() {
            studio.actions.push(Action::TogglePlay);
        }
    });

    if kit::icon_button(ui, icons::STOP, "Stop and return to start").clicked() {
        studio.actions.push(Action::Stop);
    }

    // Record / Pause-Resume Recording button + hover menus
    let has_in = studio.engine.has_input();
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
        let c = rec_rect.center();
        if rec_active {
            if rec_paused {
                ui.painter()
                    .circle_filled(c, 13.5, kit::mix(red, p.header_bg, 0.30));
                ui.painter().circle_stroke(c, 13.5, Stroke::new(2.0, red));
                let tri = vec![
                    Pos2::new(c.x - 3.5, c.y - 5.5),
                    Pos2::new(c.x + 5.5, c.y),
                    Pos2::new(c.x - 3.5, c.y + 5.5),
                ];
                ui.painter()
                    .add(egui::Shape::convex_polygon(tri, Color32::WHITE, Stroke::NONE));
            } else {
                ui.painter().circle_filled(c, 14.0, red);
                let bar_l =
                    Rect::from_min_size(Pos2::new(c.x - 4.4, c.y - 5.5), Vec2::new(3.2, 11.0));
                let bar_r =
                    Rect::from_min_size(Pos2::new(c.x + 1.2, c.y - 5.5), Vec2::new(3.2, 11.0));
                ui.painter()
                    .rect_filled(bar_l, CornerRadius::same(1), Color32::WHITE);
                ui.painter()
                    .rect_filled(bar_r, CornerRadius::same(1), Color32::WHITE);
            }
        } else {
            if (rec_resp.hovered() || studio.mic_menu_open) && has_in {
                ui.painter().circle_filled(c, 14.0, p.hover);
            }
            let dot_col = if !has_in { p.muted } else { red };
            ui.painter().circle_filled(c, 6.0, dot_col);
        }
    }
    if rec_active {
        studio.mic_menu_open = false;
        studio.mic_menu_close_at = None;
        let tip = if rec_paused {
            "Resume recording (R) — hover for Stop"
        } else {
            "Pause recording (R) — hover for Stop"
        };
        let rec_resp = rec_resp.on_hover_text(tip);
        if rec_resp.hovered() {
            studio.rec_stop_menu_close_at = None;
            studio.rec_stop_menu_open = true;
        }
        if rec_resp.clicked() {
            studio.actions.push(Action::ToggleRecord);
        }
        if studio.rec_stop_menu_open {
            show_recording_stop_foldout(ui.ctx(), studio, rec_rect, p);
        }
    } else {
        studio.rec_stop_menu_open = false;
        studio.rec_stop_menu_close_at = None;
        if rec_resp.hovered() {
            studio.mic_menu_close_at = None;
            if !studio.mic_menu_open {
                studio.mic_menu_open = true;
                studio.cached_input_devices = AudioEngine::list_input_devices();
            }
        }
        if rec_resp.clicked() {
            studio.mic_menu_open = false;
            studio.mic_menu_close_at = None;
            studio.actions.push(Action::ToggleRecord);
        }
        if studio.mic_menu_open {
            show_record_mic_hover_menu(ui.ctx(), studio, rec_rect, p);
        }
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
}

fn show_timecode_capsule(ui: &mut Ui, studio: &Studio, p: &kit::Palette, show_rate: bool) {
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
                if show_rate {
                    ui.label(
                        RichText::new(format!("{}k", studio.project.sample_rate / 1000))
                            .monospace()
                            .size(11.5)
                            .color(p.muted),
                    )
                    .on_hover_text("Session sample rate");
                }
            });
        });
}

fn show_right_controls(
    ui: &mut Ui,
    studio: &mut Studio,
    in_editor: bool,
    p: &kit::Palette,
    compact_pills: bool,
) {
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

        let m_count = studio.project.markers.len();
        let m_label = if compact_pills {
            if m_count == 0 {
                icons::FLAG.to_string()
            } else {
                format!("{} {m_count}", icons::FLAG)
            }
        } else if m_count == 0 {
            format!("{} Markers", icons::FLAG)
        } else {
            format!("{} Markers ({m_count})", icons::FLAG)
        };
        let m_fill = if m_count > 0 {
            kit::mix(p.header_bg, p.accent_bg, if p.dark { 0.14 } else { 0.10 })
        } else {
            kit::mix(p.header_bg, p.fg, if p.dark { 0.08 } else { 0.05 })
        };
        let markers_btn = ui
            .add(
                egui::Button::new(
                    RichText::new(m_label)
                        .size(12.5)
                        .strong()
                        .color(if m_count > 0 { p.accent } else { p.fg }),
                )
                .fill(m_fill)
                .stroke(Stroke::new(1.0, p.line))
                .corner_radius(CornerRadius::same(8))
                .min_size(Vec2::new(if compact_pills { 36.0 } else { 78.0 }, 28.0)),
            )
            .on_hover_text("Manage markers — jump to, move, rename, or delete");
        show_markers_menu(&markers_btn, studio);
    }
}

fn show_record_mic_hover_menu(
    ctx: &egui::Context,
    studio: &mut Studio,
    rec_rect: Rect,
    p: &kit::Palette,
) {
    let anchor = Pos2::new((rec_rect.left() - 20.0).max(8.0), rec_rect.bottom() + 2.0);
    let area_resp = egui::Area::new(egui::Id::unique("record-mic-menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(anchor)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(p.popover_bg)
                .stroke(Stroke::new(1.0, p.line))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(268.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{}  Microphone", icons::MICROPHONE))
                                .strong()
                                .size(12.5),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let (bar_rect, _) =
                                ui.allocate_exact_size(Vec2::new(66.0, 8.0), Sense::hover());
                            let db = linear_to_db(studio.snap.mic_peak);
                            let frac = ((db + 54.0) / 54.0).clamp(0.0, 1.0);
                            let painter = ui.painter();
                            painter.rect(
                                bar_rect,
                                CornerRadius::same(4),
                                p.view_bg,
                                Stroke::new(1.0, p.line),
                                egui::StrokeKind::Inside,
                            );
                            if frac > 0.01 {
                                let fill_col = if db >= -3.0 {
                                    Color32::from_rgb(0xD9, 0x45, 0x45)
                                } else if db >= -12.0 {
                                    Color32::from_rgb(0xE0, 0x9F, 0x3E)
                                } else {
                                    Color32::from_rgb(0x3D, 0xA8, 0x6B)
                                };
                                let fill_rect = Rect::from_min_max(
                                    bar_rect.min,
                                    Pos2::new(
                                        bar_rect.left() + bar_rect.width() * frac,
                                        bar_rect.bottom(),
                                    ),
                                );
                                painter.rect_filled(fill_rect, CornerRadius::same(4), fill_col);
                            }
                        });
                    });
                    ui.add_space(3.0);
                    ui.label(
                        RichText::new("Click Record (R) to start, or pick mic:")
                            .small()
                            .color(p.muted),
                    );
                    ui.add_space(4.0);

                    ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                        ui.with_layout(Layout::top_down_justified(Align::LEFT), |ui| {
                            let cur_in = studio
                                .snap
                                .input_device_name
                                .as_deref()
                                .unwrap_or("System default");
                            if ui
                                .selectable_label(
                                    studio.settings.input_device.is_none(),
                                    "System default",
                                )
                                .clicked()
                            {
                                studio.actions.push(Action::SwitchInputDevice(None));
                            }
                            if studio.cached_input_devices.is_empty() {
                                ui.label(
                                    RichText::new("No input microphones detected")
                                        .small()
                                        .color(p.muted),
                                );
                            } else {
                                let devices = studio.cached_input_devices.clone();
                                for name in devices {
                                    let explicit = studio.settings.input_device.as_deref()
                                        == Some(name.as_str());
                                    let active_default = studio.settings.input_device.is_none()
                                        && cur_in == name;
                                    let label = if active_default {
                                        format!("{name} (active)")
                                    } else {
                                        name.clone()
                                    };
                                    if ui.selectable_label(explicit, label).clicked() {
                                        studio.actions.push(Action::SwitchInputDevice(Some(name)));
                                    }
                                }
                            }
                        });
                    });

                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui
                            .small_button(format!("{} Refresh", icons::ARROW_CLOCKWISE))
                            .clicked()
                        {
                            studio.cached_input_devices = AudioEngine::list_input_devices();
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .checkbox(&mut studio.settings.overdub_monitor, "Play tracks")
                                .on_hover_text("Play existing tracks while recording")
                                .changed()
                            {
                                studio.settings.save(&studio.paths.config);
                            }
                        });
                    });
                });
        });

    if studio.mic_menu_open {
        ctx.request_repaint_after(Duration::from_millis(50));
    }

    let menu_rect = area_resp.response.rect;
    update_hover_popover(
        ctx,
        rec_rect,
        menu_rect,
        &mut studio.mic_menu_open,
        &mut studio.mic_menu_close_at,
    );
}

fn show_recording_stop_foldout(
    ctx: &egui::Context,
    studio: &mut Studio,
    rec_rect: Rect,
    p: &kit::Palette,
) {
    let red = Color32::from_rgb(0xD9, 0x45, 0x45);
    let anchor = Pos2::new((rec_rect.center().x - 86.0).max(8.0), rec_rect.bottom() + 2.0);
    let area_resp = egui::Area::new(egui::Id::unique("record-stop-foldout"))
        .order(egui::Order::Foreground)
        .fixed_pos(anchor)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(p.popover_bg)
                .stroke(Stroke::new(1.0, kit::mix(p.line, red, 0.45)))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width(172.0);
                    ui.horizontal(|ui| {
                        let (dot_r, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                        let dot_col = if studio.snap.recording_paused {
                            Color32::from_rgb(0xE0, 0x9F, 0x3E)
                        } else {
                            red
                        };
                        ui.painter().circle_filled(dot_r.center(), 3.5, dot_col);
                        let state = if studio.snap.recording_paused {
                            "Paused"
                        } else {
                            "Recording"
                        };
                        ui.label(
                            RichText::new(format!(
                                "{state} · {}",
                                format_time(studio.snap.live_rec_duration)
                            ))
                            .small()
                            .monospace(),
                        );
                    });
                    ui.add_space(6.0);
                    let stop_btn = egui::Button::new(
                        RichText::new(format!("{}  Stop recording", icons::STOP))
                            .strong()
                            .size(12.5)
                            .color(Color32::WHITE),
                    )
                    .fill(red)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(8))
                    .min_size(Vec2::new(156.0, 28.0));
                    if ui.add(stop_btn).clicked() {
                        studio.actions.push(Action::StopRecord);
                        studio.rec_stop_menu_open = false;
                        studio.rec_stop_menu_close_at = None;
                    }
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Click button above to pause / resume")
                            .small()
                            .color(p.muted),
                    );
                });
        });

    if studio.rec_stop_menu_open {
        ctx.request_repaint_after(Duration::from_millis(50));
    }

    let menu_rect = area_resp.response.rect;
    update_hover_popover(
        ctx,
        rec_rect,
        menu_rect,
        &mut studio.rec_stop_menu_open,
        &mut studio.rec_stop_menu_close_at,
    );
}

fn update_hover_popover(
    ctx: &egui::Context,
    anchor_rect: Rect,
    menu_rect: Rect,
    open: &mut bool,
    close_at: &mut Option<Instant>,
) {
    let bridge = Rect::from_min_max(
        Pos2::new(
            anchor_rect.left().min(menu_rect.left()),
            anchor_rect.bottom() - 2.0,
        ),
        Pos2::new(
            anchor_rect.right().max(menu_rect.right()),
            menu_rect.top() + 2.0,
        ),
    );
    let pointer_pos = ctx.input(|i| i.pointer.latest_pos());
    let any_click = ctx.input(|i| i.pointer.any_pressed());
    let over = pointer_pos.is_some_and(|pos| {
        anchor_rect.expand(4.0).contains(pos)
            || menu_rect.expand(6.0).contains(pos)
            || bridge.contains(pos)
    });

    if any_click && !over {
        *open = false;
        *close_at = None;
    } else if over {
        *close_at = None;
    } else {
        let deadline =
            *close_at.get_or_insert_with(|| Instant::now() + Duration::from_millis(260));
        if Instant::now() >= deadline {
            *open = false;
            *close_at = None;
        } else {
            ctx.request_repaint_after(deadline.saturating_duration_since(Instant::now()));
        }
    }
}

fn show_markers_menu(button: &egui::Response, studio: &mut Studio) {
    let p = kit::palette(&button.ctx);
    egui::Popup::menu(button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
        ui.set_width(340.0);
        let has_markers = !studio.project.markers.is_empty();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if ui
                .add_enabled(has_markers, egui::Button::new(icons::CARET_LEFT).small())
                .on_hover_text("Jump to previous marker (Alt+Left)")
                .clicked()
            {
                studio.actions.push(Action::JumpPrevMarker);
            }
            if ui
                .add_enabled(has_markers, egui::Button::new(icons::CARET_RIGHT).small())
                .on_hover_text("Jump to next marker (Alt+Right)")
                .clicked()
            {
                studio.actions.push(Action::JumpNextMarker);
            }
            ui.add_space(2.0);
            ui.label(RichText::new("Markers").strong().size(13.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if has_markers
                    && ui
                        .small_button(format!("{} Clear", icons::TRASH))
                        .on_hover_text("Delete all markers")
                        .clicked()
                {
                    studio.actions.push(Action::ClearMarkers);
                }
                if ui
                    .small_button(format!("{} Add here", icons::PLUS))
                    .on_hover_text("Drop marker at playhead (M)")
                    .clicked()
                {
                    studio.actions.push(Action::AddMarkerAtPlayhead);
                }
            });
        });

        ui.separator();
        ScrollArea::vertical()
            .max_height(340.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                show_marker_rows(ui, studio, &p);
            });
        ui.separator();
        ui.label(
            RichText::new("Tip: Drag marker flags directly on the timeline ruler to reposition them.")
                .small()
                .color(p.muted),
        );
    });
}

pub fn show_marker_rows(ui: &mut Ui, studio: &mut Studio, p: &kit::Palette) {
    if studio.project.markers.is_empty() {
        ui.label(
            RichText::new("No markers yet. Click + Add here, press M, or click the ruler with the Marker tool.")
                .small()
                .color(p.muted),
        );
        return;
    }

    let playhead = studio.snap.playhead_secs;
    let mut jump_to = None;
    let mut move_req: Option<(u64, f64)> = None;
    let mut del_id = None;
    let mut resort = false;

    for (idx, m) in studio.project.markers.iter_mut().enumerate() {
        if idx > 0 {
            ui.add_space(5.0);
        }
        egui::Frame::new()
            .fill(p.card_bg)
            .corner_radius(CornerRadius::same(8))
            .stroke(Stroke::new(1.0, kit::mix(p.line, p.card_bg, 0.35)))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    if ui
                        .small_button(
                            RichText::new(format!("{} {}", icons::MAP_PIN, format_time(m.time_secs)))
                                .monospace()
                                .size(11.0),
                        )
                        .on_hover_text("Jump playhead & scroll to marker")
                        .clicked()
                    {
                        jump_to = Some(m.time_secs);
                    }
                    let name_w = (ui.available_width() - 32.0).max(90.0);
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut m.label)
                                .desired_width(name_w)
                                .hint_text("Marker name…"),
                        )
                        .changed()
                    {
                        studio.dirty = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .small_button(icons::TRASH)
                            .on_hover_text("Delete marker")
                            .clicked()
                        {
                            del_id = Some(m.id);
                        }
                    });
                });
                ui.add_space(4.0);
                let (req_t, drag_changed) = show_marker_move_strip(ui, &mut m.time_secs, playhead, p);
                if let Some(new_t) = req_t {
                    move_req = Some((m.id, new_t));
                }
                if drag_changed {
                    studio.dirty = true;
                    resort = true;
                }
            });
    }

    if resort {
        studio
            .project
            .markers
            .sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
    }
    if let Some(t) = jump_to {
        studio.actions.push(Action::JumpToMarker(t));
    }
    if let Some((id, new_t)) = move_req {
        studio.actions.push(Action::MoveMarker(id, new_t));
    }
    if let Some(id) = del_id {
        studio.actions.push(Action::DeleteMarker(id));
    }
}

/// Compact row to nudge, scrub-type, or snap a marker to the playhead.
pub fn show_marker_move_strip(
    ui: &mut Ui,
    time_secs: &mut f64,
    playhead_secs: f64,
    p: &kit::Palette,
) -> (Option<f64>, bool) {
    let mut move_to = None;
    let mut drag_changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.label(RichText::new("Move").small().color(p.muted));
        if ui
            .small_button("-1s")
            .on_hover_text("Move earlier by 1.0s")
            .clicked()
        {
            move_to = Some((*time_secs - 1.0).max(0.0));
        }
        if ui
            .small_button("-0.1s")
            .on_hover_text("Move earlier by 0.1s")
            .clicked()
        {
            move_to = Some((*time_secs - 0.1).max(0.0));
        }
        let dv = ui
            .add(
                egui::DragValue::new(time_secs)
                    .speed(0.05)
                    .range(0.0..=86_400.0)
                    .fixed_decimals(2)
                    .suffix("s"),
            )
            .on_hover_text("Drag or double-click to set exact marker time");
        if dv.changed() {
            drag_changed = true;
        }
        if ui
            .small_button("+0.1s")
            .on_hover_text("Move later by 0.1s")
            .clicked()
        {
            move_to = Some(*time_secs + 0.1);
        }
        if ui
            .small_button("+1s")
            .on_hover_text("Move later by 1.0s")
            .clicked()
        {
            move_to = Some(*time_secs + 1.0);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .small_button(format!("{} Here", icons::CROSSHAIR))
                .on_hover_text("Move marker to current playhead")
                .clicked()
            {
                move_to = Some(playhead_secs.max(0.0));
            }
        });
    });
    (move_to, drag_changed)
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
    egui::Popup::menu(button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
        egui::CollapsingHeader::new(format!("{}  Theme & appearance", icons::PALETTE))
            .default_open(false)
            .show(ui, |ui| {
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
            });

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
                ui.close();
            }
        }
    });
}
