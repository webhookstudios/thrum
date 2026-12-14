//! Right inspector panel: segmented tabs (Effects | Edit | Analyze), rich Voice Suite
//! with auto noise removal, de-esser, gate, tone sculptor & presets, calm list-style Quick Edits,
//! Markers, and 64-band FFT Spectrum Analyzer.

use egui::{
    Align, Color32, CornerRadius, FontId, Layout, Margin, Pos2, Rect, RichText, ScrollArea, Sense,
    Stroke, Ui, Vec2,
};
use sedge_kit::{self as kit, icons};
use thrum_audio::dsp::{SPEC_BANDS, eq_curve_db};
use thrum_core::edit::ToneWaveform;
use thrum_core::model::{EasyVoicePreset, FadeCurve, HumFilter, TrackEffects};

use crate::state::{Action, EffectSection, GenerateKind, InspectorTab, Studio};
use crate::ui_widgets::{
    action_row, labeled_slider, labeled_slider_f64, preset_tile, section_eyebrow, segmented_bar,
    switch_pill, track_color,
};

pub fn show_inspector(ui: &mut Ui, studio: &mut Studio) {
    let p = kit::palette(ui.ctx());

    segmented_bar(
        ui,
        &mut studio.inspector_tab,
        &[
            (InspectorTab::Effects, "Effects", false),
            (InspectorTab::Clip, "Edit", false),
            (InspectorTab::Spectrum, "Analyze", false),
        ],
    );
    ui.add_space(10.0);

    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| match studio.inspector_tab {
            InspectorTab::Effects => show_effects_tab(ui, studio, &p),
            InspectorTab::Clip => show_clip_tab(ui, studio, &p),
            InspectorTab::Spectrum => show_spectrum_tab(ui, studio, &p),
        });
}

fn active_voice_preset(fx: &TrackEffects) -> Option<EasyVoicePreset> {
    if let Some(p) = fx.voice_preset {
        return (p != EasyVoicePreset::NaturalReset).then_some(p);
    }
    if !fx.leveler_enabled || !fx.voice_tone_enabled {
        return None;
    }
    if (fx.comp_ratio - 2.8).abs() < 0.05 && (fx.voice_clarity_db - 2.5).abs() < 0.05 {
        Some(EasyVoicePreset::CleanVoice)
    } else if (fx.comp_ratio - 4.0).abs() < 0.05 && (fx.voice_clarity_db - 3.0).abs() < 0.05 {
        Some(EasyVoicePreset::Podcast)
    } else if (fx.comp_ratio - 2.5).abs() < 0.05 && (fx.voice_warmth_db - 3.0).abs() < 0.05 {
        Some(EasyVoicePreset::WarmSmooth)
    } else if (fx.comp_ratio - 5.2).abs() < 0.05 && (fx.voice_clarity_db - 4.0).abs() < 0.05 {
        Some(EasyVoicePreset::Broadcast)
    } else {
        None
    }
}

