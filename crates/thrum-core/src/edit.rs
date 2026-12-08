//! Timeline and audio buffer editing operations and sound generators.

use crate::model::{
    AssetStore, AudioAsset, AutomationPoint, Clip, FadeCurve, Project, TimeSelection, Track,
    db_to_linear,
};

fn slice_clip_automation(clip: &Clip, a: f64, b: f64) -> Vec<AutomationPoint> {
    if clip.automation.is_empty() || b <= a + 1e-6 {
        return Vec::new();
    }
    let mut out = Vec::new();
    out.push(AutomationPoint {
        time_secs: 0.0,
        gain_db: clip.automation_db_at(a),
    });
    for &pt in &clip.automation {
        if pt.time_secs > a + 1e-5 && pt.time_secs < b - 1e-5 {
            out.push(AutomationPoint {
                time_secs: pt.time_secs - a,
                gain_db: pt.gain_db,
            });
        }
    }
    out.push(AutomationPoint {
        time_secs: b - a,
        gain_db: clip.automation_db_at(b),
    });
    out
}

fn split_single_clip(
    proj: &mut Project,
    tid: u64,
    cid: u64,
    at_secs: f64,
    edge_micro_fade_secs: f64,
) -> bool {
    let right_id = proj.alloc_id();
    let Some(t) = proj.track_mut(tid) else {
        return false;
    };
    let Some(pos) = t.clips.iter().position(|c| c.id == cid) else {
        return false;
    };
    let orig = t.clips[pos].clone();
    let local = at_secs - orig.start_secs;
    let right_dur = orig.duration_secs - local;
    if local <= 0.01 || right_dur <= 0.01 {
        return false;
    }

    let mut right = orig.clone();
    right.id = right_id;
    right.start_secs = at_secs;
    right.source_offset_secs += local;
    right.duration_secs = right_dur;
    right.fade_in_secs = edge_micro_fade_secs.min(right_dur);
    right.fade_out_secs = right.fade_out_secs.min(right_dur);
    right.automation = slice_clip_automation(&orig, local, orig.duration_secs);

    let left = &mut t.clips[pos];
    left.duration_secs = local;
    left.fade_out_secs = left.fade_out_secs.max(edge_micro_fade_secs).min(local);
    left.fade_in_secs = left.fade_in_secs.min(local);
    left.automation = slice_clip_automation(&orig, 0.0, local);

    t.clips.insert(pos + 1, right);
    true
}

/// Search `±window_secs` around `source_secs` for the nearest mono zero-crossing (or quietest sample).
pub fn find_nearest_zero_crossing(asset: &AudioAsset, source_secs: f64, window_secs: f64) -> f64 {
    let frames = asset.frames();
    if frames < 2 || asset.sample_rate == 0 {
        return source_secs.max(0.0);
    }
    let sr = asset.sample_rate as f64;
    let center = (source_secs.max(0.0) * sr).round() as isize;
    let win = (window_secs.max(0.001) * sr).round() as isize;
    let min_f = 1isize.max(center - win);
    let max_f = ((frames - 1) as isize).min(center + win);
    if min_f > max_f {
        return source_secs.clamp(0.0, asset.duration_secs());
    }

    let mono = |idx: usize| 0.5 * (asset.samples[idx * 2] + asset.samples[idx * 2 + 1]);

    let mut best_zc: Option<(isize, f32)> = None;
    let mut best_abs: Option<(isize, f32)> = None;

    for f in min_f..=max_f {
        let u = f as usize;
        let prev = mono(u - 1);
        let curr = mono(u);
        let dist = (f - center).abs();

        let amp = curr.abs();
        if best_abs.is_none_or(|(bf, ba)| amp < ba - 1e-6 || ((amp - ba).abs() <= 1e-6 && dist < (bf - center).abs())) {
            best_abs = Some((f, amp));
        }

        if prev * curr <= 0.0 {
            let energy = prev.abs().min(curr.abs());
            if best_zc.is_none_or(|(bf, be)| {
                let d_diff = dist - (bf - center).abs();
                d_diff < 0 || (d_diff == 0 && energy < be)
            }) {
                best_zc = Some((f, energy));
            }
        }
    }

    let chosen = best_zc.or(best_abs).map(|(f, _)| f).unwrap_or(center);
    (chosen as f64 / sr).clamp(0.0, asset.duration_secs())
}

/// Split any clip on `track_id` (or all tracks if `None`) that spans `at_secs`.
/// Returns `true` if at least one clip was split.
pub fn split_at(proj: &mut Project, track_id: Option<u64>, at_secs: f64) -> bool {
    let min_part = 0.01;
    let mut changed = false;
    let mut targets = Vec::new();
    for t in &proj.tracks {
        if track_id.is_some_and(|tid| tid != t.id) {
            continue;
        }
        for c in &t.clips {
            let local = at_secs - c.start_secs;
            if local > min_part && (c.duration_secs - local) > min_part {
                targets.push((t.id, c.id));
            }
        }
    }
    for (tid, cid) in targets {
        changed |= split_single_clip(proj, tid, cid, at_secs, 0.0);
    }
    changed
}

