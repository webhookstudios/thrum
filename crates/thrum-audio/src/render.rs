//! Multi-track timeline audio renderer with per-track DSP chains, metering, and spectrum feed.

use std::collections::BTreeMap;

use thrum_core::model::{AssetStore, Project, crossfade_gain_at, db_to_linear, linear_to_db};

use crate::dsp::{SPEC_BANDS, SpectrumAnalyzer, TrackDspChain, soft_limit};

pub struct TimelineRenderer {
    sample_rate: u32,
    project: Project,
    assets: AssetStore,
    playing: bool,
    playhead_secs: f64,
    track_dsp: BTreeMap<u64, TrackDspChain>,
    track_peaks: BTreeMap<u64, f32>,
    track_comp_gr: BTreeMap<u64, f32>,
    master_peaks: [f32; 2],
    master_rms: [f32; 2],
    spectrum: SpectrumAnalyzer,
}

impl TimelineRenderer {
    pub fn new(sample_rate: u32, project: Project, assets: AssetStore) -> Self {
        let mut r = Self {
            sample_rate: sample_rate.max(8_000),
            project,
            assets,
            playing: false,
            playhead_secs: 0.0,
            track_dsp: BTreeMap::new(),
            track_peaks: BTreeMap::new(),
            track_comp_gr: BTreeMap::new(),
            master_peaks: [0.0; 2],
            master_rms: [0.0; 2],
            spectrum: SpectrumAnalyzer::new(),
        };
        r.ensure_track_dsp();
        r
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn playhead_secs(&self) -> f64 {
        self.playhead_secs
    }

    pub fn set_playing(&mut self, playing: bool) {
        self.playing = playing;
    }

    pub fn seek_secs(&mut self, secs: f64) {
        self.playhead_secs = secs.max(0.0);
    }

    pub fn stop(&mut self) {
        self.playing = false;
        self.playhead_secs = 0.0;
        self.master_peaks = [0.0; 2];
        self.master_rms = [0.0; 2];
        for v in self.track_peaks.values_mut() {
            *v = 0.0;
        }
    }

    pub fn sync_project(&mut self, project: Project, assets: AssetStore) {
        self.project = project;
        self.assets = assets;
        self.ensure_track_dsp();
    }

    fn ensure_track_dsp(&mut self) {
        let sr = self.sample_rate;
        for t in &self.project.tracks {
            self.track_dsp
                .entry(t.id)
                .or_insert_with(|| TrackDspChain::new(sr));
        }
    }

    pub fn master_peaks(&self) -> [f32; 2] {
        self.master_peaks
    }

    pub fn master_rms_db(&self) -> f32 {
        let avg = 0.5 * (self.master_rms[0] + self.master_rms[1]);
        linear_to_db(avg)
    }

    pub fn track_peaks(&self) -> BTreeMap<u64, f32> {
        self.track_peaks.clone()
    }

    pub fn track_comp_gr(&self) -> BTreeMap<u64, f32> {
        self.track_comp_gr.clone()
    }

    pub fn spectrum_bands_db(&mut self) -> [f32; SPEC_BANDS] {
        self.spectrum.compute_bands_db(self.sample_rate)
    }

    /// Render `out_stereo.len() / 2` interleaved stereo frames.
    pub fn render_block(&mut self, out_stereo: &mut [f32]) {
        out_stereo.fill(0.0);
        let frames = out_stereo.len() / 2;
        if frames == 0 {
            return;
        }

        // Decay meters smoothly even when paused
        self.master_peaks[0] *= 0.86;
        self.master_peaks[1] *= 0.86;
        self.master_rms[0] *= 0.86;
        self.master_rms[1] *= 0.86;
        for v in self.track_peaks.values_mut() {
            *v *= 0.86;
        }

        if !self.playing {
            return;
        }

        let sr = self.sample_rate as f64;
        let dt = 1.0 / sr;
        let any_solo = self.project.any_solo();
        let master_gain = db_to_linear(self.project.master_gain_db);
        let loop_on = self.project.loop_enabled && self.project.loop_end > self.project.loop_start + 0.02;

        let mut frame_track_buf = vec![[0.0f32; 2]; self.project.tracks.len()];
        let mut sum_sq_l = 0.0f32;
        let mut sum_sq_r = 0.0f32;

        for f in 0..frames {
            if loop_on && self.playhead_secs >= self.project.loop_end {
                self.playhead_secs = self.project.loop_start;
            }
            let t_now = self.playhead_secs;

            for slot in &mut frame_track_buf {
                *slot = [0.0, 0.0];
            }

            for (ti, track) in self.project.tracks.iter().enumerate() {
                let audible = !track.mute && (!any_solo || track.solo);
                if !audible {
                    continue;
                }
                let mut tl = 0.0f32;
                let mut tr = 0.0f32;
                for (ci, clip) in track.clips.iter().enumerate() {
                    if clip.muted {
                        continue;
                    }
                    let local = t_now - clip.start_secs;
                    if local < 0.0 || local >= clip.duration_secs {
                        continue;
                    }
                    let Some(asset) = self.assets.get(clip.asset_id) else {
                        continue;
                    };
                    let asset_frames = asset.frames();
                    if asset_frames == 0 {
                        continue;
                    }
                    let src_pos = (clip.source_offset_secs + local) * asset.sample_rate as f64;
                    if src_pos < 0.0 {
                        continue;
                    }
                    let i0 = src_pos.floor() as usize;
                    if i0 >= asset_frames {
                        continue;
                    }
                    let i1 = (i0 + 1).min(asset_frames - 1);
                    let frac = (src_pos - i0 as f64) as f32;
                    let xf = if self.project.auto_crossfade {
                        crossfade_gain_at(track, ci, t_now)
                    } else {
                        1.0
                    };
                    let env = clip.envelope_at(local) * xf;
                    let al = asset.samples[i0 * 2] * (1.0 - frac) + asset.samples[i1 * 2] * frac;
                    let ar = asset.samples[i0 * 2 + 1] * (1.0 - frac) + asset.samples[i1 * 2 + 1] * frac;
                    tl += al * env;
                    tr += ar * env;
                }

                if let Some(chain) = self.track_dsp.get_mut(&track.id) {
                    (tl, tr) = chain.process(tl, tr, &track.fx);
                    self.track_comp_gr
                        .insert(track.id, chain.comp_gain_reduction_db());
                }

                let t_gain = db_to_linear(track.gain_db);
                let pan = track.pan.clamp(-1.0, 1.0);
                // Equal-power stereo pan law
                let angle = (pan + 1.0) * 0.25 * std::f32::consts::PI;
                let pan_l = angle.cos() * std::f32::consts::SQRT_2;
                let pan_r = angle.sin() * std::f32::consts::SQRT_2;
                let ol = tl * t_gain * pan_l;
                let or = tr * t_gain * pan_r;

                frame_track_buf[ti] = [ol, or];
                let pk = ol.abs().max(or.abs());
                let entry = self.track_peaks.entry(track.id).or_insert(0.0);
                *entry = entry.max(pk);
            }

            let mut ml = 0.0f32;
            let mut mr = 0.0f32;
            for [ol, or] in &frame_track_buf {
                ml += *ol;
                mr += *or;
            }
            ml = soft_limit(ml * master_gain);
            mr = soft_limit(mr * master_gain);
            out_stereo[f * 2] = ml;
            out_stereo[f * 2 + 1] = mr;

            self.master_peaks[0] = self.master_peaks[0].max(ml.abs());
            self.master_peaks[1] = self.master_peaks[1].max(mr.abs());
            sum_sq_l += ml * ml;
            sum_sq_r += mr * mr;
            self.spectrum.push_mono(0.5 * (ml + mr));

            self.playhead_secs += dt;
        }

        let rms_l = (sum_sq_l / frames as f32).sqrt();
        let rms_r = (sum_sq_r / frames as f32).sqrt();
        self.master_rms[0] = self.master_rms[0].max(rms_l);
        self.master_rms[1] = self.master_rms[1].max(rms_r);
    }
}
