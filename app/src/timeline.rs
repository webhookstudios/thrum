//! Left icon tool rail and multi-track waveform/spectrogram timeline canvas.

use egui::{
    Align, Color32, CornerRadius, CursorIcon, FontId, Layout, Pos2, Rect, RichText, ScrollArea,
    Sense, Stroke, Ui, Vec2,
};
use sedge_kit::{self as kit, icons};
use thrum_audio::dsp::compute_spectrogram;
use thrum_core::edit::{trim_clip_left, trim_clip_right};
use thrum_core::model::{
    AutomationPoint, Clip, FadeCurve, HumFilter, PeakBin, TimeSelection, db_to_linear, format_time,
    track_crossfade_overlaps,
};

use crate::state::{Action, Studio, ToolKind, ViewMode};
use crate::ui_widgets::{
    clip_fill, clip_stroke, cmd_key, pill_toggle, rail_tool_button, slim_slider, track_color,
};

const HEADER_W: f32 = 240.0;
const RULER_H: f32 = 30.0;
const SCROLLBAR_H: f32 = 14.0;

#[derive(Default)]
pub struct TimelineInteraction {
    drag_mode: Option<DragMode>,
    drag_start_x: f32,
    drag_orig_val: f64,
    drag_orig_dur: f64,
    drag_orig_offset: f64,
    pushed_undo: bool,
    context_secs: f64,
    context_clip_id: Option<u64>,
    context_gain_db: f32,
    hscroll_drag_offset: Option<f32>,
    drag_group_starts: Vec<(u64, f64)>,
}

#[derive(Clone, Copy)]
enum DragMode {
    ScrubPlayhead,
    SelectRange { track_id: u64, anchor_secs: f64 },
    MoveClip { clip_id: u64 },
    TrimLeft { clip_id: u64 },
    TrimRight { clip_id: u64 },
    FadeIn { clip_id: u64 },
    FadeOut { clip_id: u64 },
    MoveAutomationPoint { clip_id: u64, point_idx: usize },
    MoveMarker { marker_id: u64 },
    PanTimeline { start_scroll: f64 },
}

pub fn show_tool_rail(ui: &mut Ui, studio: &mut Studio) {
    let has_sel = studio.selection.is_some_and(|s| s.is_active());
    let has_clip = studio.active_target_clip_id().is_some();
    let has_paste = studio.clipboard.is_some();

    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.add_space(4.0);

        for (tool, icon, tip) in [
            (ToolKind::Select, icons::CURSOR, "Select & range tool (V)"),
            (
                ToolKind::Razor,
                icons::SCISSORS,
                "Split / Blade tool — click directly on any clip to cut (B or C)",
            ),
            (
                ToolKind::Marker,
                icons::BOOKMARK_SIMPLE,
                "Marker tool — click time ruler to drop & name a marker (M)",
            ),
            (ToolKind::Hand, icons::HAND, "Hand / pan timeline (H)"),
        ] {
            if rail_tool_button(ui, icon, studio.tool == tool, tip).clicked() {
                studio.tool = tool;
            }
        }

        ui.add_space(2.0);
        ui.separator();
        ui.add_space(2.0);

        if kit::icon_button_sized(
            ui,
            icons::COPY,
            &format!("Copy selection or clip ({})", cmd_key("C")),
            17.0,
            has_sel || has_clip,
            Some("drag a selection or click a clip first"),
        )
        .clicked()
        {
            studio.actions.push(Action::CopySelection);
        }

        if kit::icon_button_sized(
            ui,
            icons::CLIPBOARD,
            &format!("Paste at playhead ({})", cmd_key("V")),
            17.0,
            has_paste,
            Some("copy audio first"),
        )
        .clicked()
        {
            studio.actions.push(Action::PasteAtPlayhead);
        }

        if kit::icon_button_sized(
            ui,
            icons::CROP,
            "Trim to selection",
            17.0,
            has_sel,
            Some("drag a time range first"),
        )
        .clicked()
        {
            studio.actions.push(Action::TrimToSelection);
        }

        if kit::icon_button_sized(
            ui,
            icons::SPEAKER_SLASH,
            "Silence selection",
            17.0,
            has_clip,
            Some("select a clip or time range first"),
        )
        .clicked()
        {
            studio.actions.push(Action::SilenceSelection);
        }

        if kit::icon_button_sized(
            ui,
            icons::TRASH,
            "Delete selection or clip (Del)",
            17.0,
            has_sel || has_clip,
            Some("select a range or clip first"),
        )
        .clicked()
        {
            studio.actions.push(Action::DeleteSelected(false));
        }

        ui.add_space(2.0);
        ui.separator();
        ui.add_space(2.0);

        if kit::icon_button(ui, icons::PLUS, "Add audio track").clicked() {
            studio.actions.push(Action::AddTrack);
        }
        if kit::icon_button(ui, icons::FLAG, "Drop marker at playhead (M)").clicked() {
            studio.actions.push(Action::AddMarkerAtPlayhead);
        }
    });
}