/// Split any spanning clip snapped to the nearest zero-crossing (`±15 ms`) with a click-free 3 ms micro-fade.
pub fn split_at_zero_crossing(
    proj: &mut Project,
    assets: &AssetStore,
    track_id: Option<u64>,
    at_secs: f64,
) -> bool {
    let min_part = 0.01;
    let mut changed = false;
    let mut targets = Vec::new();
    for t in &proj.tracks {
        if track_id.is_some_and(|tid| tid != t.id) {
            continue;
        }
        for c in &t.clips {
            let local = at_secs - c.start_secs;
            if local > min_part && (c.duration_secs - local) > min_part {
                let snapped_t = if let Some(asset) = assets.get(c.asset_id) {
                    let src_t = c.source_offset_secs + local;
                    let snapped_src = find_nearest_zero_crossing(asset, src_t, 0.015);
                    let cand = c.start_secs + (snapped_src - c.source_offset_secs);
                    cand.clamp(c.start_secs + min_part, c.end_secs() - min_part)
                } else {
                    at_secs
                };
                targets.push((t.id, c.id, snapped_t));
            }
        }
    }
    for (tid, cid, cut_t) in targets {
        changed |= split_single_clip(proj, tid, cid, cut_t, 0.003);
    }
    changed
}

/// Split clips at both edges of `sel`, isolating the selected range as its own clip(s).
pub fn split_selection(proj: &mut Project, sel: TimeSelection) -> bool {
    if !sel.is_active() {
        return false;
    }
    let (a, b) = sel.normalized();
    let mut changed = false;
    changed |= split_at(proj, sel.track_id, b);
    changed |= split_at(proj, sel.track_id, a);
    changed
}

/// Split clips at both edges of `sel` snapped to zero-crossings with click-free 3 ms micro-fades.
pub fn split_selection_zero_crossing(
    proj: &mut Project,
    assets: &AssetStore,
    sel: TimeSelection,
) -> bool {
    if !sel.is_active() {
        return false;
    }
    let (a, b) = sel.normalized();
    let mut changed = false;
    changed |= split_at_zero_crossing(proj, assets, sel.track_id, b);
    changed |= split_at_zero_crossing(proj, assets, sel.track_id, a);
    changed
}

/// Delete `[sel.start, sel.end]` from clips on the target track (or all tracks if `sel.track_id` is `None`).
/// When `ripple` is true, clips after `end` shift left by the deleted duration.
pub fn delete_selection(proj: &mut Project, sel: TimeSelection, ripple: bool) -> bool {
    if !sel.is_active() {
        return false;
    }
    let (a, b) = sel.normalized();
    let span = b - a;
    let mut changed = false;

    for idx in 0..proj.tracks.len() {
        if sel.track_id.is_some_and(|tid| tid != proj.tracks[idx].id) {
            continue;
        }
        let mut next_clips: Vec<Clip> = Vec::with_capacity(proj.tracks[idx].clips.len());
        let old_clips = std::mem::take(&mut proj.tracks[idx].clips);
        for mut c in old_clips {
            let cs = c.start_secs;
            let ce = c.end_secs();
            if ce <= a + 1e-4 {
                next_clips.push(c);
            } else if cs >= b - 1e-4 {
                if ripple {
                    c.start_secs = (c.start_secs - span).max(0.0);
                }
                next_clips.push(c);
            } else {
                changed = true;
                if cs < a - 0.005 {
                    let mut left = c.clone();
                    left.duration_secs = a - cs;
                    left.fade_out_secs = left.fade_out_secs.min(left.duration_secs);
                    left.fade_in_secs = left.fade_in_secs.min(left.duration_secs);
                    left.automation = slice_clip_automation(&c, 0.0, left.duration_secs);
                    next_clips.push(left);
                }
                if ce > b + 0.005 {
                    let cut_end = b - cs;
                    let mut right = c.clone();
                    right.id = proj.alloc_id();
                    right.source_offset_secs += cut_end;
                    right.duration_secs = ce - b;
                    right.start_secs = if ripple { a } else { b };
                    right.fade_in_secs = 0.0;
                    right.fade_out_secs = right.fade_out_secs.min(right.duration_secs);
                    right.automation = slice_clip_automation(&c, cut_end, c.duration_secs);
                    next_clips.push(right);
                }
            }
        }
        proj.tracks[idx].clips = next_clips;
    }
    changed
}

/// Keep only `[sel.start, sel.end]` on the selected track (or all tracks if `track_id` is `None`).
pub fn trim_to_selection(proj: &mut Project, sel: TimeSelection) -> bool {
    if !sel.is_active() {
        return false;
    }
    let (a, b) = sel.normalized();
    let mut changed = false;
    for t in &mut proj.tracks {
        if sel.track_id.is_some_and(|tid| tid != t.id) {
            continue;
        }
        let mut kept = Vec::new();
        for mut c in std::mem::take(&mut t.clips) {
            let cs = c.start_secs;
            let ce = c.end_secs();
            let os = cs.max(a);
            let oe = ce.min(b);
            if oe - os >= 0.005 {
                let delta = os - cs;
                c.automation = slice_clip_automation(&c, delta, delta + (oe - os));
                c.source_offset_secs += delta;
                c.start_secs = os;
                c.duration_secs = oe - os;
                c.fade_in_secs = c.fade_in_secs.min(c.duration_secs);
                c.fade_out_secs = c.fade_out_secs.min(c.duration_secs);
                kept.push(c);
                changed = true;
            } else {
                changed = true;
            }
        }
        t.clips = kept;
    }
    changed
}

