//! Shared Sedge studio widgets for Thrum: track colors, tool buttons, segmented bars,
//! pill switches, labeled full-width sliders, and compact level meters.

use std::ops::RangeInclusive;

use egui::{Align, Color32, CornerRadius, FontId, Layout, Rect, Response, RichText, Sense, Stroke, Ui, Vec2};
use sedge_kit::{self as kit, Palette};
use thrum_core::model::linear_to_db;

pub const TRACK_COLORS: [Color32; 8] = [
    Color32::from_rgb(0x2A, 0x8F, 0x82), // Sedge Teal
    Color32::from_rgb(0x4E, 0x8A, 0x4E), // Pine
    Color32::from_rgb(0xC9, 0x8B, 0x2E), // Ochre
    Color32::from_rgb(0xC4, 0x5D, 0x47), // Terracotta
    Color32::from_rgb(0x47, 0x7A, 0xA8), // Slate Blue
    Color32::from_rgb(0x6D, 0x8C, 0x62), // Sage
    Color32::from_rgb(0x8E, 0x61, 0x99), // Plum
    Color32::from_rgb(0xB8, 0x71, 0x42), // Copper
];

pub fn track_color(index: usize) -> Color32 {
    TRACK_COLORS[index % TRACK_COLORS.len()]
}

pub fn clip_fill(index: usize, selected: bool, p: &Palette) -> Color32 {
    let base = track_color(index);
    let mix_amt = if p.dark {
        if selected { 0.34 } else { 0.22 }
    } else if selected {
        0.26
    } else {
        0.16
    };
    kit::mix(p.card_bg, base, mix_amt)
}

pub fn clip_stroke(index: usize, selected: bool, p: &Palette) -> Stroke {
    let base = track_color(index);
    if selected {
        Stroke::new(
            1.8,
            if p.dark {
                kit::mix(base, Color32::WHITE, 0.32)
            } else {
                base
            },
        )
    } else {
        Stroke::new(1.0, kit::mix(p.line, base, 0.5))
    }
}

pub fn cmd_key(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("⌘+{key}")
    } else {
        format!("Ctrl+{key}")
    }
}

/// Left rail rounded-square icon tool button (filled accent when active).
pub fn rail_tool_button(ui: &mut Ui, icon: &str, active: bool, tip: &str) -> Response {
    let p = kit::palette(ui.ctx());
    let btn = egui::Button::new(
        RichText::new(icon)
            .size(17.0)
            .color(if active { p.accent_fg } else { p.fg }),
    )
    .fill(if active { p.accent_bg } else { Color32::TRANSPARENT })
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(10))
    .min_size(Vec2::splat(34.0));
    ui.add(btn).on_hover_text(tip)
}

/// Top header icon-only toggle button with soft tinted fill when active.
pub fn header_toggle_icon(ui: &mut Ui, icon: &str, active: bool, tip: &str) -> Response {
    let p = kit::palette(ui.ctx());
    let fill = if active {
        kit::mix(p.header_bg, p.accent_bg, if p.dark { 0.30 } else { 0.16 })
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if active {
        Stroke::new(1.0, kit::mix(p.accent_bg, p.line, 0.35))
    } else {
        Stroke::NONE
    };
    let fg = if active { p.accent } else { p.fg };
    let btn = egui::Button::new(RichText::new(icon).size(17.0).color(fg))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(8))
        .min_size(Vec2::splat(30.0));
    ui.add(btn).on_hover_text(tip)
}

/// Compact M / S / R track pill toggle.
pub fn pill_toggle(
    ui: &mut Ui,
    label: &str,
    active: bool,
    active_bg: Color32,
    tip: &str,
) -> Response {
    let p = kit::palette(ui.ctx());
    let fill = if active {
        active_bg
    } else {
        kit::mix(p.card_bg, p.fg, if p.dark { 0.08 } else { 0.04 })
    };
    let fg = if active { Color32::WHITE } else { p.muted };
    let btn = egui::Button::new(RichText::new(label).size(11.0).strong().color(fg))
        .fill(fill)
        .stroke(Stroke::new(1.0, if active { active_bg } else { p.line }))
        .corner_radius(CornerRadius::same(6))
        .min_size(Vec2::new(24.0, 20.0));
    ui.add(btn).on_hover_text(tip)
}

