//! Headless self-check (`thrum --self-check [FILE]`) used locally and in CI installers.

use std::path::PathBuf;

use thrum_audio::dsp::{
    TrackDspChain, capture_noise_profile, reduce_noise_offline,
};
use thrum_audio::export::{ExportFormat, ExportOptions, ExportRange, export_audio, ffmpeg_available};
use thrum_core::edit::{op_fade_in, op_normalize_peak, split_at, trim_clip_left};
use thrum_core::io_audio::decode_audio_file;
use thrum_core::model::{FadeCurve, HumFilter};
use thrum_core::{project, templates};

pub fn run(report: Option<PathBuf>) -> i32 {
    match verify() {
        Ok(summary) => {
            println!("{summary}");
            if let Some(path) = report {
                let _ = std::fs::write(path, summary);
            }
            0
        }
        Err(err) => {
            let msg = format!("Thrum self-check failed: {err}");
            eprintln!("{msg}");
            if let Some(path) = report {
                let _ = std::fs::write(path, msg);
            }
            1
        }
    }
}

fn verify() -> Result<String, String> {
    let dir = std::env::temp_dir().join(format!("thrum-self-check-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    let (mut proj, assets) = templates::build_template("demo");
    let t1_id = proj.tracks[0].id;
    let first_asset = assets
        .get(proj.tracks[0].clips[0].asset_id)
        .ok_or("demo asset missing")?;

    // Verify spectral noise profile + offline denoising
    let noise_slice_frames = (0.8 * first_asset.sample_rate as f64) as usize;
    let profile = capture_noise_profile(&first_asset.samples[..noise_slice_frames * 2])
        .ok_or("failed to capture noise profile")?;
    let mut cleaned = (*first_asset.samples).clone();
    reduce_noise_offline(&mut cleaned, &profile, 0.75, 0.5);
    op_fade_in(&mut cleaned[..1024], FadeCurve::Smooth);
    op_normalize_peak(&mut cleaned, -1.0);

    // Verify live DSP chain
    proj.tracks[0].fx.noise_profile = Some(profile);
    proj.tracks[0].fx.noise_enabled = true;
    proj.tracks[0].fx.hpf_enabled = true;
    proj.tracks[0].fx.hum_filter = HumFilter::Hz60;
    proj.tracks[0].fx.leveler_enabled = true;
    proj.tracks[0].fx.eq_enabled = true;
    proj.tracks[0].fx.eq_high_db = 2.0;
    let mut dsp = TrackDspChain::new(proj.sample_rate);
    let (dl, dr) = dsp.process(0.25, -0.25, &proj.tracks[0].fx);
    if !dl.is_finite() || !dr.is_finite() {
        return Err("DSP chain produced non-finite sample".into());
    }

    // Verify split and trim
    if !split_at(&mut proj, Some(t1_id), 2.5) {
        return Err("split_at failed".into());
    }
    trim_clip_left(&mut proj.tracks[0].clips[0], 0.4);

    // Verify .thrum project save & reload round-trip
    let thrum_file = dir.join("check.thrum");
    project::save_thrum(&thrum_file, &proj, &assets)?;
    let (reloaded, reloaded_assets) = project::load_thrum(&thrum_file)?;
    if reloaded.tracks.len() != proj.tracks.len() || reloaded.tracks[0].clips.len() != 2 {
        return Err("reloaded .thrum track/clip mismatch".into());
    }

    let mut lines = vec![format!("Thrum {} self-check passed", thrum_core::VERSION)];
    lines.push(format!(
        ".thrum round-trip: {} tracks, {} clips, {} assets",
        reloaded.tracks.len(),
        reloaded.tracks.iter().map(|t| t.clips.len()).sum::<usize>(),
        reloaded_assets.assets.len()
    ));

    let mut formats = vec![
        (ExportFormat::Wav16, "mix16.wav"),
        (ExportFormat::Wav24, "mix24.wav"),
        (ExportFormat::Wav32f, "mix32f.wav"),
    ];
    if ffmpeg_available() {
        formats.push((ExportFormat::Flac, "mix.flac"));
        formats.push((ExportFormat::Ogg, "mix.ogg"));
        formats.push((ExportFormat::Mp3, "mix.mp3"));
    }

    for (fmt, name) in formats {
        let out = dir.join(name);
        let opts = ExportOptions {
            format: fmt,
            range: ExportRange::WholeProject,
            sample_rate: 48_000,
            mono: false,
            normalize_db: Some(-1.0),
            title: "Check".into(),
            artist: "Thrum".into(),
            album: String::new(),
        };
        export_audio(&reloaded, &reloaded_assets, None, &out, &opts)?;
        let decoded = decode_audio_file(999, &out)?;
        if decoded.frames() < 48_000 {
            return Err(format!("{name} decoded fewer frames than expected"));
        }
        lines.push(format!(
            "{} export: {:.2}s OK",
            fmt.label(),
            decoded.duration_secs()
        ));
    }

    let _ = std::fs::remove_dir_all(&dir);
    Ok(lines.join("\n"))
}
