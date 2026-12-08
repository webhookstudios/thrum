//! Cross-platform `cpal` real-time playback, device switching, and microphone recording engine.

use std::collections::{BTreeMap, HashSet};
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
    pub recording_paused: bool,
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
            recording_paused: false,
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
    paused: AtomicBool,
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
        let out_candidates = find_output_candidates(&host, preferred_out);
        let out_rate = out_candidates
            .iter()
            .find_map(|d| d.default_output_config().ok().map(|c| c.sample_rate()))
            .unwrap_or(48_000);

        let renderer = Arc::new(Mutex::new(TimelineRenderer::new(out_rate, project, assets)));
        let (out_stream, output_device_name, output_error) =
            open_best_output_stream(out_candidates, &renderer);
        let (in_stream, input_device_name, mic) =
            open_best_input_stream(find_input_candidates(&host, preferred_in));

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
        let raw: Vec<(String, Option<String>)> = host
            .output_devices()
            .map(|iter| {
                iter.filter_map(|d| {
                    d.description().ok().map(|desc| {
                        (
                            desc.name().to_string(),
                            desc.driver().map(str::to_string),
                        )
                    })
                })
                .collect()
            })
            .unwrap_or_default();
        dedup_device_names(raw)
    }

    pub fn list_input_devices() -> Vec<String> {
        let host = cpal::default_host();
        let raw: Vec<(String, Option<String>)> = host
            .input_devices()
            .map(|iter| {
                iter.filter_map(|d| {
                    d.description().ok().map(|desc| {
                        (
                            desc.name().to_string(),
                            desc.driver().map(str::to_string),
                        )
                    })
                })
                .collect()
            })
            .unwrap_or_default();
        dedup_device_names(raw)
    }

    pub fn switch_output_device(&mut self, name: Option<&str>) {
        let host = cpal::default_host();
        self._out_stream = None;
        let (stream, dev_name, err) =
            open_best_output_stream(find_output_candidates(&host, name), &self.renderer);
        self._out_stream = stream;
        self.output_device_name = dev_name;
        self.output_error = err;
    }

    pub fn switch_input_device(&mut self, name: Option<&str>) {
        let host = cpal::default_host();
        self._in_stream = None;
        let (stream, dev_name, mic) =
            open_best_input_stream(find_input_candidates(&host, name));
        self._in_stream = stream;
        self.input_device_name = dev_name;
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
        self.mic.paused.store(false, Ordering::SeqCst);
        self.mic.recording.store(true, Ordering::SeqCst);
        true
    }

    pub fn pause_recording_mic(&self) {
        self.mic.paused.store(true, Ordering::SeqCst);
    }

    pub fn resume_recording_mic(&self) {
        self.mic.paused.store(false, Ordering::SeqCst);
    }

    pub fn stop_recording_mic(&self, asset_id: u64, take_name: &str) -> Option<AudioAsset> {
        self.mic.recording.store(false, Ordering::SeqCst);
        self.mic.paused.store(false, Ordering::SeqCst);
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

    /// Snapshot the in-progress recording buffer without stopping or clearing it.
    pub fn peek_recording_asset(&self, asset_id: u64, take_name: &str) -> Option<AudioAsset> {
        let samples = {
            let buf = self.mic.samples.lock().ok()?;
            if buf.len() < 512 {
                return None;
            }
            buf.clone()
        };
        Some(AudioAsset::from_stereo(
            asset_id,
            take_name,
            self.mic.sample_rate,
            samples,
        ))
    }

    pub fn snapshot(&self) -> EngineSnapshot {
        let recording = self.mic.recording.load(Ordering::Relaxed);
        let recording_paused = recording && self.mic.paused.load(Ordering::Relaxed);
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
            recording_paused,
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

fn is_hidden_alsa_driver(driver: Option<&str>) -> bool {
    let Some(raw) = driver else {
        return false;
    };
    let d = raw.trim();
    if matches!(
        d,
        "null"
            | "default"
            | "pipewire"
            | "pulse"
            | "lavrate"
            | "samplerate"
            | "speexrate"
            | "speex"
            | "upmix"
            | "vdownmix"
            | "oss"
            | "jack"
    ) {
        return true;
    }
    const PREFIXES: &[&str] = &[
        "usbstream:",
        "surround",
        "iec958:",
        "spdif:",
        "modem:",
        "phoneline:",
        "rear:",
        "center_lfe:",
        "side:",
    ];
    PREFIXES.iter().any(|prefix| d.starts_with(prefix))
}

fn alsa_input_rank(driver: Option<&str>) -> u8 {
    let Some(raw) = driver else {
        return 0;
    };
    let d = raw.trim();
    if d.starts_with("sysdefault:") {
        0
    } else if d.starts_with("plughw:") {
        1
    } else if d.starts_with("dsnoop:") {
        2
    } else if d.starts_with("front:") {
        3
    } else if d.starts_with("hw:") {
        4
    } else {
        5
    }
}

fn alsa_output_rank(driver: Option<&str>) -> u8 {
    let Some(raw) = driver else {
        return 0;
    };
    let d = raw.trim();
    if d.starts_with("sysdefault:") {
        0
    } else if d.starts_with("dmix:") {
        1
    } else if d.starts_with("plughw:") {
        2
    } else if d.starts_with("front:") || d.starts_with("hdmi:") {
        3
    } else if d.starts_with("hw:") {
        4
    } else {
        5
    }
}

fn dedup_device_names<I>(items: I) -> Vec<String>
where
    I: IntoIterator<Item = (String, Option<String>)>,
{
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (name, driver) in items {
        if is_hidden_alsa_driver(driver.as_deref()) {
            continue;
        }
        let trimmed = name.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn collect_ranked_candidates<I>(
    devices: Option<I>,
    target: Option<&str>,
    default_dev: Option<cpal::Device>,
    rank_fn: fn(Option<&str>) -> u8,
) -> Vec<cpal::Device>
where
    I: Iterator<Item = cpal::Device>,
{
    let mut ranked = Vec::new();
    if let (Some(target_name), Some(iter)) = (target, devices) {
        let mut preferred = Vec::new();
        let mut hidden_fallback = Vec::new();
        for dev in iter {
            let Ok(desc) = dev.description() else {
                continue;
            };
            if desc.name().trim() != target_name.trim() {
                continue;
            }
            let drv = desc.driver().map(str::to_string);
            let r = rank_fn(drv.as_deref());
            if is_hidden_alsa_driver(drv.as_deref()) {
                hidden_fallback.push((r, dev));
            } else {
                preferred.push((r, dev));
            }
        }
        if preferred.is_empty() {
            preferred = hidden_fallback;
        }
        preferred.sort_by_key(|(r, _)| *r);
        ranked.extend(preferred.into_iter().map(|(_, d)| d));
    }
    if let Some(def) = default_dev {
        ranked.push(def);
    }
    ranked
}

fn find_output_candidates(host: &cpal::Host, name: Option<&str>) -> Vec<cpal::Device> {
    collect_ranked_candidates(
        host.output_devices().ok(),
        name,
        host.default_output_device(),
        alsa_output_rank,
    )
}

fn find_input_candidates(host: &cpal::Host, name: Option<&str>) -> Vec<cpal::Device> {
    collect_ranked_candidates(
        host.input_devices().ok(),
        name,
        host.default_input_device(),
        alsa_input_rank,
    )
}

fn open_best_output_stream(
    candidates: Vec<cpal::Device>,
    renderer: &Arc<Mutex<TimelineRenderer>>,
) -> (Option<cpal::Stream>, Option<String>, Option<String>) {
    let mut first_err: Option<String> = None;
    let mut fallback_name: Option<String> = None;
    for dev in candidates {
        let dev_name = dev
            .description()
            .ok()
            .map(|desc| desc.name().to_string());
        if fallback_name.is_none() {
            fallback_name = dev_name.clone();
        }
        let Ok(cfg) = dev.default_output_config() else {
            continue;
        };
        let ch = cfg.channels() as usize;
        let fmt = cfg.sample_format();
        let sc: cpal::StreamConfig = cfg.config();
        let built = match fmt {
            cpal::SampleFormat::F32 => build_out::<f32>(&dev, sc, ch, renderer.clone()),
            cpal::SampleFormat::I16 => build_out::<i16>(&dev, sc, ch, renderer.clone()),
            cpal::SampleFormat::U16 => build_out::<u16>(&dev, sc, ch, renderer.clone()),
            cpal::SampleFormat::I32 => build_out::<i32>(&dev, sc, ch, renderer.clone()),
            other => Err(format!("Unsupported audio output format: {other:?}")),
        };
        match built {
            Ok(s) => {
                let _ = s.play();
                return (Some(s), dev_name, None);
            }
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
        }
    }
    let err = first_err.or_else(|| Some("No audio output device found.".to_string()));
    (None, fallback_name, err)
}

fn open_best_input_stream(
    candidates: Vec<cpal::Device>,
) -> (Option<cpal::Stream>, Option<String>, Arc<MicState>) {
    let mut fallback_name: Option<String> = None;
    for dev in candidates {
        let dev_name = dev
            .description()
            .ok()
            .map(|desc| desc.name().to_string());
        if fallback_name.is_none() {
            fallback_name = dev_name.clone();
        }
        let Ok(cfg) = dev.default_input_config() else {
            continue;
        };
        let mic = Arc::new(MicState {
            recording: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            peak: AtomicU32::new(0.0f32.to_bits()),
            sample_rate: cfg.sample_rate(),
            samples: Mutex::new(Vec::new()),
            live_peaks: Mutex::new(Vec::new()),
        });
        let fmt = cfg.sample_format();
        let ch = cfg.channels() as usize;
        let sc: cpal::StreamConfig = cfg.config();
        let built = match fmt {
            cpal::SampleFormat::F32 => build_in::<f32>(&dev, sc, ch, mic.clone()),
            cpal::SampleFormat::I16 => build_in::<i16>(&dev, sc, ch, mic.clone()),
            cpal::SampleFormat::U16 => build_in::<u16>(&dev, sc, ch, mic.clone()),
            cpal::SampleFormat::I32 => build_in::<i32>(&dev, sc, ch, mic.clone()),
            _ => continue,
        };
        if let Ok(s) = built {
            let _ = s.play();
            return (Some(s), dev_name, mic);
        }
    }
    let mic = Arc::new(MicState {
        recording: AtomicBool::new(false),
        paused: AtomicBool::new(false),
        peak: AtomicU32::new(0.0f32.to_bits()),
        sample_rate: 48_000,
        samples: Mutex::new(Vec::new()),
        live_peaks: Mutex::new(Vec::new()),
    });
    (None, fallback_name, mic)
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
            let rec = mic.recording.load(Ordering::Relaxed) && !mic.paused.load(Ordering::Relaxed);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_virtual_and_redundant_alsa_drivers() {
        for hidden in [
            "null",
            "default",
            "pipewire",
            "pulse",
            "lavrate",
            "samplerate",
            "speexrate",
            "speex",
            "upmix",
            "vdownmix",
            "oss",
            "jack",
            "usbstream:CARD=Talk",
            "surround51:CARD=Talk,DEV=0",
            "iec958:CARD=S5,DEV=0",
            "spdif:CARD=PCH,DEV=0",
            "rear:CARD=Generic,DEV=0",
        ] {
            assert!(
                is_hidden_alsa_driver(Some(hidden)),
                "expected {hidden} to be hidden"
            );
        }

        for visible in [
            "sysdefault:CARD=Talk",
            "plughw:CARD=Talk,DEV=0",
            "dsnoop:CARD=Talk,DEV=0",
            "front:CARD=Talk,DEV=0",
            "hw:CARD=Talk,DEV=0",
            "dmix:CARD=Generic_1,DEV=0",
            "hdmi:CARD=PCH,DEV=0",
        ] {
            assert!(
                !is_hidden_alsa_driver(Some(visible)),
                "expected {visible} to stay visible"
            );
        }
        assert!(!is_hidden_alsa_driver(None));
    }

    #[test]
    fn deduplicates_device_names_and_preserves_order() {
        let raw = vec![
            ("Default Audio Device".into(), Some("default".into())),
            ("PipeWire Sound Server".into(), Some("pipewire".into())),
            ("Discard".into(), Some("null".into())),
            ("HD-Audio Generic".into(), Some("usbstream:CARD=Generic_1".into())),
            ("HD-Audio Generic".into(), Some("usbstream:CARD=Generic".into())),
            ("JLab GO Talk, USB Audio".into(), Some("hw:CARD=Talk,DEV=0".into())),
            ("JLab GO Talk, USB Audio".into(), Some("plughw:CARD=Talk,DEV=0".into())),
            ("JLab GO Talk, USB Audio".into(), Some("sysdefault:CARD=Talk".into())),
            ("JLab GO Talk, USB Audio".into(), Some("front:CARD=Talk,DEV=0".into())),
            ("JLab GO Talk, USB Audio".into(), Some("dsnoop:CARD=Talk,DEV=0".into())),
            ("OBSBOT Meet 2, USB Audio".into(), Some("hw:CARD=O2,DEV=0".into())),
            ("OBSBOT Meet 2, USB Audio".into(), Some("sysdefault:CARD=O2".into())),
            ("USB Mic (macOS/Win)".into(), None),
            ("USB Mic (macOS/Win)".into(), None),
        ];

        assert_eq!(
            dedup_device_names(raw),
            vec![
                "JLab GO Talk, USB Audio",
                "OBSBOT Meet 2, USB Audio",
                "USB Mic (macOS/Win)",
            ]
        );
    }

    #[test]
    fn alsa_ranks_prefer_shared_sysdefault_aliases() {
        assert!(
            alsa_input_rank(Some("sysdefault:CARD=Talk"))
                < alsa_input_rank(Some("plughw:CARD=Talk,DEV=0"))
        );
        assert!(
            alsa_input_rank(Some("plughw:CARD=Talk,DEV=0"))
                < alsa_input_rank(Some("dsnoop:CARD=Talk,DEV=0"))
        );
        assert!(
            alsa_input_rank(Some("dsnoop:CARD=Talk,DEV=0"))
                < alsa_input_rank(Some("hw:CARD=Talk,DEV=0"))
        );

        assert!(
            alsa_output_rank(Some("sysdefault:CARD=S5"))
                < alsa_output_rank(Some("dmix:CARD=S5,DEV=0"))
        );
        assert!(
            alsa_output_rank(Some("dmix:CARD=S5,DEV=0"))
                < alsa_output_rank(Some("plughw:CARD=S5,DEV=0"))
        );
        assert!(
            alsa_output_rank(Some("plughw:CARD=S5,DEV=0"))
                < alsa_output_rank(Some("hw:CARD=S5,DEV=0"))
        );
    }
}