/// Sleek 34×18 toggle switch pill.
pub fn switch_pill(ui: &mut Ui, on: &mut bool, tip: &str) -> bool {
    let p = kit::palette(ui.ctx());
    let size = Vec2::new(34.0, 18.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let mut changed = false;
    if resp.clicked() {
        *on = !*on;
        changed = true;
    }
    if ui.is_rect_visible(rect) {
        let track_fill = if *on {
            p.accent_bg
        } else {
            kit::mix(p.view_bg, p.fg, if p.dark { 0.14 } else { 0.10 })
        };
        let stroke = if resp.hovered() {
            Stroke::new(1.0, p.accent)
        } else {
            Stroke::new(1.0, if *on { p.accent_bg } else { p.line })
        };
        ui.painter().rect_filled(rect, CornerRadius::same(9), track_fill);
        ui.painter()
            .rect_stroke(rect, CornerRadius::same(9), stroke, egui::StrokeKind::Inside);
        let cx = if *on {
            rect.right() - 9.0
        } else {
            rect.left() + 9.0
        };
        let knob_col = if *on { p.accent_fg } else { p.fg };
        ui.painter()
            .circle_filled(egui::pos2(cx, rect.center().y), 6.2, knob_col);
    }
    resp.on_hover_text(tip);
    changed
}

/// Custom 18px-tall slim slider that never suffers from oversized handle bubbles.
pub fn slim_slider(
    ui: &mut Ui,
    val: &mut f32,
    range: RangeInclusive<f32>,
    width: f32,
    logarithmic: bool,
    tip: &str,
) -> bool {
    let p = kit::palette(ui.ctx());
    let min = *range.start();
    let max = *range.end();
    let span = (max - min).max(1e-6);

    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width.max(36.0), 18.0), Sense::click_and_drag());
    let mut changed = false;

    let pad_x = 6.0f32;
    let usable_w = (rect.width() - pad_x * 2.0).max(8.0);
    let left_x = rect.left() + pad_x;

    if (resp.clicked() || resp.dragged())
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let norm = ((pos.x - left_x) / usable_w).clamp(0.0, 1.0);
        let next = if logarithmic && min > 0.0 && max > min {
            min * (max / min).powf(norm)
        } else {
            min + norm * span
        }
        .clamp(min, max);
        if (next - *val).abs() > 1e-6 {
            *val = next;
            changed = true;
        }
    }

    if ui.is_rect_visible(rect) {
        let norm = if logarithmic && min > 0.0 && max > min {
            ((*val).clamp(min, max) / min).ln() / (max / min).ln()
        } else {
            ((*val - min) / span).clamp(0.0, 1.0)
        }
        .clamp(0.0, 1.0);

        let cy = rect.center().y;
        let track_r = Rect::from_min_max(
            egui::pos2(left_x, cy - 2.0),
            egui::pos2(left_x + usable_w, cy + 2.0),
        );
        let track_bg = kit::mix(p.view_bg, p.fg, if p.dark { 0.14 } else { 0.10 });
        ui.painter().rect_filled(track_r, CornerRadius::same(2), track_bg);

        let handle_x = left_x + usable_w * norm;
        if norm > 0.005 {
            let fill_r = Rect::from_min_max(
                egui::pos2(left_x, cy - 2.0),
                egui::pos2(handle_x, cy + 2.0),
            );
            ui.painter().rect_filled(fill_r, CornerRadius::same(2), p.accent_bg);
        }

        let active = resp.hovered() || resp.dragged();
        let radius = if active { 5.8 } else { 5.0 };
        ui.painter()
            .circle_filled(egui::pos2(handle_x, cy), radius, if active { p.accent } else { p.fg });
        ui.painter().circle_stroke(
            egui::pos2(handle_x, cy),
            radius,
            Stroke::new(1.0, p.card_bg),
        );
    }

    if !tip.is_empty() {
        resp.on_hover_text(tip);
    }
    changed
}

