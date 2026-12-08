//! Real-time audio engine, DSP chains, spectral noise reduction, spectrum analysis, and export.

pub mod dsp;
pub mod engine;
pub mod export;
pub mod render;

#[cfg(test)]
mod tests {
    use thrum_core::edit::{NoiseKind, ToneWaveform, generate_noise, generate_tone};
    use thrum_core::io_audio::decode_audio_file;
    use thrum_core::model::{HumFilter, TrackEffects};
    use thrum_core::templates;

    use crate::dsp::{
        Biquad, Compressor, DeEsser, TrackDspChain, VoiceGate, capture_noise_profile,
        estimate_noise_profile_auto, process_buffer_with_track_fx, reduce_noise_offline,
    };
    use crate::export::{ExportFormat, ExportOptions, ExportRange, export_audio, ffmpeg_available};

    #[test]
    fn spectral_noise_reduction_lowers_hiss_and_keeps_tone() {
        let sr = 48_000;
        let noise = generate_noise(1, sr, NoiseKind::White, 0.08, 0.5);
        let profile = capture_noise_profile(&noise.samples).expect("noise profile");

        let tone = generate_tone(2, sr, ToneWaveform::Sine, 440.0, 0.4, 0.5);
        let mut noisy = (*tone.samples).clone();
        for (s, &n) in noisy.iter_mut().zip(noise.samples.iter()) {
            *s += n;
        }
        let mut only_noise = (*noise.samples).clone();
        reduce_noise_offline(&mut only_noise, &profile, 0.85, 0.5);

        let orig_rms = rms(&noise.samples[sr as usize / 4..]);
        let clean_rms = rms(&only_noise[sr as usize / 4..]);
        assert!(
            clean_rms < orig_rms * 0.45,
            "expected noise reduction: orig={orig_rms}, clean={clean_rms}"
        );

        reduce_noise_offline(&mut noisy, &profile, 0.75, 0.4);
        let tone_rms = rms(&noisy[sr as usize / 4..]);
        assert!(tone_rms > 0.15, "tone attenuated too aggressively: {tone_rms}");
    }

    #[test]
    fn auto_noise_estimate_cleans_hiss_around_bursts() {
        let sr = 48_000;
        let noise = generate_noise(1, sr, NoiseKind::White, 0.08, 1.5);
        let tone = generate_tone(2, sr, ToneWaveform::Sine, 440.0, 0.45, 1.5);
        let mut mixed = (*noise.samples).clone();
        // Put speech-like tone bursts in middle [0.35s..0.7s] and [1.0s..1.25s], leaving noisy pauses.
        for f in (sr as usize * 35 / 100)..(sr as usize * 70 / 100) {
            mixed[f * 2] += tone.samples[f * 2];
            mixed[f * 2 + 1] += tone.samples[f * 2 + 1];
        }
        for f in (sr as usize)..(sr as usize * 125 / 100) {
            mixed[f * 2] += tone.samples[f * 2];
            mixed[f * 2 + 1] += tone.samples[f * 2 + 1];
        }
        let auto_prof = estimate_noise_profile_auto(&mixed).expect("auto profile");
        let pause_before = rms(&mixed[(sr as usize * 2 * 10 / 100)..(sr as usize * 2 * 25 / 100)]);
        reduce_noise_offline(&mut mixed, &auto_prof, 0.85, 0.5);
        let pause_after = rms(&mixed[(sr as usize * 2 * 10 / 100)..(sr as usize * 2 * 25 / 100)]);
        assert!(
            pause_after < pause_before * 0.5,
            "auto estimate should attenuate pause hiss: before={pause_before}, after={pause_after}"
        );
        let burst_after = rms(&mixed[(sr as usize * 2 * 45 / 100)..(sr as usize * 2 * 60 / 100)]);
        assert!(burst_after > 0.15, "auto clean over-attenuated voiced burst: {burst_after}");

        let mut fx = TrackEffects::default();
        fx.bypass_all = true;
        fx.hpf_enabled = true;
        let mut bypass_test = vec![0.3f32; 2048];
        process_buffer_with_track_fx(&mut bypass_test, sr, &fx);
        assert!((bypass_test[0] - 0.3).abs() < 1e-6);
    }