pub fn show_timeline(ui: &mut Ui, studio: &mut Studio, interact: &mut TimelineInteraction) {
    let ctx = ui.ctx().clone();
    let p = kit::palette(&ctx);
    let full_rect = ui.available_rect_before_wrap();
    let lanes_x = full_rect.left() + HEADER_W;
    let lanes_w = (full_rect.width() - HEADER_W).max(160.0);
    studio.timeline_width_px = lanes_w;

    // Ctrl+Wheel zoom around cursor and horizontal scroll over lanes
    if let Some(pos) = ctx.pointer_hover_pos()
        && pos.x >= lanes_x
        && full_rect.contains(pos)
    {
        let (scroll_delta, ctrl, shift) = ctx.input(|i| {
            (
                i.smooth_scroll_delta,
                i.modifiers.ctrl || i.modifiers.mac_cmd,
                i.modifiers.shift,
            )
        });
        if ctrl && scroll_delta.y.abs() > 0.5 {
            let cursor_t = studio.scroll_secs + ((pos.x - lanes_x) / studio.zoom_pps) as f64;
            let factor = (1.0 + scroll_delta.y * 0.003).clamp(0.75, 1.35);
            studio.zoom_pps =
                (studio.zoom_pps * factor).clamp(crate::state::MIN_ZOOM_PPS, crate::state::MAX_ZOOM_PPS);
            studio.scroll_secs =
                (cursor_t - ((pos.x - lanes_x) / studio.zoom_pps) as f64).max(0.0);
        } else if scroll_delta.x.abs() > 0.5 {
            studio.scroll_secs =
                (studio.scroll_secs - (scroll_delta.x / studio.zoom_pps) as f64).max(0.0);
        } else if shift && scroll_delta.y.abs() > 0.5 {
            studio.scroll_secs =
                (studio.scroll_secs - (scroll_delta.y / studio.zoom_pps) as f64).max(0.0);
        }
    }

    // Ruler row
    let ruler_row = Rect::from_min_size(full_rect.min, Vec2::new(full_rect.width(), RULER_H));
    let header_top_rect = Rect::from_min_size(ruler_row.min, Vec2::new(HEADER_W, RULER_H));
    let ruler_rect = Rect::from_min_size(
        Pos2::new(lanes_x, ruler_row.top()),
        Vec2::new(lanes_w, RULER_H),
    );

    ui.painter().rect_filled(header_top_rect, 0.0, p.sidebar_bg);
    ui.painter().line_segment(
        [header_top_rect.right_top(), header_top_rect.right_bottom()],
        Stroke::new(1.0, p.line),
    );
    ui.painter().line_segment(
        [header_top_rect.left_bottom(), header_top_rect.right_bottom()],
        Stroke::new(1.0, p.line),
    );
    ui.painter().text(
        header_top_rect.left_center() + Vec2::new(14.0, 0.0),
        egui::Align2::LEFT_CENTER,
        format!("TRACKS ({})", studio.project.tracks.len()),
        FontId::proportional(11.0),
        p.muted,
    );

    let tick_step = draw_ruler(ui, studio, interact, ruler_rect);

    // Scrollable track list above the horizontal scrollbar strip
    let content_bottom = (full_rect.bottom() - SCROLLBAR_H).max(ruler_row.bottom() + 20.0);
    let tracks_area = Rect::from_min_max(
        Pos2::new(full_rect.left(), ruler_row.bottom()),
        Pos2::new(full_rect.right(), content_bottom),
    );
    let track_ids: Vec<u64> = studio.project.tracks.iter().map(|t| t.id).collect();
    let track_count = track_ids.len();
    let has_any_clips = studio.project.tracks.iter().any(|t| !t.clips.is_empty());

    ui.scope_builder(egui::UiBuilder::new().max_rect(tracks_area), |ui| {
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (idx, tid) in track_ids.iter().copied().enumerate() {
                    let Some(track) = studio.project.track(tid).cloned() else {
                        continue;
                    };
                    let row_h = if track.collapsed {
                        62.0
                    } else {
                        track.height.clamp(98.0, 220.0)
                    };
                    let (row_rect, _) =
                        ui.allocate_exact_size(Vec2::new(full_rect.width(), row_h), Sense::hover());
                    let hdr_rect =
                        Rect::from_min_size(row_rect.min, Vec2::new(HEADER_W, row_h));
                    let lane_rect = Rect::from_min_size(
                        Pos2::new(row_rect.left() + HEADER_W, row_rect.top()),
                        Vec2::new(lanes_w, row_h),
                    );

                    draw_track_header(ui, studio, tid, idx, track_count, hdr_rect);
                    draw_track_lane(ui, studio, interact, tid, lane_rect, tick_step);
                }

                if !has_any_clips && !studio.snap.recording {
                    ui.add_space(28.0);
                    ui.horizontal(|ui| {
                        ui.add_space(HEADER_W + (lanes_w * 0.5 - 180.0).max(20.0));
                        ui.label(
                            RichText::new("Drop an audio file here, press Record, or generate a sound.")
                                .color(p.muted),
                        );
                    });
                }
                ui.add_space(18.0);
            });
    });

    // Marker vertical guide lines across track lanes
    let markers = studio.project.markers.clone();
    let marker_guide_col = Color32::from_rgba_unmultiplied(p.accent.r(), p.accent.g(), p.accent.b(), 65);
    for m in &markers {
        let mx = lanes_x + ((m.time_secs - studio.scroll_secs) as f32) * studio.zoom_pps;
        if mx >= lanes_x && mx <= full_rect.right() {
            ui.painter().line_segment(
                [Pos2::new(mx, ruler_rect.bottom()), Pos2::new(mx, content_bottom)],
                Stroke::new(1.0, marker_guide_col),
            );
        }
    }

    // Playhead needle spanning ruler and tracks
    let ph_x = lanes_x + ((studio.snap.playhead_secs - studio.scroll_secs) as f32) * studio.zoom_pps;
    if ph_x >= lanes_x && ph_x <= full_rect.right() {
        let ph_col = if studio.snap.recording {
            Color32::from_rgb(0xD9, 0x45, 0x45)
        } else {
            p.accent
        };
        ui.painter().line_segment(
            [Pos2::new(ph_x, ruler_rect.top() + 8.0), Pos2::new(ph_x, content_bottom)],
            Stroke::new(1.6, ph_col),
        );
        let cap = vec![
            Pos2::new(ph_x - 5.5, ruler_rect.top() + 2.0),
            Pos2::new(ph_x + 5.5, ruler_rect.top() + 2.0),
            Pos2::new(ph_x + 5.5, ruler_rect.top() + 7.5),
            Pos2::new(ph_x, ruler_rect.top() + 13.0),
            Pos2::new(ph_x - 5.5, ruler_rect.top() + 7.5),
        ];
        ui.painter()
            .add(egui::Shape::convex_polygon(cap, ph_col, Stroke::NONE));
    }

    // Bottom horizontal scrollbar strip
    let sb_header_rect = Rect::from_min_max(
        Pos2::new(full_rect.left(), content_bottom),
        Pos2::new(lanes_x, full_rect.bottom()),
    );
    ui.painter().rect_filled(sb_header_rect, 0.0, p.sidebar_bg);
    ui.painter().line_segment(
        [sb_header_rect.right_top(), sb_header_rect.right_bottom()],
        Stroke::new(1.0, p.line),
    );
    ui.painter().line_segment(
        [sb_header_rect.left_top(), sb_header_rect.right_top()],
        Stroke::new(1.0, p.line),
    );

    let sb_strip = Rect::from_min_max(Pos2::new(lanes_x, content_bottom), full_rect.max);
    ui.painter().rect_filled(sb_strip, 0.0, p.view_bg);
    ui.painter().line_segment(
        [sb_strip.left_top(), sb_strip.right_top()],
        Stroke::new(1.0, p.line),
    );

    let rec_end = if studio.snap.recording {
        studio.rec_start_secs + studio.snap.live_rec_duration
    } else {
        0.0
    };
    let visible_dur = (lanes_w / studio.zoom_pps) as f64;
    let base_dur = studio
        .project
        .duration_secs()
        .max(rec_end)
        .max(studio.snap.playhead_secs)
        .max(12.0)
        + (visible_dur * 0.15).max(4.0);
    let content_dur = if interact.hscroll_drag_offset.is_some() {
        base_dur.max(visible_dur)
    } else {
        base_dur.max(studio.scroll_secs + visible_dur)
    };
    let max_scroll = (content_dur - visible_dur).max(0.0);

    let bar_rect = Rect::from_min_max(
        Pos2::new(sb_strip.left() + 6.0, sb_strip.top() + 3.0),
        Pos2::new(sb_strip.right() - 6.0, sb_strip.bottom() - 3.0),
    );
    ui.painter().rect_filled(
        bar_rect,
        CornerRadius::same(4),
        kit::mix(p.view_bg, p.line, 0.5),
    );

    if max_scroll > 0.01 && bar_rect.width() > 24.0 {
        let thumb_w =
            (bar_rect.width() * (visible_dur / content_dur) as f32).clamp(32.0, bar_rect.width());
        let travel = (bar_rect.width() - thumb_w).max(1.0);
        let frac_x = (studio.scroll_secs / max_scroll).clamp(0.0, 1.0) as f32;
        let thumb_x = bar_rect.left() + travel * frac_x;
        let thumb = Rect::from_min_size(
            Pos2::new(thumb_x, bar_rect.top()),
            Vec2::new(thumb_w, bar_rect.height()),
        );

        let sb_resp = ui.interact(
            bar_rect.expand2(Vec2::new(0.0, 3.0)),
            egui::Id::unique("timeline-hscroll"),
            Sense::click_and_drag(),
        );
        if (sb_resp.drag_started() || sb_resp.clicked())
            && let Some(pos) = sb_resp.interact_pointer_pos()
        {
            if thumb.expand(3.0).contains(pos) {
                interact.hscroll_drag_offset = Some(pos.x - thumb.left());
            } else {
                let new_left = (pos.x - thumb_w * 0.5 - bar_rect.left()).clamp(0.0, travel);
                studio.scroll_secs = (new_left as f64 / travel as f64) * max_scroll;
                interact.hscroll_drag_offset = Some(thumb_w * 0.5);
            }
        }
        if sb_resp.dragged()
            && let (Some(pos), Some(off)) =
                (sb_resp.interact_pointer_pos(), interact.hscroll_drag_offset)
        {
            let new_left = (pos.x - off - bar_rect.left()).clamp(0.0, travel);
            studio.scroll_secs = (new_left as f64 / travel as f64) * max_scroll;
        }
        if !sb_resp.dragged() && !ctx.input(|i| i.pointer.primary_down()) {
            interact.hscroll_drag_offset = None;
        }

        let dragging_sb = interact.hscroll_drag_offset.is_some();
        if dragging_sb {
            ctx.set_cursor_icon(CursorIcon::Grabbing);
        } else if sb_resp.hovered() {
            ctx.set_cursor_icon(CursorIcon::Grab);
        }
        let thumb_col = if dragging_sb {
            p.accent
        } else if sb_resp.hovered() {
            p.fg
        } else {
            p.muted
        };
        ui.painter()
            .rect_filled(thumb, CornerRadius::same(4), thumb_col);
    } else {
        interact.hscroll_drag_offset = None;
    }

    if !ctx.input(|i| i.pointer.primary_down()) {
        if matches!(interact.drag_mode, Some(DragMode::MoveMarker { .. })) {
            studio
                .project
                .markers
                .sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
            studio.dirty = true;
        }
        if interact.pushed_undo {
            studio.mark_audio_dirty();
        }
        interact.drag_mode = None;
        interact.pushed_undo = false;
    }
}

