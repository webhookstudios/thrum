//! Core data model for Thrum multi-track audio projects, assets, and waveform peak pyramids.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FadeCurve {
    Linear,
    #[default]
    Smooth,
}

impl FadeCurve {
    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::Smooth => "Smooth",
        }
    }

    pub fn eval(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::Smooth => 0.5 - 0.5 * (t * std::f32::consts::PI).cos(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HumFilter {
    #[default]
    Off,
    Hz50,
    Hz60,
}

impl HumFilter {
    pub const ALL: [Self; 3] = [Self::Off, Self::Hz50, Self::Hz60];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Hz50 => "50 Hz",
            Self::Hz60 => "60 Hz",
        }
    }

    pub fn base_hz(self) -> Option<f32> {
        match self {
            Self::Off => None,
            Self::Hz50 => Some(50.0),
            Self::Hz60 => Some(60.0),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackEffects {
    pub bypass_all: bool,

    pub noise_enabled: bool,
    pub noise_strength: f32,
    pub noise_sensitivity: f32,
    pub noise_profile: Option<Vec<f32>>,

    pub hpf_enabled: bool,
    pub hpf_hz: f32,
    pub hum_filter: HumFilter,

    pub leveler_enabled: bool,
    pub comp_threshold_db: f32,
    pub comp_ratio: f32,
    pub comp_attack_ms: f32,
    pub comp_release_ms: f32,
    pub comp_makeup_db: f32,

    pub eq_enabled: bool,
    pub eq_low_db: f32,
    pub eq_mid_db: f32,
    pub eq_mid_hz: f32,
    pub eq_high_db: f32,

    pub echo_enabled: bool,
    pub echo_delay_ms: f32,
    pub echo_feedback: f32,
    pub echo_mix: f32,

    pub reverb_enabled: bool,
    pub reverb_size: f32,
    pub reverb_damp: f32,
    pub reverb_mix: f32,

    pub gate_enabled: bool,
    pub gate_threshold_db: f32,
    pub gate_reduction_db: f32,
    pub gate_release_ms: f32,

    pub deess_enabled: bool,
    pub deess_freq_hz: f32,
    pub deess_threshold_db: f32,
    pub deess_amount: f32,

    pub voice_tone_enabled: bool,
    pub voice_warmth_db: f32,
    pub voice_mud_cut_db: f32,
    pub voice_clarity_db: f32,
    pub voice_air_db: f32,

    pub voice_preset: Option<EasyVoicePreset>,
    pub auto_voice_enabled: bool,
}

impl Default for TrackEffects {
    fn default() -> Self {
        Self {
            bypass_all: false,

            noise_enabled: false,
            noise_strength: 0.65,
            noise_sensitivity: 0.5,
            noise_profile: None,

            hpf_enabled: false,
            hpf_hz: 80.0,
            hum_filter: HumFilter::Off,

            leveler_enabled: false,
            comp_threshold_db: -18.0,
            comp_ratio: 3.5,
            comp_attack_ms: 10.0,
            comp_release_ms: 140.0,
            comp_makeup_db: 2.5,

            eq_enabled: false,
            eq_low_db: 0.0,
            eq_mid_db: 0.0,
            eq_mid_hz: 1_200.0,
            eq_high_db: 0.0,

            echo_enabled: false,
            echo_delay_ms: 280.0,
            echo_feedback: 0.32,
            echo_mix: 0.22,

            reverb_enabled: false,
            reverb_size: 0.45,
            reverb_damp: 0.35,
            reverb_mix: 0.18,

            gate_enabled: false,
            gate_threshold_db: -44.0,
            gate_reduction_db: -18.0,
            gate_release_ms: 120.0,

            deess_enabled: false,
            deess_freq_hz: 6_500.0,
            deess_threshold_db: -22.0,
            deess_amount: 0.45,

            voice_tone_enabled: false,
            voice_warmth_db: 0.0,
            voice_mud_cut_db: 0.0,
            voice_clarity_db: 0.0,
            voice_air_db: 0.0,

            voice_preset: None,
            auto_voice_enabled: false,
        }
    }
}

impl TrackEffects {
    pub fn apply_easy_voice(&mut self, preset: EasyVoicePreset) {
        if preset != EasyVoicePreset::NaturalReset {
            self.voice_preset = Some(preset);
        }
        match preset {
            EasyVoicePreset::CleanVoice => {
                self.bypass_all = false;
                self.hpf_enabled = true;
                self.hpf_hz = 85.0;
                self.noise_enabled = true;
                self.noise_strength = 0.65;
                self.noise_sensitivity = 0.50;
                self.gate_enabled = true;
                self.gate_threshold_db = -46.0;
                self.gate_reduction_db = -14.0;
                self.gate_release_ms = 140.0;
                self.deess_enabled = true;
                self.deess_freq_hz = 6_500.0;
                self.deess_threshold_db = -22.0;
                self.deess_amount = 0.35;
                self.voice_tone_enabled = true;
                self.voice_warmth_db = 0.5;
                self.voice_mud_cut_db = 2.0;
                self.voice_clarity_db = 2.5;
                self.voice_air_db = 1.5;
                self.leveler_enabled = true;
                self.comp_threshold_db = -17.0;
                self.comp_ratio = 2.8;
                self.comp_attack_ms = 12.0;
                self.comp_release_ms = 150.0;
                self.comp_makeup_db = 2.0;
                self.eq_enabled = false;
            }
            EasyVoicePreset::Podcast => {
                self.bypass_all = false;
                self.hpf_enabled = true;
                self.hpf_hz = 90.0;
                self.noise_enabled = true;
                self.noise_strength = 0.72;
                self.noise_sensitivity = 0.52;
                self.gate_enabled = true;
                self.gate_threshold_db = -42.0;
                self.gate_reduction_db = -20.0;
                self.gate_release_ms = 120.0;
                self.deess_enabled = true;
                self.deess_freq_hz = 6_500.0;
                self.deess_threshold_db = -24.0;
                self.deess_amount = 0.50;
                self.voice_tone_enabled = true;
                self.voice_warmth_db = 2.0;
                self.voice_mud_cut_db = 3.0;
                self.voice_clarity_db = 3.0;
                self.voice_air_db = 2.0;
                self.leveler_enabled = true;
                self.comp_threshold_db = -19.5;
                self.comp_ratio = 4.0;
                self.comp_attack_ms = 8.0;
                self.comp_release_ms = 125.0;
                self.comp_makeup_db = 3.2;
                self.eq_enabled = false;
            }
            EasyVoicePreset::WarmSmooth => {
                self.bypass_all = false;
                self.hpf_enabled = true;
                self.hpf_hz = 75.0;
                self.noise_enabled = true;
                self.noise_strength = 0.55;
                self.noise_sensitivity = 0.45;
                self.gate_enabled = true;
                self.gate_threshold_db = -48.0;
                self.gate_reduction_db = -12.0;
                self.gate_release_ms = 160.0;
                self.deess_enabled = true;
                self.deess_freq_hz = 6_000.0;
                self.deess_threshold_db = -25.0;
                self.deess_amount = 0.55;
                self.voice_tone_enabled = true;
                self.voice_warmth_db = 3.0;
                self.voice_mud_cut_db = 1.5;
                self.voice_clarity_db = 0.5;
                self.voice_air_db = 0.0;
                self.leveler_enabled = true;
                self.comp_threshold_db = -16.0;
                self.comp_ratio = 2.5;
                self.comp_attack_ms = 14.0;
                self.comp_release_ms = 160.0;
                self.comp_makeup_db = 1.5;
                self.eq_enabled = false;
            }
            EasyVoicePreset::Broadcast => {
                self.bypass_all = false;
                self.hpf_enabled = true;
                self.hpf_hz = 95.0;
                self.noise_enabled = true;
                self.noise_strength = 0.75;
                self.noise_sensitivity = 0.55;
                self.gate_enabled = true;
                self.gate_threshold_db = -40.0;
                self.gate_reduction_db = -24.0;
                self.gate_release_ms = 100.0;
                self.deess_enabled = true;
                self.deess_freq_hz = 6_800.0;
                self.deess_threshold_db = -24.0;
                self.deess_amount = 0.55;
                self.voice_tone_enabled = true;
                self.voice_warmth_db = 2.5;
                self.voice_mud_cut_db = 3.5;
                self.voice_clarity_db = 4.0;
                self.voice_air_db = 2.5;
                self.leveler_enabled = true;
                self.comp_threshold_db = -22.0;
                self.comp_ratio = 5.2;
                self.comp_attack_ms = 4.0;
                self.comp_release_ms = 110.0;
                self.comp_makeup_db = 4.8;
                self.eq_enabled = false;
            }
            EasyVoicePreset::Voiceover => {
                self.bypass_all = false;
                self.hpf_enabled = true;
                self.hpf_hz = 80.0;
                self.noise_enabled = true;
                self.noise_strength = 0.60;
                self.noise_sensitivity = 0.48;
                self.gate_enabled = true;
                self.gate_threshold_db = -47.0;
                self.gate_reduction_db = -14.0;
                self.gate_release_ms = 140.0;
                self.deess_enabled = true;
                self.deess_freq_hz = 6_800.0;
                self.deess_threshold_db = -23.0;
                self.deess_amount = 0.45;
                self.voice_tone_enabled = true;
                self.voice_warmth_db = 1.2;
                self.voice_mud_cut_db = 2.5;
                self.voice_clarity_db = 3.2;
                self.voice_air_db = 2.2;
                self.leveler_enabled = true;
                self.comp_threshold_db = -18.0;
                self.comp_ratio = 3.2;
                self.comp_attack_ms = 10.0;
                self.comp_release_ms = 140.0;
                self.comp_makeup_db = 2.6;
                self.eq_enabled = false;
            }
            EasyVoicePreset::RoomRescue => {
                self.bypass_all = false;
                self.hpf_enabled = true;
                self.hpf_hz = 110.0;
                self.noise_enabled = true;
                self.noise_strength = 0.85;
                self.noise_sensitivity = 0.62;
                self.gate_enabled = true;
                self.gate_threshold_db = -38.0;
                self.gate_reduction_db = -26.0;
                self.gate_release_ms = 90.0;
                self.deess_enabled = true;
                self.deess_freq_hz = 6_400.0;
                self.deess_threshold_db = -22.0;
                self.deess_amount = 0.45;
                self.voice_tone_enabled = true;
                self.voice_warmth_db = 0.5;
                self.voice_mud_cut_db = 4.0;
                self.voice_clarity_db = 2.8;
                self.voice_air_db = 1.0;
                self.leveler_enabled = true;
                self.comp_threshold_db = -20.0;
                self.comp_ratio = 3.6;
                self.comp_attack_ms = 7.0;
                self.comp_release_ms = 120.0;
                self.comp_makeup_db = 3.0;
                self.eq_enabled = false;
            }
            EasyVoicePreset::NaturalReset => {
                let profile = self.noise_profile.take();
                *self = Self::default();
                self.noise_profile = profile;
            }
        }
    }

    pub fn apply_voice_preset(&mut self, preset: VoicePreset) {
        self.leveler_enabled = true;
        match preset {
            VoicePreset::Gentle => {
                self.comp_threshold_db = -16.0;
                self.comp_ratio = 2.5;
                self.comp_attack_ms = 14.0;
                self.comp_release_ms = 160.0;
                self.comp_makeup_db = 1.5;
            }
            VoicePreset::Podcast => {
                self.comp_threshold_db = -19.0;
                self.comp_ratio = 3.8;
                self.comp_attack_ms = 8.0;
                self.comp_release_ms = 130.0;
                self.comp_makeup_db = 3.0;
            }
            VoicePreset::Broadcast => {
                self.comp_threshold_db = -23.0;
                self.comp_ratio = 5.5;
                self.comp_attack_ms = 4.0;
                self.comp_release_ms = 110.0;
                self.comp_makeup_db = 5.0;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoicePreset {
    Gentle,
    Podcast,
    Broadcast,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EasyVoicePreset {
    CleanVoice,
    Podcast,
    WarmSmooth,
    Broadcast,
    Voiceover,
    RoomRescue,
    NaturalReset,
}

impl EasyVoicePreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::CleanVoice => "Clean Voice",
            Self::Podcast => "Podcast",
            Self::WarmSmooth => "Warm & Smooth",
            Self::Broadcast => "Broadcast",
            Self::Voiceover => "Voiceover",
            Self::RoomRescue => "Room Rescue",
            Self::NaturalReset => "Natural",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutomationPoint {
    pub time_secs: f64,
    pub gain_db: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clip {
    pub id: u64,
    pub name: String,
    pub asset_id: u64,
    pub start_secs: f64,
    pub source_offset_secs: f64,
    pub duration_secs: f64,
    pub gain_db: f32,
    pub fade_in_secs: f64,
    pub fade_out_secs: f64,
    pub fade_curve: FadeCurve,
    pub muted: bool,
    pub automation: Vec<AutomationPoint>,
}

impl Default for Clip {
    fn default() -> Self {
        Self {
            id: 0,
            name: "Clip".into(),
            asset_id: 0,
            start_secs: 0.0,
            source_offset_secs: 0.0,
            duration_secs: 0.0,
            gain_db: 0.0,
            fade_in_secs: 0.0,
            fade_out_secs: 0.0,
            fade_curve: FadeCurve::Smooth,
            muted: false,
            automation: Vec::new(),
        }
    }
}

impl Clip {
    pub fn end_secs(&self) -> f64 {
        self.start_secs + self.duration_secs.max(0.0)
    }

    pub fn automation_db_at(&self, local_secs: f64) -> f32 {
        if self.automation.is_empty() {
            return 0.0;
        }
        if local_secs <= self.automation[0].time_secs {
            return self.automation[0].gain_db;
        }
        let last = self.automation[self.automation.len() - 1];
        if local_secs >= last.time_secs {
            return last.gain_db;
        }
        let idx = self
            .automation
            .partition_point(|pt| pt.time_secs <= local_secs);
        let a = self.automation[idx.saturating_sub(1)];
        let b = self.automation[idx.min(self.automation.len() - 1)];
        let span = (b.time_secs - a.time_secs).max(1e-9);
        let t = ((local_secs - a.time_secs) / span).clamp(0.0, 1.0) as f32;
        a.gain_db + (b.gain_db - a.gain_db) * t
    }

    pub fn envelope_at(&self, local_secs: f64) -> f32 {
        if self.muted || local_secs < 0.0 || local_secs > self.duration_secs {
            return 0.0;
        }
        let mut g = db_to_linear(self.gain_db + self.automation_db_at(local_secs));
        if self.fade_in_secs > 1e-4 && local_secs < self.fade_in_secs {
            g *= self.fade_curve.eval((local_secs / self.fade_in_secs) as f32);
        }
        let rem = self.duration_secs - local_secs;
        if self.fade_out_secs > 1e-4 && rem < self.fade_out_secs {
            g *= self.fade_curve.eval((rem / self.fade_out_secs) as f32);
        }
        g
    }
}

/// Find overlapping unmuted clip pairs on a track: `(left_idx, right_idx, overlap_start, overlap_end)`.
pub fn track_crossfade_overlaps(clips: &[Clip]) -> Vec<(usize, usize, f64, f64)> {
    let mut out = Vec::new();
    for i in 0..clips.len() {
        let a = &clips[i];
        if a.muted || a.duration_secs <= 0.002 {
            continue;
        }
        for j in (i + 1)..clips.len() {
            let b = &clips[j];
            if b.muted || b.duration_secs <= 0.002 {
                continue;
            }
            let (left_i, right_i, left, right) = if a.start_secs <= b.start_secs {
                (i, j, a, b)
            } else {
                (j, i, b, a)
            };
            let ov_start = left.start_secs.max(right.start_secs);
            let ov_end = left.end_secs().min(right.end_secs());
            if ov_end > ov_start + 0.002 {
                out.push((left_i, right_i, ov_start, ov_end));
            }
        }
    }
    out
}

/// Equal-power crossfade gain multiplier for `track.clips[clip_idx]` at timeline time `t_secs`.
pub fn crossfade_gain_at(track: &Track, clip_idx: usize, t_secs: f64) -> f32 {
    if track.clips.len() < 2 {
        return 1.0;
    }
    let c = &track.clips[clip_idx];
    if c.muted {
        return 1.0;
    }
    let mut gain = 1.0f32;
    for (j, other) in track.clips.iter().enumerate() {
        if j == clip_idx || other.muted {
            continue;
        }
        let ov_start = c.start_secs.max(other.start_secs);
        let ov_end = c.end_secs().min(other.end_secs());
        if ov_end <= ov_start + 0.002 || t_secs < ov_start || t_secs > ov_end {
            continue;
        }
        let u = ((t_secs - ov_start) / (ov_end - ov_start)).clamp(0.0, 1.0) as f32;
        let is_outgoing =
            c.start_secs < other.start_secs || ((c.start_secs - other.start_secs).abs() < 1e-6 && clip_idx < j);
        let factor = if is_outgoing {
            (u * std::f32::consts::FRAC_PI_2).cos()
        } else {
            (u * std::f32::consts::FRAC_PI_2).sin()
        };
        gain *= factor;
    }
    gain
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Track {
    pub id: u64,
    pub name: String,
    pub color_idx: usize,
    pub gain_db: f32,
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub armed: bool,
    pub height: f32,
    pub collapsed: bool,
    pub fx: TrackEffects,
    pub clips: Vec<Clip>,
}

impl Default for Track {
    fn default() -> Self {
        Self {
            id: 0,
            name: "Track".into(),
            color_idx: 0,
            gain_db: 0.0,
            pan: 0.0,
            mute: false,
            solo: false,
            armed: false,
            height: 132.0,
            collapsed: false,
            fx: TrackEffects::default(),
            clips: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Marker {
    pub id: u64,
    pub time_secs: f64,
    pub label: String,
}

impl Default for Marker {
    fn default() -> Self {
        Self {
            id: 0,
            time_secs: 0.0,
            label: "Marker".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub title: String,
    pub sample_rate: u32,
    pub tracks: Vec<Track>,
    pub markers: Vec<Marker>,
    pub master_gain_db: f32,
    pub loop_enabled: bool,
    pub loop_start: f64,
    pub loop_end: f64,
    pub snap_enabled: bool,
    pub auto_crossfade: bool,
    pub zero_crossing_splits: bool,
    pub next_id: u64,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            title: "Untitled session".into(),
            sample_rate: DEFAULT_SAMPLE_RATE,
            tracks: Vec::new(),
            markers: Vec::new(),
            master_gain_db: 0.0,
            loop_enabled: false,
            loop_start: 0.0,
            loop_end: 8.0,
            snap_enabled: true,
            auto_crossfade: true,
            zero_crossing_splits: true,
            next_id: 1,
        }
    }
}

impl Project {
    pub fn new(title: impl Into<String>, sample_rate: u32) -> Self {
        Self {
            title: title.into(),
            sample_rate: sample_rate.clamp(8_000, 192_000),
            ..Default::default()
        }
    }

    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        id
    }

    pub fn add_track(&mut self, name: impl Into<String>) -> u64 {
        let id = self.alloc_id();
        let color_idx = self.tracks.len() % 6;
        let armed = self.tracks.is_empty();
        self.tracks.push(Track {
            id,
            name: name.into(),
            color_idx,
            armed,
            ..Default::default()
        });
        id
    }

    pub fn track(&self, id: u64) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }

    pub fn track_mut(&mut self, id: u64) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.id == id)
    }

    pub fn clip(&self, id: u64) -> Option<(&Track, &Clip)> {
        for t in &self.tracks {
            if let Some(c) = t.clips.iter().find(|c| c.id == id) {
                return Some((t, c));
            }
        }
        None
    }

    pub fn clip_mut(&mut self, id: u64) -> Option<&mut Clip> {
        for t in &mut self.tracks {
            if let Some(c) = t.clips.iter_mut().find(|c| c.id == id) {
                return Some(c);
            }
        }
        None
    }

    pub fn any_solo(&self) -> bool {
        self.tracks.iter().any(|t| t.solo)
    }

    pub fn duration_secs(&self) -> f64 {
        let mut max_end = 0.0f64;
        for t in &self.tracks {
            for c in &t.clips {
                max_end = max_end.max(c.end_secs());
            }
        }
        max_end
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TimeSelection {
    pub start_secs: f64,
    pub end_secs: f64,
    pub track_id: Option<u64>,
}

impl TimeSelection {
    pub fn normalized(&self) -> (f64, f64) {
        if self.start_secs <= self.end_secs {
            (self.start_secs.max(0.0), self.end_secs.max(0.0))
        } else {
            (self.end_secs.max(0.0), self.start_secs.max(0.0))
        }
    }

    pub fn len_secs(&self) -> f64 {
        let (a, b) = self.normalized();
        (b - a).max(0.0)
    }

    pub fn is_active(&self) -> bool {
        self.len_secs() >= 0.002
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PeakBin {
    pub min: f32,
    pub max: f32,
    pub rms: f32,
}

#[derive(Clone, Debug, Default)]
pub struct PeakPyramid {
    /// 64 frames per bin
    pub l1: Vec<PeakBin>,
    /// 512 frames per bin
    pub l2: Vec<PeakBin>,
    /// 4096 frames per bin
    pub l3: Vec<PeakBin>,
}

impl PeakPyramid {
    pub fn from_stereo(samples: &[f32]) -> Self {
        let frames = samples.len() / 2;
        if frames == 0 {
            return Self::default();
        }
        let l1 = build_bins_from_samples(samples, 64);
        let l2 = downsample_bins(&l1, 8);
        let l3 = downsample_bins(&l2, 8);
        Self { l1, l2, l3 }
    }

    /// Return `(min, max, rms)` across `[start_frame, end_frame)` using the best mip level.
    pub fn query_range(&self, start_frame: usize, end_frame: usize) -> PeakBin {
        if end_frame <= start_frame || self.l1.is_empty() {
            return PeakBin::default();
        }
        let span = end_frame - start_frame;
        let (bins, step) = if span >= 8192 && !self.l3.is_empty() {
            (&self.l3, 4096usize)
        } else if span >= 1024 && !self.l2.is_empty() {
            (&self.l2, 512usize)
        } else {
            (&self.l1, 64usize)
        };
        let i0 = (start_frame / step).min(bins.len() - 1);
        let i1 = ((end_frame.saturating_sub(1)) / step).min(bins.len() - 1);
        let mut min_v = 1.0f32;
        let mut max_v = -1.0f32;
        let mut rms_sq = 0.0f32;
        let count = (i1 - i0 + 1) as f32;
        for b in &bins[i0..=i1] {
            min_v = min_v.min(b.min);
            max_v = max_v.max(b.max);
            rms_sq += b.rms * b.rms;
        }
        PeakBin {
            min: min_v,
            max: max_v,
            rms: (rms_sq / count).sqrt(),
        }
    }
}

fn build_bins_from_samples(samples: &[f32], block: usize) -> Vec<PeakBin> {
    let frames = samples.len() / 2;
    let count = frames.div_ceil(block);
    let mut out = Vec::with_capacity(count);
    for b in 0..count {
        let f0 = b * block;
        let f1 = (f0 + block).min(frames);
        let mut min_v = 0.0f32;
        let mut max_v = 0.0f32;
        let mut sum_sq = 0.0f32;
        let mut first = true;
        for f in f0..f1 {
            let l = samples[f * 2];
            let r = samples[f * 2 + 1];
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
        let n = (f1 - f0).max(1) as f32;
        out.push(PeakBin {
            min: min_v,
            max: max_v,
            rms: (sum_sq / n).sqrt(),
        });
    }
    out
}

fn downsample_bins(src: &[PeakBin], factor: usize) -> Vec<PeakBin> {
    let count = src.len().div_ceil(factor);
    let mut out = Vec::with_capacity(count);
    for chunk in src.chunks(factor) {
        let mut min_v = chunk[0].min;
        let mut max_v = chunk[0].max;
        let mut rms_sq = 0.0f32;
        for b in chunk {
            min_v = min_v.min(b.min);
            max_v = max_v.max(b.max);
            rms_sq += b.rms * b.rms;
        }
        out.push(PeakBin {
            min: min_v,
            max: max_v,
            rms: (rms_sq / chunk.len() as f32).sqrt(),
        });
    }
    out
}

#[derive(Clone, Debug)]
pub struct AudioAsset {
    pub id: u64,
    pub name: String,
    pub sample_rate: u32,
    /// Interleaved stereo `f32` samples.
    pub samples: Arc<Vec<f32>>,
    pub peaks: Arc<PeakPyramid>,
}

impl AudioAsset {
    pub fn from_stereo(id: u64, name: impl Into<String>, sample_rate: u32, samples: Vec<f32>) -> Self {
        let sample_rate = sample_rate.max(8_000);
        let peaks = PeakPyramid::from_stereo(&samples);
        Self {
            id,
            name: name.into(),
            sample_rate,
            samples: Arc::new(samples),
            peaks: Arc::new(peaks),
        }
    }

    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }

    pub fn duration_secs(&self) -> f64 {
        self.frames() as f64 / self.sample_rate as f64
    }

    pub fn with_samples(&self, id: u64, name: impl Into<String>, samples: Vec<f32>) -> Self {
        Self::from_stereo(id, name, self.sample_rate, samples)
    }

    pub fn resampled(&self, target_rate: u32) -> Self {
        if self.sample_rate == target_rate {
            return self.clone();
        }
        let samples = resample_stereo(&self.samples, self.sample_rate, target_rate);
        Self::from_stereo(self.id, self.name.clone(), target_rate, samples)
    }

    /// Compute peak and RMS levels in dBFS for `[start_secs, end_secs]`.
    pub fn measure_stats(&self, start_secs: f64, end_secs: f64) -> (f32, f32) {
        let frames = self.frames();
        if frames == 0 {
            return (-120.0, -120.0);
        }
        let f0 = ((start_secs * self.sample_rate as f64).round() as usize).min(frames);
        let f1 = ((end_secs * self.sample_rate as f64).round() as usize).clamp(f0, frames);
        if f1 <= f0 {
            return (-120.0, -120.0);
        }
        let mut peak = 0.0f32;
        let mut sum_sq = 0.0f64;
        for f in f0..f1 {
            let l = self.samples[f * 2];
            let r = self.samples[f * 2 + 1];
            peak = peak.max(l.abs()).max(r.abs());
            sum_sq += (l as f64 * l as f64 + r as f64 * r as f64) * 0.5;
        }
        let rms = (sum_sq / (f1 - f0) as f64).sqrt() as f32;
        (linear_to_db(peak), linear_to_db(rms))
    }
}

#[derive(Clone, Debug, Default)]
pub struct AssetStore {
    pub assets: BTreeMap<u64, AudioAsset>,
}

impl AssetStore {
    pub fn insert(&mut self, asset: AudioAsset) -> u64 {
        let id = asset.id;
        self.assets.insert(id, asset);
        id
    }

    pub fn get(&self, id: u64) -> Option<&AudioAsset> {
        self.assets.get(&id)
    }
}

/// Linear-interpolated stereo resampling from `from_rate` to `to_rate`.
pub fn resample_stereo(samples: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if from_rate == to_rate || samples.len() < 2 {
        return samples.to_vec();
    }
    let src_frames = samples.len() / 2;
    let ratio = from_rate as f64 / to_rate as f64;
    let dst_frames = ((src_frames as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(dst_frames * 2);
    for i in 0..dst_frames {
        let pos = i as f64 * ratio;
        let i0 = (pos.floor() as usize).min(src_frames - 1);
        let i1 = (i0 + 1).min(src_frames - 1);
        let frac = (pos - i0 as f64) as f32;
        let l = samples[i0 * 2] * (1.0 - frac) + samples[i1 * 2] * frac;
        let r = samples[i0 * 2 + 1] * (1.0 - frac) + samples[i1 * 2 + 1] * frac;
        out.push(l);
        out.push(r);
    }
    out
}

pub fn db_to_linear(db: f32) -> f32 {
    if db <= -96.0 {
        0.0
    } else {
        10.0f32.powf(db / 20.0)
    }
}

pub fn linear_to_db(lin: f32) -> f32 {
    if lin <= 1e-6 {
        -120.0
    } else {
        20.0 * lin.log10()
    }
}

pub fn format_time(secs: f64) -> String {
    let secs = secs.max(0.0);
    let total_ms = (secs * 1000.0).round() as u64;
    let ms = total_ms % 1000;
    let total_s = total_ms / 1000;
    let s = total_s % 60;
    let m = (total_s / 60) % 60;
    let h = total_s / 3600;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}.{ms:03}")
    } else {
        format!("{m:02}:{s:02}.{ms:03}")
    }
}