/// Trim left edge of a clip to `new_start`, clamping against source bounds and minimum duration.
pub fn trim_clip_left(clip: &mut Clip, new_start: f64) {
    let max_start = clip.end_secs() - 0.02;
    let min_start = clip.start_secs - clip.source_offset_secs;
    let clamped = new_start.clamp(min_start.max(0.0), max_start.max(0.0));
    let delta = clamped - clip.start_secs;
    if !clip.automation.is_empty() && delta.abs() > 1e-6 {
        clip.automation = slice_clip_automation(clip, delta.max(0.0), clip.duration_secs);
        if delta < 0.0 {
            for pt in &mut clip.automation {
                pt.time_secs += -delta;
            }
        }
    }
    clip.start_secs = clamped;
    clip.source_offset_secs = (clip.source_offset_secs + delta).max(0.0);
    clip.duration_secs = (clip.duration_secs - delta).max(0.02);
    clip.fade_in_secs = clip.fade_in_secs.min(clip.duration_secs);
    clip.fade_out_secs = clip.fade_out_secs.min(clip.duration_secs);
}

/// Trim right edge of a clip to `new_end`, clamping against asset duration and minimum duration.
pub fn trim_clip_right(clip: &mut Clip, new_end: f64, asset_duration_secs: f64) {
    let max_dur = (asset_duration_secs - clip.source_offset_secs).max(0.02);
    let dur = (new_end - clip.start_secs).clamp(0.02, max_dur);
    if !clip.automation.is_empty() && dur < clip.duration_secs {
        clip.automation = slice_clip_automation(clip, 0.0, dur);
    }
    clip.duration_secs = dur;
    clip.fade_in_secs = clip.fade_in_secs.min(dur);
    clip.fade_out_secs = clip.fade_out_secs.min(dur);
}

/// Extract the audio inside `sel` on `track_id` into a standalone `AudioAsset` (for Copy / Cut).
pub fn extract_selection_asset(
    proj: &Project,
    assets: &AssetStore,
    sel: TimeSelection,
    new_id: u64,
    name: &str,
) -> Option<AudioAsset> {
    if !sel.is_active() {
        return None;
    }
    let tid = sel.track_id.or_else(|| proj.tracks.first().map(|t| t.id))?;
    let track = proj.track(tid)?;
    let (a, b) = sel.normalized();
    let sr = proj.sample_rate;
    let frames = ((b - a) * sr as f64).round().max(1.0) as usize;
    let mut out = vec![0.0f32; frames * 2];
    render_track_span(track, assets, sr, a, &mut out);
    Some(AudioAsset::from_stereo(new_id, name, sr, out))
}

/// Render raw clip audio (with clip gain & fades, without track FX) for `[start_secs, start_secs + frames/sr)`.
pub fn render_track_span(
    track: &Track,
    assets: &AssetStore,
    sample_rate: u32,
    start_secs: f64,
    out_stereo: &mut [f32],
) {
    out_stereo.fill(0.0);
    let frames = out_stereo.len() / 2;
    let sr = sample_rate as f64;
    for c in &track.clips {
        if c.muted {
            continue;
        }
        let Some(asset) = assets.get(c.asset_id) else {
            continue;
        };
        let asset_sr = asset.sample_rate as f64;
        let asset_frames = asset.frames();
        if asset_frames == 0 {
            continue;
        }
        let clip_end = c.end_secs();
        let span_end = start_secs + frames as f64 / sr;
        if clip_end <= start_secs || c.start_secs >= span_end {
            continue;
        }
        let f0 = ((c.start_secs - start_secs) * sr).floor().max(0.0) as usize;
        let f1 = (((clip_end - start_secs) * sr).ceil() as usize).min(frames);
        for f in f0..f1 {
            let t = start_secs + f as f64 / sr;
            let local = t - c.start_secs;
            if local < 0.0 || local >= c.duration_secs {
                continue;
            }
            let src_pos = (c.source_offset_secs + local) * asset_sr;
            if src_pos < 0.0 {
                continue;
            }
            let i0 = src_pos.floor() as usize;
            if i0 >= asset_frames {
                continue;
            }
            let i1 = (i0 + 1).min(asset_frames - 1);
            let frac = (src_pos - i0 as f64) as f32;
            let env = c.envelope_at(local);
            let l = asset.samples[i0 * 2] * (1.0 - frac) + asset.samples[i1 * 2] * frac;
            let r = asset.samples[i0 * 2 + 1] * (1.0 - frac) + asset.samples[i1 * 2 + 1] * frac;
            out_stereo[f * 2] += l * env;
            out_stereo[f * 2 + 1] += r * env;
        }
    }
}

