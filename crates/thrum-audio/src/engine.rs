//! Cross-platform `cpal` real-time playback, device switching, and microphone recording engine.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use thrum_core::model::{AssetStore, AudioAsset, Project};

use crate::dsp::SPEC_BANDS;
use crate::render::TimelineRenderer;

#[derive(Clone, Debug)]
pub struct EngineSnapshot {
    pub playing: bool,
    pub recording: bool,
    pub playhead_secs: f64,
    pub master_peaks: [f32; 2],
    pub master_rms_db: f32,
    pub track_peaks: BTreeMap<u64, f32>,
    pub track_comp_gr: BTreeMap<u64, f32>,
    pub mic_peak: f32,
    pub spectrum_bands: [f32; SPEC_BANDS],
    pub live_rec_peaks: Vec<f32>,
    pub live_rec_duration: f64,
    pub output_error: Option<String>,
    pub output_device_name: Option<String>,
    pub input_device_name: Option<String>,
    pub sample_rate: u32,
}

impl Default for EngineSnapshot {
    fn default() -> Self {
        Self {
            playing: false,
            recording: false,
            playhead_secs: 0.0,
            master_peaks: [0.0; 2],
            master_rms_db: -120.0,
            track_peaks: BTreeMap::new(),
            track_comp_gr: BTreeMap::new(),
            mic_peak: 0.0,
            spectrum_bands: [-96.0; SPEC_BANDS],
            live_rec_peaks: Vec::new(),
            live_rec_duration: 0.0,
            output_error: None,
            output_device_name: None,
            input_device_name: None,
            sample_rate: 48_000,
        }
    }
}

struct MicState {
    recording: AtomicBool,
    peak: AtomicU32,
    sample_rate: u32,
    samples: Mutex<Vec<f32>>,
    live_peaks: Mutex<Vec<f32>>,
}

pub struct AudioEngine {
    renderer: Arc<Mutex<TimelineRenderer>>,
    mic: Arc<MicState>,
    _out_stream: Option<cpal::Stream>,
    _in_stream: Option<cpal::Stream>,
    output_error: Option<String>,
    output_device_name: Option<String>,
    input_device_name: Option<String>,
}

impl AudioEngine {
    pub fn new(
        project: Project,
        assets: AssetStore,
        preferred_out: Option<&str>,
        preferred_in: Option<&str>,
    ) -> Self {
        let host = cpal::default_host();
        let out_dev = find_output_device(&host, preferred_out).or_else(|| host.default_output_device());
        let output_device_name = out_dev
            .as_ref()
            .and_then(|d| d.description().ok().map(|desc| desc.name().to_string()));
        let out_cfg = out_dev.as_ref().and_then(|d| d.default_output_config().ok());
        let (out_rate, out_ch, out_fmt) = match &out_cfg {
            Some(c) => (c.sample_rate(), c.channels() as usize, Some(c.sample_format())),
            None => (48_000, 2, None),
        };

        let renderer = Arc::new(Mutex::new(TimelineRenderer::new(out_rate, project, assets)));
        let mut output_error = None;

        let out_stream = match (out_dev, out_cfg, out_fmt) {
            (Some(dev), Some(cfg), Some(fmt)) => {
                let sc: cpal::StreamConfig = cfg.config();
                let built = match fmt {
                    cpal::SampleFormat::F32 => build_out::<f32>(&dev, sc, out_ch, renderer.clone()),
                    cpal::SampleFormat::I16 => build_out::<i16>(&dev, sc, out_ch, renderer.clone()),
                    cpal::SampleFormat::U16 => build_out::<u16>(&dev, sc, out_ch, renderer.clone()),
                    cpal::SampleFormat::I32 => build_out::<i32>(&dev, sc, out_ch, renderer.clone()),
                    other => Err(format!("Unsupported audio output format: {other:?}")),
                };
                match built {
                    Ok(s) => {
                        let _ = s.play();
                        Some(s)
                    }
                    Err(e) => {
                        output_error = Some(e);
                        None
                    }
                }
            }
            _ => {
                output_error = Some("No audio output device found.".to_string());
                None
            }
        };

        let in_dev = find_input_device(&host, preferred_in).or_else(|| host.default_input_device());
        let input_device_name = in_dev
            .as_ref()
            .and_then(|d| d.description().ok().map(|desc| desc.name().to_string()));
        let in_cfg = in_dev.as_ref().and_then(|d| d.default_input_config().ok());
        let in_rate = in_cfg.as_ref().map(|c| c.sample_rate()).unwrap_or(48_000);
        let mic = Arc::new(MicState {
            recording: AtomicBool::new(false),
            peak: AtomicU32::new(0.0f32.to_bits()),
            sample_rate: in_rate,
            samples: Mutex::new(Vec::new()),
            live_peaks: Mutex::new(Vec::new()),
        });

        let in_stream = open_input_stream(in_dev, in_cfg, mic.clone());

        Self {
            renderer,
            mic,
            _out_stream: out_stream,
            _in_stream: in_stream,
            output_error,
            output_device_name,
            input_device_name,
        }
    }

