//! Real-time and offline DSP: biquad filters, AC hum notch, voice leveler/compressor,
//! spectral noise reduction (`rustfft`), stereo delay/reverb, soft limiter, and spectrum analyzer.

use std::f32::consts::TAU;
use std::sync::Arc;

use rustfft::FftPlanner;
use rustfft::num_complex::Complex;
use thrum_core::model::{EasyVoicePreset, HumFilter, TrackEffects, db_to_linear, linear_to_db};

pub const FFT_SIZE: usize = 1024;
pub const FFT_HOP: usize = 512;
pub const FFT_BINS: usize = FFT_SIZE / 2 + 1;

#[derive(Clone, Default)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1_l: f32,
    z2_l: f32,
    z1_r: f32,
    z2_r: f32,
}

impl Biquad {
    pub fn set_highpass(&mut self, sr: f32, freq: f32, q: f32) {
        let w0 = TAU * (freq / sr).clamp(0.0005, 0.45);
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.2));
        let a0 = 1.0 + alpha;
        self.b0 = ((1.0 + cos_w) * 0.5) / a0;
        self.b1 = -(1.0 + cos_w) / a0;
        self.b2 = ((1.0 + cos_w) * 0.5) / a0;
        self.a1 = (-2.0 * cos_w) / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    pub fn set_notch(&mut self, sr: f32, freq: f32, q: f32) {
        let w0 = TAU * (freq / sr).clamp(0.0005, 0.48);
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.5));
        let a0 = 1.0 + alpha;
        self.b0 = 1.0 / a0;
        self.b1 = (-2.0 * cos_w) / a0;
        self.b2 = 1.0 / a0;
        self.a1 = (-2.0 * cos_w) / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    pub fn set_peaking(&mut self, sr: f32, freq: f32, q: f32, db: f32) {
        let a = 10.0f32.powf(db / 40.0);
        let w0 = TAU * (freq / sr).clamp(0.001, 0.45);
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.2));
        let a0 = 1.0 + alpha / a;
        self.b0 = (1.0 + alpha * a) / a0;
        self.b1 = (-2.0 * cos_w) / a0;
        self.b2 = (1.0 - alpha * a) / a0;
        self.a1 = (-2.0 * cos_w) / a0;
        self.a2 = (1.0 - alpha / a) / a0;
    }

    pub fn set_low_shelf(&mut self, sr: f32, freq: f32, db: f32) {
        let a = 10.0f32.powf(db / 40.0);
        let w0 = TAU * (freq / sr).clamp(0.001, 0.45);
        let cos_w = w0.cos();
        let sin_w = w0.sin();
        let beta = (a.sqrt() * 2.0).sqrt() * sin_w * 0.5;
        let a0 = (a + 1.0) + (a - 1.0) * cos_w + beta;
        self.b0 = (a * ((a + 1.0) - (a - 1.0) * cos_w + beta)) / a0;
        self.b1 = (2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w)) / a0;
        self.b2 = (a * ((a + 1.0) - (a - 1.0) * cos_w - beta)) / a0;
        self.a1 = (-2.0 * ((a - 1.0) + (a + 1.0) * cos_w)) / a0;
        self.a2 = ((a + 1.0) + (a - 1.0) * cos_w - beta) / a0;
    }

    pub fn set_high_shelf(&mut self, sr: f32, freq: f32, db: f32) {
        let a = 10.0f32.powf(db / 40.0);
        let w0 = TAU * (freq / sr).clamp(0.001, 0.45);
        let cos_w = w0.cos();
        let sin_w = w0.sin();
        let beta = (a.sqrt() * 2.0).sqrt() * sin_w * 0.5;
        let a0 = (a + 1.0) - (a - 1.0) * cos_w + beta;
        self.b0 = (a * ((a + 1.0) + (a - 1.0) * cos_w + beta)) / a0;
        self.b1 = (-2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w)) / a0;
        self.b2 = (a * ((a + 1.0) + (a - 1.0) * cos_w - beta)) / a0;
        self.a1 = (2.0 * ((a - 1.0) - (a + 1.0) * cos_w)) / a0;
        self.a2 = ((a + 1.0) - (a - 1.0) * cos_w - beta) / a0;
    }

    /// Constant 0 dB peak gain bandpass filter for isolating frequency bands (e.g. de-esser sidechain).
    pub fn set_bandpass(&mut self, sr: f32, freq: f32, q: f32) {
        let w0 = TAU * (freq / sr).clamp(0.001, 0.45);
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.2));
        let a0 = 1.0 + alpha;
        self.b0 = alpha / a0;
        self.b1 = 0.0;
        self.b2 = -alpha / a0;
        self.a1 = (-2.0 * cos_w) / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let yl = self.b0 * l + self.z1_l;
        self.z1_l = self.b1 * l - self.a1 * yl + self.z2_l;
        self.z2_l = self.b2 * l - self.a2 * yl;

        let yr = self.b0 * r + self.z1_r;
        self.z1_r = self.b1 * r - self.a1 * yr + self.z2_r;
        self.z2_r = self.b2 * r - self.a2 * yr;
        (yl, yr)
    }

    /// Approximate magnitude response (in dB) at frequency `freq` Hz.
    pub fn mag_db(&self, sr: f32, freq: f32) -> f32 {
        let w = TAU * (freq / sr).clamp(0.0001, 0.49);
        let c1 = w.cos();
        let s1 = w.sin();
        let c2 = (2.0 * w).cos();
        let s2 = (2.0 * w).sin();
        let num_re = self.b0 + self.b1 * c1 + self.b2 * c2;
        let num_im = -self.b1 * s1 - self.b2 * s2;
        let den_re = 1.0 + self.a1 * c1 + self.a2 * c2;
        let den_im = -self.a1 * s1 - self.a2 * s2;
        let num_sq = num_re * num_re + num_im * num_im;
        let den_sq = (den_re * den_re + den_im * den_im).max(1e-12);
        10.0 * (num_sq / den_sq).max(1e-12).log10()
    }
}