fn draw_ruler(
    ui: &mut Ui,
    studio: &mut Studio,
    interact: &mut TimelineInteraction,
    rect: Rect,
) -> f64 {
    let p = kit::palette(ui.ctx());
    ui.painter().rect_filled(rect, 0.0, p.card_bg);
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        Stroke::new(1.0, p.line),
    );

    if studio.project.loop_enabled && studio.project.loop_end > studio.project.loop_start {
        let x0 = rect.left() + ((studio.project.loop_start - studio.scroll_secs) as f32) * studio.zoom_pps;
        let x1 = rect.left() + ((studio.project.loop_end - studio.scroll_secs) as f32) * studio.zoom_pps;
        let lr = Rect::from_min_max(
            Pos2::new(x0.max(rect.left()), rect.top() + 2.0),
            Pos2::new(x1.min(rect.right()), rect.top() + 6.0),
        );
        if lr.width() > 2.0 {
            ui.painter().rect_filled(lr, CornerRadius::same(2), p.accent_bg);
        }
    }

    let min_px = 76.0f32;
    let raw_step = min_px / studio.zoom_pps;
    let step = [
        0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0,
        3600.0,
    ]
    .into_iter()
    .find(|&s| s >= raw_step as f64)
    .unwrap_or_else(|| (raw_step as f64 / 3600.0).ceil().max(1.0) * 3600.0);

    let start_t = (studio.scroll_secs / step).floor() * step;
    let end_t = studio.scroll_secs + (rect.width() / studio.zoom_pps) as f64 + step;
    let mut t = start_t;
    while t <= end_t {
        if t >= 0.0 {
            let x = rect.left() + ((t - studio.scroll_secs) as f32) * studio.zoom_pps;
            if x >= rect.left() && x <= rect.right() {
                ui.painter().line_segment(
                    [Pos2::new(x, rect.bottom() - 8.0), Pos2::new(x, rect.bottom())],
                    Stroke::new(1.0, p.muted),
                );
                ui.painter().text(
                    Pos2::new(x + 4.0, rect.center().y + 1.0),
                    egui::Align2::LEFT_CENTER,
                    format_tick(t),
                    FontId::monospace(10.5),
                    p.muted,
                );
            }
            let sub_x = x + (step as f32 * 0.5) * studio.zoom_pps;
            if sub_x >= rect.left() && sub_x <= rect.right() {
                ui.painter().line_segment(
                    [Pos2::new(sub_x, rect.bottom() - 4.0), Pos2::new(sub_x, rect.bottom())],
                    Stroke::new(0.8, p.line),
                );
            }
        }
        t += step;
    }

    // Clickable & nameable marker pills
    let markers = studio.project.markers.clone();
    let mut marker_hovered = false;
    let mut marker_clicked = false;
    for m in &markers {
        let x = rect.left() + ((m.time_secs - studio.scroll_secs) as f32) * studio.zoom_pps;
        if x >= rect.left() - 8.0 && x <= rect.right() {
            let is_editing = studio.editing_marker_id == Some(m.id);
            let galley = ui.painter().layout_no_wrap(
                m.label.clone(),
                FontId::proportional(10.0),
                p.accent_fg,
            );
            let pw = (galley.size().x + 12.0).clamp(32.0, 140.0);
            let flag = Rect::from_min_size(Pos2::new(x, rect.top() + 3.0), Vec2::new(pw, 15.0));
            let m_resp = ui.interact(
                flag,
                egui::Id::unique("marker-flag").with(m.id),
                Sense::click_and_drag(),
            );
            if m_resp.hovered() {
                marker_hovered = true;
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            }
            let is_dragging_this =
                matches!(interact.drag_mode, Some(DragMode::MoveMarker { marker_id }) if marker_id == m.id);
            let bg = if is_editing || is_dragging_this || m_resp.hovered() {
                p.accent
            } else {
                p.accent_bg
            };
            ui.painter().rect_filled(flag, CornerRadius::same(4), bg);
            if is_editing || is_dragging_this {
                ui.painter().rect_stroke(
                    flag,
                    CornerRadius::same(4),
                    Stroke::new(1.2, p.fg),
                    egui::StrokeKind::Inside,
                );
            }
            ui.painter().galley(
                flag.left_center() + Vec2::new(6.0, -galley.size().y * 0.5),
                galley,
                p.accent_fg,
            );
            let mid = m.id;
            let mtime = m.time_secs;
            if m_resp.drag_started_by(egui::PointerButton::Primary) {
                studio.push_history("Move marker");
                interact.drag_mode = Some(DragMode::MoveMarker { marker_id: mid });
                interact.pushed_undo = true;
                studio.editing_marker_id = None;
                studio.focus_marker_input = false;
                marker_clicked = true;
            } else if m_resp
                .clone()
                .on_hover_text(format!(
                    "{} ({}) — drag to move · click to edit",
                    m.label,
                    format_time(mtime)
                ))
                .clicked()
            {
                studio.actions.push(Action::JumpToMarker(mtime));
                studio.editing_marker_id = Some(mid);
                studio.focus_marker_input = true;
                marker_clicked = true;
            }
            m_resp.context_menu(|ui| {
                if ui.button("Rename / move marker").clicked() {
                    studio.editing_marker_id = Some(mid);
                    studio.focus_marker_input = true;
                    ui.close();
                }
                if ui.button("Jump playhead here").clicked() {
                    studio.actions.push(Action::JumpToMarker(mtime));
                    ui.close();
                }
                ui.separator();
                if ui.button("Delete marker").clicked() {
                    studio.actions.push(Action::DeleteMarker(mid));
                    ui.close();
                }
            });
        }
    }

    if let Some(DragMode::MoveMarker { marker_id }) = interact.drag_mode
        && ui.ctx().input(|i| i.pointer.primary_down())
        && let Some(pos) = ui.ctx().pointer_latest_pos()
    {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        let secs = (studio.scroll_secs + ((pos.x - rect.left()) / studio.zoom_pps) as f64).max(0.0);
        if let Some(m) = studio.project.markers.iter_mut().find(|m| m.id == marker_id) {
            m.time_secs = secs;
            studio.dirty = true;
        }
    }

    let resp = ui.interact(rect, egui::Id::unique("thrum-ruler"), Sense::click_and_drag());
    if !marker_hovered
        && !marker_clicked
        && !matches!(interact.drag_mode, Some(DragMode::MoveMarker { .. }))
        && (resp.drag_started_by(egui::PointerButton::Primary) || resp.clicked())
    {
        if let Some(pos) = resp.interact_pointer_pos() {
            let secs = (studio.scroll_secs + ((pos.x - rect.left()) / studio.zoom_pps) as f64).max(0.0);
            if studio.tool == ToolKind::Marker && resp.clicked() {
                studio.actions.push(Action::Seek(secs));
                studio.actions.push(Action::AddMarkerAt(secs));
            } else {
                studio.actions.push(Action::Seek(secs));
                interact.drag_mode = Some(DragMode::ScrubPlayhead);
            }
        }
    } else if matches!(interact.drag_mode, Some(DragMode::ScrubPlayhead))
        && resp.dragged()
        && let Some(pos) = ui.ctx().pointer_latest_pos()
    {
        let secs = (studio.scroll_secs + ((pos.x - rect.left()) / studio.zoom_pps) as f64).max(0.0);
        studio.engine.seek_secs(secs);
    }

    // Floating inline rename & move popover for whichever marker is currently being edited
    if let Some(edit_id) = studio.editing_marker_id {
        let playhead = studio.snap.playhead_secs;
        let mut close_popover = false;
        let mut delete_marker = false;
        let mut move_to: Option<f64> = None;
        let mut resort = false;
        let found = if let Some(m) = studio.project.markers.iter_mut().find(|m| m.id == edit_id) {
            let x = rect.left() + ((m.time_secs - studio.scroll_secs) as f32) * studio.zoom_pps;
            let px = x.clamp(rect.left() + 4.0, (rect.right() - 280.0).max(rect.left() + 4.0));
            egui::Area::new(egui::Id::unique("marker-rename-popover"))
                .order(egui::Order::Foreground)
                .fixed_pos(Pos2::new(px, rect.bottom() + 4.0))
                .show(ui.ctx(), |ui| {
                    egui::Frame::new()
                        .fill(p.popover_bg)
                        .stroke(Stroke::new(1.0, p.accent))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(egui::Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(264.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Edit marker").strong().size(12.0));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format_time(m.time_secs))
                                            .monospace()
                                            .size(11.0)
                                            .color(p.muted),
                                    );
                                });
                            });
                            ui.add_space(6.0);
                            let te = ui.add(
                                egui::TextEdit::singleline(&mut m.label)
                                    .desired_width(254.0)
                                    .hint_text("e.g. Intro, Verse, Retake…"),
                            );
                            if studio.focus_marker_input {
                                te.request_focus();
                                studio.focus_marker_input = false;
                            }
                            if te.changed() {
                                studio.dirty = true;
                            }
                            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                close_popover = true;
                            }
                            ui.add_space(6.0);
                            let (req_t, drag_changed) = crate::header::show_marker_move_strip(
                                ui,
                                &mut m.time_secs,
                                playhead,
                                &p,
                            );
                            if req_t.is_some() {
                                move_to = req_t;
                            }
                            if drag_changed {
                                studio.dirty = true;
                                resort = true;
                            }
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                if ui.small_button(icons::TRASH).on_hover_text("Delete marker").clicked() {
                                    delete_marker = true;
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if kit::suggested_button(ui, "Done").clicked() {
                                        close_popover = true;
                                    }
                                });
                            });
                        });
                });
            if close_popover && m.label.trim().is_empty() {
                m.label = "Marker".into();
            }
            true
        } else {
            false
        };

        if !found {
            studio.editing_marker_id = None;
            studio.focus_marker_input = false;
        } else {
            if resort {
                studio
                    .project
                    .markers
                    .sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
            }
            if let Some(new_t) = move_to {
                studio.actions.push(Action::MoveMarker(edit_id, new_t));
            }
            if close_popover {
                studio.editing_marker_id = None;
                studio.focus_marker_input = false;
            }
            if delete_marker {
                studio.actions.push(Action::DeleteMarker(edit_id));
            }
        }
    }

    step
}

fn draw_track_header(
    ui: &mut Ui,
    studio: &mut Studio,
    tid: u64,
    idx: usize,
    total_tracks: usize,
    rect: Rect,
) {
    let p = kit::palette(ui.ctx());
    let selected = studio.selected_track_id == Some(tid);
    let bg = if selected {
        kit::mix(p.sidebar_bg, p.accent_bg, if p.dark { 0.11 } else { 0.06 })
    } else {
        p.sidebar_bg
    };

    ui.painter().rect_filled(rect, 0.0, bg);
    ui.painter().line_segment([rect.right_top(), rect.right_bottom()], Stroke::new(1.0, p.line));
    ui.painter().line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0, p.line));

    let color_idx = studio.project.track(tid).map(|t| t.color_idx).unwrap_or(0);
    let stripe_col = track_color(color_idx);
    let stripe_r = Rect::from_min_size(
        Pos2::new(rect.left() + 6.0, rect.top() + 8.0),
        Vec2::new(4.0, rect.height() - 16.0),
    );
    ui.painter().rect_filled(stripe_r, CornerRadius::same(2), stripe_col);

    let click_bg = ui.interact(rect, egui::Id::unique("track-hdr").with(tid), Sense::click());
    if click_bg.clicked() {
        studio.selected_track_id = Some(tid);
    }

    let inner = rect.shrink2(Vec2::new(12.0, 8.0));
    let meter_w = 7.0f32;
    let controls_rect = Rect::from_min_max(
        Pos2::new(inner.left() + 6.0, inner.top()),
        Pos2::new(inner.right() - meter_w - 8.0, inner.bottom()),
    );
    let meter_rect = Rect::from_min_max(
        Pos2::new(inner.right() - meter_w, inner.top() + 2.0),
        Pos2::new(inner.right(), inner.bottom() - 2.0),
    );

    // Sleek vertical track peak meter
    let peak = studio.snap.track_peaks.get(&tid).copied().unwrap_or(0.0);
    ui.painter().rect_filled(meter_rect, CornerRadius::same(3), p.view_bg);
    let db = thrum_core::model::linear_to_db(peak).clamp(-60.0, 0.0);
    let norm = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    if norm > 0.01 {
        let fh = meter_rect.height() * norm;
        let fill_r = Rect::from_min_max(
            Pos2::new(meter_rect.left(), meter_rect.bottom() - fh),
            meter_rect.right_bottom(),
        );
        let mcol = if db > -1.0 {
            Color32::from_rgb(0xD9, 0x53, 0x4F)
        } else {
            stripe_col
        };
        ui.painter().rect_filled(fill_r, CornerRadius::same(3), mcol);
    }

    let renaming = studio.renaming_track_id == Some(tid);

    ui.scope_builder(egui::UiBuilder::new().max_rect(controls_rect), |ui| {
        ui.set_clip_rect(controls_rect);
        ui.spacing_mut().item_spacing.y = 5.0;
        let Some(track) = studio.project.track_mut(tid) else {
            return;
        };

        // Row 1: Clean track title + overflow menu
        let mut toggle_collapse = false;
        let collapsed_now = track.collapsed;
        ui.horizontal(|ui| {
            if renaming {
                let te = ui.add(
                    egui::TextEdit::singleline(&mut track.name)
                        .desired_width(142.0)
                        .font(FontId::proportional(13.0)),
                );
                if te.changed() {
                    studio.dirty = true;
                }
                if te.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    if track.name.trim().is_empty() {
                        track.name = format!("Track {}", idx + 1);
                    }
                    studio.renaming_track_id = None;
                }
            } else {
                let lbl = ui
                    .add(
                        egui::Label::new(RichText::new(&track.name).strong().size(13.5))
                            .truncate()
                            .sense(Sense::click()),
                    )
                    .on_hover_text("Click to rename track");
                if lbl.clicked() {
                    studio.selected_track_id = Some(tid);
                    studio.renaming_track_id = Some(tid);
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let menu_btn = kit::icon_button_sized(ui, icons::LIST, "Track options", 14.0, true, None);
                egui::Popup::menu(&menu_btn).show(|ui| {
                    if ui.button("Rename track").clicked() {
                        studio.renaming_track_id = Some(tid);
                        ui.close();
                    }
                    if idx > 0 && ui.button("Move up").clicked() {
                        studio.actions.push(Action::MoveTrack(tid, -1));
                        ui.close();
                    }
                    if idx + 1 < total_tracks && ui.button("Move down").clicked() {
                        studio.actions.push(Action::MoveTrack(tid, 1));
                        ui.close();
                    }
                    let lbl = if collapsed_now { "Expand track" } else { "Collapse track" };
                    if ui.button(lbl).clicked() {
                        toggle_collapse = true;
                        ui.close();
                    }
                    if total_tracks > 1 {
                        ui.separator();
                        if ui.button("Delete track").clicked() {
                            studio.actions.push(Action::DeleteTrack(tid));
                            ui.close();
                        }
                    }
                });
            });
        });

        let Some(track) = studio.project.track_mut(tid) else {
            return;
        };
        if toggle_collapse {
            track.collapsed = !track.collapsed;
        }

        let active_fx = !track.fx.bypass_all;
        let badges = [
            (
                "VOX",
                active_fx
                    && (track.fx.voice_tone_enabled
                        || track.fx.deess_enabled
                        || track.fx.gate_enabled
                        || track.fx.leveler_enabled),
            ),
            ("NR", active_fx && track.fx.noise_enabled),
            ("EQ", active_fx && track.fx.eq_enabled),
            (
                "FX",
                active_fx
                    && (track.fx.echo_enabled
                        || track.fx.reverb_enabled
                        || track.fx.hpf_enabled
                        || track.fx.hum_filter != HumFilter::Off),
            ),
        ];
        let active_count = badges.iter().filter(|(_, on)| *on).count();
        let draw_badge = |ui: &mut Ui, tag: &str| {
            egui::Frame::new()
                .fill(kit::mix(p.card_bg, p.accent_bg, if p.dark { 0.25 } else { 0.16 }))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(egui::Margin::symmetric(5, 1))
                .show(ui, |ui| {
                    ui.label(RichText::new(tag).size(9.5).strong().color(p.accent));
                });
        };

        // Row 2: M / S / R toggles (+ compact summary badge only when collapsed)
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if pill_toggle(ui, "M", track.mute, Color32::from_rgb(0xC9, 0x8B, 0x2E), "Mute track").clicked() {
                track.mute = !track.mute;
                studio.sync_pending = true;
                studio.dirty = true;
            }
            if pill_toggle(ui, "S", track.solo, p.accent_bg, "Solo track").clicked() {
                track.solo = !track.solo;
                studio.sync_pending = true;
                studio.dirty = true;
            }
            if pill_toggle(ui, "R", track.armed, Color32::from_rgb(0xD9, 0x45, 0x45), "Arm track for recording").clicked() {
                track.armed = !track.armed;
                studio.dirty = true;
            }
            if track.collapsed && active_count > 0 {
                ui.add_space(4.0);
                let summary = if active_count == 1 {
                    "FX".to_string()
                } else {
                    format!("FX·{active_count}")
                };
                draw_badge(ui, &summary);
            }
        });

        // Row 3: Constrained Volume & Pan sliders (slim, never overflow!)
        if !track.collapsed {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let mut vol = track.gain_db;
                let vol_tip = format!("Track volume: {vol:+.1} dB");
                if slim_slider(
                    ui,
                    &mut vol,
                    -48.0..=12.0,
                    76.0,
                    false,
                    &vol_tip,
                ) {
                    track.gain_db = vol;
                    studio.sync_pending = true;
                    studio.dirty = true;
                }
                ui.label(
                    RichText::new(format!("{vol:+.0}"))
                        .monospace()
                        .size(10.5)
                        .color(p.muted),
                );

                ui.add_space(2.0);
                let mut pan = track.pan;
                if slim_slider(
                    ui,
                    &mut pan,
                    -1.0..=1.0,
                    44.0,
                    false,
                    "Stereo pan (Left / Center / Right)",
                ) {
                    track.pan = pan;
                    studio.sync_pending = true;
                    studio.dirty = true;
                }
                let pan_txt = if pan.abs() < 0.04 {
                    "C".to_string()
                } else if pan < 0.0 {
                    format!("L{:.0}", -pan * 100.0)
                } else {
                    format!("R{:.0}", pan * 100.0)
                };
                ui.label(RichText::new(pan_txt).monospace().size(10.5).color(p.muted));
            });

            if active_count > 0 {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for (tag, on) in badges {
                        if on {
                            draw_badge(ui, tag);
                        }
                    }
                });
            }
        }
    });
}