fn show_effects_tab(ui: &mut Ui, studio: &mut Studio, p: &kit::Palette) {
    let Some(track_id) = studio
        .selected_track_id
        .or_else(|| studio.project.tracks.first().map(|t| t.id))
    else {
        ui.label(RichText::new("Add a track to refine audio.").color(p.muted));
        return;
    };

    let has_sel = studio.selection.is_some_and(|s| s.is_active());
    let has_clip = studio.active_target_clip_id().is_some();

    let (track_name, color_idx, mut fx, comp_gr) = {
        let t = studio.project.track(track_id).unwrap();
        let gr = studio
            .snap
            .track_comp_gr
            .get(&track_id)
            .copied()
            .unwrap_or(0.0);
        (t.name.clone(), t.color_idx, t.fx.clone(), gr)
    };
    let mut fx_changed = false;
    let mut need_auto_noise_profile = false;

    // Track header + Before/After bypass pill
    ui.horizontal(|ui| {
        let (dot_r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
        ui.painter()
            .circle_filled(dot_r.center(), 4.5, track_color(color_idx));
        ui.label(RichText::new(track_name).strong().size(13.0));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let bypassed = fx.bypass_all;
            let label = if bypassed { "Before (Raw)" } else { "After (FX On)" };
            let fill = if bypassed {
                kit::mix(p.card_bg, p.fg, if p.dark { 0.12 } else { 0.06 })
            } else {
                kit::mix(p.card_bg, p.accent_bg, if p.dark { 0.25 } else { 0.14 })
            };
            let stroke = Stroke::new(1.0, if bypassed { p.line } else { p.accent_bg });
            let fg = if bypassed { p.muted } else { p.accent };
            let btn = egui::Button::new(RichText::new(label).size(11.0).strong().color(fg))
                .fill(fill)
                .stroke(stroke)
                .corner_radius(CornerRadius::same(7))
                .min_size(Vec2::new(78.0, 22.0));
            if ui
                .add(btn)
                .on_hover_text("Toggle live Before / After comparison on this track")
                .clicked()
            {
                fx.bypass_all = !fx.bypass_all;
                fx_changed = true;
            }
        });
    });
    ui.add_space(6.0);

    let voice_dot = !fx.bypass_all
        && (fx.voice_tone_enabled
            || fx.deess_enabled
            || fx.gate_enabled
            || fx.leveler_enabled
            || fx.hpf_enabled);
    segmented_bar(
        ui,
        &mut studio.open_fx,
        &[
            (EffectSection::Voice, "Voice", voice_dot),
            (EffectSection::Noise, "Noise", !fx.bypass_all && fx.noise_enabled),
            (EffectSection::Eq, "EQ", !fx.bypass_all && fx.eq_enabled),
            (
                EffectSection::Space,
                "Space",
                !fx.bypass_all && (fx.echo_enabled || fx.reverb_enabled),
            ),
        ],
    );

    ui.add_space(8.0);

    match studio.open_fx {
        EffectSection::Voice => {
            show_voice_section(
                ui,
                studio,
                p,
                &mut fx,
                comp_gr,
                has_clip,
                &mut fx_changed,
                &mut need_auto_noise_profile,
            );
        }
        EffectSection::Noise => {
            kit::card(ui).inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Remove background noise").strong().size(13.5));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if switch_pill(ui, &mut fx.noise_enabled, "Enable live spectral noise reduction") {
                            fx_changed = true;
                            if fx.noise_enabled && fx.noise_profile.is_none() {
                                need_auto_noise_profile = true;
                            }
                        }
                    });
                });
                ui.add_space(4.0);
                let prof_txt = if fx.noise_profile.is_some() {
                    "Noise profile ready. Tune strength below or bake into the clip."
                } else {
                    "Click Auto-detect to learn room tone automatically, or select silence first."
                };
                ui.label(RichText::new(prof_txt).small().color(p.muted));
                ui.add_space(10.0);

                ui.add_enabled_ui(has_clip, |ui| {
                    if ui
                        .add_sized(
                            [ui.available_width(), 28.0],
                            egui::Button::new(format!("{}  Auto remove noise", icons::WAVEFORM)),
                        )
                        .on_disabled_hover_text("Load or record audio on this track first")
                        .clicked()
                    {
                        studio.actions.push(Action::AutoCleanNoise);
                    }
                });
                ui.add_space(6.0);
                ui.columns(2, |cols| {
                    cols[0].add_enabled_ui(has_sel, |ui| {
                        if ui
                            .add_sized([ui.available_width(), 26.0], egui::Button::new("From selection"))
                            .on_disabled_hover_text("Drag a selection over a quiet pause first")
                            .clicked()
                        {
                            studio.actions.push(Action::CaptureNoiseProfile);
                        }
                    });
                    cols[1].add_enabled_ui(fx.noise_profile.is_some() && has_clip, |ui| {
                        if kit::suggested_button(ui, "Apply to clip")
                            .on_disabled_hover_text("Detect or capture a noise profile first")
                            .clicked()
                        {
                            studio.actions.push(Action::BakeNoiseReduction);
                        }
                    });
                });
                ui.add_space(10.0);
                let mut pct = fx.noise_strength * 100.0;
                if labeled_slider(ui, "Strength", format!("{pct:.0}%"), &mut pct, 0.0..=100.0) {
                    fx.noise_strength = pct / 100.0;
                    fx.noise_enabled = true;
                    fx_changed = true;
                    if fx.noise_profile.is_none() {
                        need_auto_noise_profile = true;
                    }
                }
                ui.add_space(6.0);
                let mut sens = fx.noise_sensitivity * 100.0;
                if labeled_slider(ui, "Sensitivity", format!("{sens:.0}%"), &mut sens, 0.0..=100.0) {
                    fx.noise_sensitivity = sens / 100.0;
                    fx_changed = true;
                }
            });

            ui.add_space(8.0);
            kit::card(ui).inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Rumble & hum filter").strong().size(13.5));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if switch_pill(ui, &mut fx.hpf_enabled, "High-pass rumble filter") {
                            fx_changed = true;
                        }
                    });
                });
                ui.add_space(8.0);
                ui.add_enabled_ui(fx.hpf_enabled, |ui| {
                    if labeled_slider(
                        ui,
                        "Low-cut frequency",
                        format!("{:.0} Hz", fx.hpf_hz),
                        &mut fx.hpf_hz,
                        20.0..=280.0,
                    ) {
                        fx_changed = true;
                    }
                });
                ui.add_space(8.0);
                ui.label(RichText::new("Power-line hum notch").small().color(p.muted));
                ui.add_space(4.0);
                let mut hum = fx.hum_filter;
                if segmented_bar(
                    ui,
                    &mut hum,
                    &[
                        (HumFilter::Off, "Off", false),
                        (HumFilter::Hz50, "50 Hz", false),
                        (HumFilter::Hz60, "60 Hz", false),
                    ],
                ) {
                    fx.hum_filter = hum;
                    fx_changed = true;
                }
            });
        }
        EffectSection::Eq => {
            kit::card(ui).inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("3-Band Equalizer").strong().size(13.5));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if switch_pill(ui, &mut fx.eq_enabled, "Enable 3-band EQ") {
                            fx_changed = true;
                        }
                    });
                });
                ui.add_space(8.0);
                draw_eq_preview(ui, &fx, studio.project.sample_rate as f32);
                ui.add_space(10.0);
                if labeled_slider(
                    ui,
                    "Bass (130 Hz)",
                    format!("{:+.1} dB", fx.eq_low_db),
                    &mut fx.eq_low_db,
                    -12.0..=12.0,
                ) {
                    fx.eq_enabled = true;
                    fx_changed = true;
                }
                ui.add_space(6.0);
                if labeled_slider(
                    ui,
                    "Presence",
                    format!("{:+.1} dB", fx.eq_mid_db),
                    &mut fx.eq_mid_db,
                    -12.0..=12.0,
                ) {
                    fx.eq_enabled = true;
                    fx_changed = true;
                }
                ui.add_space(6.0);
                if labeled_slider(
                    ui,
                    "Presence frequency",
                    format!("{:.0} Hz", fx.eq_mid_hz),
                    &mut fx.eq_mid_hz,
                    250.0..=5_000.0,
                ) {
                    fx.eq_enabled = true;
                    fx_changed = true;
                }
                ui.add_space(6.0);
                if labeled_slider(
                    ui,
                    "Air (5 kHz)",
                    format!("{:+.1} dB", fx.eq_high_db),
                    &mut fx.eq_high_db,
                    -12.0..=12.0,
                ) {
                    fx.eq_enabled = true;
                    fx_changed = true;
                }
            });
        }
        EffectSection::Space => {
            kit::card(ui).inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Stereo echo").strong().size(13.5));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if switch_pill(ui, &mut fx.echo_enabled, "Enable stereo echo") {
                            fx_changed = true;
                        }
                    });
                });
                ui.add_space(6.0);
                if labeled_slider(
                    ui,
                    "Delay",
                    format!("{:.0} ms", fx.echo_delay_ms),
                    &mut fx.echo_delay_ms,
                    40.0..=1_000.0,
                ) {
                    fx_changed = true;
                }
                ui.add_space(4.0);
                if labeled_slider(
                    ui,
                    "Feedback",
                    format!("{:.0}%", fx.echo_feedback * 100.0),
                    &mut fx.echo_feedback,
                    0.0..=0.8,
                ) {
                    fx_changed = true;
                }
                ui.add_space(4.0);
                if labeled_slider(
                    ui,
                    "Echo mix",
                    format!("{:.0}%", fx.echo_mix * 100.0),
                    &mut fx.echo_mix,
                    0.0..=0.8,
                ) {
                    fx_changed = true;
                }

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    ui.label(RichText::new("Room reverb").strong().size(13.5));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if switch_pill(ui, &mut fx.reverb_enabled, "Enable room reverb") {
                            fx_changed = true;
                        }
                    });
                });
                ui.add_space(6.0);
                if labeled_slider(
                    ui,
                    "Room size",
                    format!("{:.0}%", fx.reverb_size * 100.0),
                    &mut fx.reverb_size,
                    0.0..=1.0,
                ) {
                    fx_changed = true;
                }
                ui.add_space(4.0);
                if labeled_slider(
                    ui,
                    "High damping",
                    format!("{:.0}%", fx.reverb_damp * 100.0),
                    &mut fx.reverb_damp,
                    0.05..=0.85,
                ) {
                    fx_changed = true;
                }
                ui.add_space(4.0);
                if labeled_slider(
                    ui,
                    "Reverb mix",
                    format!("{:.0}%", fx.reverb_mix * 100.0),
                    &mut fx.reverb_mix,
                    0.0..=0.7,
                ) {
                    fx_changed = true;
                }
            });
        }
    }

    if fx_changed && let Some(t) = studio.project.track_mut(track_id) {
        t.fx = fx;
        studio.mark_audio_dirty();
    }
    if need_auto_noise_profile {
        if studio.estimate_track_noise_profile(track_id, false) {
            studio.mark_audio_dirty();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn show_voice_section(
    ui: &mut Ui,
    studio: &mut Studio,
    p: &kit::Palette,
    fx: &mut TrackEffects,
    comp_gr: f32,
    has_clip: bool,
    fx_changed: &mut bool,
    need_auto_noise_profile: &mut bool,
) {
    // 1. Voice Presets 2x2 grid
    ui.horizontal(|ui| {
        section_eyebrow(ui, "Voice presets");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .small_button("Reset to natural")
                .on_hover_text("Turn off voice chain and keep audio untouched")
                .clicked()
            {
                studio
                    .actions
                    .push(Action::ApplyVoicePresetEasy(EasyVoicePreset::NaturalReset));
            }
        });
    });
    ui.add_space(4.0);

    let active_p = active_voice_preset(fx);
    let preset_rows = [
        [
            (EasyVoicePreset::CleanVoice, "Clean Voice", "Clear, low noise"),
            (EasyVoicePreset::Podcast, "Podcast", "Full, warm & even"),
        ],
        [
            (EasyVoicePreset::WarmSmooth, "Warm & Smooth", "Soft highs, gentle body"),
            (EasyVoicePreset::Broadcast, "Broadcast", "Punchy & upfront"),
        ],
        [
            (EasyVoicePreset::Voiceover, "Voiceover", "Crisp narration & air"),
            (EasyVoicePreset::RoomRescue, "Room Rescue", "Tame room & noise"),
        ],
    ];
    for (ri, row) in preset_rows.into_iter().enumerate() {
        if ri > 0 {
            ui.add_space(6.0);
        }
        ui.columns(2, |cols| {
            for (ci, (preset, title, sub)) in row.into_iter().enumerate() {
                if preset_tile(&mut cols[ci], title, sub, active_p == Some(preset)).clicked() {
                    studio.actions.push(Action::ApplyVoicePresetEasy(preset));
                }
            }
        });
    }

    ui.add_space(8.0);
    let auto_on = fx.auto_voice_enabled;
    let target_name = active_p.unwrap_or(EasyVoicePreset::CleanVoice).label();
    let auto_fill = if auto_on {
        kit::mix(p.card_bg, p.accent_bg, if p.dark { 0.24 } else { 0.14 })
    } else {
        p.card_bg
    };
    let auto_stroke = Stroke::new(if auto_on { 1.5 } else { 1.0 }, if auto_on { p.accent } else { p.line });
    let auto_w = ui.available_width().max(180.0);
    let (auto_rect, auto_resp) = ui.allocate_exact_size(Vec2::new(auto_w, 42.0), Sense::click());
    if ui.is_rect_visible(auto_rect) {
        let fill = if auto_resp.hovered() && !auto_on {
            kit::mix(p.card_bg, p.fg, 0.05)
        } else {
            auto_fill
        };
        ui.painter().rect_filled(auto_rect, CornerRadius::same(10), fill);
        ui.painter().rect_stroke(
            auto_rect,
            CornerRadius::same(10),
            auto_stroke,
            egui::StrokeKind::Inside,
        );
        let text_clip = Rect::from_min_max(
            auto_rect.min + Vec2::new(0.0, 2.0),
            Pos2::new(auto_rect.right() - 50.0, auto_rect.bottom() - 2.0),
        );
        let text_painter = ui.painter().with_clip_rect(text_clip);
        let text_left = auto_rect.left() + 12.0;
        let title_col = if auto_on { p.accent } else { p.fg };
        text_painter.text(
            Pos2::new(text_left, auto_rect.top() + 14.0),
            egui::Align2::LEFT_CENTER,
            format!("{}  Auto-edit from preset", icons::SLIDERS),
            FontId::proportional(13.0),
            title_col,
        );
        let sub = if auto_on {
            format!("Auto EQ, leveling & cleanup for {target_name}")
        } else {
            "Toggle on to auto-tune EQ, leveling & noise".into()
        };
        text_painter.text(
            Pos2::new(text_left, auto_rect.top() + 30.0),
            egui::Align2::LEFT_CENTER,
            sub,
            FontId::proportional(10.8),
            p.muted,
        );
        let badge_r = Rect::from_min_size(
            Pos2::new(auto_rect.right() - 44.0, auto_rect.center().y - 10.0),
            Vec2::new(34.0, 20.0),
        );
        let badge_bg = if auto_on {
            p.accent_bg
        } else {
            kit::mix(p.view_bg, p.fg, 0.10)
        };
        let badge_fg = if auto_on { p.accent_fg } else { p.muted };
        ui.painter().rect_filled(badge_r, CornerRadius::same(6), badge_bg);
        ui.painter().text(
            badge_r.center(),
            egui::Align2::CENTER_CENTER,
            if auto_on { "ON" } else { "OFF" },
            FontId::proportional(10.5),
            badge_fg,
        );
    }
    if auto_resp
        .on_hover_text("Toggle automatic calibration of 3-band EQ, leveler, de-esser, gate & noise cleanup based on the selected preset")
        .clicked()
    {
        studio.actions.push(Action::ToggleAutoVoiceEdit);
    }

    ui.add_space(10.0);

    // 2. Cleanup: Noise Reduction + Plosive/Rumble HPF + Hum
    kit::card(ui).inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Noise & rumble cleanup").strong().size(13.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if switch_pill(ui, &mut fx.noise_enabled, "Toggle live background noise removal") {
                    *fx_changed = true;
                    if fx.noise_enabled && fx.noise_profile.is_none() {
                        *need_auto_noise_profile = true;
                    }
                }
            });
        });
        ui.add_space(6.0);
        ui.add_enabled_ui(has_clip, |ui| {
            if kit::suggested_button(ui, &format!("{}  Auto clean background noise", icons::WAVEFORM))
                .on_disabled_hover_text("Load or record voice audio on this track first")
                .clicked()
            {
                studio.actions.push(Action::AutoCleanNoise);
            }
        });
        ui.add_space(8.0);

        let mut nr_pct = fx.noise_strength * 100.0;
        if labeled_slider(
            ui,
            "Noise reduction",
            format!("{nr_pct:.0}%"),
            &mut nr_pct,
            0.0..=100.0,
        ) {
            fx.noise_strength = nr_pct / 100.0;
            fx.noise_enabled = true;
            *fx_changed = true;
            if fx.noise_profile.is_none() {
                *need_auto_noise_profile = true;
            }
        }
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            ui.label(RichText::new("Rumble / plosive filter").small().color(p.muted));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if switch_pill(ui, &mut fx.hpf_enabled, "Cut low desk rumble and P/B pops") {
                    *fx_changed = true;
                }
            });
        });
        if fx.hpf_enabled {
            ui.add_space(4.0);
            if labeled_slider(
                ui,
                "Low-cut cutoff",
                format!("{:.0} Hz", fx.hpf_hz),
                &mut fx.hpf_hz,
                40.0..=220.0,
            ) {
                *fx_changed = true;
            }
        }

        ui.add_space(6.0);
        ui.label(RichText::new("AC hum removal").small().color(p.muted));
        ui.add_space(3.0);
        let mut hum = fx.hum_filter;
        if segmented_bar(
            ui,
            &mut hum,
            &[
                (HumFilter::Off, "Off", false),
                (HumFilter::Hz50, "50 Hz", false),
                (HumFilter::Hz60, "60 Hz", false),
            ],
        ) {
            fx.hum_filter = hum;
            *fx_changed = true;
        }
    });

    ui.add_space(8.0);

    // 3. Voice Tone Sculptor
    kit::card(ui).inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Voice tone").strong().size(13.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if switch_pill(ui, &mut fx.voice_tone_enabled, "Enable voice tone shaping") {
                    *fx_changed = true;
                }
            });
        });
        ui.add_space(6.0);
        if labeled_slider(
            ui,
            "Warmth (low body)",
            format!("{:+.1} dB", fx.voice_warmth_db),
            &mut fx.voice_warmth_db,
            -6.0..=8.0,
        ) {
            fx.voice_tone_enabled = true;
            *fx_changed = true;
        }
        ui.add_space(4.0);
        if labeled_slider(
            ui,
            "De-box / mud cut",
            format!("-{:.1} dB", fx.voice_mud_cut_db),
            &mut fx.voice_mud_cut_db,
            0.0..=9.0,
        ) {
            fx.voice_tone_enabled = true;
            *fx_changed = true;
        }
        ui.add_space(4.0);
        if labeled_slider(
            ui,
            "Clarity (presence)",
            format!("{:+.1} dB", fx.voice_clarity_db),
            &mut fx.voice_clarity_db,
            -4.0..=8.0,
        ) {
            fx.voice_tone_enabled = true;
            *fx_changed = true;
        }
        ui.add_space(4.0);
        if labeled_slider(
            ui,
            "Air (brightness)",
            format!("{:+.1} dB", fx.voice_air_db),
            &mut fx.voice_air_db,
            -4.0..=6.0,
        ) {
            fx.voice_tone_enabled = true;
            *fx_changed = true;
        }
    });

    ui.add_space(8.0);

    // 4. De-Esser & Breath Gate
    kit::card(ui).inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("De-esser (harsh S/T)").strong().size(13.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if switch_pill(ui, &mut fx.deess_enabled, "Smooth sharp S and T sounds") {
                    *fx_changed = true;
                }
            });
        });
        if fx.deess_enabled {
            ui.add_space(6.0);
            let mut amt = fx.deess_amount * 100.0;
            if labeled_slider(ui, "Reduction", format!("{amt:.0}%"), &mut amt, 0.0..=100.0) {
                fx.deess_amount = amt / 100.0;
                *fx_changed = true;
            }
            ui.add_space(4.0);
            if labeled_slider(
                ui,
                "Threshold",
                format!("{:.0} dB", fx.deess_threshold_db),
                &mut fx.deess_threshold_db,
                -40.0..=-6.0,
            ) {
                *fx_changed = true;
            }
            ui.add_space(4.0);
            if labeled_slider(
                ui,
                "Sibilance focus",
                format!("{:.0} Hz", fx.deess_freq_hz),
                &mut fx.deess_freq_hz,
                4_500.0..=9_500.0,
            ) {
                *fx_changed = true;
            }
        }

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            ui.label(RichText::new("Breath & pause gate").strong().size(13.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if switch_pill(ui, &mut fx.gate_enabled, "Quiet breaths and background gaps between phrases") {
                    *fx_changed = true;
                }
            });
        });
        if fx.gate_enabled {
            ui.add_space(6.0);
            if labeled_slider(
                ui,
                "Gate threshold",
                format!("{:.0} dB", fx.gate_threshold_db),
                &mut fx.gate_threshold_db,
                -60.0..=-18.0,
            ) {
                *fx_changed = true;
            }
            ui.add_space(4.0);
            if labeled_slider(
                ui,
                "Quiet floor",
                format!("{:.0} dB", fx.gate_reduction_db),
                &mut fx.gate_reduction_db,
                -40.0..=0.0,
            ) {
                *fx_changed = true;
            }
            ui.add_space(4.0);
            if labeled_slider(
                ui,
                "Gate release",
                format!("{:.0} ms", fx.gate_release_ms),
                &mut fx.gate_release_ms,
                30.0..=400.0,
            ) {
                *fx_changed = true;
            }
        }
    });

    ui.add_space(8.0);

    // 5. Voice Leveler / Dynamics
    kit::card(ui).inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Voice leveler").strong().size(13.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if switch_pill(ui, &mut fx.leveler_enabled, "Even out quiet and loud speech") {
                    *fx_changed = true;
                }
            });
        });
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            ui.label(RichText::new("Gain reduction").small().color(p.muted));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("-{comp_gr:.1} dB"))
                        .monospace()
                        .size(11.0)
                        .color(p.muted),
                );
            });
        });
        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
        ui.painter().rect_filled(r, CornerRadius::same(3), p.view_bg);
        let norm = (comp_gr / 18.0).clamp(0.0, 1.0);
        if norm > 0.01 {
            let fr = Rect::from_min_size(
                r.right_top() - Vec2::new(r.width() * norm, 0.0),
                Vec2::new(r.width() * norm, r.height()),
            );
            ui.painter().rect_filled(fr, CornerRadius::same(3), p.accent_bg);
        }

        ui.add_space(8.0);
        if labeled_slider(
            ui,
            "Evenness (ratio)",
            format!("{:.1} : 1", fx.comp_ratio),
            &mut fx.comp_ratio,
            1.5..=8.0,
        ) {
            fx.leveler_enabled = true;
            *fx_changed = true;
        }
        ui.add_space(4.0);
        if labeled_slider(
            ui,
            "Threshold",
            format!("{:.0} dB", fx.comp_threshold_db),
            &mut fx.comp_threshold_db,
            -36.0..=-6.0,
        ) {
            fx.leveler_enabled = true;
            *fx_changed = true;
        }
        ui.add_space(4.0);
        if labeled_slider(
            ui,
            "Loudness boost",
            format!("{:+.1} dB", fx.comp_makeup_db),
            &mut fx.comp_makeup_db,
            -6.0..=14.0,
        ) {
            fx.leveler_enabled = true;
            *fx_changed = true;
        }

        ui.add_space(4.0);
        egui::CollapsingHeader::new(RichText::new("Timing (Attack / Release)").small().color(p.muted))
            .default_open(false)
            .show(ui, |ui| {
                if labeled_slider(
                    ui,
                    "Attack",
                    format!("{:.0} ms", fx.comp_attack_ms),
                    &mut fx.comp_attack_ms,
                    2.0..=40.0,
                ) {
                    *fx_changed = true;
                }
                ui.add_space(4.0);
                if labeled_slider(
                    ui,
                    "Release",
                    format!("{:.0} ms", fx.comp_release_ms),
                    &mut fx.comp_release_ms,
                    40.0..=400.0,
                ) {
                    *fx_changed = true;
                }
            });
    });

    ui.add_space(8.0);

    ui.add_enabled_ui(has_clip, |ui| {
        if ui
            .add_sized(
                [ui.available_width(), 30.0],
                egui::Button::new(format!("{}  Apply voice chain to clip", icons::CHECK_CIRCLE)),
            )
            .on_hover_text("Bake current voice processing permanently into the selected clip waveform")
            .on_disabled_hover_text("Select or load a clip first")
            .clicked()
        {
            studio.actions.push(Action::BakeTrackEffects);
        }
    });
}

