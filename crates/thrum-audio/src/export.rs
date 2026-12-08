//! Offline mixdown and export to WAV (16/24/32f), FLAC, OGG Vorbis, and MP3.

use std::path::{Path, PathBuf};
use std::process::Command;

use thrum_core::edit::op_normalize_peak;
use thrum_core::io_audio::{WavBitDepth, write_wav_file};
use thrum_core::model::{AssetStore, Project, TimeSelection};

use crate::render::TimelineRenderer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Wav16,
    Wav24,
    Wav32f,
    Flac,
    Ogg,
    Mp3,
}

impl ExportFormat {
    pub const ALL: [Self; 6] = [
        Self::Wav16,
        Self::Wav24,
        Self::Wav32f,
        Self::Flac,
        Self::Ogg,
        Self::Mp3,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Wav16 => "WAV (16-bit PCM)",
            Self::Wav24 => "WAV (24-bit PCM)",
            Self::Wav32f => "WAV (32-bit float)",
            Self::Flac => "FLAC (lossless)",
            Self::Ogg => "OGG Vorbis",
            Self::Mp3 => "MP3 (192 kbps)",
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Self::Wav16 | Self::Wav24 | Self::Wav32f => "wav",
            Self::Flac => "flac",
            Self::Ogg => "ogg",
            Self::Mp3 => "mp3",
        }
    }

    pub fn needs_ffmpeg(self) -> bool {
        matches!(self, Self::Flac | Self::Ogg | Self::Mp3)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportRange {
    WholeProject,
    Selection,
}

#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub format: ExportFormat,
    pub range: ExportRange,
    pub sample_rate: u32,
    pub mono: bool,
    pub normalize_db: Option<f32>,
    pub title: String,
    pub artist: String,
    pub album: String,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: ExportFormat::Wav24,
            range: ExportRange::WholeProject,
            sample_rate: 48_000,
            mono: false,
            normalize_db: None,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
        }
    }
}

pub fn find_ffmpeg() -> Option<PathBuf> {
    if Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return Some(PathBuf::from("ffmpeg"));
    }
    for candidate in ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg", "/usr/bin/ffmpeg"] {
        let p = Path::new(candidate);
        if p.exists() {
            return Some(p.to_path_buf());
        }
    }
    None
}

pub fn ffmpeg_available() -> bool {
    find_ffmpeg().is_some()
}

/// Render a project (or active time selection) offline to interleaved stereo `f32` PCM.
pub fn render_offline(
    project: &Project,
    assets: &AssetStore,
    selection: Option<TimeSelection>,
    opts: &ExportOptions,
) -> Vec<f32> {
    let mut render_proj = project.clone();
    render_proj.loop_enabled = false;

    let (start_secs, end_secs) = match opts.range {
        ExportRange::Selection if selection.is_some_and(|s| s.is_active()) => {
            selection.unwrap().normalized()
        }
        _ => (0.0, render_proj.duration_secs().max(0.5)),
    };

    let dur = (end_secs - start_secs).max(0.1);
    let tail_secs = if opts.range == ExportRange::WholeProject {
        0.5
    } else {
        0.0
    };
    let sr = opts.sample_rate.clamp(8_000, 192_000);
    let total_frames = ((dur + tail_secs) * sr as f64).round() as usize;

    let mut renderer = TimelineRenderer::new(sr, render_proj, assets.clone());
    renderer.seek_secs(start_secs);
    renderer.set_playing(true);

    let mut out = vec![0.0f32; total_frames * 2];
    let block_frames = 512usize;
    let mut done = 0usize;
    while done < total_frames {
        let take = (total_frames - done).min(block_frames);
        renderer.render_block(&mut out[done * 2..(done + take) * 2]);
        done += take;
    }

    if let Some(target_db) = opts.normalize_db {
        op_normalize_peak(&mut out, target_db);
    }
    out
}

pub fn export_audio(
    project: &Project,
    assets: &AssetStore,
    selection: Option<TimeSelection>,
    path: &Path,
    opts: &ExportOptions,
) -> Result<(), String> {
    let pcm = render_offline(project, assets, selection, opts);
    match opts.format {
        ExportFormat::Wav16 => write_wav_file(path, &pcm, opts.sample_rate, WavBitDepth::Bits16, opts.mono),
        ExportFormat::Wav24 => write_wav_file(path, &pcm, opts.sample_rate, WavBitDepth::Bits24, opts.mono),
        ExportFormat::Wav32f => write_wav_file(path, &pcm, opts.sample_rate, WavBitDepth::Float32, opts.mono),
        ExportFormat::Flac | ExportFormat::Ogg | ExportFormat::Mp3 => {
            let Some(ffmpeg) = find_ffmpeg() else {
                return Err(format!(
                    "{} export needs FFmpeg installed. You can export as WAV right away.",
                    opts.format.label()
                ));
            };
            let tmp_wav = std::env::temp_dir().join(format!(
                "thrum-export-{}-{}.wav",
                std::process::id(),
                opts.format.ext()
            ));
            write_wav_file(&tmp_wav, &pcm, opts.sample_rate, WavBitDepth::Bits24, opts.mono)?;

            let mut cmd = Command::new(ffmpeg);
            cmd.args(["-y", "-loglevel", "error", "-i"]).arg(&tmp_wav);
            if !opts.title.trim().is_empty() {
                cmd.args(["-metadata", &format!("title={}", opts.title.trim())]);
            }
            if !opts.artist.trim().is_empty() {
                cmd.args(["-metadata", &format!("artist={}", opts.artist.trim())]);
            }
            if !opts.album.trim().is_empty() {
                cmd.args(["-metadata", &format!("album={}", opts.album.trim())]);
            }
            match opts.format {
                ExportFormat::Flac => {
                    cmd.args(["-c:a", "flac"]);
                }
                ExportFormat::Ogg => {
                    cmd.args(["-c:a", "libvorbis", "-q:a", "6"]);
                }
                ExportFormat::Mp3 => {
                    cmd.args(["-c:a", "libmp3lame", "-b:a", "192k"]);
                }
                _ => {}
            }
            cmd.arg(path);
            let status = cmd.status();
            let _ = std::fs::remove_file(&tmp_wav);
            match status {
                Ok(s) if s.success() => Ok(()),
                Ok(_) => Err(format!("FFmpeg could not convert the audio to {}.", opts.format.label())),
                Err(e) => Err(format!("Could not run FFmpeg: {e}")),
            }
        }
    }
}