fn draw_track_lane(
    ui: &mut Ui,
    studio: &mut Studio,
    interact: &mut TimelineInteraction,
    tid: u64,
    rect: Rect,
    tick_step: f64,
) {
    let p = kit::palette(ui.ctx());
    let selected_track = studio.selected_track_id == Some(tid);
    let lane_bg = if selected_track {
        kit::mix(p.view_bg, p.accent_bg, if p.dark { 0.04 } else { 0.025 })
    } else {
        p.view_bg
    };
    ui.painter().rect_filled(rect, 0.0, lane_bg);
    ui.painter().line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0, p.line));

    // Subtle vertical time gridlines matching ruler
    let grid_col = kit::mix(lane_bg, p.line, 0.45);
    let start_t = (studio.scroll_secs / tick_step).floor() * tick_step;
    let end_t = studio.scroll_secs + (rect.width() / studio.zoom_pps) as f64 + tick_step;
    let mut t = start_t;
    while t <= end_t {
        if t >= 0.0 {
            let gx = rect.left() + ((t - studio.scroll_secs) as f32) * studio.zoom_pps;
            if gx > rect.left() && gx < rect.right() {
                ui.painter().line_segment(
                    [Pos2::new(gx, rect.top()), Pos2::new(gx, rect.bottom())],
                    Stroke::new(0.6, grid_col),
                );
            }
        }
        t += tick_step;
    }

    // Center zero hairline
    ui.painter().line_segment(
        [Pos2::new(rect.left(), rect.center().y), Pos2::new(rect.right(), rect.center().y)],
        Stroke::new(0.6, kit::mix(p.line, lane_bg, 0.55)),
    );

    let Some(track) = studio.project.track(tid).cloned() else {
        return;
    };
    let accent_col = track_color(track.color_idx);

    // Draw clips
    for clip in &track.clips {
        let x0 = rect.left() + ((clip.start_secs - studio.scroll_secs) as f32) * studio.zoom_pps;
        let x1 = rect.left() + ((clip.end_secs() - studio.scroll_secs) as f32) * studio.zoom_pps;
        if x1 < rect.left() || x0 > rect.right() {
            continue;
        }
        let clip_rect = Rect::from_min_max(
            Pos2::new(x0, rect.top() + 5.0),
            Pos2::new(x1.max(x0 + 8.0), rect.bottom() - 5.0),
        );
        let vis_rect = clip_rect.intersect(rect);
        let is_sel = studio.is_clip_selected(clip.id);
        let in_group =
            studio.selected_clip_ids.len() > 1 && studio.selected_clip_ids.contains(&clip.id);
        let body_fill = clip_fill(track.color_idx, is_sel, &p);
        let border = clip_stroke(track.color_idx, is_sel, &p);

        ui.painter().rect_filled(vis_rect, CornerRadius::same(10), body_fill);

        let hdr_h = 22.0f32;
        let hdr_rect = Rect::from_min_max(
            vis_rect.min,
            Pos2::new(vis_rect.right(), (vis_rect.top() + hdr_h).min(vis_rect.bottom())),
        );
        ui.painter().rect_filled(
            hdr_rect,
            CornerRadius {
                nw: 10,
                ne: 10,
                sw: 0,
                se: 0,
            },
            kit::mix(accent_col, p.card_bg, if p.dark { 0.58 } else { 0.65 }),
        );
        if vis_rect.width() > 42.0 {
            ui.painter().with_clip_rect(hdr_rect).text(
                Pos2::new(vis_rect.left() + 9.0, hdr_rect.center().y),
                egui::Align2::LEFT_CENTER,
                &clip.name,
                FontId::proportional(11.5),
                p.fg,
            );
        }
        if vis_rect.width() > 110.0 {
            let meta = if in_group {
                format!("GRP · {:.1}s", clip.duration_secs)
            } else {
                format!("{:.1}s", clip.duration_secs)
            };
            ui.painter().with_clip_rect(hdr_rect).text(
                Pos2::new(vis_rect.right() - 8.0, hdr_rect.center().y),
                egui::Align2::RIGHT_CENTER,
                meta,
                FontId::monospace(10.0),
                if in_group { p.accent } else { p.muted },
            );
        }

        let wave_rect = Rect::from_min_max(
            Pos2::new(clip_rect.left(), clip_rect.top() + hdr_h + 2.0),
            Pos2::new(clip_rect.right(), clip_rect.bottom() - 3.0),
        );
        let wave_vis = wave_rect.intersect(rect);
        if let Some(asset) = studio.assets.get(clip.asset_id) {
            let track_gain = db_to_linear(track.gain_db);
            match studio.view_mode {
                ViewMode::Waveform => {
                    draw_clip_waveform(
                        ui,
                        clip,
                        asset,
                        wave_rect,
                        wave_vis,
                        accent_col,
                        p.dark,
                        track_gain,
                        studio.waveform_zoom,
                    );
                }
                ViewMode::Spectrogram => {
                    draw_clip_spectrogram(
                        ui,
                        &mut studio.spectrogram_cache,
                        clip,
                        asset,
                        wave_rect,
                        wave_vis,
                        accent_col,
                    );
                }
            }
        }

        draw_fade_overlays(ui, clip, wave_rect, studio.zoom_pps, border.color);
        if studio.show_automation
            && (!clip.automation.is_empty()
                || is_sel
                || ui
                    .ctx()
                    .pointer_hover_pos()
                    .is_some_and(|hp| vis_rect.contains(hp)))
        {
            draw_clip_automation(ui, clip, wave_rect, rect, studio.scroll_secs, studio.zoom_pps);
        }
        ui.painter()
            .rect_stroke(vis_rect, CornerRadius::same(10), border, egui::StrokeKind::Inside);
    }

    // Automatic equal-power crossfade overlays when clips overlap on the same track
    if studio.project.auto_crossfade {
        let gold = Color32::from_rgb(0xE8, 0xB8, 0x56);
        for (_, _, ov_s, ov_e) in track_crossfade_overlaps(&track.clips) {
            let x0 = rect.left() + ((ov_s - studio.scroll_secs) as f32) * studio.zoom_pps;
            let x1 = rect.left() + ((ov_e - studio.scroll_secs) as f32) * studio.zoom_pps;
            let ov_rect = Rect::from_min_max(
                Pos2::new(x0, rect.top() + 5.0),
                Pos2::new(x1, rect.bottom() - 5.0),
            )
            .intersect(rect);
            if ov_rect.width() > 2.0 {
                ui.painter().rect_filled(
                    ov_rect,
                    CornerRadius::same(4),
                    Color32::from_rgba_unmultiplied(gold.r(), gold.g(), gold.b(), 30),
                );
                let steps = 14usize;
                let mut out_pts = Vec::with_capacity(steps + 1);
                let mut in_pts = Vec::with_capacity(steps + 1);
                let top_y = ov_rect.top() + 24.0;
                let bot_y = (ov_rect.bottom() - 4.0).max(top_y + 8.0);
                for s in 0..=steps {
                    let u = s as f32 / steps as f32;
                    let px = x0 + (x1 - x0) * u;
                    let g_out = (u * std::f32::consts::FRAC_PI_2).cos();
                    let g_in = (u * std::f32::consts::FRAC_PI_2).sin();
                    out_pts.push(Pos2::new(px, bot_y - g_out * (bot_y - top_y)));
                    in_pts.push(Pos2::new(px, bot_y - g_in * (bot_y - top_y)));
                }
                ui.painter()
                    .with_clip_rect(ov_rect)
                    .add(egui::Shape::line(out_pts, Stroke::new(1.5, gold)));
                ui.painter()
                    .with_clip_rect(ov_rect)
                    .add(egui::Shape::line(in_pts, Stroke::new(1.5, gold)));
                if ov_rect.width() > 26.0 {
                    ui.painter().text(
                        Pos2::new(ov_rect.center().x, ov_rect.top() + 12.0),
                        egui::Align2::CENTER_CENTER,
                        "XF",
                        FontId::monospace(9.5),
                        gold,
                    );
                }
            }
        }
    }

    // Live recording clip preview
    if studio.snap.recording && studio.rec_track_id == Some(tid) {
        let dur = studio.snap.live_rec_duration.max(0.05);
        let x0 = rect.left() + ((studio.rec_start_secs - studio.scroll_secs) as f32) * studio.zoom_pps;
        let x1 = rect.left() + ((studio.rec_start_secs + dur - studio.scroll_secs) as f32) * studio.zoom_pps;
        let rec_rect = Rect::from_min_max(
            Pos2::new(x0.max(rect.left()), rect.top() + 5.0),
            Pos2::new(x1.min(rect.right()).max(x0.max(rect.left()) + 8.0), rect.bottom() - 5.0),
        );
        let red = Color32::from_rgb(0xD9, 0x45, 0x45);
        let full_w = (x1 - x0).max(1.0);
        ui.painter()
            .rect_filled(rec_rect, CornerRadius::same(10), kit::mix(p.card_bg, red, 0.22));
        ui.painter()
            .rect_stroke(rec_rect, CornerRadius::same(10), Stroke::new(1.5, red), egui::StrokeKind::Inside);
        let peaks = &studio.snap.live_rec_peaks;
        if !peaks.is_empty() && rec_rect.width() > 4.0 {
            let cy = rec_rect.center().y;
            let hh = rec_rect.height() * 0.44;
            let cols = (rec_rect.width() as usize).max(1);
            for c in 0..cols {
                let x = rec_rect.left() + c as f32;
                let frac0 = ((x - x0) / full_w).clamp(0.0, 0.9999);
                let frac1 = ((x + 1.0 - x0) / full_w).clamp(frac0, 1.0);
                let p0 = ((frac0 * peaks.len() as f32).floor() as usize).min(peaks.len() - 1);
                let p1 = ((frac1 * peaks.len() as f32).ceil() as usize).clamp(p0 + 1, peaks.len());
                let raw_pk = peaks[p0..p1].iter().copied().fold(0.0f32, f32::max);
                let disp = wave_display_amp(raw_pk, studio.waveform_zoom);
                if disp > 0.0 {
                    let pk = (disp * hh).max(1.5);
                    ui.painter().line_segment(
                        [Pos2::new(x, cy - pk), Pos2::new(x, cy + pk)],
                        Stroke::new(1.0, red),
                    );
                }
            }
        }
        if studio.snap.recording_paused && rec_rect.width() > 54.0 {
            let badge = Rect::from_min_size(rec_rect.min + Vec2::new(6.0, 5.0), Vec2::new(50.0, 16.0));
            ui.painter().rect_filled(badge, CornerRadius::same(4), red);
            ui.painter().text(
                badge.center(),
                egui::Align2::CENTER_CENTER,
                "PAUSED",
                FontId::proportional(9.5),
                Color32::WHITE,
            );
        }
    }

    // Time selection overlay
    if let Some(sel) = studio.selection.filter(|s| s.is_active())
        && sel.track_id.is_none_or(|id| id == tid)
    {
        let (sa, sb) = sel.normalized();
        let sx0 = rect.left() + ((sa - studio.scroll_secs) as f32) * studio.zoom_pps;
        let sx1 = rect.left() + ((sb - studio.scroll_secs) as f32) * studio.zoom_pps;
        let sr = Rect::from_min_max(Pos2::new(sx0, rect.top()), Pos2::new(sx1, rect.bottom()))
            .intersect(rect);
        if sr.width() > 1.0 {
            let sel_col = Color32::from_rgba_unmultiplied(
                p.accent_bg.r(),
                p.accent_bg.g(),
                p.accent_bg.b(),
                48,
            );
            ui.painter().rect_filled(sr, 0.0, sel_col);
            ui.painter().line_segment([sr.left_top(), sr.left_bottom()], Stroke::new(1.5, p.accent));
            ui.painter().line_segment([sr.right_top(), sr.right_bottom()], Stroke::new(1.5, p.accent));
        }
    }

    // Lane interactions
    let lane_resp = ui.interact(
        rect,
        egui::Id::unique("track-lane").with(tid),
        Sense::click_and_drag(),
    );
    let hover_pos = ui.ctx().pointer_hover_pos().filter(|pos| rect.contains(*pos));
    if let Some(pos) = hover_pos {
        if studio.tool == ToolKind::Razor {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            let hover_secs =
                (studio.scroll_secs + ((pos.x - rect.left()) / studio.zoom_pps) as f64).max(0.0);
            ui.painter().line_segment(
                [Pos2::new(pos.x, rect.top()), Pos2::new(pos.x, rect.bottom())],
                Stroke::new(2.0, p.accent),
            );
            let txt = format!("Split {}", format_time(hover_secs));
            let galley = ui.painter().layout_no_wrap(txt, FontId::monospace(10.5), p.accent_fg);
            let pill_w = galley.size().x + 12.0;
            let px = if pos.x + 8.0 + pill_w > rect.right() {
                pos.x - pill_w - 8.0
            } else {
                pos.x + 8.0
            };
            let pill = Rect::from_min_size(
                Pos2::new(px, rect.top() + 8.0),
                Vec2::new(pill_w, 18.0),
            );
            ui.painter().rect_filled(pill, CornerRadius::same(5), p.accent_bg);
            ui.painter().galley(pill.center() - galley.size() * 0.5, galley, p.accent_fg);
        } else if studio.tool == ToolKind::Hand {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        } else if studio.show_automation
            && studio.tool == ToolKind::Select
            && let Some((_, _, gain_db)) =
                hit_automation_point(&track.clips, rect, studio.scroll_secs, studio.zoom_pps, pos)
        {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
            let txt = format!("{gain_db:+.1} dB");
            let galley = ui.painter().layout_no_wrap(txt, FontId::monospace(10.0), p.accent_fg);
            let pill = Rect::from_center_size(
                Pos2::new(pos.x, (pos.y - 18.0).max(rect.top() + 12.0)),
                Vec2::new(galley.size().x + 10.0, 16.0),
            );
            ui.painter().rect_filled(pill, CornerRadius::same(4), p.accent_bg);
            ui.painter().galley(pill.center() - galley.size() * 0.5, galley, p.accent_fg);
        } else if studio.show_automation
            && studio.tool == ToolKind::Select
            && hit_automation_line(
                &track.clips,
                rect,
                studio.scroll_secs,
                studio.zoom_pps,
                studio.selected_clip_id,
                ui.ctx().input(|i| i.modifiers.alt),
                pos,
            )
            .is_some()
        {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        } else if let Some(hit) =
            hit_test_clip(&track.clips, rect, studio.scroll_secs, studio.zoom_pps, pos)
        {
            match hit {
                ClipHit::LeftEdge(_) | ClipHit::RightEdge(_) => {
                    ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                }
                ClipHit::FadeIn(_) | ClipHit::FadeOut(_) | ClipHit::Header(_) => {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                ClipHit::Body(_) => {
                    ui.ctx().set_cursor_icon(CursorIcon::Text);
                }
            }
        }
    }

    if lane_resp.secondary_clicked()
        && let Some(pos) = lane_resp.interact_pointer_pos()
    {
        let secs = (studio.scroll_secs + ((pos.x - rect.left()) / studio.zoom_pps) as f64).max(0.0);
        interact.context_secs = secs;
        studio.selected_track_id = Some(tid);
        let hit_cid = hit_test_clip(&track.clips, rect, studio.scroll_secs, studio.zoom_pps, pos)
            .map(|h| match h {
                ClipHit::Header(id)
                | ClipHit::LeftEdge(id)
                | ClipHit::RightEdge(id)
                | ClipHit::FadeIn(id)
                | ClipHit::FadeOut(id)
                | ClipHit::Body(id) => id,
            });
        interact.context_clip_id = hit_cid;
        interact.context_gain_db = y_to_gain_db(pos.y, clip_wave_rect(rect.left(), rect.right(), rect));
        if let Some(cid) = hit_cid
            && !studio.is_clip_selected(cid)
        {
            studio.select_single_clip(cid);
        }
    }

    let has_sel = studio.selection.is_some_and(|s| s.is_active());
    lane_resp.context_menu(|ui| {
        let can_split_here = track.clips.iter().any(|c| {
            let local = interact.context_secs - c.start_secs;
            local > 0.01 && (c.duration_secs - local) > 0.01
        });
        if ui
            .add_enabled(
                can_split_here,
                egui::Button::new(format!("{} Split clip here ({:.2}s)", icons::SCISSORS, interact.context_secs)),
            )
            .clicked()
        {
            studio.actions.push(Action::SplitAt(Some(tid), interact.context_secs));
            ui.close();
        }
        if ui.button("Split at playhead (S)").clicked() {
            studio.actions.push(Action::SplitAtPlayhead);
            ui.close();
        }
        if has_sel && ui.button("Split out selection").clicked() {
            studio.actions.push(Action::SplitSelection);
            ui.close();
        }
        if ui
            .button(format!("{} Add marker here", icons::BOOKMARK_SIMPLE))
            .clicked()
        {
            studio.actions.push(Action::AddMarkerAt(interact.context_secs));
            ui.close();
        }
        if has_sel {
            ui.separator();
            if ui.button("Ripple delete selection").clicked() {
                studio.actions.push(Action::DeleteSelected(true));
                ui.close();
            }
            if ui.button("Silence selection").clicked() {
                studio.actions.push(Action::SilenceSelection);
                ui.close();
            }
            if ui.button("Use selection as noise print").clicked() {
                studio.actions.push(Action::CaptureNoiseProfile);
                ui.close();
            }
        }
        if let Some(cid) = interact.context_clip_id {
            ui.separator();
            if let Some((_, c)) = studio.project.clip(cid).map(|(t, c)| (t.id, c.clone())) {
                let local = (interact.context_secs - c.start_secs).clamp(0.0, c.duration_secs);
                if ui
                    .button(format!("Add volume point ({:+.1} dB)", interact.context_gain_db))
                    .clicked()
                {
                    studio.push_history("Add volume point");
                    if let Some(cm) = studio.project.clip_mut(cid) {
                        cm.automation.push(AutomationPoint {
                            time_secs: local,
                            gain_db: interact.context_gain_db,
                        });
                        cm.automation.sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
                    }
                    studio.show_automation = true;
                    studio.engine.sync_project(&studio.project, &studio.assets);
                    ui.close();
                }
                if !c.automation.is_empty()
                    && ui.button("Reset clip volume curve").clicked()
                {
                    studio.actions.push(Action::ClearClipAutomation(cid));
                    ui.close();
                }
            }
            let group_n = studio.selected_group_ids().len();
            if group_n > 1 && studio.is_clip_selected(cid) {
                if ui
                    .button(format!("Duplicate {group_n} grouped clips (Ctrl+D)"))
                    .clicked()
                {
                    studio.actions.push(Action::DuplicateSelectedClip);
                    ui.close();
                }
                if ui
                    .button(format!("Delete {group_n} grouped clips (Del)"))
                    .clicked()
                {
                    studio.actions.push(Action::DeleteSelected(false));
                    ui.close();
                }
                if ui.button("Exit group selection").clicked() {
                    studio.actions.push(Action::UngroupClips);
                    ui.close();
                }
            } else {
                if ui.button("Duplicate clip (Ctrl+D)").clicked() {
                    studio.actions.push(Action::DuplicateSelectedClip);
                    ui.close();
                }
                if ui.button("Delete clip (Del)").clicked() {
                    studio.actions.push(Action::DeleteSelected(false));
                    ui.close();
                }
            }
        }
    });

    if studio.show_automation
        && studio.tool == ToolKind::Select
        && lane_resp.double_clicked()
        && let Some(pos) = lane_resp.interact_pointer_pos()
        && let Some((cid, pt_idx, _)) =
            hit_automation_point(&track.clips, rect, studio.scroll_secs, studio.zoom_pps, pos)
    {
        studio.push_history("Remove volume point");
        if let Some(c) = studio.project.clip_mut(cid)
            && pt_idx < c.automation.len()
        {
            c.automation.remove(pt_idx);
        }
        studio.engine.sync_project(&studio.project, &studio.assets);
    } else if studio.tool == ToolKind::Razor {
        if lane_resp.clicked()
            && let Some(pos) = lane_resp.interact_pointer_pos()
        {
            let secs =
                (studio.scroll_secs + ((pos.x - rect.left()) / studio.zoom_pps) as f64).max(0.0);
            studio.selected_track_id = Some(tid);
            studio.actions.push(Action::SplitAt(Some(tid), secs));
        }
    } else if lane_resp.drag_started_by(egui::PointerButton::Primary) || lane_resp.clicked() {
        if let Some(pos) = lane_resp.interact_pointer_pos() {
            let secs =
                (studio.scroll_secs + ((pos.x - rect.left()) / studio.zoom_pps) as f64).max(0.0);
            studio.selected_track_id = Some(tid);

            if studio.tool == ToolKind::Hand {
                interact.drag_mode = Some(DragMode::PanTimeline {
                    start_scroll: studio.scroll_secs,
                });
                interact.drag_start_x = pos.x;
            } else if studio.show_automation
                && let Some((cid, pt_idx, _)) =
                    hit_automation_point(&track.clips, rect, studio.scroll_secs, studio.zoom_pps, pos)
            {
                studio.selected_clip_id = Some(cid);
                interact.drag_mode = Some(DragMode::MoveAutomationPoint {
                    clip_id: cid,
                    point_idx: pt_idx,
                });
                interact.drag_start_x = pos.x;
                interact.pushed_undo = false;
            } else if studio.show_automation
                && let Some((cid, local_secs, gain_db)) = hit_automation_line(
                    &track.clips,
                    rect,
                    studio.scroll_secs,
                    studio.zoom_pps,
                    studio.selected_clip_id,
                    ui.ctx().input(|i| i.modifiers.alt),
                    pos,
                )
            {
                studio.selected_clip_id = Some(cid);
                studio.push_history("Add volume point");
                let mut new_idx = 0usize;
                if let Some(c) = studio.project.clip_mut(cid) {
                    c.automation.push(AutomationPoint {
                        time_secs: local_secs,
                        gain_db,
                    });
                    c.automation.sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
                    new_idx = c
                        .automation
                        .iter()
                        .position(|pt| (pt.time_secs - local_secs).abs() < 1e-6 && (pt.gain_db - gain_db).abs() < 1e-3)
                        .unwrap_or(0);
                }
                studio.sync_pending = true;
                interact.drag_mode = Some(DragMode::MoveAutomationPoint {
                    clip_id: cid,
                    point_idx: new_idx,
                });
                interact.drag_start_x = pos.x;
                interact.pushed_undo = true;
            } else if let Some(hit) =
                hit_test_clip(&track.clips, rect, studio.scroll_secs, studio.zoom_pps, pos)
            {
                let ctrl_held = ui.ctx().input(|i| i.modifiers.ctrl || i.modifiers.mac_cmd);
                let hit_cid = match hit {
                    ClipHit::Header(id)
                    | ClipHit::LeftEdge(id)
                    | ClipHit::RightEdge(id)
                    | ClipHit::FadeIn(id)
                    | ClipHit::FadeOut(id)
                    | ClipHit::Body(id) => id,
                };
                if ctrl_held {
                    if lane_resp.drag_started_by(egui::PointerButton::Primary) {
                        studio.toggle_clip_in_group(hit_cid);
                        studio.selection = None;
                    }
                } else {
                    match hit {
                        ClipHit::Header(cid) => {
                            if !(studio.selected_clip_ids.len() > 1 && studio.is_clip_selected(cid))
                            {
                                studio.select_single_clip(cid);
                            } else {
                                studio.selected_clip_id = Some(cid);
                            }
                            if let Some((_, c)) = studio.project.clip(cid) {
                                interact.drag_mode = Some(DragMode::MoveClip { clip_id: cid });
                                interact.drag_start_x = pos.x;
                                interact.drag_orig_val = c.start_secs;
                                interact.pushed_undo = false;
                                interact.drag_group_starts = studio
                                    .selected_group_ids()
                                    .into_iter()
                                    .filter_map(|id| {
                                        studio.project.clip(id).map(|(_, cl)| (id, cl.start_secs))
                                    })
                                    .collect();
                            }
                        }
                        ClipHit::LeftEdge(cid) => {
                            studio.select_single_clip(cid);
                            if let Some((_, c)) = studio.project.clip(cid) {
                                interact.drag_mode = Some(DragMode::TrimLeft { clip_id: cid });
                                interact.drag_start_x = pos.x;
                                interact.drag_orig_val = c.start_secs;
                                interact.drag_orig_dur = c.duration_secs;
                                interact.drag_orig_offset = c.source_offset_secs;
                                interact.pushed_undo = false;
                            }
                        }
                        ClipHit::RightEdge(cid) => {
                            studio.select_single_clip(cid);
                            if let Some((_, c)) = studio.project.clip(cid) {
                                interact.drag_mode = Some(DragMode::TrimRight { clip_id: cid });
                                interact.drag_start_x = pos.x;
                                interact.drag_orig_val = c.end_secs();
                                interact.pushed_undo = false;
                            }
                        }
                        ClipHit::FadeIn(cid) => {
                            studio.select_single_clip(cid);
                            if let Some((_, c)) = studio.project.clip(cid) {
                                interact.drag_mode = Some(DragMode::FadeIn { clip_id: cid });
                                interact.drag_start_x = pos.x;
                                interact.drag_orig_val = c.fade_in_secs;
                                interact.pushed_undo = false;
                            }
                        }
                        ClipHit::FadeOut(cid) => {
                            studio.select_single_clip(cid);
                            if let Some((_, c)) = studio.project.clip(cid) {
                                interact.drag_mode = Some(DragMode::FadeOut { clip_id: cid });
                                interact.drag_start_x = pos.x;
                                interact.drag_orig_val = c.fade_out_secs;
                                interact.pushed_undo = false;
                            }
                        }
                        ClipHit::Body(cid) => {
                            studio.select_single_clip(cid);
                            if lane_resp.clicked() {
                                studio.selection = None;
                                studio.engine.seek_secs(secs);
                            } else {
                                studio.selection = Some(TimeSelection {
                                    start_secs: secs,
                                    end_secs: secs,
                                    track_id: Some(tid),
                                });
                                interact.drag_mode = Some(DragMode::SelectRange {
                                    track_id: tid,
                                    anchor_secs: secs,
                                });
                            }
                        }
                    }
                }
            } else {
                let ctrl_held = ui.ctx().input(|i| i.modifiers.ctrl || i.modifiers.mac_cmd);
                if !ctrl_held {
                    studio.clear_clip_selection();
                }
                if lane_resp.clicked() {
                    studio.selection = None;
                    studio.engine.seek_secs(secs);
                } else {
                    studio.selection = Some(TimeSelection {
                        start_secs: secs,
                        end_secs: secs,
                        track_id: Some(tid),
                    });
                    interact.drag_mode = Some(DragMode::SelectRange {
                        track_id: tid,
                        anchor_secs: secs,
                    });
                }
            }
        }
    }

    if lane_resp.dragged()
        && let Some(pos) = ui.ctx().pointer_latest_pos()
        && let Some(mode) = interact.drag_mode
    {
        let dx_secs = ((pos.x - interact.drag_start_x) / studio.zoom_pps) as f64;
        match mode {
            DragMode::PanTimeline { start_scroll } => {
                studio.scroll_secs = (start_scroll - dx_secs).max(0.0);
            }
            DragMode::SelectRange {
                track_id,
                anchor_secs,
            } => {
                let secs =
                    (studio.scroll_secs + ((pos.x - rect.left()) / studio.zoom_pps) as f64).max(0.0);
                studio.selection = Some(TimeSelection {
                    start_secs: anchor_secs,
                    end_secs: secs,
                    track_id: Some(track_id),
                });
            }
            DragMode::MoveClip { clip_id } => {
                let is_group = interact.drag_group_starts.len() > 1;
                if !interact.pushed_undo && dx_secs.abs() > 0.005 {
                    studio.push_history(if is_group { "Move clip group" } else { "Move clip" });
                    interact.pushed_undo = true;
                }
                let excluded: Vec<u64> = if interact.drag_group_starts.is_empty() {
                    vec![clip_id]
                } else {
                    interact.drag_group_starts.iter().map(|(id, _)| *id).collect()
                };
                let mut next = (interact.drag_orig_val + dx_secs).max(0.0);
                if studio.project.snap_enabled {
                    next = snap_time_excluding(
                        &studio.project,
                        studio.snap.playhead_secs,
                        &excluded,
                        next,
                    );
                }
                if is_group {
                    let min_start = interact
                        .drag_group_starts
                        .iter()
                        .map(|(_, s)| *s)
                        .fold(f64::INFINITY, f64::min);
                    let delta = (next - interact.drag_orig_val).max(-min_start);
                    for &(gid, orig_s) in &interact.drag_group_starts {
                        if let Some(c) = studio.project.clip_mut(gid) {
                            c.start_secs = (orig_s + delta).max(0.0);
                        }
                    }
                    studio.sync_pending = true;
                } else if let Some(c) = studio.project.clip_mut(clip_id) {
                    c.start_secs = next;
                    studio.sync_pending = true;
                }
            }
            DragMode::TrimLeft { clip_id } => {
                if !interact.pushed_undo && dx_secs.abs() > 0.005 {
                    studio.push_history("Trim clip");
                    interact.pushed_undo = true;
                }
                if let Some(c) = studio.project.clip_mut(clip_id) {
                    c.start_secs = interact.drag_orig_val;
                    c.duration_secs = interact.drag_orig_dur;
                    c.source_offset_secs = interact.drag_orig_offset;
                    trim_clip_left(c, interact.drag_orig_val + dx_secs);
                    studio.sync_pending = true;
                }
            }
            DragMode::TrimRight { clip_id } => {
                if !interact.pushed_undo && dx_secs.abs() > 0.005 {
                    studio.push_history("Trim clip");
                    interact.pushed_undo = true;
                }
                let asset_dur = studio
                    .project
                    .clip(clip_id)
                    .and_then(|(_, c)| studio.assets.get(c.asset_id))
                    .map(|a| a.duration_secs())
                    .unwrap_or(600.0);
                if let Some(c) = studio.project.clip_mut(clip_id) {
                    trim_clip_right(c, interact.drag_orig_val + dx_secs, asset_dur);
                    studio.sync_pending = true;
                }
            }
            DragMode::FadeIn { clip_id } => {
                if !interact.pushed_undo && dx_secs.abs() > 0.005 {
                    studio.push_history("Adjust fade in");
                    interact.pushed_undo = true;
                }
                if let Some(c) = studio.project.clip_mut(clip_id) {
                    c.fade_in_secs =
                        (interact.drag_orig_val + dx_secs).clamp(0.0, c.duration_secs * 0.8);
                    studio.sync_pending = true;
                }
            }
            DragMode::FadeOut { clip_id } => {
                if !interact.pushed_undo && dx_secs.abs() > 0.005 {
                    studio.push_history("Adjust fade out");
                    interact.pushed_undo = true;
                }
                if let Some(c) = studio.project.clip_mut(clip_id) {
                    c.fade_out_secs =
                        (interact.drag_orig_val - dx_secs).clamp(0.0, c.duration_secs * 0.8);
                    studio.sync_pending = true;
                }
            }
            DragMode::MoveAutomationPoint { clip_id, point_idx } => {
                if !interact.pushed_undo {
                    studio.push_history("Edit volume curve");
                    interact.pushed_undo = true;
                }
                let wave_r = clip_wave_rect(rect.left(), rect.right(), rect);
                let next_db = y_to_gain_db(pos.y, wave_r);
                let abs_t = (studio.scroll_secs + ((pos.x - rect.left()) / studio.zoom_pps) as f64)
                    .max(0.0);
                if let Some(c) = studio.project.clip_mut(clip_id)
                    && point_idx < c.automation.len()
                {
                    let min_t = if point_idx > 0 {
                        c.automation[point_idx - 1].time_secs + 0.005
                    } else {
                        0.0
                    };
                    let max_t = if point_idx + 1 < c.automation.len() {
                        (c.automation[point_idx + 1].time_secs - 0.005).max(min_t)
                    } else {
                        c.duration_secs.max(min_t)
                    };
                    c.automation[point_idx].time_secs = (abs_t - c.start_secs).clamp(min_t, max_t);
                    c.automation[point_idx].gain_db = next_db;
                    studio.sync_pending = true;
                }
            }
            DragMode::ScrubPlayhead | DragMode::MoveMarker { .. } => {}
        }
    }
}