    pub fn list_output_devices() -> Vec<String> {
        let host = cpal::default_host();
        host.output_devices()
            .map(|iter| {
                iter.filter_map(|d| d.description().ok().map(|desc| desc.name().to_string()))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn list_input_devices() -> Vec<String> {
        let host = cpal::default_host();
        host.input_devices()
            .map(|iter| {
                iter.filter_map(|d| d.description().ok().map(|desc| desc.name().to_string()))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn switch_output_device(&mut self, name: Option<&str>) {
        let host = cpal::default_host();
        let out_dev = find_output_device(&host, name).or_else(|| host.default_output_device());
        self.output_device_name = out_dev
            .as_ref()
            .and_then(|d| d.description().ok().map(|desc| desc.name().to_string()));
        let out_cfg = out_dev.as_ref().and_then(|d| d.default_output_config().ok());
        self._out_stream = None;
        self.output_error = None;
        if let (Some(dev), Some(cfg)) = (out_dev, out_cfg) {
            let ch = cfg.channels() as usize;
            let fmt = cfg.sample_format();
            let sc: cpal::StreamConfig = cfg.config();
            let built = match fmt {
                cpal::SampleFormat::F32 => build_out::<f32>(&dev, sc, ch, self.renderer.clone()),
                cpal::SampleFormat::I16 => build_out::<i16>(&dev, sc, ch, self.renderer.clone()),
                cpal::SampleFormat::U16 => build_out::<u16>(&dev, sc, ch, self.renderer.clone()),
                cpal::SampleFormat::I32 => build_out::<i32>(&dev, sc, ch, self.renderer.clone()),
                other => Err(format!("Unsupported output format: {other:?}")),
            };
            match built {
                Ok(s) => {
                    let _ = s.play();
                    self._out_stream = Some(s);
                }
                Err(e) => self.output_error = Some(e),
            }
        } else {
            self.output_error = Some("No audio output device found.".to_string());
        }
    }

    pub fn switch_input_device(&mut self, name: Option<&str>) {
        let host = cpal::default_host();
        let in_dev = find_input_device(&host, name).or_else(|| host.default_input_device());
        self.input_device_name = in_dev
            .as_ref()
            .and_then(|d| d.description().ok().map(|desc| desc.name().to_string()));
        let in_cfg = in_dev.as_ref().and_then(|d| d.default_input_config().ok());
        let in_rate = in_cfg.as_ref().map(|c| c.sample_rate()).unwrap_or(48_000);
        self._in_stream = None;
        let mic = Arc::new(MicState {
            recording: AtomicBool::new(false),
            peak: AtomicU32::new(0.0f32.to_bits()),
            sample_rate: in_rate,
            samples: Mutex::new(Vec::new()),
            live_peaks: Mutex::new(Vec::new()),
        });
        self._in_stream = open_input_stream(in_dev, in_cfg, mic.clone());
        self.mic = mic;
    }

    pub fn sync_project(&self, project: &Project, assets: &AssetStore) {
        if let Ok(mut r) = self.renderer.lock() {
            r.sync_project(project.clone(), assets.clone());
        }
    }

    pub fn play(&self) {
        if let Ok(mut r) = self.renderer.lock() {
            r.set_playing(true);
        }
    }

    pub fn pause(&self) {
        if let Ok(mut r) = self.renderer.lock() {
            r.set_playing(false);
        }
    }

    pub fn stop(&self) {
        if let Ok(mut r) = self.renderer.lock() {
            r.stop();
        }
    }

    pub fn seek_secs(&self, secs: f64) {
        if let Ok(mut r) = self.renderer.lock() {
            r.seek_secs(secs);
        }
    }

    pub fn has_input(&self) -> bool {
        self._in_stream.is_some()
    }

    pub fn start_recording_mic(&self) -> bool {
        if self._in_stream.is_none() {
            return false;
        }
        if let Ok(mut buf) = self.mic.samples.lock() {
            buf.clear();
        }
        if let Ok(mut pk) = self.mic.live_peaks.lock() {
            pk.clear();
        }
        self.mic.recording.store(true, Ordering::SeqCst);
        true
    }

    pub fn stop_recording_mic(&self, asset_id: u64, take_name: &str) -> Option<AudioAsset> {
        self.mic.recording.store(false, Ordering::SeqCst);
        let samples = {
            let mut buf = self.mic.samples.lock().ok()?;
            std::mem::take(&mut *buf)
        };
        if let Ok(mut pk) = self.mic.live_peaks.lock() {
            pk.clear();
        }
        if samples.len() < 512 {
            return None;
        }
        Some(AudioAsset::from_stereo(
            asset_id,
            take_name,
            self.mic.sample_rate,
            samples,
        ))
    }

    pub fn snapshot(&self) -> EngineSnapshot {
        let recording = self.mic.recording.load(Ordering::Relaxed);
        let (live_rec_peaks, live_rec_duration) = if recording {
            let peaks = self
                .mic
                .live_peaks
                .lock()
                .map(|p| p.clone())
                .unwrap_or_default();
            let frames = self
                .mic
                .samples
                .lock()
                .map(|s| s.len() / 2)
                .unwrap_or(0);
            (peaks, frames as f64 / self.mic.sample_rate.max(1) as f64)
        } else {
            (Vec::new(), 0.0)
        };

        let mut snap = EngineSnapshot {
            recording,
            mic_peak: f32::from_bits(self.mic.peak.load(Ordering::Relaxed)),
            live_rec_peaks,
            live_rec_duration,
            output_error: self.output_error.clone(),
            output_device_name: self.output_device_name.clone(),
            input_device_name: self.input_device_name.clone(),
            ..Default::default()
        };
        if let Ok(mut r) = self.renderer.lock() {
            snap.playing = r.is_playing();
            snap.playhead_secs = r.playhead_secs();
            snap.master_peaks = r.master_peaks();
            snap.master_rms_db = r.master_rms_db();
            snap.track_peaks = r.track_peaks();
            snap.track_comp_gr = r.track_comp_gr();
            snap.sample_rate = r.sample_rate();
            snap.spectrum_bands = r.spectrum_bands_db();
        }
        snap
    }
}

fn find_output_device(host: &cpal::Host, name: Option<&str>) -> Option<cpal::Device> {
    let target = name?;
    host.output_devices().ok()?.find(|d| {
        d.description()
            .ok()
            .is_some_and(|desc| desc.name() == target)
    })
}

fn find_input_device(host: &cpal::Host, name: Option<&str>) -> Option<cpal::Device> {
    let target = name?;
    host.input_devices().ok()?.find(|d| {
        d.description()
            .ok()
            .is_some_and(|desc| desc.name() == target)
    })
}

fn open_input_stream(
    in_dev: Option<cpal::Device>,
    in_cfg: Option<cpal::SupportedStreamConfig>,
    mic: Arc<MicState>,
) -> Option<cpal::Stream> {
    let (Some(dev), Some(cfg)) = (in_dev, in_cfg) else {
        return None;
    };
    let fmt = cfg.sample_format();
    let ch = cfg.channels() as usize;
    let sc: cpal::StreamConfig = cfg.config();
    let built = match fmt {
        cpal::SampleFormat::F32 => build_in::<f32>(&dev, sc, ch, mic),
        cpal::SampleFormat::I16 => build_in::<i16>(&dev, sc, ch, mic),
        cpal::SampleFormat::U16 => build_in::<u16>(&dev, sc, ch, mic),
        cpal::SampleFormat::I32 => build_in::<i32>(&dev, sc, ch, mic),
        _ => return None,
    };
    if let Ok(s) = built {
        let _ = s.play();
        Some(s)
    } else {
        None
    }
}

fn build_out<T>(
    dev: &cpal::Device,
    cfg: cpal::StreamConfig,
    ch: usize,
    renderer: Arc<Mutex<TimelineRenderer>>,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let mut scratch: Vec<f32> = Vec::with_capacity(2048);
    dev.build_output_stream::<T, _, _>(
        cfg,
        move |data: &mut [T], _| {
            let silence = T::from_sample(0.0f32);
            let ch = ch.max(1);
            let frames = data.len() / ch;
            if frames == 0 {
                return;
            }
            scratch.resize(frames * 2, 0.0);
            if let Ok(mut r) = renderer.try_lock() {
                r.render_block(&mut scratch);
            } else {
                scratch.fill(0.0);
            }
            for f in 0..frames {
                let l = scratch[f * 2];
                let r = scratch[f * 2 + 1];
                if ch == 1 {
                    data[f] = T::from_sample(0.5 * (l + r));
                } else {
                    data[f * ch] = T::from_sample(l);
                    data[f * ch + 1] = T::from_sample(r);
                    for extra in 2..ch {
                        data[f * ch + extra] = silence;
                    }
                }
            }
        },
        |e| eprintln!("thrum: sound output error: {e}"),
        None,
    )
    .map_err(|e| format!("Could not open audio output: {e}"))
}

fn build_in<T>(
    dev: &cpal::Device,
    cfg: cpal::StreamConfig,
    ch: usize,
    mic: Arc<MicState>,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    let ch = ch.max(1);
    dev.build_input_stream::<T, _, _>(
        cfg,
        move |data: &[T], _| {
            let frames = data.len() / ch;
            let mut peak = 0.0f32;
            let rec = mic.recording.load(Ordering::Relaxed);
            if rec {
                if let Ok(mut buf) = mic.samples.try_lock() {
                    buf.reserve(frames * 2);
                    for f in 0..frames {
                        let l = <f32 as cpal::FromSample<T>>::from_sample_(data[f * ch]);
                        let r = if ch >= 2 {
                            <f32 as cpal::FromSample<T>>::from_sample_(data[f * ch + 1])
                        } else {
                            l
                        };
                        peak = peak.max(l.abs()).max(r.abs());
                        buf.push(l);
                        buf.push(r);
                    }
                }
                if let Ok(mut pk) = mic.live_peaks.try_lock() {
                    pk.push(peak);
                }
            } else {
                for &s in data {
                    let v = <f32 as cpal::FromSample<T>>::from_sample_(s);
                    peak = peak.max(v.abs());
                }
            }
            let prev = f32::from_bits(mic.peak.load(Ordering::Relaxed));
            let smoothed = (prev * 0.8).max(peak);
            mic.peak.store(smoothed.to_bits(), Ordering::Relaxed);
        },
        |e| eprintln!("thrum: microphone input error: {e}"),
        None,
    )
    .map_err(|e| format!("Could not open microphone input: {e}"))
}