/// Custom 18px-tall slim slider for `f64` values.
pub fn slim_slider_f64(
    ui: &mut Ui,
    val: &mut f64,
    range: RangeInclusive<f64>,
    width: f32,
    logarithmic: bool,
    tip: &str,
) -> bool {
    let mut v = *val as f32;
    let r = (*range.start() as f32)..=(*range.end() as f32);
    if slim_slider(ui, &mut v, r, width, logarithmic, tip) {
        *val = v as f64;
        true
    } else {
        false
    }
}

/// Compact 22×22px icon button for dense bars like the bottom status strip.
pub fn compact_icon_button(ui: &mut Ui, icon: &str, tip: &str) -> Response {
    let p = kit::palette(ui.ctx());
    let btn = egui::Button::new(RichText::new(icon).size(14.0).color(p.fg))
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(6))
        .min_size(Vec2::splat(22.0));
    ui.add(btn).on_hover_text(tip)
}

/// Calm uppercase-style section eyebrow for inspector groupings.
pub fn section_eyebrow(ui: &mut Ui, text: &str) {
    let p = kit::palette(ui.ctx());
    ui.label(
        RichText::new(text.to_uppercase())
            .size(10.5)
            .strong()
            .color(p.muted),
    );
}

/// Calm full-width inspector action row with icon, title, subtitle, and optional shortcut pill.
pub fn action_row(
    ui: &mut Ui,
    icon: &str,
    title: &str,
    detail: &str,
    shortcut: Option<&str>,
    enabled: bool,
    disabled_tip: &str,
) -> Response {
    let p = kit::palette(ui.ctx());
    let w = ui.available_width().max(120.0);
    let h = if detail.is_empty() { 30.0 } else { 36.0 };
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), sense);

    if ui.is_rect_visible(rect) {
        let fill = if enabled && resp.hovered() {
            p.hover
        } else {
            Color32::TRANSPARENT
        };
        if fill != Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
        }
        let icon_col = if enabled { p.accent } else { p.muted };
        let fg_col = if enabled { p.fg } else { p.muted };
        let sub_col = if enabled { p.muted } else { kit::mix(p.muted, p.card_bg, 0.35) };

        ui.painter().text(
            egui::pos2(rect.left() + 10.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            icon,
            FontId::proportional(15.0),
            icon_col,
        );

        if detail.is_empty() {
            ui.painter().text(
                egui::pos2(rect.left() + 34.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                title,
                FontId::proportional(13.0),
                fg_col,
            );
        } else {
            ui.painter().text(
                egui::pos2(rect.left() + 34.0, rect.top() + 10.5),
                egui::Align2::LEFT_CENTER,
                title,
                FontId::proportional(12.5),
                fg_col,
            );
            ui.painter().text(
                egui::pos2(rect.left() + 34.0, rect.bottom() - 9.5),
                egui::Align2::LEFT_CENTER,
                detail,
                FontId::proportional(10.5),
                sub_col,
            );
        }

        if let Some(sc) = shortcut {
            let galley = ui.painter().layout_no_wrap(
                sc.to_string(),
                FontId::monospace(10.5),
                p.muted,
            );
            let pw = galley.size().x + 10.0;
            let badge = Rect::from_center_size(
                egui::pos2(rect.right() - 8.0 - pw * 0.5, rect.center().y),
                Vec2::new(pw, 18.0),
            );
            ui.painter().rect_filled(
                badge,
                CornerRadius::same(5),
                kit::mix(p.view_bg, p.fg, if p.dark { 0.08 } else { 0.04 }),
            );
            ui.painter().galley(
                badge.center() - galley.size() * 0.5,
                galley,
                p.muted,
            );
        }
    }

    if !enabled && !disabled_tip.is_empty() {
        resp.clone().on_hover_text(disabled_tip);
    }
    resp
}