enum ClipHit {
    Header(u64),
    LeftEdge(u64),
    RightEdge(u64),
    FadeIn(u64),
    FadeOut(u64),
    Body(u64),
}

fn hit_test_clip(
    clips: &[thrum_core::model::Clip],
    lane_rect: Rect,
    scroll_secs: f64,
    zoom_pps: f32,
    pos: Pos2,
) -> Option<ClipHit> {
    for c in clips.iter().rev() {
        let x0 = lane_rect.left() + ((c.start_secs - scroll_secs) as f32) * zoom_pps;
        let x1 = lane_rect.left() + ((c.end_secs() - scroll_secs) as f32) * zoom_pps;
        if pos.x < x0 - 4.0 || pos.x > x1 + 4.0 {
            continue;
        }
        let fi_x = x0 + (c.fade_in_secs as f32) * zoom_pps;
        let fo_x = x1 - (c.fade_out_secs as f32) * zoom_pps;
        if (pos.x - fi_x).abs() < 7.0
            && pos.y < lane_rect.top() + 38.0
            && pos.y >= lane_rect.top() + 22.0
        {
            return Some(ClipHit::FadeIn(c.id));
        }
        if (pos.x - fo_x).abs() < 7.0
            && pos.y < lane_rect.top() + 38.0
            && pos.y >= lane_rect.top() + 22.0
        {
            return Some(ClipHit::FadeOut(c.id));
        }
        if (pos.x - x0).abs() <= 6.0 {
            return Some(ClipHit::LeftEdge(c.id));
        }
        if (pos.x - x1).abs() <= 6.0 {
            return Some(ClipHit::RightEdge(c.id));
        }
        if pos.y <= lane_rect.top() + 28.0 {
            return Some(ClipHit::Header(c.id));
        }
        return Some(ClipHit::Body(c.id));
    }
    None
}

