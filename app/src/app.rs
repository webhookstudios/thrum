//! Root eframe application wiring, keyboard shortcuts, drag-and-drop, and toast notifications.

use std::path::PathBuf;
use std::time::Instant;

use egui::{CornerRadius, Key, KeyboardShortcut, Margin, Modifiers, RichText, Stroke, Ui};
use sedge_kit::{self as kit, icons};
use thrum_core::model::format_time;

use crate::export_dialog;
use crate::header;
use crate::home;
use crate::inspector;
use crate::legal;
use crate::state::{Action, Screen, Studio, ToolKind};
use crate::timeline::{self, TimelineInteraction};
#[cfg(target_os = "linux")]
use crate::wayland_dnd::WaylandDnd;

pub const APP_ID: &str = "io.github.webhookstudios.Thrum";

pub struct ThrumApp {
    studio: Studio,
    timeline: TimelineInteraction,
    #[cfg(target_os = "linux")]
    wayland_dnd: Option<WaylandDnd>,
}

impl ThrumApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_file: Option<PathBuf>) -> Self {
        Self {
            studio: Studio::new(&cc.egui_ctx, initial_file),
            timeline: TimelineInteraction::default(),
            #[cfg(target_os = "linux")]
            wayland_dnd: WaylandDnd::start(cc),
        }
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        let system_dark = ctx
            .system_theme()
            .map(|t| t == egui::Theme::Dark)
            .unwrap_or(false);
        let look = (
            self.studio.settings.theme.clone(),
            self.studio.settings.scheme.clone(),
            self.studio.settings.accent.clone(),
            system_dark,
        );
        if look != self.studio.look {
            let p = kit::Palette::resolve(&look.0, &look.1, &look.2, look.3);
            kit::apply(ctx, &p);
            self.studio.look = look;
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let typing = ctx.text_edit_focused();
        let modal_open = self.studio.dialog.is_some() || self.studio.export_open;
        let in_editor = self.studio.screen == Screen::Editor;
        let cmd = Modifiers::COMMAND;
        let sc = |m, k| KeyboardShortcut::new(m, k);

        let mut acts = Vec::new();
        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::Escape) {
                if self.studio.dialog.is_some() {
                    self.studio.dialog = None;
                } else if self.studio.export_open {
                    self.studio.export_open = false;
                } else if self.studio.renaming_title || self.studio.renaming_track_id.is_some() {
                    self.studio.renaming_title = false;
                    self.studio.renaming_track_id = None;
                } else if self.studio.editing_marker_id.is_some() {
                    self.studio.editing_marker_id = None;
                    self.studio.focus_marker_input = false;
                } else if self.studio.mic_menu_open || self.studio.rec_stop_menu_open {
                    self.studio.mic_menu_open = false;
                    self.studio.mic_menu_close_at = None;
                    self.studio.rec_stop_menu_open = false;
                    self.studio.rec_stop_menu_close_at = None;
                } else if self.studio.selected_clip_ids.len() > 1 {
                    self.studio.clear_clip_selection();
                } else {
                    self.studio.selection = None;
                }
                return;
            }

            if i.consume_shortcut(&sc(cmd, Key::Q)) {
                acts.push(Action::Quit);
            }
            if modal_open {
                return;
            }

            if i.consume_shortcut(&sc(cmd, Key::O)) {
                acts.push(Action::OpenDialog);
            }
            if in_editor && i.consume_shortcut(&sc(cmd, Key::I)) {
                acts.push(Action::ImportAudioDialog);
            }
            if in_editor && i.consume_shortcut(&sc(cmd | Modifiers::SHIFT, Key::S)) {
                acts.push(Action::SaveAs);
            } else if in_editor && i.consume_shortcut(&sc(cmd, Key::S)) {
                acts.push(Action::Save);
            }
            if in_editor && i.consume_shortcut(&sc(cmd, Key::E)) {
                acts.push(Action::OpenExport);
            }

