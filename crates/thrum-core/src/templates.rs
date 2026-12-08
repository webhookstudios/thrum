//! Starter session templates and a built-in demo take for immediate listening and editing.

use crate::model::{
    AssetStore, AudioAsset, Clip, DEFAULT_SAMPLE_RATE, FadeCurve, HumFilter, Marker, Project,
    Track, TrackEffects,
};

pub struct SessionTemplate {
    pub id: &'static str,
    pub name: &'static str,
    pub subtitle: &'static str,
}

pub const TEMPLATES: &[SessionTemplate] = &[
    SessionTemplate {
        id: "empty",
        name: "Empty studio",
        subtitle: "One clean stereo track, ready to record or drop audio",
    },
    SessionTemplate {
        id: "voice",
        name: "Voice & podcast",
        subtitle: "Voice track with rumble filter and gentle leveler + music bed",
    },
    SessionTemplate {
        id: "interview",
        name: "Two-mic interview",
        subtitle: "Host, Guest, and Intro/Outro tracks pre-balanced for speech",
    },
    SessionTemplate {
        id: "demo",
        name: "Demo take",
        subtitle: "A sample acoustic take with markers so you can test edits right away",
    },
];

pub fn build_template(id: &str) -> (Project, AssetStore) {
    match id {
        "voice" => build_voice(),
        "interview" => build_interview(),
        "demo" => build_demo(),
        _ => build_empty(),
    }
}

fn build_empty() -> (Project, AssetStore) {
    let mut p = Project::new("Untitled session", DEFAULT_SAMPLE_RATE);
    p.add_track("Audio 1");
    (p, AssetStore::default())
}

fn build_voice() -> (Project, AssetStore) {
    let mut p = Project::new("Voice episode", DEFAULT_SAMPLE_RATE);
    let voice_id = p.alloc_id();
    let mut voice_fx = TrackEffects {
        hpf_enabled: true,
        hpf_hz: 85.0,
        hum_filter: HumFilter::Hz60,
        leveler_enabled: true,
        comp_threshold_db: -19.0,
        comp_ratio: 3.8,
        comp_makeup_db: 3.0,
        eq_enabled: true,
        eq_low_db: -1.5,
        eq_mid_db: 1.5,
        eq_mid_hz: 2_400.0,
        eq_high_db: 2.0,
        ..Default::default()
    };
    voice_fx.noise_strength = 0.65;

    p.tracks.push(Track {
        id: voice_id,
        name: "Voice".into(),
        color_idx: 0,
        armed: true,
        fx: voice_fx,
        ..Default::default()
    });

    let bed_id = p.alloc_id();
    p.tracks.push(Track {
        id: bed_id,
        name: "Music bed".into(),
        color_idx: 2,
        gain_db: -10.0,
        ..Default::default()
    });

    (p, AssetStore::default())
}

fn build_interview() -> (Project, AssetStore) {
    let mut p = Project::new("Interview session", DEFAULT_SAMPLE_RATE);
    for (i, (name, pan)) in [("Host", -0.18f32), ("Guest", 0.18), ("Intro & bumper", 0.0)]
        .into_iter()
        .enumerate()
    {
        let tid = p.alloc_id();
        p.tracks.push(Track {
            id: tid,
            name: name.into(),
            color_idx: i,
            pan,
            armed: i == 0,
            gain_db: if i == 2 { -8.0 } else { 0.0 },
            fx: TrackEffects {
                hpf_enabled: i < 2,
                hpf_hz: 80.0,
                leveler_enabled: i < 2,
                ..Default::default()
            },
            ..Default::default()
        });
    }
    (p, AssetStore::default())
}