/// Apply a destructive sample-level operation to the selected range of a clip (or the entire clip
/// if no active selection intersects it), creating a new `AudioAsset` so undo remains lossless.
pub fn transform_clip_region<F>(
    proj: &mut Project,
    assets: &mut AssetStore,
    clip_id: u64,
    selection: Option<TimeSelection>,
    new_label: &str,
    mut transform: F,
) -> bool
where
    F: FnMut(&mut [f32], u32),
{
    let Some((_, clip_ref)) = proj.clip(clip_id) else {
        return false;
    };
    let clip = clip_ref.clone();
    let Some(orig_asset) = assets.get(clip.asset_id).cloned() else {
        return false;
    };
    let sr = orig_asset.sample_rate;
    let total_frames = orig_asset.frames();
    if total_frames == 0 {
        return false;
    }
    let mut samples = (*orig_asset.samples).clone();

    let (local_a, local_b) = match selection.filter(|s| s.is_active()) {
        Some(sel) => {
            let (sa, sb) = sel.normalized();
            let ia = sa.max(clip.start_secs);
            let ib = sb.min(clip.end_secs());
            if ib - ia >= 0.002 {
                (ia - clip.start_secs, ib - clip.start_secs)
            } else {
                (0.0, clip.duration_secs)
            }
        }
        None => (0.0, clip.duration_secs),
    };

    let f0 = (((clip.source_offset_secs + local_a) * sr as f64).round() as usize).min(total_frames);
    let f1 = (((clip.source_offset_secs + local_b) * sr as f64).round() as usize).clamp(f0, total_frames);
    if f1 <= f0 {
        return false;
    }

    transform(&mut samples[f0 * 2..f1 * 2], sr);

    let new_asset_id = proj.alloc_id();
    let new_asset = AudioAsset::from_stereo(
        new_asset_id,
        format!("{} ({new_label})", orig_asset.name),
        sr,
        samples,
    );
    assets.insert(new_asset);
    if let Some(c) = proj.clip_mut(clip_id) {
        c.asset_id = new_asset_id;
    }
    true
}

pub fn op_silence(samples: &mut [f32]) {
    samples.fill(0.0);
}

pub fn op_gain_db(samples: &mut [f32], db: f32) {
    let g = db_to_linear(db);
    for s in samples {
        *s = (*s * g).clamp(-1.0, 1.0);
    }
}

pub fn op_normalize_peak(samples: &mut [f32], target_db: f32) {
    let mut peak = 0.0f32;
    for &s in samples.iter() {
        peak = peak.max(s.abs());
    }
    if peak < 1e-6 {
        return;
    }
    let target = db_to_linear(target_db);
    let g = (target / peak).min(64.0);
    for s in samples {
        *s = (*s * g).clamp(-1.0, 1.0);
    }
}

pub fn op_normalize_loudness(samples: &mut [f32], target_lufs: f32) {
    if samples.is_empty() {
        return;
    }
    let mut sum_sq = 0.0f64;
    for &s in samples.iter() {
        sum_sq += (s as f64) * (s as f64);
    }
    let rms = (sum_sq / samples.len() as f64).sqrt() as f32;
    if rms < 1e-6 {
        return;
    }
    let target_rms = db_to_linear(target_lufs + 3.0);
    let mut g = (target_rms / rms).min(32.0);
    // Keep peak safely below -0.3 dBFS
    let peak = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    if peak * g > 0.966 {
        g = 0.966 / peak;
    }
    for s in samples {
        *s = (*s * g).clamp(-1.0, 1.0);
    }
}

pub fn op_fade_in(samples: &mut [f32], curve: FadeCurve) {
    let frames = samples.len() / 2;
    if frames <= 1 {
        return;
    }
    for f in 0..frames {
        let g = curve.eval(f as f32 / (frames - 1) as f32);
        samples[f * 2] *= g;
        samples[f * 2 + 1] *= g;
    }
}

pub fn op_fade_out(samples: &mut [f32], curve: FadeCurve) {
    let frames = samples.len() / 2;
    if frames <= 1 {
        return;
    }
    for f in 0..frames {
        let g = curve.eval(1.0 - f as f32 / (frames - 1) as f32);
        samples[f * 2] *= g;
        samples[f * 2 + 1] *= g;
    }
}

pub fn op_reverse(samples: &mut [f32]) {
    let frames = samples.len() / 2;
    for f in 0..(frames / 2) {
        let j = frames - 1 - f;
        samples.swap(f * 2, j * 2);
        samples.swap(f * 2 + 1, j * 2 + 1);
    }
}

pub fn op_remove_dc_offset(samples: &mut [f32]) {
    let frames = samples.len() / 2;
    if frames == 0 {
        return;
    }
    let mut sum_l = 0.0f64;
    let mut sum_r = 0.0f64;
    for f in 0..frames {
        sum_l += samples[f * 2] as f64;
        sum_r += samples[f * 2 + 1] as f64;
    }
    let dc_l = (sum_l / frames as f64) as f32;
    let dc_r = (sum_r / frames as f64) as f32;
    for f in 0..frames {
        samples[f * 2] -= dc_l;
        samples[f * 2 + 1] -= dc_r;
    }
}