/// Compute the combined 3-band EQ magnitude response curve for UI plotting.
pub fn eq_curve_db(sr: f32, fx: &TrackEffects, freqs: &[f32]) -> Vec<f32> {
    let mut low = Biquad::default();
    let mut mid = Biquad::default();
    let mut high = Biquad::default();
    low.set_low_shelf(sr, 130.0, fx.eq_low_db.clamp(-15.0, 15.0));
    mid.set_peaking(sr, fx.eq_mid_hz.clamp(220.0, 6_000.0), 0.9, fx.eq_mid_db.clamp(-15.0, 15.0));
    high.set_high_shelf(sr, 5_000.0, fx.eq_high_db.clamp(-15.0, 15.0));
    freqs
        .iter()
        .map(|&f| low.mag_db(sr, f) + mid.mag_db(sr, f) + high.mag_db(sr, f))
        .collect()
}

/// Smooth soft-knee dynamics compressor / voice leveler.
pub struct Compressor {
    sr: f32,
    env: f32,
    last_gr_db: f32,
}

impl Compressor {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sr: sample_rate.max(8_000) as f32,
            env: 0.0,
            last_gr_db: 0.0,
        }
    }

    pub fn last_gain_reduction_db(&self) -> f32 {
        self.last_gr_db
    }

    pub fn process(&mut self, l: f32, r: f32, fx: &TrackEffects) -> (f32, f32) {
        let det = l.abs().max(r.abs());
        let att_c = (-1.0 / ((fx.comp_attack_ms.max(1.0) * 0.001) * self.sr)).exp();
        let rel_c = (-1.0 / ((fx.comp_release_ms.max(10.0) * 0.001) * self.sr)).exp();
        let c = if det > self.env { att_c } else { rel_c };
        self.env = c * self.env + (1.0 - c) * det;

        let level_db = linear_to_db(self.env);
        let thresh = fx.comp_threshold_db.clamp(-48.0, 0.0);
        let ratio = fx.comp_ratio.clamp(1.0, 16.0);
        let knee = 4.0f32;
        let over = level_db - thresh;

        let gr_db = if over <= -knee * 0.5 {
            0.0
        } else if over < knee * 0.5 {
            let x = over + knee * 0.5;
            (1.0 / ratio - 1.0) * (x * x) / (2.0 * knee)
        } else {
            over * (1.0 / ratio - 1.0)
        };

        self.last_gr_db = -gr_db;
        let total_gain = db_to_linear(gr_db + fx.comp_makeup_db.clamp(-12.0, 24.0));
        (l * total_gain, r * total_gain)
    }
}

/// Smooth breath / background silence gate for vocal tracks.
pub struct VoiceGate {
    sr: f32,
    env: f32,
    gain: f32,
}

impl VoiceGate {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sr: sample_rate.max(8_000) as f32,
            env: 0.0,
            gain: 1.0,
        }
    }

    pub fn process(&mut self, l: f32, r: f32, threshold_db: f32, reduction_db: f32, release_ms: f32) -> (f32, f32) {
        let det = l.abs().max(r.abs());
        let att_c = (-1.0 / (0.004 * self.sr)).exp();
        let rel_c = (-1.0 / ((release_ms.clamp(20.0, 600.0) * 0.001) * self.sr)).exp();
        let c_env = if det > self.env { att_c } else { rel_c };
        self.env = c_env * self.env + (1.0 - c_env) * det;

        let thresh = db_to_linear(threshold_db.clamp(-70.0, -10.0));
        let floor = db_to_linear(reduction_db.clamp(-48.0, 0.0));
        let target = if self.env >= thresh {
            1.0
        } else if self.env <= thresh * 0.5 {
            floor
        } else {
            let t = (self.env - thresh * 0.5) / (thresh * 0.5).max(1e-6);
            floor + (1.0 - floor) * t
        };
        let c_gain = if target > self.gain { att_c } else { rel_c };
        self.gain = c_gain * self.gain + (1.0 - c_gain) * target;
        (l * self.gain, r * self.gain)
    }
}

/// Dynamic high-frequency de-esser that gently tames harsh S/T sibilance without dulling vocals.
pub struct DeEsser {
    sr: f32,
    band: Biquad,
    env: f32,
    att: f32,
    last_freq: f32,
}

impl DeEsser {
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(8_000) as f32;
        let mut band = Biquad::default();
        band.set_bandpass(sr, 6_500.0, 1.4);
        Self {
            sr,
            band,
            env: 0.0,
            att: 0.0,
            last_freq: 6_500.0,
        }
    }

    pub fn process(&mut self, l: f32, r: f32, freq_hz: f32, threshold_db: f32, amount: f32) -> (f32, f32) {
        let freq = freq_hz.clamp(4_000.0, 10_000.0);
        if (freq - self.last_freq).abs() > 15.0 {
            self.band.set_bandpass(self.sr, freq, 1.4);
            self.last_freq = freq;
        }
        let (sb_l, sb_r) = self.band.process(l, r);
        let det = sb_l.abs().max(sb_r.abs());
        let att_c = (-1.0 / (0.0015 * self.sr)).exp();
        let rel_c = (-1.0 / (0.045 * self.sr)).exp();
        let c_env = if det > self.env { att_c } else { rel_c };
        self.env = c_env * self.env + (1.0 - c_env) * det;

        let sib_db = linear_to_db(self.env);
        let over = (sib_db - threshold_db.clamp(-45.0, -4.0)).max(0.0);
        let target_att = (over / 10.0).clamp(0.0, 1.0) * amount.clamp(0.0, 1.0) * 0.85;
        let c_att = if target_att > self.att { att_c } else { rel_c };
        self.att = c_att * self.att + (1.0 - c_att) * target_att;
        (l - sb_l * self.att, r - sb_r * self.att)
    }
}