fn snap_time_excluding(
    proj: &thrum_core::model::Project,
    playhead: f64,
    moving_ids: &[u64],
    candidate: f64,
) -> f64 {
    let tol = 0.08;
    let mut targets = vec![0.0, playhead];
    for m in &proj.markers {
        targets.push(m.time_secs);
    }
    for t in &proj.tracks {
        for c in &t.clips {
            if !moving_ids.contains(&c.id) {
                targets.push(c.start_secs);
                targets.push(c.end_secs());
            }
        }
    }
    for tg in targets {
        if (candidate - tg).abs() < tol {
            return tg;
        }
    }
    candidate
}

fn wave_display_amp(v: f32, wave_zoom: f32) -> f32 {
    let a = (v.abs() * wave_zoom).clamp(0.0, 1.0);
    if a < 5e-4 {
        0.0
    } else {
        a.powf(0.55)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_clip_waveform(
    ui: &mut Ui,
    clip: &thrum_core::model::Clip,
    asset: &thrum_core::model::AudioAsset,
    wave_rect: Rect,
    vis_rect: Rect,
    color: Color32,
    dark: bool,
    track_gain: f32,
    wave_zoom: f32,
) {
    if vis_rect.width() < 2.0 || vis_rect.height() < 8.0 || clip.duration_secs <= 0.001 {
        return;
    }
    let painter = ui.painter().with_clip_rect(vis_rect);
    let cy = wave_rect.center().y;
    let hh = wave_rect.height() * 0.47;
    let frames = asset.frames();
    if frames == 0 {
        return;
    }

    let baseline_col = Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        if dark { 55 } else { 45 },
    );
    painter.line_segment(
        [Pos2::new(vis_rect.left(), cy), Pos2::new(vis_rect.right(), cy)],
        Stroke::new(1.0, baseline_col),
    );

    let peak_fill = Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        if dark { 200 } else { 180 },
    );
    let rms_fill = Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        if dark { 250 } else { 235 },
    );

    let px_start = (vis_rect.left() - wave_rect.left()).max(0.0).floor() as usize;
    let px_end = (vis_rect.right() - wave_rect.left()).ceil() as usize;
    let total_w = wave_rect.width().max(1.0);

    for px in px_start..px_end {
        let t0 = (px as f64 / total_w as f64) * clip.duration_secs;
        let t1 = ((px + 1) as f64 / total_w as f64) * clip.duration_secs;
        let f0 = (((clip.source_offset_secs + t0) * asset.sample_rate as f64).floor() as usize)
            .min(frames - 1);
        let f1 = (((clip.source_offset_secs + t1) * asset.sample_rate as f64).ceil() as usize)
            .clamp(f0 + 1, frames);
        let bin = if f1 - f0 < 128 {
            let mut min_v = 0.0f32;
            let mut max_v = 0.0f32;
            let mut sum_sq = 0.0f32;
            let mut first = true;
            for f in f0..f1 {
                let l = asset.samples[f * 2];
                let r = asset.samples[f * 2 + 1];
                let f_min = l.min(r);
                let f_max = l.max(r);
                if first {
                    min_v = f_min;
                    max_v = f_max;
                    first = false;
                } else {
                    min_v = min_v.min(f_min);
                    max_v = max_v.max(f_max);
                }
                sum_sq += 0.5 * (l * l + r * r);
            }
            PeakBin {
                min: min_v,
                max: max_v,
                rms: (sum_sq / (f1 - f0).max(1) as f32).sqrt(),
            }
        } else {
            asset.peaks.query_range(f0, f1)
        };
        let gain = (clip.envelope_at(0.5 * (t0 + t1)) * track_gain).clamp(0.0, 4.0);
        let pos_a = wave_display_amp(bin.max.max(0.0) * gain, wave_zoom);
        let neg_a = wave_display_amp((-bin.min).max(0.0) * gain, wave_zoom);
        let any_a = wave_display_amp(bin.max.abs().max(bin.min.abs()) * gain, wave_zoom);

        let x = wave_rect.left() + px as f32 + 0.5;
        if any_a > 0.0 {
            let top_h = (pos_a * hh).max(1.5);
            let bot_h = (neg_a * hh).max(1.5);
            painter.line_segment(
                [Pos2::new(x, cy - top_h), Pos2::new(x, cy + bot_h)],
                Stroke::new(1.0, peak_fill),
            );
        }

        let rms_a = wave_display_amp(bin.rms * gain, wave_zoom);
        if rms_a > 0.0 {
            let r_h = (rms_a * hh).max(1.0);
            painter.line_segment(
                [Pos2::new(x, cy - r_h), Pos2::new(x, cy + r_h)],
                Stroke::new(1.0, rms_fill),
            );
        }
    }
}