            if !typing && in_editor {
                if i.consume_shortcut(&sc(cmd | Modifiers::SHIFT, Key::Z))
                    || i.consume_shortcut(&sc(cmd, Key::Y))
                {
                    acts.push(Action::Redo);
                } else if i.consume_shortcut(&sc(cmd, Key::Z)) {
                    acts.push(Action::Undo);
                }
                if i.consume_shortcut(&sc(cmd, Key::C)) {
                    acts.push(Action::CopySelection);
                }
                if i.consume_shortcut(&sc(cmd, Key::X)) {
                    acts.push(Action::CutSelection);
                }
                if i.consume_shortcut(&sc(cmd, Key::V)) {
                    acts.push(Action::PasteAtPlayhead);
                }
                if i.consume_shortcut(&sc(cmd, Key::D)) {
                    acts.push(Action::DuplicateSelectedClip);
                }
                if i.consume_shortcut(&sc(cmd, Key::A)) {
                    acts.push(Action::SelectAll);
                }
                if i.consume_shortcut(&sc(cmd, Key::Num0)) {
                    acts.push(Action::ZoomFit);
                }
                if i.consume_shortcut(&sc(cmd, Key::Plus))
                    || i.consume_shortcut(&sc(cmd, Key::Equals))
                {
                    acts.push(Action::ZoomIn);
                }
                if i.consume_shortcut(&sc(cmd, Key::Minus)) {
                    acts.push(Action::ZoomOut);
                }

                // Single-key transport, tools, and editing shortcuts (consumed so focused buttons do not hijack them).
                if i.consume_key(Modifiers::NONE, Key::Space) {
                    acts.push(Action::TogglePlay);
                }
                if i.consume_key(Modifiers::NONE, Key::R) {
                    acts.push(Action::ToggleRecord);
                }
                if i.consume_key(Modifiers::NONE, Key::L) {
                    acts.push(Action::ToggleLoop);
                }
                if i.consume_key(Modifiers::NONE, Key::Home) {
                    acts.push(Action::Rewind);
                }
                if i.consume_key(Modifiers::NONE, Key::V) {
                    self.studio.tool = ToolKind::Select;
                }
                if i.consume_key(Modifiers::NONE, Key::B) || i.consume_key(Modifiers::NONE, Key::C) {
                    self.studio.tool = ToolKind::Razor;
                }
                if i.consume_key(Modifiers::NONE, Key::H) {
                    self.studio.tool = ToolKind::Hand;
                }
                if i.consume_key(Modifiers::NONE, Key::S) {
                    if self.studio.selection.is_some() {
                        acts.push(Action::SplitSelection);
                    } else {
                        acts.push(Action::SplitAtPlayhead);
                    }
                }
                if i.consume_key(Modifiers::NONE, Key::M) {
                    acts.push(Action::AddMarkerAtPlayhead);
                }
                if i.consume_key(Modifiers::ALT, Key::ArrowLeft) {
                    acts.push(Action::JumpPrevMarker);
                } else if i.consume_key(Modifiers::SHIFT, Key::ArrowLeft) {
                    acts.push(Action::NudgePlayhead(-0.1));
                } else if i.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                    acts.push(Action::NudgePlayhead(-1.0));
                }
                if i.consume_key(Modifiers::ALT, Key::ArrowRight) {
                    acts.push(Action::JumpNextMarker);
                } else if i.consume_key(Modifiers::SHIFT, Key::ArrowRight) {
                    acts.push(Action::NudgePlayhead(0.1));
                } else if i.consume_key(Modifiers::NONE, Key::ArrowRight) {
                    acts.push(Action::NudgePlayhead(1.0));
                }
                if i.consume_key(Modifiers::SHIFT, Key::Delete)
                    || i.consume_key(Modifiers::SHIFT, Key::Backspace)
                {
                    acts.push(Action::DeleteSelected(true));
                } else if i.consume_key(Modifiers::NONE, Key::Delete)
                    || i.consume_key(Modifiers::NONE, Key::Backspace)
                {
                    acts.push(Action::DeleteSelected(false));
                }
            }
        });

        self.studio.actions.extend(acts);
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let mut dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        #[cfg(target_os = "linux")]
        if let Some(dnd) = &self.wayland_dnd {
            dropped.extend(dnd.take_dropped());
        }
        for p in dropped {
            self.studio.open_path(p);
        }
    }

    fn is_hovering_files(&self, ctx: &egui::Context) -> bool {
        let egui_hover = ctx.input(|i| !i.raw.hovered_files.is_empty());
        #[cfg(target_os = "linux")]
        let wl_hover = self.wayland_dnd.as_ref().is_some_and(WaylandDnd::is_hovering);
        #[cfg(not(target_os = "linux"))]
        let wl_hover = false;
        egui_hover || wl_hover
    }

    #[cfg(target_os = "macos")]
    fn handle_mac_open(&mut self) {
        for p in crate::mac_open::take() {
            self.studio.open_path(PathBuf::from(p));
        }
    }

    fn show_status_bar(&mut self, ui: &mut Ui) {
        let p = kit::palette(ui.ctx());
        let hint = if self.studio.importing_count > 0 {
            "Importing audio…".into()
        } else if self.studio.snap.recording {
            let name = self
                .studio
                .rec_track_id
                .and_then(|id| self.studio.project.track(id))
                .map(|t| t.name.as_str())
                .unwrap_or("Track");
            let state_word = if self.studio.snap.recording_paused {
                "Recording paused on"
            } else {
                "Recording onto"
            };
            format!(
                "{state_word} {name} · {}",
                format_time(self.studio.snap.live_rec_duration)
            )
        } else if self.studio.selected_clip_ids.len() > 1 {
            format!(
                "{} clips grouped · Drag any header to move together · Click empty space to ungroup",
                self.studio.selected_clip_ids.len()
            )
        } else {
            match self.studio.tool {
                ToolKind::Select => {
                    "Drag waveform to select · Drag clip header to move · Drag edges to trim".into()
                }
                ToolKind::Razor => "Click any clip waveform to split it at that spot".into(),
                ToolKind::Marker => "Click the time ruler to drop a named marker".into(),
                ToolKind::Hand => "Drag horizontally to pan across the timeline".into(),
            }
        };

        egui::Sides::new()
            .height(24.0)
            .spacing(8.0)
            .shrink_left()
            .truncate()
            .show(
                ui,
                |ui| {
                    ui.add(egui::Label::new(RichText::new(hint).small().color(p.muted)).truncate());
                },
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if crate::ui_widgets::compact_icon_button(
                        ui,
                        icons::MAGNIFYING_GLASS_PLUS,
                        "Zoom in (Ctrl++)",
                    )
                    .clicked()
                    {
                        self.studio.actions.push(Action::ZoomIn);
                    }

                    crate::ui_widgets::slim_slider(
                        ui,
                        &mut self.studio.zoom_pps,
                        crate::state::MIN_ZOOM_PPS..=crate::state::MAX_ZOOM_PPS,
                        104.0,
                        true,
                        "Timeline zoom (Ctrl+Scroll)",
                    );

                    if crate::ui_widgets::compact_icon_button(
                        ui,
                        icons::MAGNIFYING_GLASS_MINUS,
                        "Zoom out (Ctrl+-)",
                    )
                    .clicked()
                    {
                        self.studio.actions.push(Action::ZoomOut);
                    }

                    if crate::ui_widgets::compact_icon_button(
                        ui,
                        icons::ARROWS_OUT_LINE_HORIZONTAL,
                        "Fit project in view (Ctrl+0)",
                    )
                    .clicked()
                    {
                        self.studio.actions.push(Action::ZoomFit);
                    }

                    let wz = self.studio.waveform_zoom;
                    let wlabel = if (wz - wz.round()).abs() < 0.05 {
                        format!("{} {:.0}×", icons::WAVEFORM, wz)
                    } else {
                        format!("{} {:.1}×", icons::WAVEFORM, wz)
                    };
                    let boosted = (wz - 1.0).abs() > 0.05;
                    let wbtn = egui::Button::new(
                        RichText::new(wlabel)
                            .size(11.0)
                            .color(if boosted { p.accent } else { p.muted }),
                    )
                    .fill(if boosted {
                        kit::mix(p.card_bg, p.accent_bg, 0.16)
                    } else {
                        p.card_bg
                    })
                    .stroke(Stroke::new(
                        1.0,
                        if boosted { p.accent } else { p.line },
                    ))
                    .corner_radius(CornerRadius::same(6))
                    .min_size(egui::vec2(56.0, 20.0));
                    let wresp = ui
                        .add(wbtn)
                        .on_hover_text("Boost waveform height visually (right-click to reset; does not change audio volume)");
                    if wresp.clicked() {
                        self.studio.waveform_zoom = if wz < 1.3 {
                            1.5
                        } else if wz < 1.8 {
                            2.0
                        } else if wz < 2.6 {
                            3.0
                        } else {
                            1.0
                        };
                    } else if wresp.secondary_clicked() {
                        self.studio.waveform_zoom = 1.0;
                    }
                },
            );
    }

    fn toast_ui(&mut self, ctx: &egui::Context) {
        if self
            .studio
            .toast
            .as_ref()
            .is_some_and(|t| Instant::now() > t.until)
        {
            self.studio.toast = None;
        }
        let Some(t) = &self.studio.toast else {
            return;
        };
        ctx.request_repaint_after(t.until.saturating_duration_since(Instant::now()));
        let p = kit::palette(ctx);
        let text = t.text.clone();
        let folder = t.folder.clone();

        egui::Area::new(egui::Id::unique("thrum-toast"))
            .anchor(egui::Align2::CENTER_BOTTOM, egui::Vec2::new(0.0, -34.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(p.popover_bg)
                    .stroke(Stroke::new(1.0, p.accent))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(14, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&text).strong());
                            if let Some(dir) = folder
                                && ui
                                    .small_button(format!("{} Show folder", icons::FOLDER_SIMPLE))
                                    .clicked()
                            {
                                let _ = open::that_detached(dir);
                            }
                        });
                    });
            });
    }
}