fn draw_eq_preview(ui: &mut Ui, fx: &TrackEffects, sr: f32) {
    let p = kit::palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 64.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(8), p.view_bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0, p.line),
        egui::StrokeKind::Inside,
    );

    // Zero & ±6 dB gridlines
    for frac in [0.25, 0.5, 0.75] {
        let y = rect.top() + rect.height() * frac;
        ui.painter().line_segment(
            [Pos2::new(rect.left() + 4.0, y), Pos2::new(rect.right() - 4.0, y)],
            Stroke::new(0.6, kit::mix(p.line, p.view_bg, 0.4)),
        );
    }

    let cols = 44usize;
    let freqs: Vec<f32> = (0..cols)
        .map(|i| 30.0 * (18_000.0f32 / 30.0).powf(i as f32 / (cols - 1) as f32))
        .collect();
    let db_vals = eq_curve_db(sr, fx, &freqs);
    let pts: Vec<Pos2> = db_vals
        .iter()
        .enumerate()
        .map(|(i, &db)| {
            let x = rect.left() + 4.0 + (i as f32 / (cols - 1) as f32) * (rect.width() - 8.0);
            let y = rect.center().y - (db.clamp(-14.0, 14.0) / 14.0) * (rect.height() * 0.42);
            Pos2::new(x, y)
        })
        .collect();
    let col = if fx.eq_enabled { p.accent } else { p.muted };
    ui.painter().add(egui::Shape::line(pts, Stroke::new(2.0, col)));
}