pub fn op_noise_gate(samples: &mut [f32], sample_rate: u32, threshold_db: f32) {
    let thresh = db_to_linear(threshold_db);
    let frames = samples.len() / 2;
    let release_coeff = (-1.0 / (0.045 * sample_rate as f32)).exp();
    let attack_coeff = (-1.0 / (0.004 * sample_rate as f32)).exp();
    let mut env = 0.0f32;
    let mut gate = 0.0f32;
    for f in 0..frames {
        let level = samples[f * 2].abs().max(samples[f * 2 + 1].abs());
        env = if level > env {
            attack_coeff * env + (1.0 - attack_coeff) * level
        } else {
            release_coeff * env + (1.0 - release_coeff) * level
        };
        let target_gate = if env >= thresh { 1.0 } else { 0.02 };
        let c = if target_gate > gate { attack_coeff } else { release_coeff };
        gate = c * gate + (1.0 - c) * target_gate;
        samples[f * 2] *= gate;
        samples[f * 2 + 1] *= gate;
    }
}

/// Change playback speed (and pitch) of a stereo slice by resampling and returning a new buffer.
pub fn speed_change_stereo(samples: &[f32], speed: f32) -> Vec<f32> {
    let speed = speed.clamp(0.25, 4.0);
    let src_frames = samples.len() / 2;
    if src_frames < 2 {
        return samples.to_vec();
    }
    let dst_frames = ((src_frames as f64) / speed as f64).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(dst_frames * 2);
    for i in 0..dst_frames {
        let pos = i as f64 * speed as f64;
        let i0 = (pos.floor() as usize).min(src_frames - 1);
        let i1 = (i0 + 1).min(src_frames - 1);
        let frac = (pos - i0 as f64) as f32;
        out.push(samples[i0 * 2] * (1.0 - frac) + samples[i1 * 2] * frac);
        out.push(samples[i0 * 2 + 1] * (1.0 - frac) + samples[i1 * 2 + 1] * frac);
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToneWaveform {
    Sine,
    Square,
    Saw,
    Triangle,
}

impl ToneWaveform {
    pub const ALL: [Self; 4] = [Self::Sine, Self::Square, Self::Saw, Self::Triangle];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sine => "Sine",
            Self::Square => "Square",
            Self::Saw => "Sawtooth",
            Self::Triangle => "Triangle",
        }
    }
}

pub fn generate_silence(id: u64, sample_rate: u32, duration_secs: f64) -> AudioAsset {
    let frames = ((duration_secs.max(0.05) * sample_rate as f64).round()) as usize;
    AudioAsset::from_stereo(id, "Silence", sample_rate, vec![0.0; frames * 2])
}