fn build_demo() -> (Project, AssetStore) {
    let sr = DEFAULT_SAMPLE_RATE;
    let mut p = Project::new("Field demo take", sr);
    let mut assets = AssetStore::default();

    // Track 1: Warm plucked-bell arpeggio with subtle room hiss at the start (great for Noise Profile testing)
    let lead_asset_id = p.alloc_id();
    let lead_samples = synthesize_demo_phrase(sr, 7.5);
    assets.insert(AudioAsset::from_stereo(
        lead_asset_id,
        "Acoustic phrase",
        sr,
        lead_samples,
    ));

    let t1_id = p.alloc_id();
    let c1_id = p.alloc_id();
    p.tracks.push(Track {
        id: t1_id,
        name: "Voice / Lead".into(),
        color_idx: 0,
        armed: true,
        clips: vec![Clip {
            id: c1_id,
            name: "Acoustic phrase".into(),
            asset_id: lead_asset_id,
            start_secs: 0.25,
            source_offset_secs: 0.0,
            duration_secs: 7.5,
            gain_db: 0.0,
            fade_in_secs: 0.04,
            fade_out_secs: 0.35,
            fade_curve: FadeCurve::Smooth,
            muted: false,
            ..Default::default()
        }],
        ..Default::default()
    });

    // Track 2: Warm low pad bed
    let pad_asset_id = p.alloc_id();
    let pad_samples = synthesize_warm_pad(sr, 7.5);
    assets.insert(AudioAsset::from_stereo(pad_asset_id, "Warm pad", sr, pad_samples));
    let t2_id = p.alloc_id();
    let c2_id = p.alloc_id();
    p.tracks.push(Track {
        id: t2_id,
        name: "Atmosphere".into(),
        color_idx: 1,
        gain_db: -6.0,
        clips: vec![Clip {
            id: c2_id,
            name: "Warm pad".into(),
            asset_id: pad_asset_id,
            start_secs: 0.25,
            source_offset_secs: 0.0,
            duration_secs: 7.5,
            gain_db: 0.0,
            fade_in_secs: 0.4,
            fade_out_secs: 0.8,
            fade_curve: FadeCurve::Smooth,
            muted: false,
            ..Default::default()
        }],
        ..Default::default()
    });

    let m1 = p.alloc_id();
    let m2 = p.alloc_id();
    p.markers = vec![
        Marker {
            id: m1,
            time_secs: 0.25,
            label: "Room noise".into(),
        },
        Marker {
            id: m2,
            time_secs: 1.5,
            label: "Phrase start".into(),
        },
    ];
    p.loop_start = 1.5;
    p.loop_end = 7.75;

    (p, assets)
}

fn synthesize_demo_phrase(sr: u32, duration_secs: f64) -> Vec<f32> {
    let frames = (duration_secs * sr as f64).round() as usize;
    let mut out = vec![0.0f32; frames * 2];
    // Deterministic gentle room hiss bed across the whole clip (first 1.2s is pure room tone)
    let mut rng: u32 = 0x1234_5678;
    for f in 0..frames {
        rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
        let white = (f32::from_bits((rng >> 9) | 0x3F80_0000) - 1.5) * 2.0;
        let hiss = white * 0.016;
        out[f * 2] = hiss;
        out[f * 2 + 1] = hiss * 0.92;
    }

    let notes = [
        (1.25, 293.66f32), // D4
        (1.90, 369.99),    // F#4
        (2.55, 440.00),    // A4
        (3.20, 554.37),    // C#5
        (3.85, 493.88),    // B4
        (4.50, 440.00),    // A4
        (5.20, 369.99),    // F#4
        (5.90, 293.66),    // D4
    ];
    for (idx, (start_s, freq)) in notes.into_iter().enumerate() {
        let start_f = (start_s * sr as f64) as usize;
        let note_len = (1.55 * sr as f64) as usize;
        let pan = if idx % 2 == 0 { -0.18f32 } else { 0.18f32 };
        let gl = (1.0 - pan) * 0.5;
        let gr = (1.0 + pan) * 0.5;
        for i in 0..note_len {
            let f = start_f + i;
            if f >= frames {
                break;
            }
            let t = i as f32 / sr as f32;
            let attack = (t / 0.012).min(1.0);
            let decay = (-t * 2.6).exp();
            let fundamental = (t * freq * std::f32::consts::TAU).sin();
            let harmonic2 = (t * freq * 2.0 * std::f32::consts::TAU).sin() * 0.28 * (-t * 4.5).exp();
            let harmonic3 = (t * freq * 3.0 * std::f32::consts::TAU).sin() * 0.10 * (-t * 7.0).exp();
            let s = (fundamental + harmonic2 + harmonic3) * attack * decay * 0.34;
            out[f * 2] += s * gl;
            out[f * 2 + 1] += s * gr;
        }
    }
    out
}

fn synthesize_warm_pad(sr: u32, duration_secs: f64) -> Vec<f32> {
    let frames = (duration_secs * sr as f64).round() as usize;
    let mut out = vec![0.0f32; frames * 2];
    let freqs = [146.83f32, 220.0, 293.66, 369.99];
    for f in 0..frames {
        let t = f as f32 / sr as f32;
        let swell = (t / 1.4).min(1.0) * ((duration_secs as f32 - t).max(0.0) / 1.2).min(1.0);
        let mut l = 0.0f32;
        let mut r = 0.0f32;
        for (i, &freq) in freqs.iter().enumerate() {
            let detune = if i % 2 == 0 { 1.0015 } else { 0.9985 };
            let s1 = (t * freq * std::f32::consts::TAU).sin();
            let s2 = (t * freq * detune * std::f32::consts::TAU).sin();
            l += s1 * 0.07;
            r += s2 * 0.07;
        }
        out[f * 2] = l * swell;
        out[f * 2 + 1] = r * swell;
    }
    out
}