fn show_clip_tab(ui: &mut Ui, studio: &mut Studio, p: &kit::Palette) {
    let has_sel = studio.selection.is_some_and(|s| s.is_active());
    let has_clip = studio.active_target_clip_id().is_some();
    let tip_need = "Load, select a clip, or drag a range first";

    section_eyebrow(ui, "Quick edits");
    ui.add_space(4.0);

    kit::card(ui).inner_margin(Margin::same(6)).show(ui, |ui| {
        if has_sel {
            if action_row(
                ui,
                icons::SCISSORS,
                "Split out selection",
                "Separate selected range into its own clip",
                Some("S"),
                true,
                "",
            )
            .clicked()
            {
                studio.actions.push(Action::SplitSelection);
            }
        } else if action_row(
            ui,
            icons::SCISSORS,
            "Split at playhead",
            "Cut clip under the playhead line",
            Some("S"),
            has_clip,
            tip_need,
        )
        .clicked()
        {
            studio.actions.push(Action::SplitAtPlayhead);
        }

        if action_row(
            ui,
            icons::CHART_BAR,
            "Normalize peak",
            "Bring highest peak safely to -1 dB",
            None,
            has_clip,
            tip_need,
        )
        .clicked()
        {
            studio.actions.push(Action::ApplyNormalizePeak(-1.0));
        }

        if action_row(
            ui,
            icons::WAVEFORM,
            "Level loudness",
            "Match broadcast target (-16 LUFS)",
            None,
            has_clip,
            tip_need,
        )
        .clicked()
        {
            studio.actions.push(Action::ApplyNormalizeLoudness(-16.0));
        }

        if action_row(
            ui,
            icons::SLIDERS_HORIZONTAL,
            "Smooth fade in",
            "Gentle entrance ramp on clip or range",
            None,
            has_clip,
            tip_need,
        )
        .clicked()
        {
            studio.actions.push(Action::ApplyFadeIn);
        }

        if action_row(
            ui,
            icons::SLIDERS_HORIZONTAL,
            "Smooth fade out",
            "Gentle exit ramp on clip or range",
            None,
            has_clip,
            tip_need,
        )
        .clicked()
        {
            studio.actions.push(Action::ApplyFadeOut);
        }

        if action_row(
            ui,
            icons::SPEAKER_SLASH,
            "Silence audio",
            "Mute the selected range cleanly",
            None,
            has_clip,
            tip_need,
        )
        .clicked()
        {
            studio.actions.push(Action::SilenceSelection);
        }

        if action_row(
            ui,
            icons::CHECK_CIRCLE,
            "Noise gate (offline)",
            "Quiet pauses below -38 dB into file",
            None,
            has_clip,
            tip_need,
        )
        .clicked()
        {
            studio.actions.push(Action::ApplyNoiseGate);
        }

        if action_row(
            ui,
            icons::ARROW_COUNTER_CLOCKWISE,
            "Reverse audio",
            "Flip playback direction",
            None,
            has_clip,
            tip_need,
        )
        .clicked()
        {
            studio.actions.push(Action::ApplyReverse);
        }

        if action_row(
            ui,
            icons::EYEDROPPER,
            "Remove DC offset",
            "Center waveform back to 0.0 baseline",
            None,
            has_clip,
            tip_need,
        )
        .clicked()
        {
            studio.actions.push(Action::ApplyRemoveDc);
        }
    });

    ui.add_space(10.0);
    kit::card(ui).inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.add_enabled_ui(has_clip, |ui| {
            labeled_slider(
                ui,
                "Amplify / Trim gain",
                format!("{:+.1} dB", studio.amplify_db),
                &mut studio.amplify_db,
                -18.0..=18.0,
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .button("Apply gain")
                        .on_disabled_hover_text(tip_need)
                        .clicked()
                    {
                        studio.actions.push(Action::ApplyGainDb(studio.amplify_db));
                    }
                });
            });

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            labeled_slider(
                ui,
                "Speed & pitch",
                format!("{:.2}x", studio.speed_factor),
                &mut studio.speed_factor,
                0.5..=2.0,
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .button("Apply speed")
                        .on_disabled_hover_text(tip_need)
                        .clicked()
                    {
                        studio
                            .actions
                            .push(Action::ApplySpeedChange(studio.speed_factor));
                    }
                });
            });
        });
    });

    // Remove Dead Air / Trim Silences card
    let track_has_clips = studio
        .selected_track()
        .is_some_and(|t| !t.clips.is_empty());
    ui.add_space(12.0);
    section_eyebrow(ui, "Remove dead air");
    ui.add_space(4.0);
    kit::card(ui).inner_margin(Margin::same(12)).show(ui, |ui| {
        labeled_slider(
            ui,
            "Silence threshold",
            format!("{:.0} dB", studio.silence_opts.threshold_db),
            &mut studio.silence_opts.threshold_db,
            -60.0..=-18.0,
        );
        ui.add_space(4.0);
        labeled_slider_f64(
            ui,
            "Minimum pause",
            format!("{:.2}s", studio.silence_opts.min_silence_secs),
            &mut studio.silence_opts.min_silence_secs,
            0.15..=3.0,
        );
        ui.add_space(4.0);
        labeled_slider_f64(
            ui,
            "Keep breath gap",
            format!("{:.2}s", studio.silence_opts.keep_pad_secs),
            &mut studio.silence_opts.keep_pad_secs,
            0.0..=0.50,
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Ripple close gaps").small().color(p.muted));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                switch_pill(
                    ui,
                    &mut studio.silence_opts.ripple,
                    "Slide following audio left to close removed pauses",
                );
            });
        });
        ui.add_space(8.0);
        ui.add_enabled_ui(track_has_clips, |ui| {
            if kit::suggested_button(ui, &format!("{}  Trim dead air on track", icons::SCISSORS))
                .on_disabled_hover_text("Select a track with audio clips first")
                .clicked()
            {
                studio.actions.push(Action::TrimDeadAir);
            }
        });
    });

    // Volume Automation & Auto-Ducking card
    let cur_tid = studio.selected_track_id.unwrap_or(0);
    let other_tracks: Vec<(u64, String)> = studio
        .project
        .tracks
        .iter()
        .filter(|t| t.id != cur_tid)
        .map(|t| (t.id, t.name.clone()))
        .collect();
    if !other_tracks.is_empty()
        && !other_tracks.iter().any(|(id, _)| *id == studio.duck_opts.voice_track_id)
    {
        studio.duck_opts.voice_track_id = other_tracks[0].0;
    }
    let duck_ready = !other_tracks.is_empty() && track_has_clips;

    ui.add_space(12.0);
    section_eyebrow(ui, "Volume automation & ducking");
    ui.add_space(4.0);
    kit::card(ui).inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Show clip volume curves").small().color(p.muted));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                switch_pill(
                    ui,
                    &mut studio.show_automation,
                    "Show interactive gold volume curves on clips",
                );
            });
        });
        ui.label(
            RichText::new("Click a clip curve to add points, drag to shape, double-click to remove.")
                .small()
                .color(p.muted),
        );
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            ui.label(RichText::new("Voice guide track").small().color(p.muted));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let selected_lbl = other_tracks
                    .iter()
                    .find(|(id, _)| *id == studio.duck_opts.voice_track_id)
                    .map(|(_, n)| n.as_str())
                    .unwrap_or("Add 2nd track");
                egui::ComboBox::from_id_salt("duck-voice-track")
                    .selected_text(selected_lbl)
                    .width(136.0)
                    .show_ui(ui, |ui| {
                        for (id, name) in &other_tracks {
                            ui.selectable_value(&mut studio.duck_opts.voice_track_id, *id, name);
                        }
                    });
            });
        });
        ui.add_space(6.0);
        labeled_slider(
            ui,
            "Duck depth",
            format!("{:.1} dB", studio.duck_opts.duck_db),
            &mut studio.duck_opts.duck_db,
            -24.0..=-3.0,
        );
        ui.add_space(4.0);
        labeled_slider(
            ui,
            "Voice trigger",
            format!("{:.0} dB", studio.duck_opts.threshold_db),
            &mut studio.duck_opts.threshold_db,
            -50.0..=-15.0,
        );
        ui.add_space(8.0);
        ui.add_enabled_ui(duck_ready, |ui| {
            if ui
                .add_sized(
                    [ui.available_width(), 28.0],
                    egui::Button::new("Auto-duck this track under voice"),
                )
                .on_disabled_hover_text("Requires a guide voice track and clips on the target track")
                .clicked()
            {
                studio.actions.push(Action::AutoDuckTrack);
            }
        });
        if let Some(cid) = studio.selected_clip_id
            && studio
                .project
                .clip(cid)
                .is_some_and(|(_, c)| !c.automation.is_empty())
        {
            ui.add_space(4.0);
            if ui
                .add_sized([ui.available_width(), 24.0], egui::Button::new("Reset selected clip curve"))
                .clicked()
            {
                studio.actions.push(Action::ClearClipAutomation(cid));
            }
        }
    });

    // Editing Behavior: Zero-crossing splits & Auto-crossfades
    ui.add_space(12.0);
    section_eyebrow(ui, "Splits & crossfades");
    ui.add_space(4.0);
    kit::card(ui).inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Zero-crossing splits").small().color(p.muted));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if switch_pill(
                    ui,
                    &mut studio.project.zero_crossing_splits,
                    "Snap cuts to nearest zero crossing with 3 ms edge micro-fade to prevent clicks",
                ) {
                    studio.dirty = true;
                }
            });
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Auto-crossfade overlaps").small().color(p.muted));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if switch_pill(
                    ui,
                    &mut studio.project.auto_crossfade,
                    "Apply equal-power crossfades when clips overlap on the same track",
                ) {
                    studio.mark_audio_dirty();
                }
            });
        });
    });

    let group = studio.selected_group_ids();
    ui.add_space(12.0);
    if group.len() > 1 {
        section_eyebrow(ui, "Selected group");
        ui.add_space(4.0);
        let any_unmuted = group
            .iter()
            .any(|id| studio.project.clip(*id).is_some_and(|(_, c)| !c.muted));
        kit::card(ui).inner_margin(Margin::same(12)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{} clips grouped", group.len()))
                        .strong()
                        .size(13.0)
                        .color(p.accent),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button("Exit group").clicked() {
                        studio.actions.push(Action::UngroupClips);
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "Quick edits, gain & speed above apply to all clips in this group. Click empty space on the timeline to ungroup.",
                )
                .small()
                .color(p.muted),
            );
            ui.add_space(8.0);
            ui.columns(2, |cols| {
                let mute_lbl = if any_unmuted {
                    "Mute group"
                } else {
                    "Unmute group"
                };
                if cols[0]
                    .add_sized([cols[0].available_width(), 28.0], egui::Button::new(mute_lbl))
                    .clicked()
                {
                    studio.actions.push(Action::SetGroupMuted(any_unmuted));
                }
                if cols[1]
                    .add_sized(
                        [cols[1].available_width(), 28.0],
                        egui::Button::new(format!("{}  Duplicate", icons::COPY)),
                    )
                    .clicked()
                {
                    studio.actions.push(Action::DuplicateSelectedClip);
                }
            });
            ui.add_space(6.0);
            if ui
                .add_sized(
                    [ui.available_width(), 28.0],
                    egui::Button::new(format!("{}  Delete {} clips", icons::TRASH, group.len())),
                )
                .clicked()
            {
                studio.actions.push(Action::DeleteSelected(false));
            }
        });
    } else {
        section_eyebrow(ui, "Selected clip");
        ui.add_space(4.0);
        if let Some(cid) = studio.selected_clip_id {
            if let Some((_, clip)) = studio.project.clip(cid) {
                let mut c = clip.clone();
                let mut changed = false;

                kit::card(ui).inner_margin(Margin::same(12)).show(ui, |ui| {
                    ui.label(RichText::new("Clip name").small().color(p.muted));
                    if ui
                        .add(egui::TextEdit::singleline(&mut c.name).desired_width(ui.available_width()))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.add_space(8.0);

                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Start").small().color(p.muted));
                        if ui
                            .add(
                                egui::DragValue::new(&mut c.start_secs)
                                    .range(0.0..=36000.0)
                                    .speed(0.02)
                                    .suffix(" s"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("Length {:.2}s", c.duration_secs))
                                    .monospace()
                                    .small()
                                    .color(p.muted),
                            );
                        });
                    });

                    ui.add_space(8.0);
                    if labeled_slider(
                        ui,
                        "Clip gain",
                        format!("{:+.1} dB", c.gain_db),
                        &mut c.gain_db,
                        -36.0..=18.0,
                    ) {
                        changed = true;
                    }
                    ui.add_space(6.0);
                    let max_fade = c.duration_secs * 0.8;
                    if labeled_slider_f64(
                        ui,
                        "Fade in",
                        format!("{:.2}s", c.fade_in_secs),
                        &mut c.fade_in_secs,
                        0.0..=max_fade,
                    ) {
                        changed = true;
                    }
                    ui.add_space(6.0);
                    if labeled_slider_f64(
                        ui,
                        "Fade out",
                        format!("{:.2}s", c.fade_out_secs),
                        &mut c.fade_out_secs,
                        0.0..=max_fade,
                    ) {
                        changed = true;
                    }

                    ui.add_space(8.0);
                    ui.label(RichText::new("Fade curve").small().color(p.muted));
                    ui.add_space(4.0);
                    if segmented_bar(
                        ui,
                        &mut c.fade_curve,
                        &[
                            (FadeCurve::Smooth, "Smooth", false),
                            (FadeCurve::Linear, "Linear", false),
                        ],
                    ) {
                        changed = true;
                    }

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Mute clip").small().color(p.muted));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if switch_pill(ui, &mut c.muted, "Mute this clip") {
                                changed = true;
                            }
                        });
                    });

                    ui.add_space(8.0);
                    if ui
                        .add_sized(
                            [ui.available_width(), 28.0],
                            egui::Button::new(format!("{}  Duplicate clip", icons::COPY)),
                        )
                        .clicked()
                    {
                        studio.actions.push(Action::DuplicateSelectedClip);
                    }
                });

                if changed && let Some(dst) = studio.project.clip_mut(cid) {
                    *dst = c;
                    studio.mark_audio_dirty();
                }
            }
        } else {
            kit::card(ui).inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.label(
                    RichText::new("Click a clip on the timeline (Ctrl+Click to group multiple).")
                        .small()
                        .color(p.muted),
                );
            });
        }
    }

    ui.add_space(12.0);
    let has_markers = !studio.project.markers.is_empty();
    ui.horizontal(|ui| {
        section_eyebrow(ui, "Markers");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.small_button(format!("{} Add", icons::PLUS)).clicked() {
                studio.actions.push(Action::AddMarkerAtPlayhead);
            }
            if ui
                .add_enabled(has_markers, egui::Button::new(icons::CARET_RIGHT).small())
                .on_hover_text("Jump to next marker (Alt+Right)")
                .clicked()
            {
                studio.actions.push(Action::JumpNextMarker);
            }
            if ui
                .add_enabled(has_markers, egui::Button::new(icons::CARET_LEFT).small())
                .on_hover_text("Jump to previous marker (Alt+Left)")
                .clicked()
            {
                studio.actions.push(Action::JumpPrevMarker);
            }
        });
    });
    ui.add_space(4.0);
    kit::card(ui).inner_margin(Margin::same(10)).show(ui, |ui| {
        crate::header::show_marker_rows(ui, studio, p);
    });

    ui.add_space(10.0);
    kit::card(ui).inner_margin(Margin::same(12)).show(ui, |ui| {
        egui::CollapsingHeader::new(RichText::new("Generate sound").strong().size(13.0))
            .default_open(false)
            .show(ui, |ui| {
                segmented_bar(
                    ui,
                    &mut studio.gen_wave,
                    &[
                        (ToneWaveform::Sine, "Sine", false),
                        (ToneWaveform::Square, "Square", false),
                        (ToneWaveform::Saw, "Saw", false),
                        (ToneWaveform::Triangle, "Tri", false),
                    ],
                );
                ui.add_space(8.0);
                labeled_slider(
                    ui,
                    "Frequency",
                    format!("{:.0} Hz", studio.gen_freq),
                    &mut studio.gen_freq,
                    40.0..=4000.0,
                );
                ui.add_space(6.0);
                labeled_slider_f64(
                    ui,
                    "Duration",
                    format!("{:.1}s", studio.gen_dur),
                    &mut studio.gen_dur,
                    0.2..=20.0,
                );
                ui.add_space(8.0);
                ui.columns(2, |cols| {
                    if cols[0]
                        .add_sized([cols[0].available_width(), 26.0], egui::Button::new("Tone"))
                        .clicked()
                    {
                        studio.actions.push(Action::GenerateAudio(GenerateKind::Tone));
                    }
                    if cols[1]
                        .add_sized([cols[1].available_width(), 26.0], egui::Button::new("Pink noise"))
                        .clicked()
                    {
                        studio.actions.push(Action::GenerateAudio(GenerateKind::Noise));
                    }
                });
                ui.add_space(4.0);
                ui.columns(2, |cols| {
                    if cols[0]
                        .add_sized([cols[0].available_width(), 26.0], egui::Button::new("Silence"))
                        .clicked()
                    {
                        studio.actions.push(Action::GenerateAudio(GenerateKind::Silence));
                    }
                    if cols[1]
                        .add_sized([cols[1].available_width(), 26.0], egui::Button::new("Click 120 BPM"))
                        .clicked()
                    {
                        studio.actions.push(Action::GenerateAudio(GenerateKind::Click));
                    }
                });
            });
    });
}