fn hann_window(len: usize) -> Vec<f32> {
    (0..len)
        .map(|i| 0.5 * (1.0 - (TAU * i as f32 / len as f32).cos()))
        .collect()
}

/// Capture an average magnitude spectrum profile (513 bins) from an interleaved stereo noise sample.
pub fn capture_noise_profile(stereo_samples: &[f32]) -> Option<Vec<f32>> {
    let frames = stereo_samples.len() / 2;
    if frames < FFT_SIZE {
        return None;
    }
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(FFT_SIZE);
    let win = hann_window(FFT_SIZE);
    let mut buf = vec![Complex::new(0.0f32, 0.0); FFT_SIZE];
    let mut profile = vec![0.0f32; FFT_BINS];
    let mut count = 0usize;

    let mut pos = 0usize;
    while pos + FFT_SIZE <= frames {
        for i in 0..FFT_SIZE {
            let f = pos + i;
            let mono = 0.5 * (stereo_samples[f * 2] + stereo_samples[f * 2 + 1]);
            buf[i] = Complex::new(mono * win[i], 0.0);
        }
        fft.process(&mut buf);
        for k in 0..FFT_BINS {
            profile[k] += buf[k].norm();
        }
        count += 1;
        pos += FFT_HOP;
    }
    if count == 0 {
        return None;
    }
    for v in &mut profile {
        *v /= count as f32;
    }
    Some(profile)
}

/// Automatically estimate a noise floor magnitude profile (513 bins) from the
/// quietest non-silent windows in an interleaved stereo buffer.
pub fn estimate_noise_profile_auto(stereo_samples: &[f32]) -> Option<Vec<f32>> {
    let frames = stereo_samples.len() / 2;
    if frames < FFT_SIZE {
        return None;
    }

    let mut windows: Vec<(usize, f32)> = Vec::new();
    let mut pos = 0usize;
    while pos + FFT_SIZE <= frames {
        let mut sum_sq = 0.0f32;
        for i in 0..FFT_SIZE {
            let f = pos + i;
            let mono = 0.5 * (stereo_samples[f * 2] + stereo_samples[f * 2 + 1]);
            sum_sq += mono * mono;
        }
        let rms = (sum_sq / FFT_SIZE as f32).sqrt();
        if rms > 1e-6 {
            windows.push((pos, rms));
        }
        pos += FFT_HOP;
    }

    if windows.is_empty() {
        return capture_noise_profile(stereo_samples);
    }

    windows.sort_by(|a, b| a.1.total_cmp(&b.1));
    let take_count = (windows.len() / 8).clamp(3, 24).min(windows.len());

    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(FFT_SIZE);
    let win = hann_window(FFT_SIZE);
    let mut buf = vec![Complex::new(0.0f32, 0.0); FFT_SIZE];
    let mut profile = vec![0.0f32; FFT_BINS];

    for &(start, _) in &windows[..take_count] {
        for i in 0..FFT_SIZE {
            let f = start + i;
            let mono = 0.5 * (stereo_samples[f * 2] + stereo_samples[f * 2 + 1]);
            buf[i] = Complex::new(mono * win[i], 0.0);
        }
        fft.process(&mut buf);
        for k in 0..FFT_BINS {
            profile[k] += buf[k].norm();
        }
    }

    for v in &mut profile {
        *v /= take_count as f32;
    }
    Some(profile)
}

/// Streaming STFT overlap-add spectral noise reducer (50% hop, Hann window).
pub struct SpectralNoiseReducer {
    fwd: Arc<dyn rustfft::Fft<f32>>,
    inv: Arc<dyn rustfft::Fft<f32>>,
    win: Vec<f32>,
    in_l: Vec<f32>,
    in_r: Vec<f32>,
    out_l: Vec<f32>,
    out_r: Vec<f32>,
    in_pos: usize,
    out_pos: usize,
    scratch_l: Vec<Complex<f32>>,
    scratch_r: Vec<Complex<f32>>,
    prev_gain: Vec<f32>,
}

impl Default for SpectralNoiseReducer {
    fn default() -> Self {
        Self::new()
    }
}