pub fn generate_tone(
    id: u64,
    sample_rate: u32,
    waveform: ToneWaveform,
    freq_hz: f32,
    amplitude: f32,
    duration_secs: f64,
) -> AudioAsset {
    let frames = ((duration_secs.max(0.05) * sample_rate as f64).round()) as usize;
    let freq = freq_hz.clamp(20.0, 18_000.0);
    let amp = amplitude.clamp(0.01, 1.0);
    let mut out = Vec::with_capacity(frames * 2);
    let fade_frames = ((0.008 * sample_rate as f32) as usize).min(frames / 4);
    for f in 0..frames {
        let t = f as f32 / sample_rate as f32;
        let phase = (t * freq).fract();
        let raw = match waveform {
            ToneWaveform::Sine => (phase * std::f32::consts::TAU).sin(),
            ToneWaveform::Square => {
                if phase < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            ToneWaveform::Saw => phase * 2.0 - 1.0,
            ToneWaveform::Triangle => 1.0 - 4.0 * (phase - 0.5).abs(),
        };
        let mut env = 1.0f32;
        if fade_frames > 0 && f < fade_frames {
            env = f as f32 / fade_frames as f32;
        } else if fade_frames > 0 && frames - f <= fade_frames {
            env = (frames - f) as f32 / fade_frames as f32;
        }
        let v = raw * amp * env;
        out.push(v);
        out.push(v);
    }
    AudioAsset::from_stereo(id, format!("{} {:.0} Hz", waveform.label(), freq), sample_rate, out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoiseKind {
    White,
    Pink,
}

pub fn generate_noise(
    id: u64,
    sample_rate: u32,
    kind: NoiseKind,
    amplitude: f32,
    duration_secs: f64,
) -> AudioAsset {
    let frames = ((duration_secs.max(0.05) * sample_rate as f64).round()) as usize;
    let amp = amplitude.clamp(0.005, 1.0);
    let mut out = Vec::with_capacity(frames * 2);
    let mut state: u32 = 0x5A17_9C31;
    let mut b0 = 0.0f32;
    let mut b1 = 0.0f32;
    let mut b2 = 0.0f32;
    let mut next_white = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let bits = (state >> 9) | 0x3F80_0000;
        let f = f32::from_bits(bits) - 1.5;
        f * 2.0
    };
    for _ in 0..frames {
        let w = next_white();
        let s = match kind {
            NoiseKind::White => w * amp,
            NoiseKind::Pink => {
                b0 = 0.99765 * b0 + w * 0.099046;
                b1 = 0.96300 * b1 + w * 0.296516;
                b2 = 0.57000 * b2 + w * 1.052691;
                (b0 + b1 + b2 + w * 0.1848) * 0.2 * amp
            }
        };
        out.push(s.clamp(-1.0, 1.0));
        out.push(s.clamp(-1.0, 1.0));
    }
    let name = match kind {
        NoiseKind::White => "White noise",
        NoiseKind::Pink => "Pink noise",
    };
    AudioAsset::from_stereo(id, name, sample_rate, out)
}

pub fn generate_click_track(
    id: u64,
    sample_rate: u32,
    bpm: f32,
    bars: usize,
    beats_per_bar: usize,
) -> AudioAsset {
    let bpm = bpm.clamp(40.0, 240.0);
    let beats_per_bar = beats_per_bar.clamp(1, 12);
    let total_beats = bars.clamp(1, 64) * beats_per_bar;
    let beat_secs = 60.0 / bpm as f64;
    let total_secs = total_beats as f64 * beat_secs;
    let frames = (total_secs * sample_rate as f64).round() as usize;
    let mut out = vec![0.0f32; frames * 2];
    let click_len = (0.032 * sample_rate as f32) as usize;

    for beat in 0..total_beats {
        let start = (beat as f64 * beat_secs * sample_rate as f64).round() as usize;
        let accent = beat % beats_per_bar == 0;
        let freq = if accent { 1_320.0f32 } else { 880.0f32 };
        let amp = if accent { 0.65f32 } else { 0.42f32 };
        for i in 0..click_len {
            let f = start + i;
            if f >= frames {
                break;
            }
            let t = i as f32 / sample_rate as f32;
            let env = (-t * 110.0).exp();
            let v = (t * freq * std::f32::consts::TAU).sin() * env * amp;
            out[f * 2] += v;
            out[f * 2 + 1] += v;
        }
    }
    AudioAsset::from_stereo(id, format!("Click {bpm:.0} BPM"), sample_rate, out)
}

#[derive(Clone, Copy, Debug)]
pub struct SilenceTrimOptions {
    pub threshold_db: f32,
    pub min_silence_secs: f64,
    pub keep_pad_secs: f64,
    pub ripple: bool,
}

impl Default for SilenceTrimOptions {
    fn default() -> Self {
        Self {
            threshold_db: -40.0,
            min_silence_secs: 0.50,
            keep_pad_secs: 0.15,
            ripple: true,
        }
    }
}

/// Detect and remove dead-air pauses on `track_id`, returning `(pauses_trimmed, seconds_saved)`.
pub fn trim_silences_on_track(
    proj: &mut Project,
    assets: &AssetStore,
    track_id: u64,
    opts: SilenceTrimOptions,
) -> (usize, f64) {
    let Some(old_clips) = proj.track(track_id).map(|t| {
        let mut v = t.clips.clone();
        v.sort_by(|a, b| a.start_secs.total_cmp(&b.start_secs));
        v
    }) else {
        return (0, 0.0);
    };

    let thresh_lin = db_to_linear(opts.threshold_db.clamp(-72.0, -6.0));
    let min_sil = opts.min_silence_secs.max(0.10);
    let keep_pad = opts.keep_pad_secs.max(0.0);

    let mut new_clips = Vec::with_capacity(old_clips.len());
    let mut total_pauses = 0usize;
    let mut total_saved = 0.0f64;

    for mut clip in old_clips {
        if opts.ripple {
            clip.start_secs = (clip.start_secs - total_saved).max(0.0);
        }
        let Some(asset) = (!clip.muted)
            .then(|| assets.get(clip.asset_id))
            .flatten()
        else {
            new_clips.push(clip);
            continue;
        };
        let sr = asset.sample_rate.max(1) as f64;
        let frames = asset.frames();
        if clip.duration_secs <= min_sil || frames == 0 {
            new_clips.push(clip);
            continue;
        }

        let win_dur = 0.010;
        let win_frames = ((win_dur * sr).round() as usize).max(16);
        let start_f = ((clip.source_offset_secs * sr).round() as usize).min(frames);
        let end_f = (((clip.source_offset_secs + clip.duration_secs) * sr).round() as usize).min(frames);
        if end_f <= start_f + win_frames {
            new_clips.push(clip);
            continue;
        }

        let num_bins = (end_f - start_f) / win_frames;
        let mut silent_runs: Vec<(f64, f64)> = Vec::new();
        let mut run_start: Option<usize> = None;

        for b in 0..num_bins {
            let f0 = start_f + b * win_frames;
            let f1 = (f0 + win_frames).min(end_f);
            let mut sum_sq = 0.0f64;
            for f in f0..f1 {
                let m = 0.5 * (asset.samples[f * 2] as f64 + asset.samples[f * 2 + 1] as f64);
                sum_sq += m * m;
            }
            let rms = (sum_sq / (f1 - f0).max(1) as f64).sqrt() as f32;
            if rms < thresh_lin {
                if run_start.is_none() {
                    run_start = Some(b);
                }
            } else if let Some(rs) = run_start.take() {
                let t0 = rs as f64 * win_frames as f64 / sr;
                let t1 = b as f64 * win_frames as f64 / sr;
                if t1 - t0 >= min_sil {
                    silent_runs.push((t0, t1));
                }
            }
        }
        if let Some(rs) = run_start {
            let t0 = rs as f64 * win_frames as f64 / sr;
            let t1 = clip.duration_secs;
            if t1 - t0 >= min_sil {
                silent_runs.push((t0, t1));
            }
        }

        if silent_runs.is_empty() {
            new_clips.push(clip);
            continue;
        }

        // Convert silent runs into removable dead-air cut intervals in clip-local seconds.
        let mut cuts: Vec<(f64, f64)> = Vec::new();
        for (rs, re) in silent_runs {
            let run_dur = re - rs;
            let pad_half = (keep_pad * 0.5).min(run_dur * 0.45);
            let mut a = if rs <= 0.015 { 0.0 } else { rs + pad_half };
            let mut b = if re >= clip.duration_secs - 0.015 {
                clip.duration_secs
            } else {
                re - pad_half
            };
            if a > 0.0 {
                let z = find_nearest_zero_crossing(asset, clip.source_offset_secs + a, 0.012);
                a = (z - clip.source_offset_secs).clamp(rs, re);
            }
            if b < clip.duration_secs {
                let z = find_nearest_zero_crossing(asset, clip.source_offset_secs + b, 0.012);
                b = (z - clip.source_offset_secs).clamp(a, re);
            }
            if b - a >= 0.05 {
                cuts.push((a, b));
            }
        }

        if cuts.is_empty() {
            new_clips.push(clip);
            continue;
        }

        // Build kept audio segments between the cut intervals.
        let mut kept_ranges: Vec<(f64, f64)> = Vec::new();
        let mut cursor = 0.0f64;
        for &(ca, cb) in &cuts {
            if ca > cursor + 0.02 {
                kept_ranges.push((cursor, ca));
            }
            total_pauses += 1;
            cursor = cb.max(cursor);
        }
        if clip.duration_secs > cursor + 0.02 {
            kept_ranges.push((cursor, clip.duration_secs));
        }

        if kept_ranges.is_empty() {
            // Entire clip was silent; keep a tiny sliver if all dead air, or count full duration saved.
            total_saved += clip.duration_secs;
            continue;
        }

        let mut clip_saved = 0.0f64;
        let orig_dur = clip.duration_secs;
        let last_idx = kept_ranges.len() - 1;
        for (idx, (sa, sb)) in kept_ranges.into_iter().enumerate() {
            let gap_before = if idx == 0 { sa } else { 0.0 };
            if idx == 0 {
                clip_saved += gap_before;
            }
            let seg_dur = sb - sa;
            let seg_id = if idx == 0 { clip.id } else { proj.alloc_id() };
            let timeline_start = if opts.ripple {
                clip.start_secs + sa - clip_saved
            } else {
                clip.start_secs + sa
            };
            let fade_in = if sa <= 0.005 {
                clip.fade_in_secs.min(seg_dur)
            } else {
                clip.fade_in_secs.max(0.006).min(seg_dur * 0.45)
            };
            let fade_out = if idx == last_idx && sb >= orig_dur - 0.005 {
                clip.fade_out_secs.min(seg_dur)
            } else {
                clip.fade_out_secs.max(0.006).min(seg_dur * 0.45)
            };

            let mut seg = clip.clone();
            seg.id = seg_id;
            seg.start_secs = timeline_start.max(0.0);
            seg.source_offset_secs = clip.source_offset_secs + sa;
            seg.duration_secs = seg_dur;
            seg.fade_in_secs = fade_in;
            seg.fade_out_secs = fade_out;
            seg.automation = slice_clip_automation(&clip, sa, sb);
            new_clips.push(seg);

            // Accumulate interior gap removed after this segment.
            if idx < cuts.len() {
                let (ca, cb) = cuts[idx];
                if sa <= ca + 1e-4 {
                    clip_saved += (cb - ca).max(0.0);
                }
            }
        }
        // Account for trailing cut if it fell after the last kept range.
        if let Some(&(ca, cb)) = cuts.last()
            && cb >= orig_dur - 0.005
            && ca > 0.0
        {
            let expected_saved: f64 = cuts.iter().map(|(a, b)| b - a).sum();
            clip_saved = clip_saved.max(expected_saved);
        }
        total_saved += clip_saved;
    }

    if let Some(t) = proj.track_mut(track_id) {
        t.clips = new_clips;
    }
    (total_pauses, total_saved)
}

#[derive(Clone, Copy, Debug)]
pub struct AutoDuckOptions {
    pub voice_track_id: u64,
    pub duck_db: f32,
    pub threshold_db: f32,
    pub attack_secs: f64,
    pub release_secs: f64,
    pub hold_secs: f64,
}

impl Default for AutoDuckOptions {
    fn default() -> Self {
        Self {
            voice_track_id: 0,
            duck_db: -12.0,
            threshold_db: -34.0,
            attack_secs: 0.15,
            release_secs: 0.45,
            hold_secs: 0.30,
        }
    }
}

/// Generate smooth clip volume automation on `target_track_id` whenever `opts.voice_track_id` speaks.
/// Returns the number of speech segments detected and ducked.
pub fn auto_duck_track(
    proj: &mut Project,
    assets: &AssetStore,
    target_track_id: u64,
    opts: AutoDuckOptions,
) -> usize {
    let Some(voice_clips) = proj.track(opts.voice_track_id).map(|t| t.clips.clone()) else {
        return 0;
    };
    if target_track_id == opts.voice_track_id {
        return 0;
    }

    let thresh_lin = db_to_linear(opts.threshold_db.clamp(-65.0, -6.0));
    let mut active_spans: Vec<(f64, f64)> = Vec::new();
    let bin_dur = 0.025;

    for vc in &voice_clips {
        if vc.muted || vc.duration_secs < 0.02 {
            continue;
        }
        let Some(asset) = assets.get(vc.asset_id) else {
            continue;
        };
        let sr = asset.sample_rate.max(1) as f64;
        let frames = asset.frames();
        let win_frames = ((bin_dur * sr).round() as usize).max(16);
        let f_start = ((vc.source_offset_secs * sr).round() as usize).min(frames);
        let f_end = (((vc.source_offset_secs + vc.duration_secs) * sr).round() as usize).min(frames);
        if f_end <= f_start {
            continue;
        }

        let mut pos = f_start;
        let mut span_s: Option<f64> = None;
        while pos < f_end {
            let sub_end = (pos + win_frames).min(f_end);
            let mut sum_sq = 0.0f64;
            for f in pos..sub_end {
                let m = 0.5 * (asset.samples[f * 2] as f64 + asset.samples[f * 2 + 1] as f64);
                sum_sq += m * m;
            }
            let rms = (sum_sq / (sub_end - pos).max(1) as f64).sqrt() as f32;
            let rel_t = (pos - f_start) as f64 / sr;
            let abs_t = vc.start_secs + rel_t;
            if rms >= thresh_lin {
                if span_s.is_none() {
                    span_s = Some(abs_t);
                }
            } else if let Some(s0) = span_s.take() {
                active_spans.push((s0, abs_t));
            }
            pos = sub_end;
        }
        if let Some(s0) = span_s {
            active_spans.push((s0, vc.end_secs()));
        }
    }

    if active_spans.is_empty() {
        return 0;
    }

    active_spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let attack = opts.attack_secs.clamp(0.02, 2.0);
    let release = opts.release_secs.clamp(0.05, 3.0);
    let merge_gap = opts.hold_secs.max(0.0) + attack + release;

    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (s, e) in active_spans {
        if let Some(last) = merged.last_mut()
            && s <= last.1 + merge_gap
        {
            last.1 = last.1.max(e);
        } else {
            merged.push((s, e));
        }
    }

    let duck_db = opts.duck_db.clamp(-36.0, 0.0);
    let trap_db = |abs_t: f64, vs: f64, ve: f64| -> f32 {
        let pre = vs - attack;
        let post = ve + release;
        if abs_t <= pre || abs_t >= post {
            0.0
        } else if abs_t < vs {
            let u = ((abs_t - pre) / attack).clamp(0.0, 1.0) as f32;
            duck_db * u
        } else if abs_t <= ve {
            duck_db
        } else {
            let u = ((post - abs_t) / release).clamp(0.0, 1.0) as f32;
            duck_db * u
        }
    };

    let Some(target) = proj.track_mut(target_track_id) else {
        return 0;
    };
    let mut regions_applied = 0usize;
    for clip in &mut target.clips {
        if clip.muted || clip.duration_secs <= 0.02 {
            continue;
        }
        let cs = clip.start_secs;
        let ce = clip.end_secs();
        let mut times: Vec<f64> = vec![0.0, clip.duration_secs];
        let mut touched = false;
        for &(vs, ve) in &merged {
            if ve + release <= cs || vs - attack >= ce {
                continue;
            }
            touched = true;
            for knot in [vs - attack, vs, ve, ve + release] {
                if knot > cs + 1e-4 && knot < ce - 1e-4 {
                    times.push(knot - cs);
                }
            }
        }
        if !touched {
            continue;
        }
        regions_applied += merged
            .iter()
            .filter(|&&(vs, ve)| ve + release > cs && vs - attack < ce)
            .count();
        times.sort_by(|a, b| a.total_cmp(b));
        times.dedup_by(|a, b| (*a - *b).abs() < 1e-4);

        let mut pts = Vec::with_capacity(times.len());
        for local in times {
            let abs_t = cs + local;
            let mut db = 0.0f32;
            for &(vs, ve) in &merged {
                db = db.min(trap_db(abs_t, vs, ve));
            }
            pts.push(AutomationPoint {
                time_secs: local,
                gain_db: db,
            });
        }
        clip.automation = pts;
    }

    regions_applied.max(merged.len().min(usize::from(regions_applied > 0)))
}