impl eframe::App for ThrumApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let s = &mut self.studio;
        if s.follower.poll(&ctx, &mut s.settings.theme, &mut s.settings.scheme, &mut s.settings.accent) {
            s.settings.save(&s.paths.config);
        }
        self.apply_theme(&ctx);
        #[cfg(target_os = "macos")]
        self.handle_mac_open();
        self.handle_dropped_files(&ctx);
        self.handle_shortcuts(&ctx);
        self.studio.tick(&ctx);

        let p = kit::palette(&ctx);
        let win_w = ctx.content_rect().width();
        let in_editor = self.studio.screen == Screen::Editor;
        let compact_header = in_editor && win_w < header::COMPACT_HEADER_BREAKPOINT;
        let header_h = header::header_height(in_editor, win_w);

        egui::Panel::top("header")
            .exact_size(header_h)
            .frame(
                egui::Frame::new()
                    .fill(p.header_bg)
                    .inner_margin(Margin::symmetric(10, 6))
                    .stroke(Stroke::new(1.0, p.line)),
            )
            .show(ui, |ui| header::show_header(ui, &mut self.studio, compact_header));

        let hovering = self.is_hovering_files(&ctx);

        match self.studio.screen {
            Screen::Home => {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(p.window_bg))
                    .show(ui, |ui| {
                        home::show_home(ui, &mut self.studio);
                        if hovering {
                            let r = ui.max_rect().shrink(10.0);
                            ui.painter().rect_stroke(
                                r,
                                CornerRadius::same(14),
                                Stroke::new(2.0, p.accent),
                                egui::StrokeKind::Inside,
                            );
                        }
                    });
            }
            Screen::Editor => {
                egui::Panel::bottom("status-bar")
                    .exact_size(32.0)
                    .frame(
                        egui::Frame::new()
                            .fill(p.header_bg)
                            .inner_margin(Margin::symmetric(12, 4))
                            .stroke(Stroke::new(1.0, p.line)),
                    )
                    .show(ui, |ui| self.show_status_bar(ui));

                egui::Panel::left("tool-rail")
                    .exact_size(48.0)
                    .frame(
                        egui::Frame::new()
                            .fill(p.sidebar_bg)
                            .inner_margin(Margin::symmetric(4, 6))
                            .stroke(Stroke::new(1.0, p.line)),
                    )
                    .show(ui, |ui| timeline::show_tool_rail(ui, &mut self.studio));

                if self.studio.show_inspector {
                    egui::Panel::right("inspector")
                        .exact_size(338.0)
                        .frame(
                            egui::Frame::new()
                                .fill(p.sidebar_bg)
                                .inner_margin(Margin::same(12))
                                .stroke(Stroke::new(1.0, p.line)),
                        )
                        .show(ui, |ui| inspector::show_inspector(ui, &mut self.studio));
                }

                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(p.view_bg))
                    .show(ui, |ui| {
                        timeline::show_timeline(ui, &mut self.studio, &mut self.timeline);
                        if hovering {
                            let r = ui.max_rect().shrink(8.0);
                            ui.painter().rect_stroke(
                                r,
                                CornerRadius::same(12),
                                Stroke::new(2.0, p.accent),
                                egui::StrokeKind::Inside,
                            );
                        }
                    });
            }
        }

        export_dialog::show_export_dialog(&ctx, &mut self.studio);
        legal::show_dialog(
            &ctx,
            &mut self.studio.dialog,
            &mut self.studio.legal_tab,
            self.studio.icon.as_ref(),
        );
        self.toast_ui(&ctx);
        let s = &mut self.studio;
        if kit::shared::overlays(&ctx, &mut s.follower, &mut s.settings.theme, &mut s.settings.scheme, &mut s.settings.accent).changed {
            s.settings.save(&s.paths.config);
        }
        self.studio.process_actions(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.studio.engine.stop();
        self.studio.settings.save(&self.studio.paths.config);
    }
}