impl SpectralNoiseReducer {
    pub fn new() -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let fwd = planner.plan_fft_forward(FFT_SIZE);
        let inv = planner.plan_fft_inverse(FFT_SIZE);
        Self {
            fwd,
            inv,
            win: hann_window(FFT_SIZE),
            in_l: vec![0.0; FFT_SIZE],
            in_r: vec![0.0; FFT_SIZE],
            out_l: vec![0.0; FFT_SIZE * 2],
            out_r: vec![0.0; FFT_SIZE * 2],
            in_pos: FFT_SIZE - FFT_HOP,
            out_pos: 0,
            scratch_l: vec![Complex::new(0.0, 0.0); FFT_SIZE],
            scratch_r: vec![Complex::new(0.0, 0.0); FFT_SIZE],
            prev_gain: vec![1.0; FFT_BINS],
        }
    }

    pub fn process_sample(
        &mut self,
        l: f32,
        r: f32,
        profile: &[f32],
        strength: f32,
        sensitivity: f32,
    ) -> (f32, f32) {
        self.in_l[self.in_pos] = l;
        self.in_r[self.in_pos] = r;
        self.in_pos += 1;

        let yl = self.out_l[self.out_pos];
        let yr = self.out_r[self.out_pos];
        self.out_l[self.out_pos] = 0.0;
        self.out_r[self.out_pos] = 0.0;
        self.out_pos = (self.out_pos + 1) % self.out_l.len();

        if self.in_pos >= FFT_SIZE {
            self.process_hop(profile, strength, sensitivity);
            self.in_l.copy_within(FFT_HOP.., 0);
            self.in_r.copy_within(FFT_HOP.., 0);
            self.in_pos = FFT_SIZE - FFT_HOP;
        }
        (yl, yr)
    }

    fn process_hop(&mut self, profile: &[f32], strength: f32, sensitivity: f32) {
        for i in 0..FFT_SIZE {
            self.scratch_l[i] = Complex::new(self.in_l[i] * self.win[i], 0.0);
            self.scratch_r[i] = Complex::new(self.in_r[i] * self.win[i], 0.0);
        }
        self.fwd.process(&mut self.scratch_l);
        self.fwd.process(&mut self.scratch_r);

        let alpha = 1.0 + sensitivity.clamp(0.0, 1.0) * 3.0;
        let floor_gain = 1.0 - strength.clamp(0.0, 1.0) * 0.94;
        let strength = strength.clamp(0.0, 1.0);

        for k in 0..FFT_BINS {
            let noise_mag = profile.get(k).copied().unwrap_or(0.0) * alpha;
            let mag = 0.5 * (self.scratch_l[k].norm() + self.scratch_r[k].norm());
            let target_gain = if mag <= 1e-9 || noise_mag <= 1e-9 {
                1.0
            } else {
                let ratio = ((mag - noise_mag) / mag).clamp(0.0, 1.0);
                let g = floor_gain.max(ratio);
                1.0 - strength * (1.0 - g)
            };
            // Temporal smoothing avoids watery musical noise artifacts
            let smooth = self.prev_gain[k] * 0.55 + target_gain * 0.45;
            self.prev_gain[k] = smooth;

            self.scratch_l[k] *= smooth;
            self.scratch_r[k] *= smooth;
            if k > 0 && k < FFT_SIZE / 2 {
                let conj_idx = FFT_SIZE - k;
                self.scratch_l[conj_idx] *= smooth;
                self.scratch_r[conj_idx] *= smooth;
            }
        }

        self.inv.process(&mut self.scratch_l);
        self.inv.process(&mut self.scratch_r);

        let norm = 1.0 / (FFT_SIZE as f32);
        let len = self.out_l.len();
        for i in 0..FFT_SIZE {
            let idx = (self.out_pos + i) % len;
            // With 50% Hann overlap, sum of squared Hann windows is 1.0 * 0.5? Actually sum of Hann (not squared) is 1.0.
            // We apply Hann once on analysis, so norm = 1 / FFT_SIZE reconstructs unity gain!
            self.out_l[idx] += self.scratch_l[i].re * norm;
            self.out_r[idx] += self.scratch_r[i].re * norm;
        }
    }
}

/// Apply spectral noise reduction offline to an interleaved stereo buffer.
pub fn reduce_noise_offline(
    samples: &mut [f32],
    profile: &[f32],
    strength: f32,
    sensitivity: f32,
) {
    let frames = samples.len() / 2;
    if frames == 0 || profile.is_empty() {
        return;
    }
    let mut nr = SpectralNoiseReducer::new();
    // Feed initial frames so latency (FFT_SIZE) aligns cleanly
    let mut out = vec![0.0f32; samples.len()];
    let latency = FFT_SIZE;
    for f in 0..(frames + latency) {
        let (il, ir) = if f < frames {
            (samples[f * 2], samples[f * 2 + 1])
        } else {
            (0.0, 0.0)
        };
        let (yl, yr) = nr.process_sample(il, ir, profile, strength, sensitivity);
        if f >= latency {
            let dst = f - latency;
            if dst < frames {
                out[dst * 2] = yl;
                out[dst * 2 + 1] = yr;
            }
        }
    }
    samples.copy_from_slice(&out);
}

struct Comb {
    buf: Vec<f32>,
    idx: usize,
    filter_store: f32,
}

impl Comb {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            idx: 0,
            filter_store: 0.0,
        }
    }

    fn process(&mut self, input: f32, feedback: f32, damp: f32) -> f32 {
        let out = self.buf[self.idx];
        self.filter_store = out * (1.0 - damp) + self.filter_store * damp;
        self.buf[self.idx] = input + self.filter_store * feedback;
        self.idx = (self.idx + 1) % self.buf.len();
        out
    }
}

struct Allpass {
    buf: Vec<f32>,
    idx: usize,
}

impl Allpass {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            idx: 0,
        }
    }

    fn process(&mut self, input: f32) -> f32 {
        let bufout = self.buf[self.idx];
        let out = -input + bufout;
        self.buf[self.idx] = input + bufout * 0.5;
        self.idx = (self.idx + 1) % self.buf.len();
        out
    }
}

pub struct StereoReverb {
    combs_l: Vec<Comb>,
    combs_r: Vec<Comb>,
    allpass_l: Vec<Allpass>,
    allpass_r: Vec<Allpass>,
}