    #[test]
    fn hpf_hum_and_compressor_work() {
        let sr = 48_000.0;
        let mut hpf = Biquad::default();
        hpf.set_highpass(sr, 120.0, 0.707);
        assert!(hpf.mag_db(sr, 40.0) < -15.0);
        assert!(hpf.mag_db(sr, 1_000.0).abs() < 0.3);

        let mut notch = Biquad::default();
        notch.set_notch(sr, 60.0, 8.0);
        assert!(notch.mag_db(sr, 60.0) < -20.0);
        assert!(notch.mag_db(sr, 500.0).abs() < 0.2);

        let mut comp = Compressor::new(48_000);
        let mut fx = TrackEffects::default();
        fx.leveler_enabled = true;
        fx.comp_threshold_db = -20.0;
        fx.comp_ratio = 6.0;
        fx.comp_makeup_db = 0.0;
        let mut out_peak = 0.0f32;
        for _ in 0..4_800 {
            let (l, _) = comp.process(0.9, 0.9, &fx);
            out_peak = l;
        }
        assert!(out_peak < 0.45, "compressor did not reduce loud steady signal: {out_peak}");
        assert!(comp.last_gain_reduction_db() > 4.0);

        let mut chain = TrackDspChain::new(48_000);
        fx.hum_filter = HumFilter::Hz60;
        fx.hpf_enabled = true;
        fx.eq_enabled = true;
        fx.eq_high_db = 3.0;
        fx.echo_enabled = true;
        fx.reverb_enabled = true;
        let (l, r) = chain.process(0.25, -0.25, &fx);
        assert!(l.is_finite() && r.is_finite());
    }

    #[test]
    fn auto_crossfade_and_clip_automation_render_smoothly() {
        use thrum_core::model::{AssetStore, AudioAsset, AutomationPoint, Clip, Project};
        let sr = 48_000;
        let mut proj = Project::new("XF", sr);
        let tid = proj.add_track("Mix");
        let mut assets = AssetStore::default();
        assets.insert(AudioAsset::from_stereo(1, "Const", sr, vec![0.3f32; sr as usize * 4]));
        let c1 = proj.alloc_id();
        let c2 = proj.alloc_id();
        let t = proj.track_mut(tid).unwrap();
        t.clips.push(Clip {
            id: c1,
            asset_id: 1,
            start_secs: 0.0,
            duration_secs: 1.0,
            ..Default::default()
        });
        t.clips.push(Clip {
            id: c2,
            asset_id: 1,
            start_secs: 0.5,
            duration_secs: 1.0,
            automation: vec![AutomationPoint { time_secs: 0.5, gain_db: -12.0 }],
            ..Default::default()
        });
        let mut renderer = crate::render::TimelineRenderer::new(sr, proj, assets);
        renderer.set_playing(true);
        renderer.seek_secs(0.75); // midpoint of [0.5..1.0] crossfade overlap
        let mut block = vec![0.0f32; 64];
        renderer.render_block(&mut block);
        // At midpoint of equal-power XF, outgoing cos(pi/4)*0.3 + incoming sin(pi/4)*0.3*db(-12)
        let expected = 0.70710677 * 0.3 + 0.70710677 * 0.3 * thrum_core::model::db_to_linear(-12.0);
        assert!((block[0] - expected).abs() < 0.02, "got {} expected {}", block[0], expected);
    }

