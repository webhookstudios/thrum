//! Core data model, audio file I/O, editing primitives, undo history, templates, and `.thrum` persistence.

pub mod edit;
pub mod history;
pub mod io_audio;
pub mod model;
pub mod project;
pub mod settings;
pub mod templates;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{
        AutoDuckOptions, SilenceTrimOptions, ToneWaveform, auto_duck_track, delete_selection,
        find_nearest_zero_crossing, generate_silence, generate_tone, op_fade_in,
        op_normalize_peak, op_reverse, split_at, split_at_zero_crossing, split_selection,
        trim_clip_left, trim_clip_right, trim_silences_on_track,
    };
    use crate::io_audio::{WavBitDepth, decode_wav_bytes, encode_wav_bytes};
    use crate::model::{AssetStore, AudioAsset, Clip, FadeCurve, PeakPyramid, Project, TimeSelection, resample_stereo};
    use crate::project::{load_thrum, save_thrum};

    #[test]
    fn wav_roundtrip_16_24_32f() {
        let asset = generate_tone(1, 44_100, ToneWaveform::Sine, 440.0, 0.5, 0.25);
        for depth in [WavBitDepth::Bits16, WavBitDepth::Bits24, WavBitDepth::Float32] {
            let bytes = encode_wav_bytes(&asset.samples, 44_100, depth, false);
            let decoded = decode_wav_bytes(1, &bytes, "tone").expect("decode wav");
            assert_eq!(decoded.sample_rate, 44_100);
            assert_eq!(decoded.frames(), asset.frames());
            let diff = decoded
                .samples
                .iter()
                .zip(asset.samples.iter())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(diff < 0.001, "max diff too high for {depth:?}: {diff}");
        }
    }

    #[test]
    fn project_archive_roundtrip() {
        let (proj, assets) = templates::build_template("demo");
        let dir = std::env::temp_dir().join(format!("thrum-core-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("demo.thrum");
        save_thrum(&file, &proj, &assets).expect("save thrum");
        let (loaded, loaded_assets) = load_thrum(&file).expect("load thrum");
        assert_eq!(loaded.title, proj.title);
        assert_eq!(loaded.tracks.len(), proj.tracks.len());
        assert_eq!(loaded.tracks[0].clips.len(), proj.tracks[0].clips.len());
        assert_eq!(loaded_assets.assets.len(), assets.assets.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn split_trim_delete_and_undo() {
        let (mut proj, mut assets) = templates::build_template("demo");
        let mut hist = history::History::default();
        let tid = proj.tracks[0].id;
        let orig_dur = proj.tracks[0].clips[0].duration_secs;

        hist.push("Split", &proj, &assets);
        assert!(split_at(&mut proj, Some(tid), 2.0));
        assert_eq!(proj.tracks[0].clips.len(), 2);

        let asset_dur = assets.get(proj.tracks[0].clips[0].asset_id).unwrap().duration_secs();
        trim_clip_left(&mut proj.tracks[0].clips[0], 0.5);
        trim_clip_right(&mut proj.tracks[0].clips[1], 6.5, asset_dur);
        assert!(proj.tracks[0].clips[0].duration_secs < orig_dur);

        // Split out a selection inside [2.5, 4.0] and verify it creates an isolated clip.
        assert!(split_selection(
            &mut proj,
            TimeSelection {
                start_secs: 2.5,
                end_secs: 4.0,
                track_id: Some(tid),
            }
        ));
        assert_eq!(proj.tracks[0].clips.len(), 4);
        assert!((proj.tracks[0].clips[2].start_secs - 2.5).abs() < 1e-6);
        assert!((proj.tracks[0].clips[2].duration_secs - 1.5).abs() < 1e-6);

        assert!(delete_selection(
            &mut proj,
            TimeSelection {
                start_secs: 1.0,
                end_secs: 3.0,
                track_id: Some(tid),
            },
            true
        ));

        let (_, prev_proj, prev_assets) = hist.undo(&proj, &assets).unwrap();
        assert_eq!(prev_proj.tracks[0].clips.len(), 1);
        assert_eq!(prev_assets.assets.len(), assets.assets.len());
        assets = prev_assets;
        assert!(!assets.assets.is_empty());
    }

    #[test]
    fn dsp_buffer_ops_and_resample() {
        let mut buf = vec![0.25f32; 400];
        op_normalize_peak(&mut buf, -6.0);
        let peak = buf.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
        assert!((peak - 0.501187).abs() < 0.01);

        let mut ramp = vec![1.0f32; 200];
        op_fade_in(&mut ramp, FadeCurve::Linear);
        assert!(ramp[0].abs() < 1e-5);
        assert!((ramp[198] - 1.0).abs() < 1e-4);

        let mut rev = vec![0.1, 0.2, 0.8, 0.9];
        op_reverse(&mut rev);
        assert_eq!(rev, vec![0.8, 0.9, 0.1, 0.2]);

        let resampled = resample_stereo(&vec![0.5f32; 4410 * 2], 44_100, 48_000);
        assert_eq!(resampled.len() / 2, 4800);

        let pyr = PeakPyramid::from_stereo(&vec![0.4f32; 10_000 * 2]);
        let bin = pyr.query_range(0, 10_000);
        assert!((bin.max - 0.4).abs() < 1e-4);
    }

    #[test]
    fn zero_crossing_dead_air_and_auto_duck_work() {
        let sr = 48_000;
        let tone = generate_tone(1, sr, ToneWaveform::Sine, 440.0, 0.5, 2.0);
        let zc = find_nearest_zero_crossing(&tone, 0.5003, 0.015);
        let zf = (zc * sr as f64).round() as usize;
        assert!(tone.samples[zf * 2].abs() < 0.05, "expected near zero sample: {}", tone.samples[zf * 2]);

        let mut proj = Project::new("Test", sr);
        let mut assets = AssetStore::default();
        let tid = proj.add_track("Voice");

        // Build [0..0.4s tone] + [0.4..1.6s silence] + [1.6..2.0s tone] = 2.0s speech with 1.2s dead air.
        let mut samples = generate_silence(2, sr, 2.0).samples.to_vec();
        for f in 0..(sr as usize * 4 / 10) {
            samples[f * 2] = tone.samples[f * 2];
            samples[f * 2 + 1] = tone.samples[f * 2 + 1];
        }
        for f in (sr as usize * 16 / 10)..(sr as usize * 2) {
            let sf = f - sr as usize * 16 / 10;
            samples[f * 2] = tone.samples[sf * 2];
            samples[f * 2 + 1] = tone.samples[sf * 2 + 1];
        }
        let voice_asset = AudioAsset::from_stereo(2, "SpeechGap", sr, samples);
        assets.insert(voice_asset);
        let cid = proj.alloc_id();
        proj.track_mut(tid).unwrap().clips.push(Clip {
            id: cid,
            name: "Take".into(),
            asset_id: 2,
            duration_secs: 2.0,
            ..Default::default()
        });

        let mut test_zc_proj = proj.clone();
        assert!(split_at_zero_crossing(&mut test_zc_proj, &assets, Some(tid), 0.2004));
        assert_eq!(test_zc_proj.track(tid).unwrap().clips.len(), 2);
        assert!(test_zc_proj.track(tid).unwrap().clips[1].fade_in_secs >= 0.0029);

        let (pauses, saved) = trim_silences_on_track(
            &mut proj,
            &assets,
            tid,
            SilenceTrimOptions {
                min_silence_secs: 0.5,
                keep_pad_secs: 0.16,
                ..Default::default()
            },
        );
        assert_eq!(pauses, 1);
        assert!(saved > 0.9, "expected >0.9s saved, got {saved}");
        assert_eq!(proj.track(tid).unwrap().clips.len(), 2);
        assert!(proj.track(tid).unwrap().clips[1].start_secs < 0.7);

        // Auto-ducking test: 5s music track with a voice burst during [1.0..3.0]s.
        let mut duck_proj = Project::new("Duck", sr);
        let v_tid = duck_proj.add_track("Voice");
        let m_tid = duck_proj.add_track("Music");
        let mut duck_assets = AssetStore::default();
        let mut v_buf = vec![0.0f32; sr as usize * 5 * 2];
        for f in (sr as usize)..(sr as usize * 3) {
            v_buf[f * 2] = 0.4;
            v_buf[f * 2 + 1] = 0.4;
        }
        let m_buf = vec![0.5f32; sr as usize * 5 * 2];
        duck_assets.insert(AudioAsset::from_stereo(10, "Voice", sr, v_buf));
        duck_assets.insert(AudioAsset::from_stereo(11, "Music", sr, m_buf));
        let vc_id = duck_proj.alloc_id();
        let mc_id = duck_proj.alloc_id();
        duck_proj.track_mut(v_tid).unwrap().clips.push(Clip {
            id: vc_id,
            asset_id: 10,
            duration_secs: 5.0,
            ..Default::default()
        });
        duck_proj.track_mut(m_tid).unwrap().clips.push(Clip {
            id: mc_id,
            asset_id: 11,
            duration_secs: 5.0,
            ..Default::default()
        });
        let regions = auto_duck_track(
            &mut duck_proj,
            &duck_assets,
            m_tid,
            AutoDuckOptions {
                voice_track_id: v_tid,
                duck_db: -12.0,
                ..Default::default()
            },
        );
        assert_eq!(regions, 1);
        let music_clip = &duck_proj.track(m_tid).unwrap().clips[0];
        assert!(music_clip.automation_db_at(0.2).abs() < 0.2);
        assert!((music_clip.automation_db_at(2.0) - (-12.0)).abs() < 0.2);
        assert!(music_clip.automation_db_at(4.5).abs() < 0.2);
    }

    #[test]
    fn stereo_peak_pyramid_preserves_single_channel_and_antiphase_peaks() {
        let mut mono_left = Vec::with_capacity(256 * 2);
        let mut anti_phase = Vec::with_capacity(256 * 2);
        for i in 0..256 {
            let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
            mono_left.push(0.5 * sign);
            mono_left.push(0.0);
            anti_phase.push(0.5 * sign);
            anti_phase.push(-0.5 * sign);
        }

        let left_pyr = PeakPyramid::from_stereo(&mono_left);
        let left_bin = left_pyr.query_range(0, 256);
        assert!((left_bin.max - 0.5).abs() < 1e-4);
        assert!((left_bin.min + 0.5).abs() < 1e-4);

        let anti_pyr = PeakPyramid::from_stereo(&anti_phase);
        let anti_bin = anti_pyr.query_range(0, 256);
        assert!((anti_bin.max - 0.5).abs() < 1e-4);
        assert!((anti_bin.min + 0.5).abs() < 1e-4);
    }

    #[test]
    fn trim_dead_air_ripples_pieces_flush_with_leading_silence() {
        let sr = 48_000u32;
        let mut proj = Project::new("DeadAir", sr);
        let tid = proj.add_track("Voice");
        let mut assets = AssetStore::default();
        // 0.8s leading silence + 0.5s tone + 1.0s silence + 0.5s tone + 0.8s trailing silence
        let total_frames = (3.6 * sr as f64) as usize;
        let mut samples = vec![0.0f32; total_frames * 2];
        for f in (0.8 * sr as f64) as usize..(1.3 * sr as f64) as usize {
            samples[f * 2] = 0.4;
            samples[f * 2 + 1] = 0.4;
        }
        for f in (2.3 * sr as f64) as usize..(2.8 * sr as f64) as usize {
            samples[f * 2] = 0.4;
            samples[f * 2 + 1] = 0.4;
        }
        assets.insert(AudioAsset::from_stereo(1, "Rec", sr, samples));
        let cid = proj.alloc_id();
        proj.track_mut(tid).unwrap().clips.push(Clip {
            id: cid,
            asset_id: 1,
            start_secs: 0.0,
            duration_secs: 3.6,
            ..Default::default()
        });
        let (pauses, saved) = trim_silences_on_track(
            &mut proj,
            &assets,
            tid,
            SilenceTrimOptions {
                min_silence_secs: 0.4,
                keep_pad_secs: 0.12,
                ripple: true,
                ..Default::default()
            },
        );
        assert!(pauses >= 2);
        assert!(saved > 2.0, "expected >2.0s saved, got {saved}");
        let clips = &proj.track(tid).unwrap().clips;
        assert_eq!(clips.len(), 2);
        assert!((clips[0].start_secs - 0.0).abs() < 1e-6);
        assert!(
            (clips[1].start_secs - clips[0].end_secs()).abs() < 1e-6,
            "pieces should line up flush: first ends {}, second starts {}",
            clips[0].end_secs(),
            clips[1].start_secs
        );
    }
}