impl StereoReverb {
    pub fn new(sample_rate: u32) -> Self {
        let scale = sample_rate.max(8_000) as f32 / 44_100.0;
        let comb_lens = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
        let ap_lens = [556, 441, 341, 225];
        let spread = 23usize;
        Self {
            combs_l: comb_lens.iter().map(|&n| Comb::new((n as f32 * scale) as usize)).collect(),
            combs_r: comb_lens.iter().map(|&n| Comb::new(((n + spread) as f32 * scale) as usize)).collect(),
            allpass_l: ap_lens.iter().map(|&n| Allpass::new((n as f32 * scale) as usize)).collect(),
            allpass_r: ap_lens.iter().map(|&n| Allpass::new(((n + spread) as f32 * scale) as usize)).collect(),
        }
    }

    pub fn process(&mut self, in_l: f32, in_r: f32, size: f32, damp: f32) -> (f32, f32) {
        let mono = (in_l + in_r) * 0.015;
        let feedback = 0.68 + size.clamp(0.0, 1.0) * 0.22;
        let damp = damp.clamp(0.05, 0.85);
        let mut out_l = 0.0f32;
        let mut out_r = 0.0f32;
        for c in &mut self.combs_l {
            out_l += c.process(mono, feedback, damp);
        }
        for c in &mut self.combs_r {
            out_r += c.process(mono, feedback, damp);
        }
        for ap in &mut self.allpass_l {
            out_l = ap.process(out_l);
        }
        for ap in &mut self.allpass_r {
            out_r = ap.process(out_r);
        }
        (out_l, out_r)
    }
}

/// Full per-track real-time DSP chain.
pub struct TrackDspChain {
    sr: f32,
    noise_reducer: SpectralNoiseReducer,
    hpf: Biquad,
    hum_n1: Biquad,
    hum_n2: Biquad,
    gate: VoiceGate,
    deesser: DeEsser,
    vt_warmth: Biquad,
    vt_mud: Biquad,
    vt_clarity: Biquad,
    vt_air: Biquad,
    eq_low: Biquad,
    eq_mid: Biquad,
    eq_high: Biquad,
    comp: Compressor,
    delay_l: Vec<f32>,
    delay_r: Vec<f32>,
    delay_pos: usize,
    reverb: StereoReverb,
    last_hpf_hz: f32,
    last_hum: HumFilter,
    last_eq: (f32, f32, f32, f32),
    last_vt: (f32, f32, f32, f32),
}