/// Clean rounded 2-line preset tile for 2×2 voice preset grids.
pub fn preset_tile(ui: &mut Ui, title: &str, subtitle: &str, active: bool) -> Response {
    let p = kit::palette(ui.ctx());
    let w = ui.available_width().max(80.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 46.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if active {
            kit::mix(p.card_bg, p.accent_bg, if p.dark { 0.28 } else { 0.14 })
        } else if resp.hovered() {
            p.hover
        } else {
            p.view_bg
        };
        let stroke = if active {
            Stroke::new(1.4, p.accent_bg)
        } else {
            Stroke::new(1.0, p.line)
        };
        ui.painter().rect_filled(rect, CornerRadius::same(9), fill);
        ui.painter()
            .rect_stroke(rect, CornerRadius::same(9), stroke, egui::StrokeKind::Inside);
        let text_painter = ui.painter().with_clip_rect(rect.shrink2(Vec2::new(8.0, 2.0)));
        text_painter.text(
            egui::pos2(rect.left() + 10.0, rect.top() + 15.0),
            egui::Align2::LEFT_CENTER,
            title,
            FontId::proportional(12.5),
            if active { p.accent } else { p.fg },
        );
        text_painter.text(
            egui::pos2(rect.left() + 10.0, rect.bottom() - 13.0),
            egui::Align2::LEFT_CENTER,
            subtitle,
            FontId::proportional(10.5),
            p.muted,
        );
    }
    resp
}

/// Two-row labeled slider with right-aligned monospace value and full-width slim track.
pub fn labeled_slider(
    ui: &mut Ui,
    label: &str,
    value_text: String,
    val: &mut f32,
    range: RangeInclusive<f32>,
) -> bool {
    let p = kit::palette(ui.ctx());
    let mut changed = false;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.horizontal(|ui| {
            ui.label(RichText::new(label).size(12.0).color(p.muted));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(value_text).monospace().size(11.5).color(p.fg));
            });
        });
        let w = ui.available_width().max(80.0);
        if slim_slider(ui, val, range, w, false, "") {
            changed = true;
        }
    });
    changed
}

/// Two-row labeled slider for `f64` values.
pub fn labeled_slider_f64(
    ui: &mut Ui,
    label: &str,
    value_text: String,
    val: &mut f64,
    range: RangeInclusive<f64>,
) -> bool {
    let p = kit::palette(ui.ctx());
    let mut changed = false;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.horizontal(|ui| {
            ui.label(RichText::new(label).size(12.0).color(p.muted));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(value_text).monospace().size(11.5).color(p.fg));
            });
        });
        let w = ui.available_width().max(80.0);
        if slim_slider_f64(ui, val, range, w, false, "") {
            changed = true;
        }
    });
    changed
}