fn show_spectrum_tab(ui: &mut Ui, studio: &mut Studio, p: &kit::Palette) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Master spectrum").strong().size(13.0));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.small_button("Reset hold").clicked() {
                studio.peak_hold_bands = [-96.0; SPEC_BANDS];
            }
        });
    });
    ui.add_space(4.0);

    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 172.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(10), p.view_bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0, p.line),
        egui::StrokeKind::Inside,
    );

    // Reference lines (-12, -36, -60 dBFS)
    for db_ref in [-12.0f32, -36.0, -60.0] {
        let norm = (db_ref + 96.0) / 96.0;
        let y = rect.bottom() - 10.0 - norm * (rect.height() - 20.0);
        ui.painter().line_segment(
            [Pos2::new(rect.left() + 6.0, y), Pos2::new(rect.right() - 6.0, y)],
            Stroke::new(0.6, kit::mix(p.line, p.view_bg, 0.45)),
        );
    }

    let bar_w = (rect.width() - 14.0) / SPEC_BANDS as f32;
    let x0 = rect.left() + 7.0;
    for i in 0..SPEC_BANDS {
        let db = studio.snap.spectrum_bands[i].clamp(-96.0, 0.0);
        let norm = ((db + 96.0) / 96.0).clamp(0.0, 1.0);
        let bh = norm * (rect.height() - 20.0);
        let bx = x0 + i as f32 * bar_w;
        if bh > 1.0 {
            let br = Rect::from_min_size(
                Pos2::new(bx + 0.5, rect.bottom() - 10.0 - bh),
                Vec2::new((bar_w - 1.2).max(1.2), bh),
            );
            let col = if db > -3.0 {
                Color32::from_rgb(0xD9, 0x9B, 0x2E)
            } else {
                p.accent_bg
            };
            ui.painter().rect_filled(br, CornerRadius::same(1), col);
        }
        let hold_db = studio.peak_hold_bands[i].clamp(-96.0, 0.0);
        let hold_norm = ((hold_db + 96.0) / 96.0).clamp(0.0, 1.0);
        if hold_norm > 0.02 {
            let hy = rect.bottom() - 10.0 - hold_norm * (rect.height() - 20.0);
            ui.painter().line_segment(
                [Pos2::new(bx + 0.5, hy), Pos2::new(bx + bar_w - 0.8, hy)],
                Stroke::new(1.2, p.accent),
            );
        }
    }

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        for (i, lbl) in ["30", "160", "800", "4k", "18k"].into_iter().enumerate() {
            ui.label(RichText::new(lbl).monospace().size(10.0).color(p.muted));
            if i < 4 {
                ui.add_space(((ui.available_width() - 28.0) / (4 - i) as f32).max(4.0) * 0.45);
            }
        }
    });

    ui.add_space(12.0);
    kit::card(ui).inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.label(RichText::new("Master output").strong().size(13.0));
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Average RMS").small().color(p.muted));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{:.1} dBFS", studio.snap.master_rms_db.max(-96.0)))
                        .monospace()
                        .size(12.0),
                );
            });
        });
    });

    if let Some(cid) = studio.active_target_clip_id()
        && let Some((_, clip)) = studio.project.clip(cid)
        && let Some(asset) = studio.assets.get(clip.asset_id)
    {
        ui.add_space(8.0);
        let (peak_db, rms_db) = asset.measure_stats(
            clip.source_offset_secs,
            clip.source_offset_secs + clip.duration_secs,
        );
        kit::card(ui).inner_margin(Margin::same(12)).show(ui, |ui| {
            ui.label(RichText::new(format!("Clip · {}", clip.name)).strong().size(13.0));
            ui.add_space(6.0);
            for (k, v) in [
                ("Peak level", format!("{peak_db:.1} dBFS")),
                ("RMS level", format!("{rms_db:.1} dBFS")),
                ("Sample rate", format!("{} Hz", asset.sample_rate)),
                ("Duration", format!("{:.2}s", clip.duration_secs)),
            ] {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(k).small().color(p.muted));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(v).monospace().size(12.0));
                    });
                });
            }
        });
    }
    let _ = FontId::proportional(11.0);
}