impl TrackDspChain {
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(8_000) as f32;
        let max_delay = (sr * 2.0) as usize;
        let mut chain = Self {
            sr,
            noise_reducer: SpectralNoiseReducer::new(),
            hpf: Biquad::default(),
            hum_n1: Biquad::default(),
            hum_n2: Biquad::default(),
            gate: VoiceGate::new(sample_rate),
            deesser: DeEsser::new(sample_rate),
            vt_warmth: Biquad::default(),
            vt_mud: Biquad::default(),
            vt_clarity: Biquad::default(),
            vt_air: Biquad::default(),
            eq_low: Biquad::default(),
            eq_mid: Biquad::default(),
            eq_high: Biquad::default(),
            comp: Compressor::new(sample_rate),
            delay_l: vec![0.0; max_delay],
            delay_r: vec![0.0; max_delay],
            delay_pos: 0,
            reverb: StereoReverb::new(sample_rate),
            last_hpf_hz: -1.0,
            last_hum: HumFilter::Off,
            last_eq: (999.0, 999.0, 999.0, 999.0),
            last_vt: (999.0, 999.0, 999.0, 999.0),
        };
        chain.sync_params(&TrackEffects::default());
        chain
    }

    pub fn comp_gain_reduction_db(&self) -> f32 {
        self.comp.last_gain_reduction_db()
    }

    fn sync_params(&mut self, fx: &TrackEffects) {
        let hpf_hz = fx.hpf_hz.clamp(20.0, 350.0);
        if (hpf_hz - self.last_hpf_hz).abs() > 0.2 {
            self.hpf.set_highpass(self.sr, hpf_hz, 0.707);
            self.last_hpf_hz = hpf_hz;
        }
        if fx.hum_filter != self.last_hum {
            if let Some(hz) = fx.hum_filter.base_hz() {
                self.hum_n1.set_notch(self.sr, hz, 8.0);
                self.hum_n2.set_notch(self.sr, hz * 2.0, 10.0);
            }
            self.last_hum = fx.hum_filter;
        }
        let eq = (fx.eq_low_db, fx.eq_mid_db, fx.eq_mid_hz, fx.eq_high_db);
        if (eq.0 - self.last_eq.0).abs() > 0.05 {
            self.eq_low.set_low_shelf(self.sr, 130.0, eq.0.clamp(-15.0, 15.0));
            self.last_eq.0 = eq.0;
        }
        if (eq.1 - self.last_eq.1).abs() > 0.05 || (eq.2 - self.last_eq.2).abs() > 2.0 {
            self.eq_mid.set_peaking(self.sr, eq.2.clamp(220.0, 6_000.0), 0.9, eq.1.clamp(-15.0, 15.0));
            self.last_eq.1 = eq.1;
            self.last_eq.2 = eq.2;
        }
        if (eq.3 - self.last_eq.3).abs() > 0.05 {
            self.eq_high.set_high_shelf(self.sr, 5_000.0, eq.3.clamp(-15.0, 15.0));
            self.last_eq.3 = eq.3;
        }
        let vt = (
            fx.voice_warmth_db,
            fx.voice_mud_cut_db,
            fx.voice_clarity_db,
            fx.voice_air_db,
        );
        if (vt.0 - self.last_vt.0).abs() > 0.05 {
            self.vt_warmth.set_low_shelf(self.sr, 180.0, vt.0.clamp(-8.0, 10.0));
            self.last_vt.0 = vt.0;
        }
        if (vt.1 - self.last_vt.1).abs() > 0.05 {
            self.vt_mud.set_peaking(self.sr, 320.0, 1.2, -vt.1.clamp(0.0, 12.0));
            self.last_vt.1 = vt.1;
        }
        if (vt.2 - self.last_vt.2).abs() > 0.05 {
            self.vt_clarity.set_peaking(self.sr, 3_200.0, 1.0, vt.2.clamp(-6.0, 10.0));
            self.last_vt.2 = vt.2;
        }
        if (vt.3 - self.last_vt.3).abs() > 0.05 {
            self.vt_air.set_high_shelf(self.sr, 8_500.0, vt.3.clamp(-6.0, 8.0));
            self.last_vt.3 = vt.3;
        }
    }

    #[inline]
    pub fn process(&mut self, mut l: f32, mut r: f32, fx: &TrackEffects) -> (f32, f32) {
        if fx.bypass_all {
            return (l, r);
        }
        self.sync_params(fx);

        if fx.noise_enabled
            && let Some(profile) = fx.noise_profile.as_deref()
        {
            (l, r) = self
                .noise_reducer
                .process_sample(l, r, profile, fx.noise_strength, fx.noise_sensitivity);
        }

        if fx.hpf_enabled {
            (l, r) = self.hpf.process(l, r);
        }

        if fx.hum_filter != HumFilter::Off {
            (l, r) = self.hum_n1.process(l, r);
            (l, r) = self.hum_n2.process(l, r);
        }

        if fx.gate_enabled {
            (l, r) = self.gate.process(
                l,
                r,
                fx.gate_threshold_db,
                fx.gate_reduction_db,
                fx.gate_release_ms,
            );
        }

        if fx.deess_enabled {
            (l, r) = self.deesser.process(
                l,
                r,
                fx.deess_freq_hz,
                fx.deess_threshold_db,
                fx.deess_amount,
            );
        }

        if fx.voice_tone_enabled {
            (l, r) = self.vt_warmth.process(l, r);
            (l, r) = self.vt_mud.process(l, r);
            (l, r) = self.vt_clarity.process(l, r);
            (l, r) = self.vt_air.process(l, r);
        }

        if fx.eq_enabled {
            (l, r) = self.eq_low.process(l, r);
            (l, r) = self.eq_mid.process(l, r);
            (l, r) = self.eq_high.process(l, r);
        }

        if fx.leveler_enabled {
            (l, r) = self.comp.process(l, r, fx);
        }

        let buf_len = self.delay_l.len();
        if buf_len > 0 {
            let delay_secs = (fx.echo_delay_ms.clamp(30.0, 1500.0)) * 0.001;
            let tap = ((delay_secs * self.sr) as usize).clamp(1, buf_len - 1);
            let read_idx = (self.delay_pos + buf_len - tap) % buf_len;
            let dl = self.delay_l[read_idx];
            let dr = self.delay_r[read_idx];
            let fb = fx.echo_feedback.clamp(0.0, 0.85);
            self.delay_l[self.delay_pos] = l + dr * fb;
            self.delay_r[self.delay_pos] = r + dl * fb;
            self.delay_pos = (self.delay_pos + 1) % buf_len;
            if fx.echo_enabled && fx.echo_mix > 0.005 {
                let wet = fx.echo_mix.clamp(0.0, 1.0);
                l = l * (1.0 - wet * 0.35) + dl * wet;
                r = r * (1.0 - wet * 0.35) + dr * wet;
            }
        }

        if fx.reverb_enabled && fx.reverb_mix > 0.005 {
            let (rl, rr) = self.reverb.process(l, r, fx.reverb_size, fx.reverb_damp);
            let wet = fx.reverb_mix.clamp(0.0, 1.0) * 1.6;
            l += rl * wet;
            r += rr * wet;
        }

        (l, r)
    }
}

/// Offline destructively bake a `TrackEffects` chain onto an interleaved stereo buffer.
pub fn process_buffer_with_track_fx(samples: &mut [f32], sample_rate: u32, fx: &TrackEffects) {
    if fx.bypass_all || samples.is_empty() {
        return;
    }
    if fx.noise_enabled
        && let Some(profile) = fx.noise_profile.as_deref()
    {
        reduce_noise_offline(samples, profile, fx.noise_strength, fx.noise_sensitivity);
    }

    let mut time_fx = fx.clone();
    time_fx.noise_enabled = false;
    let mut chain = TrackDspChain::new(sample_rate);
    let frames = samples.len() / 2;
    for f in 0..frames {
        let (l, r) = chain.process(samples[f * 2], samples[f * 2 + 1], &time_fx);
        samples[f * 2] = l;
        samples[f * 2 + 1] = r;
    }
}

#[inline]
pub fn soft_limit(s: f32) -> f32 {
    if s.abs() <= 0.88 {
        s
    } else {
        let sign = s.signum();
        let excess = (s.abs() - 0.88) / 0.12;
        sign * (0.88 + 0.115 * excess.tanh())
    }
}

/// 64-band log-frequency FFT spectrum analyzer (30 Hz – 18 kHz).
pub const SPEC_FFT: usize = 2048;
pub const SPEC_BANDS: usize = 64;

pub struct SpectrumAnalyzer {
    fft: Arc<dyn rustfft::Fft<f32>>,
    win: Vec<f32>,
    ring: Vec<f32>,
    pos: usize,
    scratch: Vec<Complex<f32>>,
}