fn draw_clip_spectrogram(
    ui: &mut Ui,
    cache: &mut std::collections::BTreeMap<(u64, usize), Vec<f32>>,
    clip: &thrum_core::model::Clip,
    asset: &thrum_core::model::AudioAsset,
    wave_rect: Rect,
    vis_rect: Rect,
    accent: Color32,
) {
    if vis_rect.width() < 4.0 || vis_rect.height() < 12.0 {
        return;
    }
    let cols = (wave_rect.width() / 4.0).round().clamp(16.0, 260.0) as usize;
    let rows = 28usize;
    let key = (clip.id, cols);
    let data = cache.entry(key).or_insert_with(|| {
        let frames = asset.frames();
        let f0 = ((clip.source_offset_secs * asset.sample_rate as f64).round() as usize).min(frames);
        let f1 = (((clip.source_offset_secs + clip.duration_secs) * asset.sample_rate as f64)
            .round() as usize)
            .clamp(f0, frames);
        compute_spectrogram(&asset.samples, asset.sample_rate, f0, f1, cols, rows)
    });

    let painter = ui.painter().with_clip_rect(vis_rect);
    let cw = wave_rect.width() / cols as f32;
    let rh = wave_rect.height() / rows as f32;
    for c in 0..cols {
        let x0 = wave_rect.left() + c as f32 * cw;
        if x0 + cw < vis_rect.left() || x0 > vis_rect.right() {
            continue;
        }
        for r in 0..rows {
            let v = data[c * rows + r];
            if v < 0.08 {
                continue;
            }
            let y0 = wave_rect.bottom() - (r + 1) as f32 * rh;
            let alpha = (v * 235.0).clamp(0.0, 255.0) as u8;
            let col = if v > 0.72 {
                Color32::from_rgba_unmultiplied(0xEF, 0xA8, 0x3B, alpha)
            } else {
                Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), alpha)
            };
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(x0, y0), Vec2::new(cw + 0.5, rh + 0.5)),
                0.0,
                col,
            );
        }
    }
}