/// Sleek segmented pill bar evenly spanning available width.
/// Each item is `(value, label, has_active_dot)`.
pub fn segmented_bar<T: Copy + PartialEq>(
    ui: &mut Ui,
    current: &mut T,
    items: &[(T, &str, bool)],
) -> bool {
    let p = kit::palette(ui.ctx());
    let n = items.len().max(1);
    let total_w = ui.available_width().max(120.0);
    let h = 30.0f32;
    let (outer, _) = ui.allocate_exact_size(Vec2::new(total_w, h), Sense::hover());

    ui.painter().rect_filled(outer, CornerRadius::same(9), p.view_bg);
    ui.painter().rect_stroke(
        outer,
        CornerRadius::same(9),
        Stroke::new(1.0, p.line),
        egui::StrokeKind::Inside,
    );

    let inner = outer.shrink(3.0);
    let seg_w = inner.width() / n as f32;
    let mut changed = false;

    for (i, &(val, label, dot)) in items.iter().enumerate() {
        let seg_r = Rect::from_min_size(
            egui::pos2(inner.left() + i as f32 * seg_w, inner.top()),
            Vec2::new(seg_w, inner.height()),
        );
        let resp = ui.interact(
            seg_r,
            ui.scope_id().with(("seg", i)),
            Sense::click(),
        );
        let active = *current == val;
        if active {
            ui.painter().rect_filled(seg_r, CornerRadius::same(6), p.card_bg);
            ui.painter().rect_stroke(
                seg_r,
                CornerRadius::same(6),
                Stroke::new(1.0, p.line),
                egui::StrokeKind::Inside,
            );
        } else if resp.hovered() {
            ui.painter().rect_filled(seg_r, CornerRadius::same(6), p.hover);
        }

        let txt_col = if active { p.fg } else { p.muted };
        let font = if active {
            FontId::proportional(12.5)
        } else {
            FontId::proportional(12.0)
        };
        let center = if dot {
            seg_r.center() + Vec2::new(3.0, 0.0)
        } else {
            seg_r.center()
        };
        ui.painter()
            .text(center, egui::Align2::CENTER_CENTER, label, font, txt_col);

        if dot {
            let dot_x = (seg_r.left() + 7.0).min(center.x - 16.0);
            ui.painter()
                .circle_filled(egui::pos2(dot_x, seg_r.center().y), 2.5, p.accent);
        }

        if resp.clicked() && !active {
            *current = val;
            changed = true;
        }
    }
    changed
}

/// Compact header stereo L/R + Mic peak meters.
pub fn draw_compact_meters(ui: &mut Ui, master_peaks: [f32; 2], mic_peak: f32) -> Response {
    let p = kit::palette(ui.ctx());
    let w = 68.0f32;
    let h = 22.0f32;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, CornerRadius::same(6), p.view_bg);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(1.0, p.line),
            egui::StrokeKind::Inside,
        );
        let levels = [
            (master_peaks[0], p.accent_bg),
            (master_peaks[1], p.accent_bg),
            (mic_peak, Color32::from_rgb(0xC9, 0x8B, 0x2E)),
        ];
        let bar_h = 4.0f32;
        let gap = 2.0f32;
        let top0 = rect.top() + 3.0;
        let x0 = rect.left() + 4.0;
        let bw = rect.width() - 8.0;
        for (idx, (lin, base_col)) in levels.into_iter().enumerate() {
            let y = top0 + idx as f32 * (bar_h + gap);
            let bg_r = Rect::from_min_size(egui::pos2(x0, y), Vec2::new(bw, bar_h));
            ui.painter().rect_filled(
                bg_r,
                CornerRadius::same(2),
                kit::mix(p.view_bg, p.fg, if p.dark { 0.08 } else { 0.05 }),
            );
            let db = linear_to_db(lin).clamp(-60.0, 0.0);
            let norm = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
            if norm > 0.01 {
                let col = if db > -1.0 {
                    Color32::from_rgb(0xD9, 0x53, 0x4F)
                } else if db > -6.0 {
                    Color32::from_rgb(0xD9, 0x9B, 0x2E)
                } else {
                    base_col
                };
                let fill_r = Rect::from_min_size(egui::pos2(x0, y), Vec2::new(bw * norm, bar_h));
                ui.painter().rect_filled(fill_r, CornerRadius::same(2), col);
            }
        }
    }
    let db_l = linear_to_db(master_peaks[0]).max(-96.0);
    let db_r = linear_to_db(master_peaks[1]).max(-96.0);
    resp.on_hover_text(format!("Master L {db_l:.1} dBFS · R {db_r:.1} dBFS"))
}