impl Default for SpectrumAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl SpectrumAnalyzer {
    pub fn new() -> Self {
        let mut planner = FftPlanner::<f32>::new();
        Self {
            fft: planner.plan_fft_forward(SPEC_FFT),
            win: hann_window(SPEC_FFT),
            ring: vec![0.0; SPEC_FFT],
            pos: 0,
            scratch: vec![Complex::new(0.0, 0.0); SPEC_FFT],
        }
    }

    pub fn push_mono(&mut self, sample: f32) {
        self.ring[self.pos] = sample;
        self.pos = (self.pos + 1) % SPEC_FFT;
    }

    pub fn compute_bands_db(&mut self, sample_rate: u32) -> [f32; SPEC_BANDS] {
        for i in 0..SPEC_FFT {
            let idx = (self.pos + i) % SPEC_FFT;
            self.scratch[i] = Complex::new(self.ring[idx] * self.win[i], 0.0);
        }
        self.fft.process(&mut self.scratch);

        let sr = sample_rate.max(8_000) as f32;
        let max_bin = SPEC_FFT / 2;
        let min_hz = 30.0f32;
        let max_hz = (sr * 0.45).min(18_000.0);
        let norm = 2.0 / SPEC_FFT as f32;

        let mut bands = [-96.0f32; SPEC_BANDS];
        for (b, slot) in bands.iter_mut().enumerate() {
            let t0 = b as f32 / SPEC_BANDS as f32;
            let t1 = (b + 1) as f32 / SPEC_BANDS as f32;
            let f0 = min_hz * (max_hz / min_hz).powf(t0);
            let f1 = min_hz * (max_hz / min_hz).powf(t1);
            let k0 = ((f0 * SPEC_FFT as f32 / sr).floor() as usize).clamp(1, max_bin - 1);
            let k1 = ((f1 * SPEC_FFT as f32 / sr).ceil() as usize).clamp(k0 + 1, max_bin);
            let mut peak_mag = 0.0f32;
            for k in k0..k1 {
                peak_mag = peak_mag.max(self.scratch[k].norm() * norm);
            }
            *slot = linear_to_db(peak_mag).clamp(-96.0, 0.0);
        }
        bands
    }
}

/// Compute STFT spectrogram columns for a stereo slice (`cols` columns × `rows` log-frequency rows, 0.0..=1.0).
pub fn compute_spectrogram(samples: &[f32], sample_rate: u32, start_frame: usize, end_frame: usize, cols: usize, rows: usize) -> Vec<f32> {
    if cols == 0 || rows == 0 || end_frame <= start_frame || samples.len() < 2 {
        return vec![0.0; cols * rows];
    }
    let frames = samples.len() / 2;
    let start_frame = start_frame.min(frames);
    let end_frame = end_frame.clamp(start_frame, frames);
    let mut planner = FftPlanner::<f32>::new();
    let n = 512usize;
    let fft = planner.plan_fft_forward(n);
    let win = hann_window(n);
    let mut buf = vec![Complex::new(0.0f32, 0.0); n];
    let mut out = vec![0.0f32; cols * rows];
    let sr = sample_rate.max(8_000) as f32;
    let min_hz = 40.0f32;
    let max_hz = (sr * 0.45).min(16_000.0);
    let norm = 2.0 / n as f32;

    for col in 0..cols {
        let center = start_frame + ((end_frame - start_frame) * col) / cols.max(1);
        let base = center.saturating_sub(n / 2);
        for i in 0..n {
            let f = base + i;
            let mono = if f < frames {
                0.5 * (samples[f * 2] + samples[f * 2 + 1])
            } else {
                0.0
            };
            buf[i] = Complex::new(mono * win[i], 0.0);
        }
        fft.process(&mut buf);
        for row in 0..rows {
            let t0 = row as f32 / rows as f32;
            let t1 = (row + 1) as f32 / rows as f32;
            let f0 = min_hz * (max_hz / min_hz).powf(t0);
            let f1 = min_hz * (max_hz / min_hz).powf(t1);
            let k0 = ((f0 * n as f32 / sr).floor() as usize).clamp(1, n / 2 - 1);
            let k1 = ((f1 * n as f32 / sr).ceil() as usize).clamp(k0 + 1, n / 2);
            let mut peak = 0.0f32;
            for k in k0..k1 {
                peak = peak.max(buf[k].norm() * norm);
            }
            let db = linear_to_db(peak).clamp(-84.0, 0.0);
            out[col * rows + row] = ((db + 84.0) / 84.0).powf(1.3);
        }
    }
    out
}