    #[test]
    fn voice_gate_and_deesser_process_cleanly() {
        let sr = 48_000;
        let mut gate = VoiceGate::new(sr);
        // Quiet -54 dBFS signal should get attenuated toward -18 dB floor.
        let quiet = 0.002f32;
        let mut quiet_out = quiet;
        for _ in 0..8_000 {
            quiet_out = gate.process(quiet, quiet, -36.0, -18.0, 40.0).0;
        }
        assert!(
            quiet_out.abs() < quiet * 0.25,
            "voice gate did not attenuate quiet signal: {quiet_out}"
        );
        // Loud -10 dBFS signal should open cleanly near unity.
        let loud = 0.31f32;
        let mut loud_out = 0.0f32;
        for _ in 0..2_000 {
            loud_out = gate.process(loud, loud, -36.0, -18.0, 40.0).0;
        }
        assert!(loud_out > loud * 0.9, "voice gate choked loud speech: {loud_out}");

        // DeEsser should reduce loud 6.5 kHz sibilance much more than 300 Hz fundamental.
        let sib = generate_tone(1, sr, ToneWaveform::Sine, 6_500.0, 0.35, 0.2);
        let low = generate_tone(2, sr, ToneWaveform::Sine, 300.0, 0.35, 0.2);
        let mut deess = DeEsser::new(sr);
        let mut sib_proc = Vec::with_capacity(sib.samples.len());
        for f in 0..sib.frames() {
            let (l, r) = deess.process(sib.samples[f * 2], sib.samples[f * 2 + 1], 6_500.0, -24.0, 0.8);
            sib_proc.push(l);
            sib_proc.push(r);
        }
        let mut deess2 = DeEsser::new(sr);
        let mut low_proc = Vec::with_capacity(low.samples.len());
        for f in 0..low.frames() {
            let (l, r) = deess2.process(low.samples[f * 2], low.samples[f * 2 + 1], 6_500.0, -24.0, 0.8);
            low_proc.push(l);
            low_proc.push(r);
        }
        let sib_ratio = rms(&sib_proc[sr as usize / 20..]) / rms(&sib.samples[sr as usize / 20..]);
        let low_ratio = rms(&low_proc[sr as usize / 20..]) / rms(&low.samples[sr as usize / 20..]);
        assert!(
            sib_ratio < 0.72 && low_ratio > 0.95,
            "de-esser ratio unexpected: sib={sib_ratio}, low={low_ratio}"
        );
    }

    #[test]
    fn offline_export_wav_and_ffmpeg_formats() {
        let (proj, assets) = templates::build_template("demo");
        let dir = std::env::temp_dir().join(format!("thrum-audio-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let wav_path = dir.join("mix.wav");
        let opts = ExportOptions {
            format: ExportFormat::Wav24,
            range: ExportRange::WholeProject,
            sample_rate: 48_000,
            mono: false,
            normalize_db: Some(-1.0),
            ..Default::default()
        };
        export_audio(&proj, &assets, None, &wav_path, &opts).expect("wav export");
        let decoded = decode_audio_file(99, &wav_path).expect("decode exported wav");
        assert!(decoded.duration_secs() > 7.0);

        if ffmpeg_available() {
            for (fmt, name) in [
                (ExportFormat::Flac, "mix.flac"),
                (ExportFormat::Ogg, "mix.ogg"),
                (ExportFormat::Mp3, "mix.mp3"),
            ] {
                let p = dir.join(name);
                let mut o = opts.clone();
                o.format = fmt;
                export_audio(&proj, &assets, None, &p, &o).expect("ffmpeg export");
                let dec = decode_audio_file(100, &p).expect("decode exported audio");
                assert!(dec.frames() > 10_000);
            }
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_voice_preset_calibrates_eq_and_leveling() {
        let sr = 48_000;
        let quiet_voice = generate_tone(1, sr, ToneWaveform::Sine, 400.0, 0.06, 0.6);
        let mut fx_voiceover = thrum_core::model::TrackEffects::default();
        crate::dsp::auto_calibrate_voice_preset(
            &quiet_voice.samples,
            sr,
            thrum_core::model::EasyVoicePreset::Voiceover,
            &mut fx_voiceover,
        );
        assert!(fx_voiceover.auto_voice_enabled);
        assert!(fx_voiceover.eq_enabled);
        assert_eq!(
            fx_voiceover.voice_preset,
            Some(thrum_core::model::EasyVoicePreset::Voiceover)
        );
        assert!(
            fx_voiceover.comp_makeup_db > 3.0,
            "expected positive makeup gain for quiet speech, got {}",
            fx_voiceover.comp_makeup_db
        );

        let mut fx_warm = thrum_core::model::TrackEffects::default();
        crate::dsp::auto_calibrate_voice_preset(
            &quiet_voice.samples,
            sr,
            thrum_core::model::EasyVoicePreset::WarmSmooth,
            &mut fx_warm,
        );
        assert_ne!(fx_voiceover.eq_high_db, fx_warm.eq_high_db);
    }

    fn rms(slice: &[f32]) -> f32 {
        let s: f64 = slice.iter().map(|&v| (v as f64) * (v as f64)).sum();
        (s / slice.len().max(1) as f64).sqrt() as f32
    }
}