fn draw_fade_overlays(
    ui: &mut Ui,
    clip: &thrum_core::model::Clip,
    wave_rect: Rect,
    zoom_pps: f32,
    col: Color32,
) {
    let steps = 12usize;
    let fi_px = (clip.fade_in_secs as f32) * zoom_pps;
    if fi_px > 2.0 {
        let x_end = (wave_rect.left() + fi_px).min(wave_rect.right());
        let mut pts = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let x = wave_rect.left() + (x_end - wave_rect.left()) * t;
            let e = match clip.fade_curve {
                FadeCurve::Linear => t,
                FadeCurve::Smooth => 0.5 - 0.5 * (t * std::f32::consts::PI).cos(),
            };
            let y = wave_rect.bottom() - (wave_rect.height() * e);
            pts.push(Pos2::new(x, y));
        }
        ui.painter().add(egui::Shape::line(pts, Stroke::new(1.5, col)));
        ui.painter()
            .circle_filled(Pos2::new(x_end, wave_rect.top() + 3.0), 3.5, col);
    }

    let fo_px = (clip.fade_out_secs as f32) * zoom_pps;
    if fo_px > 2.0 {
        let x_start = (wave_rect.right() - fo_px).max(wave_rect.left());
        let mut pts = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let x = x_start + (wave_rect.right() - x_start) * t;
            let e = match clip.fade_curve {
                FadeCurve::Linear => 1.0 - t,
                FadeCurve::Smooth => 0.5 + 0.5 * (t * std::f32::consts::PI).cos(),
            };
            let y = wave_rect.bottom() - (wave_rect.height() * e);
            pts.push(Pos2::new(x, y));
        }
        ui.painter().add(egui::Shape::line(pts, Stroke::new(1.5, col)));
        ui.painter()
            .circle_filled(Pos2::new(x_start, wave_rect.top() + 3.0), 3.5, col);
    }
}

fn clip_wave_rect(clip_left: f32, clip_right: f32, lane_rect: Rect) -> Rect {
    Rect::from_min_max(
        Pos2::new(clip_left, lane_rect.top() + 5.0 + 22.0 + 2.0),
        Pos2::new(clip_right, lane_rect.bottom() - 8.0),
    )
}

fn gain_db_to_y(gain_db: f32, wave_rect: Rect) -> f32 {
    let top = wave_rect.top() + 5.0;
    let bot = (wave_rect.bottom() - 5.0).max(top + 10.0);
    let zero_y = top + (bot - top) * 0.28;
    let db = gain_db.clamp(-36.0, 12.0);
    if db >= 0.0 {
        let t = (12.0 - db) / 12.0;
        top + t * (zero_y - top)
    } else {
        let t = (-db) / 36.0;
        zero_y + t * (bot - zero_y)
    }
}

fn y_to_gain_db(y: f32, wave_rect: Rect) -> f32 {
    let top = wave_rect.top() + 5.0;
    let bot = (wave_rect.bottom() - 5.0).max(top + 10.0);
    let zero_y = top + (bot - top) * 0.28;
    if y <= zero_y {
        let t = ((y - top) / (zero_y - top).max(1.0)).clamp(0.0, 1.0);
        12.0 - t * 12.0
    } else {
        let t = ((y - zero_y) / (bot - zero_y).max(1.0)).clamp(0.0, 1.0);
        -t * 36.0
    }
}

fn draw_clip_automation(
    ui: &mut Ui,
    clip: &Clip,
    wave_rect: Rect,
    lane_rect: Rect,
    scroll_secs: f64,
    zoom_pps: f32,
) {
    let gold = Color32::from_rgb(0xE8, 0xB8, 0x56);
    let has_pts = !clip.automation.is_empty();
    let line_col = if has_pts {
        gold
    } else {
        Color32::from_rgba_unmultiplied(gold.r(), gold.g(), gold.b(), 48)
    };
    let line_w = if has_pts { 1.6 } else { 1.0 };
    let mut poly = Vec::new();
    let x0 = lane_rect.left() + ((clip.start_secs - scroll_secs) as f32) * zoom_pps;
    let x1 = lane_rect.left() + ((clip.end_secs() - scroll_secs) as f32) * zoom_pps;
    if has_pts {
        poly.push(Pos2::new(x0, gain_db_to_y(clip.automation_db_at(0.0), wave_rect)));
        for pt in &clip.automation {
            let px = x0 + (pt.time_secs as f32) * zoom_pps;
            let py = gain_db_to_y(pt.gain_db, wave_rect);
            poly.push(Pos2::new(px, py));
        }
        poly.push(Pos2::new(
            x1,
            gain_db_to_y(clip.automation_db_at(clip.duration_secs), wave_rect),
        ));
    } else {
        let zy = gain_db_to_y(0.0, wave_rect);
        poly.push(Pos2::new(x0, zy));
        poly.push(Pos2::new(x1, zy));
    }
    let vis = wave_rect.intersect(lane_rect);
    ui.painter()
        .with_clip_rect(vis)
        .add(egui::Shape::line(poly, Stroke::new(line_w, line_col)));

    for pt in &clip.automation {
        let px = x0 + (pt.time_secs as f32) * zoom_pps;
        if px < lane_rect.left() - 6.0 || px > lane_rect.right() + 6.0 {
            continue;
        }
        let py = gain_db_to_y(pt.gain_db, wave_rect);
        let p = Pos2::new(px, py);
        ui.painter().circle_filled(p, 4.5, gold);
        ui.painter()
            .circle_stroke(p, 4.5, Stroke::new(1.2, Color32::from_rgb(0x18, 0x22, 0x1E)));
    }
}

fn hit_automation_point(
    clips: &[Clip],
    lane_rect: Rect,
    scroll_secs: f64,
    zoom_pps: f32,
    pos: Pos2,
) -> Option<(u64, usize, f32)> {
    let mut best: Option<(u64, usize, f32, f32)> = None;
    for c in clips {
        if c.automation.is_empty() {
            continue;
        }
        let x0 = lane_rect.left() + ((c.start_secs - scroll_secs) as f32) * zoom_pps;
        let x1 = lane_rect.left() + ((c.end_secs() - scroll_secs) as f32) * zoom_pps;
        let wave_r = clip_wave_rect(x0, x1, lane_rect);
        for (idx, pt) in c.automation.iter().enumerate() {
            let px = x0 + (pt.time_secs as f32) * zoom_pps;
            let py = gain_db_to_y(pt.gain_db, wave_r);
            let d = pos.distance(Pos2::new(px, py));
            if d <= 9.0 && best.is_none_or(|(_, _, _, bd)| d < bd) {
                best = Some((c.id, idx, pt.gain_db, d));
            }
        }
    }
    best.map(|(cid, idx, db, _)| (cid, idx, db))
}

fn hit_automation_line(
    clips: &[Clip],
    lane_rect: Rect,
    scroll_secs: f64,
    zoom_pps: f32,
    selected_clip_id: Option<u64>,
    alt_down: bool,
    pos: Pos2,
) -> Option<(u64, f64, f32)> {
    for c in clips.iter().rev() {
        let x0 = lane_rect.left() + ((c.start_secs - scroll_secs) as f32) * zoom_pps;
        let x1 = lane_rect.left() + ((c.end_secs() - scroll_secs) as f32) * zoom_pps;
        let wave_r = clip_wave_rect(x0, x1, lane_rect);
        if !wave_r.contains(pos) {
            continue;
        }
        let local = (scroll_secs + ((pos.x - lane_rect.left()) / zoom_pps) as f64 - c.start_secs)
            .clamp(0.0, c.duration_secs);
        let curve_y = gain_db_to_y(c.automation_db_at(local), wave_r);
        let eligible = !c.automation.is_empty() || selected_clip_id == Some(c.id) || alt_down;
        if eligible && ((pos.y - curve_y).abs() <= 7.0 || alt_down) {
            return Some((c.id, local, y_to_gain_db(pos.y, wave_r)));
        }
    }
    None
}

fn format_tick(secs: f64) -> String {
    if secs < 60.0 {
        if (secs - secs.round()).abs() < 0.02 {
            format!("{:.0}s", secs)
        } else {
            format!("{:.1}s", secs)
        }
    } else {
        let total = secs.round() as u64;
        let h = total / 3600;
        let m = (total % 3600) / 60;
        let s = total % 60;
        if h > 0 {
            format!("{h}:{m:02}:{s:02}")
        } else {
            format!("{m}:{s:02}")
        }
    }
}