/// Automatically calibrate 3-band EQ, leveling, de-esser, gate, and noise cleanup around `preset`
/// by analyzing the track's audio (`samples` interleaved stereo at `sample_rate`).
pub fn auto_calibrate_voice_preset(
    samples: &[f32],
    sample_rate: u32,
    preset: EasyVoicePreset,
    fx: &mut TrackEffects,
) {
    fx.apply_easy_voice(preset);
    if preset == EasyVoicePreset::NaturalReset {
        fx.auto_voice_enabled = false;
        return;
    }

    fx.auto_voice_enabled = true;
    fx.bypass_all = false;
    fx.eq_enabled = true;

    let (target_rms_db, target_low_rel, target_high_rel, mid_hz, base_eq_low, base_eq_mid, base_eq_high) =
        match preset {
            EasyVoicePreset::CleanVoice => (-18.0f32, -1.5f32, -3.5f32, 2_200.0f32, -0.5f32, 1.0f32, 1.5f32),
            EasyVoicePreset::Podcast => (-16.0, 0.5, -3.0, 1_800.0, 1.0, -1.0, 2.0),
            EasyVoicePreset::WarmSmooth => (-18.0, 2.0, -5.0, 1_400.0, 2.0, 0.0, -1.5),
            EasyVoicePreset::Broadcast => (-14.0, 1.0, -2.0, 2_400.0, 1.5, -1.5, 2.5),
            EasyVoicePreset::Voiceover => (-16.0, 0.0, -2.5, 2_600.0, 0.5, -1.0, 2.5),
            EasyVoicePreset::RoomRescue => (-17.0, -2.0, -3.0, 2_000.0, -2.0, 1.5, 1.5),
            EasyVoicePreset::NaturalReset => unreachable!(),
        };

    let frames = samples.len() / 2;
    if frames < 256 {
        fx.eq_low_db = base_eq_low;
        fx.eq_mid_hz = mid_hz;
        fx.eq_mid_db = base_eq_mid;
        fx.eq_high_db = base_eq_high;
        return;
    }

    let sr = sample_rate.max(8_000) as f32;
    let a_low = 1.0 - (-TAU * 250.0 / sr).exp();
    let a_high_lp = 1.0 - (-TAU * 2_500.0 / sr).exp();
    let mut lp_250 = 0.0f32;
    let mut lp_2500 = 0.0f32;

    let chunk_frames = (sample_rate as usize / 50).max(64);
    let mut chunk_dbs = Vec::with_capacity(frames / chunk_frames + 1);
    let mut peak = 0.0f32;
    let mut low_sq = 0.0f64;
    let mut mid_sq = 0.0f64;
    let mut high_sq = 0.0f64;
    let mut active_sq = 0.0f64;
    let mut active_frames = 0usize;

    for chunk in samples.chunks(chunk_frames * 2) {
        let cf = chunk.len() / 2;
        if cf == 0 {
            continue;
        }
        let mut c_sq = 0.0f64;
        for f in 0..cf {
            let l = chunk[f * 2];
            let r = chunk[f * 2 + 1];
            peak = peak.max(l.abs()).max(r.abs());
            let m = 0.5 * (l + r);
            c_sq += (m * m) as f64;
        }
        let c_rms = (c_sq / cf as f64).sqrt() as f32;
        let c_db = linear_to_db(c_rms).clamp(-96.0, 0.0);
        chunk_dbs.push(c_db);

        let active = c_db > -52.0;
        if active {
            active_frames += cf;
        }
        for f in 0..cf {
            let m = 0.5 * (chunk[f * 2] + chunk[f * 2 + 1]);
            lp_250 += a_low * (m - lp_250);
            lp_2500 += a_high_lp * (m - lp_2500);
            let low = lp_250;
            let mid = lp_2500 - lp_250;
            let high = m - lp_2500;
            if active {
                active_sq += (m * m) as f64;
                low_sq += (low * low) as f64;
                mid_sq += (mid * mid) as f64;
                high_sq += (high * high) as f64;
            }
        }
    }

    if active_frames == 0 {
        fx.eq_low_db = base_eq_low;
        fx.eq_mid_hz = mid_hz;
        fx.eq_mid_db = base_eq_mid;
        fx.eq_high_db = base_eq_high;
        return;
    }

    chunk_dbs.sort_by(|a, b| a.total_cmp(b));
    let p15_idx = (chunk_dbs.len() / 7).min(chunk_dbs.len() - 1);
    let noise_floor_db = chunk_dbs[p15_idx].clamp(-78.0, -24.0);
    let speech_rms_db = linear_to_db((active_sq / active_frames as f64).sqrt() as f32).clamp(-60.0, -3.0);
    let peak_db = linear_to_db(peak).clamp(-72.0, 0.0);

    // Auto leveling calibrated to speech RMS and clipped safely below peak
    fx.comp_threshold_db = (speech_rms_db - 3.0).clamp(-34.0, -8.0);
    let needed_gain = (target_rms_db - speech_rms_db).clamp(0.0, 12.0);
    let safe_ceiling = (-1.5 - peak_db).clamp(0.0, 12.0);
    fx.comp_makeup_db = needed_gain.min(safe_ceiling).max(0.5);

    // Auto gate & noise reduction calibrated to noise floor and SNR
    fx.gate_threshold_db = (noise_floor_db + 7.0).clamp(-56.0, -26.0);
    let snr_db = (speech_rms_db - noise_floor_db).max(0.0);
    if snr_db < 18.0 {
        fx.noise_strength = (fx.noise_strength + 0.12).clamp(0.4, 0.92);
    } else if snr_db > 38.0 {
        fx.noise_strength = (fx.noise_strength - 0.12).clamp(0.35, 0.85);
    }

    // Auto de-esser calibrated to speech level
    fx.deess_threshold_db = (speech_rms_db - 4.0).clamp(-34.0, -12.0);

    // Auto 3-band EQ comparing spectral balance against preset's tonal target
    let n = active_frames as f64;
    let low_db = linear_to_db((low_sq / n).sqrt() as f32).clamp(-72.0, 0.0);
    let mid_db = linear_to_db((mid_sq / n).sqrt() as f32).clamp(-72.0, 0.0);
    let high_db = linear_to_db((high_sq / n).sqrt() as f32).clamp(-72.0, 0.0);

    let low_rel = low_db - mid_db;
    let high_rel = high_db - mid_db;
    fx.eq_low_db = (base_eq_low + (target_low_rel - low_rel) * 0.45).clamp(-4.5, 4.5);
    fx.eq_high_db = (base_eq_high + (target_high_rel - high_rel) * 0.45).clamp(-4.5, 4.5);
    fx.eq_mid_hz = mid_hz;
    fx.eq_mid_db = if low_rel > 2.5 {
        (base_eq_mid - 0.8).clamp(-4.0, 4.0)
    } else {
        base_eq_mid
    };
}


