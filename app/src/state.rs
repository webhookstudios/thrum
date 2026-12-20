//! Application state, action queue, undo/redo coordination, recording, and file I/O.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use sedge_kit as kit;
use thrum_audio::dsp::{
    auto_calibrate_voice_preset, capture_noise_profile, estimate_noise_profile_auto,
    process_buffer_with_track_fx, reduce_noise_offline,
};
use thrum_audio::engine::{AudioEngine, EngineSnapshot};
use thrum_audio::export::{ExportOptions, export_audio};
use thrum_core::edit::{
    AutoDuckOptions, NoiseKind, SilenceTrimOptions, ToneWaveform, auto_duck_track,
    delete_selection, extract_selection_asset, generate_click_track, generate_noise,
    generate_silence, generate_tone, op_fade_in, op_fade_out, op_gain_db, op_noise_gate,
    op_normalize_loudness, op_normalize_peak, op_remove_dc_offset, op_reverse, speed_change_stereo,
    split_at, split_at_zero_crossing, split_selection, split_selection_zero_crossing,
    transform_clip_region, trim_silences_on_track, trim_to_selection,
};
use thrum_core::history::History;
use thrum_core::io_audio::decode_audio_file;
use thrum_core::model::{
    AssetStore, AudioAsset, Clip, EasyVoicePreset, FadeCurve, Marker, Project, TimeSelection,
    Track, TrackEffects,
};
use thrum_core::project::{load_thrum, save_thrum};
use thrum_core::settings::{Paths, Settings};

pub const MIN_ZOOM_PPS: f32 = 0.1;
pub const MAX_ZOOM_PPS: f32 = 1200.0;
use thrum_core::templates;

use crate::legal::{Dialog, LegalTab};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Home,
    Editor,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    Select,
    Razor,
    Marker,
    Hand,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InspectorTab {
    Effects,
    Clip,
    Spectrum,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Waveform,
    Spectrogram,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EffectSection {
    Voice,
    Noise,
    Eq,
    Space,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GenerateKind {
    Tone,
    Noise,
    Silence,
    Click,
}

pub struct Toast {
    pub text: String,
    pub until: Instant,
    pub folder: Option<PathBuf>,
}

pub struct ImportResult {
    pub path: PathBuf,
    pub target_track_id: Option<u64>,
    pub at_secs: Option<f64>,
    pub result: Result<AudioAsset, String>,
}

pub enum Action {
    GoHome,
    NewTemplate(&'static str),
    NewAndRecord,
    OpenDialog,
    ImportAudioDialog,
    OpenPath(PathBuf),
    Save,
    SaveAs,
    OpenExport,
    RunExport,
    Undo,
    Redo,
    TogglePlay,
    Stop,
    Rewind,
    ToggleRecord,
    StopRecord,
    ToggleLoop,
    Seek(f64),
    AddTrack,
    DeleteTrack(u64),
    MoveTrack(u64, i32),
    SplitAtPlayhead,
    SplitAt(Option<u64>, f64),
    SplitSelection,
    SelectAll,
    NudgePlayhead(f64),
    CutSelection,
    CopySelection,
    PasteAtPlayhead,
    DeleteSelected(bool),
    TrimToSelection,
    SilenceSelection,
    DuplicateSelectedClip,
    SetGroupMuted(bool),
    UngroupClips,
    AddMarkerAtPlayhead,
    AddMarkerAt(f64),
    DeleteMarker(u64),
    JumpToMarker(f64),
    JumpPrevMarker,
    JumpNextMarker,
    MoveMarker(u64, f64),
    ClearMarkers,
    CaptureNoiseProfile,
    AutoCleanNoise,
    ApplyVoicePresetEasy(EasyVoicePreset),
    ToggleAutoVoiceEdit,
    BakeNoiseReduction,
    BakeTrackEffects,
    ApplyNormalizePeak(f32),
    ApplyNormalizeLoudness(f32),
    ApplyGainDb(f32),
    ApplyFadeIn,
    ApplyFadeOut,
    ApplyReverse,
    ApplyNoiseGate,
    ApplyRemoveDc,
    ApplySpeedChange(f32),
    TrimDeadAir,
    AutoDuckTrack,
    ClearClipAutomation(u64),
    GenerateAudio(GenerateKind),
    ZoomIn,
    ZoomOut,
    ZoomFit,
    SwitchOutputDevice(Option<String>),
    SwitchInputDevice(Option<String>),
    Quit,
}

pub struct Studio {
    pub screen: Screen,
    pub project: Project,
    pub assets: AssetStore,
    pub history: History,
    pub engine: AudioEngine,
    pub snap: EngineSnapshot,
    pub settings: Settings,
    pub paths: Paths,
    pub look: (String, String, String, bool),
    pub icon: Option<egui::TextureHandle>,

    pub project_path: Option<PathBuf>,
    pub dirty: bool,
    pub tool: ToolKind,
    pub inspector_tab: InspectorTab,
    pub view_mode: ViewMode,
    pub open_fx: EffectSection,
    pub show_inspector: bool,
    pub renaming_title: bool,
    pub renaming_track_id: Option<u64>,
    pub editing_marker_id: Option<u64>,
    pub focus_marker_input: bool,
    pub mic_menu_open: bool,
    pub mic_menu_close_at: Option<Instant>,
    pub rec_stop_menu_open: bool,
    pub rec_stop_menu_close_at: Option<Instant>,
    pub cached_input_devices: Vec<String>,
    pub waveform_zoom: f32,

    pub selected_track_id: Option<u64>,
    pub selected_clip_id: Option<u64>,
    pub selected_clip_ids: BTreeSet<u64>,
    pub selection: Option<TimeSelection>,
    pub clipboard: Option<AudioAsset>,

    pub zoom_pps: f32,
    pub scroll_secs: f64,
    pub timeline_width_px: f32,

    pub rec_track_id: Option<u64>,
    pub rec_start_secs: f64,
    pub sync_pending: bool,

    pub peak_hold_bands: [f32; 64],
    pub spectrogram_cache: BTreeMap<(u64, usize), Vec<f32>>,

    pub amplify_db: f32,
    pub speed_factor: f32,
    pub show_automation: bool,
    pub silence_opts: SilenceTrimOptions,
    pub duck_opts: AutoDuckOptions,
    pub gen_freq: f32,
    pub gen_wave: ToneWaveform,
    pub gen_dur: f64,
    pub gen_bpm: f32,

    pub export_open: bool,
    pub export_opts: ExportOptions,
    pub dialog: Option<Dialog>,
    pub legal_tab: LegalTab,
    pub toast: Option<Toast>,
    pub actions: Vec<Action>,
    pub import_tx: Sender<ImportResult>,
    pub import_rx: Receiver<ImportResult>,
    pub importing_count: usize,
    pub ctx: egui::Context,
    /// Keeps Thrum in the shared Sedge look (webhookstudios/theme.json).
    pub follower: kit::shared::Follower,
}

impl Studio {
    pub fn new(ctx: &egui::Context, initial_file: Option<PathBuf>) -> Self {
        kit::install_fonts(ctx);
        let paths = Paths::get();
        let existed = paths.config.exists();
        let mut settings = Settings::load(&paths.config);
        let follower = kit::shared::Follower::new(
            "io.github.webhookstudios.Thrum",
            "Thrum",
            &mut settings.theme,
            &mut settings.scheme,
            &mut settings.accent,
            existed,
        );
        let system_dark = ctx
            .system_theme()
            .map(|t| t == egui::Theme::Dark)
            .unwrap_or(false);
        let look = (
            settings.theme.clone(),
            settings.scheme.clone(),
            settings.accent.clone(),
            system_dark,
        );
        let p = kit::Palette::resolve(&look.0, &look.1, &look.2, look.3);
        kit::apply(ctx, &p);

        let icon = image::load_from_memory(include_bytes!("../assets/thrum-256.png"))
            .ok()
            .map(|img| {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let ci = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                ctx.load_texture("thrum-icon", ci, egui::TextureOptions::LINEAR)
            });

        let (project, assets) = templates::build_template("empty");
        let engine = AudioEngine::new(
            project.clone(),
            assets.clone(),
            settings.output_device.as_deref(),
            settings.input_device.as_deref(),
        );
        let selected_track_id = project.tracks.first().map(|t| t.id);

        let (import_tx, import_rx) = mpsc::channel();

        let mut studio = Self {
            screen: Screen::Home,
            project,
            assets,
            history: History::default(),
            engine,
            snap: EngineSnapshot::default(),
            settings,
            paths,
            look,
            icon,
            project_path: None,
            dirty: false,
            tool: ToolKind::Select,
            inspector_tab: InspectorTab::Effects,
            view_mode: ViewMode::Waveform,
            open_fx: EffectSection::Voice,
            show_inspector: true,
            renaming_title: false,
            renaming_track_id: None,
            editing_marker_id: None,
            focus_marker_input: false,
            mic_menu_open: false,
            mic_menu_close_at: None,
            rec_stop_menu_open: false,
            rec_stop_menu_close_at: None,
            cached_input_devices: Vec::new(),
            waveform_zoom: 1.0,
            selected_track_id,
            selected_clip_id: None,
            selected_clip_ids: BTreeSet::new(),
            selection: None,
            clipboard: None,
            zoom_pps: 96.0,
            scroll_secs: 0.0,
            timeline_width_px: 800.0,
            rec_track_id: None,
            rec_start_secs: 0.0,
            sync_pending: false,
            peak_hold_bands: [-96.0; 64],
            spectrogram_cache: BTreeMap::new(),
            amplify_db: 3.0,
            speed_factor: 1.15,
            show_automation: true,
            silence_opts: SilenceTrimOptions::default(),
            duck_opts: AutoDuckOptions::default(),
            gen_freq: 440.0,
            gen_wave: ToneWaveform::Sine,
            gen_dur: 2.0,
            gen_bpm: 120.0,
            export_open: false,
            export_opts: ExportOptions::default(),
            dialog: None,
            legal_tab: LegalTab::default(),
            toast: None,
            actions: Vec::new(),
            import_tx,
            import_rx,
            importing_count: 0,
            ctx: ctx.clone(),
            follower,
        };

        if let Some(path) = initial_file {
            studio.open_path(path);
        }
        studio
    }

    pub fn toast(&mut self, msg: impl Into<String>, folder: Option<PathBuf>) {
        self.toast = Some(Toast {
            text: msg.into(),
            until: Instant::now() + Duration::from_secs(4),
            folder,
        });
    }

    pub fn selected_track(&self) -> Option<&Track> {
        self.selected_track_id
            .and_then(|id| self.project.track(id))
            .or_else(|| self.project.tracks.first())
    }

    pub fn selected_track_mut(&mut self) -> Option<&mut Track> {
        let id = self
            .selected_track_id
            .or_else(|| self.project.tracks.first().map(|t| t.id))?;
        self.project.track_mut(id)
    }

    pub fn selected_clip(&self) -> Option<&Clip> {
        self.selected_clip_id
            .and_then(|id| self.project.clip(id).map(|(_, c)| c))
    }

    pub fn push_history(&mut self, label: impl Into<String>) {
        self.history.push(label, &self.project, &self.assets);
        self.dirty = true;
        self.sync_pending = true;
    }

    pub fn mark_audio_dirty(&mut self) {
        self.dirty = true;
        self.sync_pending = true;
    }

    pub fn load_session(&mut self, project: Project, assets: AssetStore, path: Option<PathBuf>) {
        self.engine.stop();
        self.project = project;
        self.assets = assets;
        self.history.clear();
        self.project_path = path;
        self.dirty = false;
        self.selected_track_id = self.project.tracks.first().map(|t| t.id);
        self.selected_clip_id = self
            .project
            .tracks
            .first()
            .and_then(|t| t.clips.first().map(|c| c.id));
        self.selected_clip_ids.clear();
        if let Some(cid) = self.selected_clip_id {
            self.selected_clip_ids.insert(cid);
        }
        self.selection = None;
        self.scroll_secs = 0.0;
        self.spectrogram_cache.clear();
        self.export_opts.sample_rate = self.project.sample_rate;
        self.export_opts.title = self.project.title.clone();
        self.screen = Screen::Editor;
        self.engine.sync_project(&self.project, &self.assets);
        self.zoom_fit();
    }

    pub fn zoom_fit(&mut self) {
        let dur = self.project.duration_secs().max(8.0);
        let avail = (self.timeline_width_px - 40.0).max(240.0);
        self.zoom_pps = (avail / dur as f32).clamp(MIN_ZOOM_PPS, 900.0);
        self.scroll_secs = 0.0;
    }

    pub fn jump_to_time(&mut self, secs: f64) {
        let t = secs.max(0.0);
        self.engine.seek_secs(t);
        let visible_dur = (self.timeline_width_px.max(240.0) / self.zoom_pps) as f64;
        if t < self.scroll_secs || t > self.scroll_secs + visible_dur * 0.92 {
            self.scroll_secs = (t - visible_dur * 0.25).max(0.0);
        }
    }

    pub fn open_path(&mut self, path: PathBuf) {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if ext == "thrum" {
            match load_thrum(&path) {
                Ok((proj, assets)) => {
                    self.settings.record_recent(path.clone());
                    self.settings.save(&self.paths.config);
                    self.load_session(proj, assets, Some(path));
                    self.toast("Project opened", None);
                }
                Err(e) => self.toast(e, None),
            }
        } else {
            self.import_audio_file(path, self.selected_track_id, None);
        }
    }

    pub fn import_audio_file(
        &mut self,
        path: PathBuf,
        target_track_id: Option<u64>,
        at_secs: Option<f64>,
    ) {
        let label = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("audio")
            .to_string();
        self.toast(format!("Importing {label}…"), None);
        self.importing_count += 1;
        let tx = self.import_tx.clone();
        let ctx = self.ctx.clone();
        let target_sr = self.project.sample_rate;
        let spawned = std::thread::Builder::new()
            .name("thrum-import".into())
            .spawn(move || {
                let res = decode_audio_file(0, &path).map(|a| a.resampled(target_sr));
                let _ = tx.send(ImportResult {
                    path,
                    target_track_id,
                    at_secs,
                    result: res,
                });
                ctx.request_repaint();
            });
        if let Err(e) = spawned {
            self.importing_count = self.importing_count.saturating_sub(1);
            self.toast(format!("Could not start import: {e}"), None);
        }
    }

    fn finish_import(&mut self, item: ImportResult) {
        self.importing_count = self.importing_count.saturating_sub(1);
        match item.result {
            Ok(mut asset) => {
                if self.screen == Screen::Home {
                    let mut proj = Project::new(asset.name.clone(), self.project.sample_rate);
                    let tid = proj.add_track("Audio 1");
                    let cid = proj.alloc_id();
                    let asset_id = proj.alloc_id();
                    asset.id = asset_id;
                    let dur = asset.duration_secs();
                    let cname = asset.name.clone();
                    let mut assets = AssetStore::default();
                    assets.insert(asset);
                    proj.track_mut(tid).unwrap().clips.push(Clip {
                        id: cid,
                        name: cname,
                        asset_id,
                        start_secs: 0.0,
                        source_offset_secs: 0.0,
                        duration_secs: dur,
                        ..Default::default()
                    });
                    self.settings.record_recent(item.path);
                    self.settings.save(&self.paths.config);
                    self.load_session(proj, assets, None);
                    self.toast("Audio opened", None);
                    return;
                }

                self.push_history(format!("Import {}", asset.name));
                let tid = item
                    .target_track_id
                    .or(self.selected_track_id)
                    .unwrap_or_else(|| self.project.add_track("Audio"));
                let start = item.at_secs.unwrap_or_else(|| {
                    self.project
                        .track(tid)
                        .map(|t| {
                            t.clips
                                .iter()
                                .map(|c| c.end_secs())
                                .fold(0.0f64, f64::max)
                        })
                        .unwrap_or(0.0)
                });
                let dur = asset.duration_secs();
                let cname = asset.name.clone();
                let asset_id = self.project.alloc_id();
                asset.id = asset_id;
                self.assets.insert(asset);
                let cid = self.project.alloc_id();
                if let Some(track) = self.project.track_mut(tid) {
                    track.clips.push(Clip {
                        id: cid,
                        name: cname,
                        asset_id,
                        start_secs: start,
                        source_offset_secs: 0.0,
                        duration_secs: dur,
                        ..Default::default()
                    });
                }
                self.selected_track_id = Some(tid);
                self.selected_clip_id = Some(cid);
                self.settings.record_recent(item.path);
                self.settings.save(&self.paths.config);
                self.engine.sync_project(&self.project, &self.assets);
                self.toast("Audio imported", None);
            }
            Err(e) => self.toast(e, None),
        }
    }

    pub fn tick(&mut self, ctx: &egui::Context) {
        while let Ok(item) = self.import_rx.try_recv() {
            self.finish_import(item);
        }
        if self.sync_pending {
            self.engine.sync_project(&self.project, &self.assets);
            self.sync_pending = false;
        }
        self.snap = self.engine.snapshot();
        for (i, &b) in self.snap.spectrum_bands.iter().enumerate() {
            if b > self.peak_hold_bands[i] {
                self.peak_hold_bands[i] = b;
            } else {
                self.peak_hold_bands[i] = (self.peak_hold_bands[i] - 0.35).max(-96.0);
            }
        }
        if self.snap.playing || self.snap.recording {
            ctx.request_repaint();
        }
    }

    pub fn process_actions(&mut self, ctx: &egui::Context) {
        let acts = std::mem::take(&mut self.actions);
        for act in acts {
            match act {
                Action::GoHome => {
                    if self.snap.recording {
                        self.finish_recording();
                    }
                    self.engine.pause();
                    self.screen = Screen::Home;
                }
                Action::NewTemplate(id) => {
                    let (proj, assets) = templates::build_template(id);
                    self.load_session(proj, assets, None);
                }
                Action::NewAndRecord => {
                    let (proj, assets) = templates::build_template("empty");
                    self.load_session(proj, assets, None);
                    self.actions.push(Action::ToggleRecord);
                }
                Action::OpenDialog => {
                    if let Some(p) = rfd::FileDialog::new()
                        .set_title("Open project or audio file")
                        .add_filter(
                            "Thrum & Audio",
                            &["thrum", "wav", "mp3", "flac", "ogg", "m4a", "aac"],
                        )
                        .pick_file()
                    {
                        self.open_path(p);
                    }
                }
                Action::ImportAudioDialog => {
                    if let Some(p) = rfd::FileDialog::new()
                        .set_title("Import audio file")
                        .add_filter("Audio", &["wav", "mp3", "flac", "ogg", "m4a", "aac"])
                        .pick_file()
                    {
                        self.import_audio_file(p, self.selected_track_id, Some(self.snap.playhead_secs));
                    }
                }
                Action::OpenPath(p) => self.open_path(p),
                Action::Save => self.save(false),
                Action::SaveAs => self.save(true),
                Action::OpenExport => {
                    self.export_opts.title = self.project.title.clone();
                    self.export_opts.sample_rate = self.project.sample_rate;
                    self.export_open = true;
                }
                Action::RunExport => {
                    let ext = self.export_opts.format.ext();
                    let default_name = format!(
                        "{}.{}",
                        self.project.title.trim().replace('/', "-"),
                        ext
                    );
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title("Export audio")
                        .set_file_name(&default_name)
                        .add_filter(self.export_opts.format.label(), &[ext])
                        .save_file()
                    {
                        match export_audio(
                            &self.project,
                            &self.assets,
                            self.selection,
                            &path,
                            &self.export_opts,
                        ) {
                            Ok(()) => {
                                self.export_open = false;
                                let dir = path.parent().map(|d| d.to_path_buf());
                                self.toast("Audio exported", dir);
                            }
                            Err(e) => self.toast(e, None),
                        }
                    }
                }
                Action::Undo => {
                    if let Some((label, proj, assets)) = self.history.undo(&self.project, &self.assets) {
                        self.project = proj;
                        self.assets = assets;
                        self.prune_selected_clips();
                        self.spectrogram_cache.clear();
                        self.dirty = true;
                        self.engine.sync_project(&self.project, &self.assets);
                        self.toast(format!("Undid {label}"), None);
                    }
                }
                Action::Redo => {
                    if let Some((label, proj, assets)) = self.history.redo(&self.project, &self.assets) {
                        self.project = proj;
                        self.assets = assets;
                        self.prune_selected_clips();
                        self.spectrogram_cache.clear();
                        self.dirty = true;
                        self.engine.sync_project(&self.project, &self.assets);
                        self.toast(format!("Redid {label}"), None);
                    }
                }
                Action::TogglePlay => {
                    if self.snap.recording && !self.snap.recording_paused {
                        continue;
                    }
                    if self.snap.playing {
                        self.engine.pause();
                    } else if self.snap.recording && self.snap.recording_paused {
                        self.sync_paused_recording_preview();
                        let rec_end = self.rec_start_secs + self.snap.live_rec_duration;
                        if self.snap.playhead_secs >= rec_end - 0.05
                            || self.snap.playhead_secs < self.rec_start_secs
                        {
                            self.engine.seek_secs(self.rec_start_secs);
                        }
                        self.engine.play();
                    } else {
                        self.engine.sync_project(&self.project, &self.assets);
                        self.engine.play();
                    }
                }
                Action::Stop => {
                    if self.snap.recording {
                        self.finish_recording();
                    }
                    self.engine.stop();
                }
                Action::Rewind => {
                    self.engine.seek_secs(0.0);
                }
                Action::ToggleRecord => {
                    if !self.snap.recording {
                        if !self.engine.has_input() {
                            self.toast("No microphone input device is available.", None);
                            continue;
                        }
                        self.mic_menu_open = false;
                        self.mic_menu_close_at = None;
                        let tid = self
                            .project
                            .tracks
                            .iter()
                            .find(|t| t.armed)
                            .map(|t| t.id)
                            .or(self.selected_track_id)
                            .unwrap_or_else(|| self.project.add_track("Recording"));
                        self.selected_track_id = Some(tid);
                        self.rec_track_id = Some(tid);
                        self.rec_start_secs = self.snap.playhead_secs;
                        if self.engine.start_recording_mic() {
                            if self.settings.overdub_monitor {
                                self.engine.sync_project(&self.project, &self.assets);
                                self.engine.play();
                            }
                        } else {
                            self.toast("Could not start microphone recording.", None);
                        }
                    } else if !self.snap.recording_paused {
                        self.engine.pause_recording_mic();
                        if self.snap.playing {
                            self.engine.pause();
                        }
                        self.sync_paused_recording_preview();
                        self.toast(
                            "Recording paused — click Play to listen back, red button to resume, or hover to stop",
                            None,
                        );
                    } else {
                        self.engine.pause();
                        self.engine.sync_project(&self.project, &self.assets);
                        self.engine
                            .seek_secs(self.rec_start_secs + self.snap.live_rec_duration);
                        self.engine.resume_recording_mic();
                        if self.settings.overdub_monitor {
                            self.engine.play();
                        }
                        self.toast("Recording resumed", None);
                    }
                }
                Action::StopRecord => {
                    self.rec_stop_menu_open = false;
                    self.rec_stop_menu_close_at = None;
                    if self.snap.recording {
                        self.finish_recording();
                    }
                }
                Action::ToggleLoop => {
                    self.project.loop_enabled = !self.project.loop_enabled;
                    self.mark_audio_dirty();
                }
                Action::Seek(secs) => {
                    self.engine.seek_secs(secs.max(0.0));
                }
                Action::AddTrack => {
                    self.push_history("Add track");
                    let n = self.project.tracks.len() + 1;
                    let tid = self.project.add_track(format!("Track {n}"));
                    self.selected_track_id = Some(tid);
                    self.engine.sync_project(&self.project, &self.assets);
                }
                Action::DeleteTrack(tid) => {
                    if self.project.tracks.len() <= 1 {
                        self.toast("Keep at least one track in the studio.", None);
                        continue;
                    }
                    self.push_history("Delete track");
                    self.project.tracks.retain(|t| t.id != tid);
                    if self.selected_track_id == Some(tid) {
                        self.selected_track_id = self.project.tracks.first().map(|t| t.id);
                    }
                    self.engine.sync_project(&self.project, &self.assets);
                }
                Action::MoveTrack(tid, delta) => {
                    if let Some(pos) = self.project.tracks.iter().position(|t| t.id == tid) {
                        let next = (pos as i32 + delta).clamp(0, self.project.tracks.len() as i32 - 1) as usize;
                        if next != pos {
                            self.push_history("Reorder track");
                            self.project.tracks.swap(pos, next);
                            self.engine.sync_project(&self.project, &self.assets);
                        }
                    }
                }
                Action::SplitAtPlayhead => {
                    let t = self.snap.playhead_secs;
                    self.push_history("Split clip");
                    let zc = self.project.zero_crossing_splits;
                    let ok = if zc {
                        split_at_zero_crossing(&mut self.project, &self.assets, self.selected_track_id, t)
                            || split_at_zero_crossing(&mut self.project, &self.assets, None, t)
                    } else {
                        split_at(&mut self.project, self.selected_track_id, t)
                            || split_at(&mut self.project, None, t)
                    };
                    if ok {
                        self.engine.sync_project(&self.project, &self.assets);
                        self.toast(
                            if zc { "Split clip cleanly at zero crossing" } else { "Split clip at playhead" },
                            None,
                        );
                    } else {
                        let _ = self.history.undo(&self.project, &self.assets);
                        self.toast("Place the playhead inside a clip to split.", None);
                    }
                }
                Action::SplitAt(tid, at_secs) => {
                    self.push_history("Split clip");
                    let ok = if self.project.zero_crossing_splits {
                        split_at_zero_crossing(&mut self.project, &self.assets, tid, at_secs)
                    } else {
                        split_at(&mut self.project, tid, at_secs)
                    };
                    if ok {
                        self.engine.sync_project(&self.project, &self.assets);
                        self.toast(format!("Split clip at {at_secs:.2}s"), None);
                    } else {
                        let _ = self.history.undo(&self.project, &self.assets);
                        self.toast("Click inside a clip to split.", None);
                    }
                }
                Action::SplitSelection => {
                    if let Some(sel) = self.selection.filter(|s| s.is_active()) {
                        let target = TimeSelection {
                            track_id: sel.track_id.or(self.selected_track_id),
                            ..sel
                        };
                        self.push_history("Split selection");
                        let ok = if self.project.zero_crossing_splits {
                            split_selection_zero_crossing(&mut self.project, &self.assets, target)
                        } else {
                            split_selection(&mut self.project, target)
                        };
                        if ok {
                            self.engine.sync_project(&self.project, &self.assets);
                            self.toast("Split selection into separate clip", None);
                        } else {
                            let _ = self.history.undo(&self.project, &self.assets);
                            self.toast("Select across a clip to split.", None);
                        }
                    }
                }
                Action::SelectAll => {
                    let tid = self.selected_track_id;
                    let end = self
                        .selected_track()
                        .and_then(|t| {
                            t.clips
                                .iter()
                                .map(|c| c.end_secs())
                                .fold(None::<f64>, |a, b| Some(a.map_or(b, |x| x.max(b))))
                        })
                        .unwrap_or_else(|| self.project.duration_secs())
                        .max(0.0);
                    if end > 0.02 {
                        self.selection = Some(TimeSelection {
                            start_secs: 0.0,
                            end_secs: end,
                            track_id: tid,
                        });
                        if let Some(cid) = self.selected_track().and_then(|t| t.clips.first()).map(|c| c.id) {
                            self.selected_clip_id = Some(cid);
                        }
                    }
                }
                Action::NudgePlayhead(delta) => {
                    let next = (self.snap.playhead_secs + delta).max(0.0);
                    self.engine.seek_secs(next);
                }
                Action::CopySelection => {
                    if let Some(sel) = self.selection.filter(|s| s.is_active()) {
                        let target = TimeSelection {
                            track_id: sel.track_id.or(self.selected_track_id),
                            ..sel
                        };
                        let id = self.project.alloc_id();
                        if let Some(asset) = extract_selection_asset(&self.project, &self.assets, target, id, "Copied") {
                            self.clipboard = Some(asset);
                            self.toast("Selection copied", None);
                        }
                    } else if let Some(clip) = self.selected_clip().cloned()
                        && let Some(asset) = self.assets.get(clip.asset_id).cloned()
                    {
                        self.clipboard = Some(asset);
                        self.toast("Clip copied", None);
                    }
                }
                Action::CutSelection => {
                    if let Some(sel) = self.selection.filter(|s| s.is_active()) {
                        let target = TimeSelection {
                            track_id: sel.track_id.or(self.selected_track_id),
                            ..sel
                        };
                        let id = self.project.alloc_id();
                        if let Some(asset) = extract_selection_asset(&self.project, &self.assets, target, id, "Cut") {
                            self.clipboard = Some(asset);
                            self.push_history("Cut selection");
                            delete_selection(&mut self.project, target, false);
                            self.engine.sync_project(&self.project, &self.assets);
                        }
                    }
                }
                Action::PasteAtPlayhead => {
                    if let Some(clip_asset) = self.clipboard.clone() {
                        self.push_history("Paste");
                        let asset_id = self.project.alloc_id();
                        let asset = clip_asset.with_samples(asset_id, clip_asset.name.clone(), (*clip_asset.samples).clone());
                        let dur = asset.duration_secs();
                        let name = asset.name.clone();
                        self.assets.insert(asset);
                        let tid = self
                            .selected_track_id
                            .unwrap_or_else(|| self.project.add_track("Audio"));
                        let cid = self.project.alloc_id();
                        if let Some(t) = self.project.track_mut(tid) {
                            t.clips.push(Clip {
                                id: cid,
                                name,
                                asset_id,
                                start_secs: self.snap.playhead_secs,
                                source_offset_secs: 0.0,
                                duration_secs: dur,
                                ..Default::default()
                            });
                        }
                        self.selected_clip_id = Some(cid);
                        self.engine.sync_project(&self.project, &self.assets);
                    }
                }
                Action::DeleteSelected(ripple) => {
                    if let Some(sel) = self.selection.filter(|s| s.is_active()) {
                        let target = TimeSelection {
                            track_id: sel.track_id.or(self.selected_track_id),
                            ..sel
                        };
                        self.push_history(if ripple { "Ripple delete" } else { "Delete range" });
                        delete_selection(&mut self.project, target, ripple);
                        self.selection = None;
                        self.prune_selected_clips();
                        self.engine.sync_project(&self.project, &self.assets);
                    } else {
                        let group = self.selected_group_ids();
                        if !group.is_empty() {
                            self.push_history(if group.len() > 1 {
                                "Delete clip group"
                            } else {
                                "Delete clip"
                            });
                            for t in &mut self.project.tracks {
                                t.clips.retain(|c| !group.contains(&c.id));
                            }
                            let count = group.len();
                            self.clear_clip_selection();
                            self.engine.sync_project(&self.project, &self.assets);
                            if count > 1 {
                                self.toast(format!("Deleted {count} clips"), None);
                            }
                        }
                    }
                }
                Action::TrimToSelection => {
                    if let Some(sel) = self.selection.filter(|s| s.is_active()) {
                        let target = TimeSelection {
                            track_id: sel.track_id.or(self.selected_track_id),
                            ..sel
                        };
                        self.push_history("Trim to selection");
                        trim_to_selection(&mut self.project, target);
                        self.engine.sync_project(&self.project, &self.assets);
                    }
                }
                Action::SilenceSelection => {
                    self.apply_clip_op("Silence", "Silence", |s, _| thrum_core::edit::op_silence(s));
                }
                Action::DuplicateSelectedClip => {
                    let group = self.selected_group_ids();
                    if group.len() > 1 {
                        let mut copies: Vec<(u64, Clip)> = Vec::new();
                        let mut min_s = f64::MAX;
                        let mut max_e = 0.0f64;
                        for cid in &group {
                            if let Some((t, c)) = self.project.clip(*cid) {
                                min_s = min_s.min(c.start_secs);
                                max_e = max_e.max(c.end_secs());
                                copies.push((t.id, c.clone()));
                            }
                        }
                        if !copies.is_empty() {
                            let shift = (max_e - min_s).max(0.1) + 0.1;
                            self.push_history("Duplicate clip group");
                            let mut new_ids = BTreeSet::new();
                            let mut last_new = None;
                            for (tid, mut copy) in copies {
                                copy.id = self.project.alloc_id();
                                copy.start_secs += shift;
                                copy.name = format!("{} copy", copy.name);
                                new_ids.insert(copy.id);
                                last_new = Some(copy.id);
                                if let Some(t) = self.project.track_mut(tid) {
                                    t.clips.push(copy);
                                }
                            }
                            self.selected_clip_ids = new_ids;
                            self.selected_clip_id = last_new;
                            let n = self.selected_clip_ids.len();
                            self.engine.sync_project(&self.project, &self.assets);
                            self.toast(format!("Duplicated {n} clips"), None);
                        }
                    } else if let Some((_, clip)) = self.selected_clip_id.and_then(|id| self.project.clip(id)) {
                        let mut copy = clip.clone();
                        let tid = self
                            .project
                            .tracks
                            .iter()
                            .find(|t| t.clips.iter().any(|c| c.id == copy.id))
                            .map(|t| t.id);
                        if let Some(tid) = tid {
                            self.push_history("Duplicate clip");
                            copy.id = self.project.alloc_id();
                            copy.start_secs = copy.end_secs() + 0.1;
                            copy.name = format!("{} copy", copy.name);
                            let cid = copy.id;
                            self.project.track_mut(tid).unwrap().clips.push(copy);
                            self.select_single_clip(cid);
                            self.engine.sync_project(&self.project, &self.assets);
                        }
                    }
                }
                Action::SetGroupMuted(muted) => {
                    let group = self.selected_group_ids();
                    if !group.is_empty() {
                        self.push_history(if muted { "Mute clips" } else { "Unmute clips" });
                        for cid in &group {
                            if let Some(c) = self.project.clip_mut(*cid) {
                                c.muted = muted;
                            }
                        }
                        self.engine.sync_project(&self.project, &self.assets);
                    }
                }
                Action::UngroupClips => {
                    self.clear_clip_selection();
                }
                Action::AddMarkerAtPlayhead => {
                    self.add_marker_at(self.snap.playhead_secs);
                }
                Action::AddMarkerAt(secs) => {
                    self.add_marker_at(secs.max(0.0));
                }
                Action::DeleteMarker(mid) => {
                    self.push_history("Delete marker");
                    self.project.markers.retain(|m| m.id != mid);
                    if self.editing_marker_id == Some(mid) {
                        self.editing_marker_id = None;
                        self.focus_marker_input = false;
                    }
                    self.dirty = true;
                }
                Action::JumpToMarker(t) => {
                    self.jump_to_time(t);
                }
                Action::JumpPrevMarker => {
                    let cur = self.snap.playhead_secs;
                    let target = self
                        .project
                        .markers
                        .iter()
                        .rev()
                        .find(|m| m.time_secs < cur - 0.05)
                        .or_else(|| self.project.markers.last())
                        .map(|m| m.time_secs);
                    if let Some(t) = target {
                        self.jump_to_time(t);
                    }
                }
                Action::JumpNextMarker => {
                    let cur = self.snap.playhead_secs;
                    let target = self
                        .project
                        .markers
                        .iter()
                        .find(|m| m.time_secs > cur + 0.05)
                        .or_else(|| self.project.markers.first())
                        .map(|m| m.time_secs);
                    if let Some(t) = target {
                        self.jump_to_time(t);
                    }
                }
                Action::MoveMarker(mid, new_t) => {
                    if let Some(m) = self.project.markers.iter().find(|m| m.id == mid)
                        && (m.time_secs - new_t.max(0.0)).abs() > 1e-4
                    {
                        self.push_history("Move marker");
                        if let Some(m) = self.project.markers.iter_mut().find(|m| m.id == mid) {
                            m.time_secs = new_t.max(0.0);
                        }
                        self.project
                            .markers
                            .sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
                        self.dirty = true;
                    }
                }
                Action::ClearMarkers => {
                    if !self.project.markers.is_empty() {
                        self.push_history("Clear markers");
                        self.project.markers.clear();
                        self.editing_marker_id = None;
                        self.focus_marker_input = false;
                        self.dirty = true;
                        self.toast("Cleared all markers", None);
                    }
                }
                Action::CaptureNoiseProfile => {
                    let Some(sel) = self.selection.filter(|s| s.is_active()) else {
                        self.toast("Select a short quiet section of room noise first.", None);
                        continue;
                    };
                    let tid = sel.track_id.or(self.selected_track_id);
                    let target = TimeSelection { track_id: tid, ..sel };
                    let id = self.project.alloc_id();
                    if let Some(sample) = extract_selection_asset(&self.project, &self.assets, target, id, "Noise")
                        && let Some(profile) = capture_noise_profile(&sample.samples)
                    {
                        self.push_history("Capture noise profile");
                        if let Some(track) = self.selected_track_mut() {
                            track.fx.noise_profile = Some(profile);
                            track.fx.noise_enabled = true;
                        }
                        self.engine.sync_project(&self.project, &self.assets);
                        self.toast("Noise profile captured", None);
                    } else {
                        self.toast("Select at least 0.1s of audio to capture a profile.", None);
                    }
                }
                Action::AutoCleanNoise => {
                    let Some(tid) = self.selected_track_id else {
                        self.toast("Select a track with audio first.", None);
                        continue;
                    };
                    self.push_history("Auto clean background noise");
                    if self.estimate_track_noise_profile(tid, true) {
                        if let Some(t) = self.selected_track_mut() {
                            t.fx.bypass_all = false;
                            t.fx.noise_enabled = true;
                            if t.fx.noise_strength < 0.15 {
                                t.fx.noise_strength = 0.7;
                            }
                            if !t.fx.hpf_enabled {
                                t.fx.hpf_enabled = true;
                                t.fx.hpf_hz = 85.0;
                            }
                        }
                        self.engine.sync_project(&self.project, &self.assets);
                        self.toast("Background noise cleaned automatically", None);
                    } else {
                        let _ = self.history.undo(&self.project, &self.assets);
                        self.toast("Add at least 0.1s of audio to estimate noise.", None);
                    }
                }
                Action::ApplyVoicePresetEasy(preset) => {
                    let Some(tid) = self.selected_track_id else {
                        continue;
                    };
                    self.push_history("Apply voice preset");
                    if preset == EasyVoicePreset::NaturalReset {
                        if let Some(t) = self.project.track_mut(tid) {
                            t.fx.apply_easy_voice(preset);
                        }
                        self.engine.sync_project(&self.project, &self.assets);
                        self.toast("Reset voice processing to Natural", None);
                    } else {
                        let auto_on = self
                            .project
                            .track(tid)
                            .is_some_and(|t| t.fx.auto_voice_enabled);
                        if auto_on {
                            self.apply_auto_voice_calibration(tid, preset);
                            self.engine.sync_project(&self.project, &self.assets);
                            self.toast(
                                format!(
                                    "Auto-edited for {} (EQ, leveling & cleanup)",
                                    preset.label()
                                ),
                                None,
                            );
                        } else {
                            let _ = self.estimate_track_noise_profile(tid, false);
                            if let Some(t) = self.project.track_mut(tid) {
                                t.fx.apply_easy_voice(preset);
                            }
                            self.engine.sync_project(&self.project, &self.assets);
                            self.toast(format!("Applied {} preset", preset.label()), None);
                        }
                    }
                }
                Action::ToggleAutoVoiceEdit => {
                    let Some(tid) = self.selected_track_id else {
                        continue;
                    };
                    let Some(t) = self.project.track(tid) else {
                        continue;
                    };
                    let turn_on = !t.fx.auto_voice_enabled;
                    let preset = t.fx.voice_preset.unwrap_or(EasyVoicePreset::CleanVoice);
                    let had_explicit_preset = t.fx.voice_preset.is_some();
                    self.push_history("Toggle auto voice edit");
                    if turn_on {
                        self.apply_auto_voice_calibration(tid, preset);
                        self.engine.sync_project(&self.project, &self.assets);
                        self.toast(
                            format!(
                                "Auto-edit ON — tuned EQ, leveling & cleanup for {}",
                                preset.label()
                            ),
                            None,
                        );
                    } else {
                        if let Some(t) = self.project.track_mut(tid) {
                            t.fx.auto_voice_enabled = false;
                            if had_explicit_preset {
                                t.fx.apply_easy_voice(preset);
                            } else {
                                t.fx.eq_enabled = false;
                            }
                        }
                        self.engine.sync_project(&self.project, &self.assets);
                        self.toast("Auto-edit OFF — reverted to manual preset controls", None);
                    }
                }
                Action::BakeNoiseReduction => {
                    let Some(profile) = self
                        .selected_track()
                        .and_then(|t| t.fx.noise_profile.clone())
                    else {
                        self.toast("Capture or auto-detect a noise profile first.", None);
                        continue;
                    };
                    let (strength, sens) = self
                        .selected_track()
                        .map(|t| (t.fx.noise_strength, t.fx.noise_sensitivity))
                        .unwrap_or((0.65, 0.5));
                    if let Some(cid) = self.active_target_clip_id() {
                        self.push_history("Apply noise reduction");
                        transform_clip_region(
                            &mut self.project,
                            &mut self.assets,
                            cid,
                            self.selection,
                            "Denoised",
                            |s, _| reduce_noise_offline(s, &profile, strength, sens),
                        );
                        if let Some(t) = self.selected_track_mut() {
                            t.fx.noise_enabled = false;
                        }
                        self.spectrogram_cache.clear();
                        self.engine.sync_project(&self.project, &self.assets);
                        self.toast("Noise reduction applied to clip", None);
                    }
                }
                Action::BakeTrackEffects => {
                    let Some(cid) = self.active_target_clip_id() else {
                        self.toast("Select a track or clip first.", None);
                        continue;
                    };
                    let Some(fx) = self.selected_track().map(|t| {
                        let mut f = t.fx.clone();
                        f.bypass_all = false;
                        f
                    }) else {
                        continue;
                    };
                    self.push_history("Bake voice chain to clip");
                    transform_clip_region(
                        &mut self.project,
                        &mut self.assets,
                        cid,
                        self.selection,
                        "VoiceFX",
                        move |s, sr| process_buffer_with_track_fx(s, sr, &fx),
                    );
                    if let Some(t) = self.selected_track_mut() {
                        t.fx = TrackEffects::default();
                    }
                    self.spectrogram_cache.clear();
                    self.engine.sync_project(&self.project, &self.assets);
                    self.toast("Voice chain applied permanently to clip", None);
                }
                Action::ApplyNormalizePeak(target_db) => {
                    self.apply_clip_op("Normalize", "Norm", move |s, _| op_normalize_peak(s, target_db));
                }
                Action::ApplyNormalizeLoudness(lufs) => {
                    self.apply_clip_op("Level loudness", "Loud", move |s, _| op_normalize_loudness(s, lufs));
                }
                Action::ApplyGainDb(db) => {
                    self.apply_clip_op("Amplify", "Gain", move |s, _| op_gain_db(s, db));
                }
                Action::ApplyFadeIn => {
                    self.apply_clip_op("Fade in", "FadeIn", |s, _| op_fade_in(s, FadeCurve::Smooth));
                }
                Action::ApplyFadeOut => {
                    self.apply_clip_op("Fade out", "FadeOut", |s, _| op_fade_out(s, FadeCurve::Smooth));
                }
                Action::ApplyReverse => {
                    self.apply_clip_op("Reverse", "Rev", |s, _| op_reverse(s));
                }
                Action::ApplyNoiseGate => {
                    self.apply_clip_op("Noise gate", "Gate", |s, sr| op_noise_gate(s, sr, -38.0));
                }
                Action::ApplyRemoveDc => {
                    self.apply_clip_op("Remove DC offset", "DC", |s, _| op_remove_dc_offset(s));
                }
                Action::ApplySpeedChange(factor) => {
                    let group = self.selected_group_ids();
                    if group.len() > 1 {
                        self.push_history("Change group speed");
                        let mut any = false;
                        for cid in group {
                            any |= self.apply_speed_to_clip(cid, factor);
                        }
                        if any {
                            self.spectrogram_cache.clear();
                            self.engine.sync_project(&self.project, &self.assets);
                        } else {
                            let _ = self.history.undo(&self.project, &self.assets);
                        }
                    } else if let Some(cid) = self.active_target_clip_id() {
                        self.push_history("Change speed");
                        if self.apply_speed_to_clip(cid, factor) {
                            self.spectrogram_cache.clear();
                            self.engine.sync_project(&self.project, &self.assets);
                        } else {
                            let _ = self.history.undo(&self.project, &self.assets);
                        }
                    }
                }
                Action::TrimDeadAir => {
                    let Some(tid) = self.selected_track_id else {
                        self.toast("Select a track with audio first.", None);
                        continue;
                    };
                    self.push_history("Remove dead air");
                    let (pauses, saved) = trim_silences_on_track(
                        &mut self.project,
                        &self.assets,
                        tid,
                        self.silence_opts,
                    );
                    if pauses > 0 {
                        self.selection = None;
                        self.prune_selected_clips();
                        self.engine.sync_project(&self.project, &self.assets);
                        self.toast(
                            format!("Removed {pauses} pauses (saved {saved:.1}s)"),
                            None,
                        );
                    } else {
                        let _ = self.history.undo(&self.project, &self.assets);
                        self.toast("No silent pauses exceeded the threshold.", None);
                    }
                }
                Action::AutoDuckTrack => {
                    let Some(target_tid) = self.selected_track_id else {
                        self.toast("Select the music/background track to duck first.", None);
                        continue;
                    };
                    let mut opts = self.duck_opts;
                    if opts.voice_track_id == 0 || opts.voice_track_id == target_tid {
                        if let Some(other) = self
                            .project
                            .tracks
                            .iter()
                            .find(|t| t.id != target_tid && !t.clips.is_empty())
                            .or_else(|| self.project.tracks.iter().find(|t| t.id != target_tid))
                        {
                            opts.voice_track_id = other.id;
                            self.duck_opts.voice_track_id = other.id;
                        }
                    }
                    if opts.voice_track_id == 0 || opts.voice_track_id == target_tid {
                        self.toast("Add a second track with voice audio to auto-duck.", None);
                        continue;
                    }
                    self.push_history("Auto-duck under voice");
                    let count = auto_duck_track(&mut self.project, &self.assets, target_tid, opts);
                    if count > 0 {
                        self.show_automation = true;
                        self.engine.sync_project(&self.project, &self.assets);
                        self.toast(format!("Auto-ducked under {count} voice sections"), None);
                    } else {
                        let _ = self.history.undo(&self.project, &self.assets);
                        self.toast("No speech detected on the guide track.", None);
                    }
                }
                Action::ClearClipAutomation(cid) => {
                    if let Some((_, c)) = self.project.clip(cid)
                        && !c.automation.is_empty()
                    {
                        self.push_history("Reset volume curve");
                        if let Some(c_mut) = self.project.clip_mut(cid) {
                            c_mut.automation.clear();
                        }
                        self.engine.sync_project(&self.project, &self.assets);
                        self.toast("Clip volume curve reset", None);
                    }
                }
                Action::GenerateAudio(kind) => {
                    self.push_history("Generate audio");
                    let id = self.project.alloc_id();
                    let sr = self.project.sample_rate;
                    let asset = match kind {
                        GenerateKind::Tone => generate_tone(id, sr, self.gen_wave, self.gen_freq, 0.35, self.gen_dur),
                        GenerateKind::Noise => generate_noise(id, sr, NoiseKind::Pink, 0.25, self.gen_dur),
                        GenerateKind::Silence => generate_silence(id, sr, self.gen_dur),
                        GenerateKind::Click => generate_click_track(id, sr, self.gen_bpm, 4, 4),
                    };
                    let dur = asset.duration_secs();
                    let name = asset.name.clone();
                    self.assets.insert(asset);
                    let tid = self
                        .selected_track_id
                        .unwrap_or_else(|| self.project.add_track("Generated"));
                    let cid = self.project.alloc_id();
                    if let Some(t) = self.project.track_mut(tid) {
                        t.clips.push(Clip {
                            id: cid,
                            name,
                            asset_id: id,
                            start_secs: self.snap.playhead_secs,
                            source_offset_secs: 0.0,
                            duration_secs: dur,
                            ..Default::default()
                        });
                    }
                    self.selected_clip_id = Some(cid);
                    self.engine.sync_project(&self.project, &self.assets);
                }
                Action::ZoomIn => {
                    self.zoom_pps = (self.zoom_pps * 1.35).clamp(MIN_ZOOM_PPS, MAX_ZOOM_PPS);
                }
                Action::ZoomOut => {
                    self.zoom_pps = (self.zoom_pps / 1.35).clamp(MIN_ZOOM_PPS, MAX_ZOOM_PPS);
                }
                Action::ZoomFit => self.zoom_fit(),
                Action::SwitchOutputDevice(dev) => {
                    self.settings.output_device = dev.clone();
                    self.settings.save(&self.paths.config);
                    self.engine.switch_output_device(dev.as_deref());
                }
                Action::SwitchInputDevice(dev) => {
                    self.settings.input_device = dev.clone();
                    self.settings.save(&self.paths.config);
                    self.engine.switch_input_device(dev.as_deref());
                    let msg = match dev {
                        Some(name) => format!("Microphone switched to {name}"),
                        None => "Microphone set to System default".into(),
                    };
                    self.toast(msg, None);
                }
                Action::Quit => {
                    if self.snap.recording {
                        self.finish_recording();
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    pub fn active_target_clip_id(&self) -> Option<u64> {
        if let Some(cid) = self.selected_clip_id {
            return Some(cid);
        }
        if let Some(sel) = self.selection.filter(|s| s.is_active()) {
            let (a, b) = sel.normalized();
            let tid = sel.track_id.or(self.selected_track_id);
            if let Some(t) = tid.and_then(|id| self.project.track(id))
                && let Some(c) = t.clips.iter().find(|c| c.end_secs() > a && c.start_secs < b)
            {
                return Some(c.id);
            }
        }
        self.selected_track().and_then(|t| t.clips.first().map(|c| c.id))
    }

    fn track_active_clip_audio(&self, tid: u64) -> Option<(u32, &[f32])> {
        let cid = self
            .selected_clip_id
            .filter(|&cid| {
                self.project
                    .track(tid)
                    .is_some_and(|t| t.clips.iter().any(|c| c.id == cid))
            })
            .or_else(|| self.project.track(tid).and_then(|t| t.clips.first()).map(|c| c.id))?;
        let (_, clip) = self.project.clip(cid)?;
        let asset = self.assets.get(clip.asset_id)?;
        let start_f = ((clip.source_offset_secs * asset.sample_rate as f64).round() as usize)
            .min(asset.frames());
        let len_f = ((clip.duration_secs * asset.sample_rate as f64).round() as usize)
            .min(asset.frames().saturating_sub(start_f));
        Some((asset.sample_rate, &asset.samples[start_f * 2..(start_f + len_f) * 2]))
    }

    fn apply_auto_voice_calibration(&mut self, tid: u64, preset: EasyVoicePreset) {
        let _ = self.estimate_track_noise_profile(tid, false);
        let calibrated = {
            let (sr, slice) = self
                .track_active_clip_audio(tid)
                .unwrap_or((self.project.sample_rate, &[]));
            self.project.track(tid).map(|t| {
                let mut next = t.fx.clone();
                auto_calibrate_voice_preset(slice, sr, preset, &mut next);
                next
            })
        };
        if let (Some(next), Some(t)) = (calibrated, self.project.track_mut(tid)) {
            t.fx = next;
        }
    }

    /// Estimate a noise profile from the quietest frames of a track's clip if needed (or `force`).
    pub fn estimate_track_noise_profile(&mut self, tid: u64, force: bool) -> bool {
        let already = self
            .project
            .track(tid)
            .is_some_and(|t| t.fx.noise_profile.is_some());
        if already && !force {
            return true;
        }
        let Some((_, slice)) = self.track_active_clip_audio(tid) else {
            return false;
        };
        let Some(profile) = estimate_noise_profile_auto(slice) else {
            return false;
        };
        if let Some(t) = self.project.track_mut(tid) {
            t.fx.noise_profile = Some(profile);
            true
        } else {
            false
        }
    }

    fn add_marker_at(&mut self, time_secs: f64) {
        self.push_history("Add marker");
        let id = self.project.alloc_id();
        let n = self.project.markers.len() + 1;
        self.project.markers.push(Marker {
            id,
            time_secs: time_secs.max(0.0),
            label: format!("Marker {n}"),
        });
        self.project
            .markers
            .sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
        self.editing_marker_id = Some(id);
        self.focus_marker_input = true;
    }

    pub fn select_single_clip(&mut self, cid: u64) {
        self.selected_clip_id = Some(cid);
        self.selected_clip_ids.clear();
        self.selected_clip_ids.insert(cid);
    }

    pub fn toggle_clip_in_group(&mut self, cid: u64) {
        if self.selected_clip_ids.is_empty()
            && let Some(prev) = self.selected_clip_id
        {
            self.selected_clip_ids.insert(prev);
        }
        if !self.selected_clip_ids.insert(cid) {
            self.selected_clip_ids.remove(&cid);
        }
        self.prune_selected_clips();
        if self.selected_clip_ids.contains(&cid) {
            self.selected_clip_id = Some(cid);
        } else {
            self.selected_clip_id = self.selected_clip_ids.iter().copied().next();
        }
    }

    pub fn clear_clip_selection(&mut self) {
        self.selected_clip_id = None;
        self.selected_clip_ids.clear();
    }

    pub fn is_clip_selected(&self, cid: u64) -> bool {
        self.selected_clip_id == Some(cid) || self.selected_clip_ids.contains(&cid)
    }

    pub fn selected_group_ids(&self) -> Vec<u64> {
        let mut out: Vec<u64> = self
            .selected_clip_ids
            .iter()
            .copied()
            .filter(|id| self.project.clip(*id).is_some())
            .collect();
        if out.is_empty()
            && let Some(cid) = self.selected_clip_id
            && self.project.clip(cid).is_some()
        {
            out.push(cid);
        }
        out
    }

    pub fn prune_selected_clips(&mut self) {
        self.selected_clip_ids
            .retain(|id| self.project.clip(*id).is_some());
        if let Some(cid) = self.selected_clip_id
            && self.project.clip(cid).is_none()
        {
            self.selected_clip_id = self.selected_clip_ids.iter().copied().next();
        }
    }

    fn apply_speed_to_clip(&mut self, cid: u64, factor: f32) -> bool {
        let Some((_, clip)) = self.project.clip(cid) else {
            return false;
        };
        let clip = clip.clone();
        let Some(asset) = self.assets.get(clip.asset_id).cloned() else {
            return false;
        };
        let new_samples = speed_change_stereo(&asset.samples, factor);
        let new_id = self.project.alloc_id();
        let new_asset = AudioAsset::from_stereo(
            new_id,
            format!("{} ({factor:.2}x)", asset.name),
            asset.sample_rate,
            new_samples,
        );
        let new_dur = new_asset.duration_secs();
        self.assets.insert(new_asset);
        if let Some(c) = self.project.clip_mut(cid) {
            c.asset_id = new_id;
            c.source_offset_secs = 0.0;
            c.duration_secs = new_dur;
            c.fade_in_secs = c.fade_in_secs.min(new_dur);
            c.fade_out_secs = c.fade_out_secs.min(new_dur);
            true
        } else {
            false
        }
    }

    fn apply_clip_op<F>(&mut self, undo_label: &str, suffix: &str, mut op: F)
    where
        F: FnMut(&mut [f32], u32),
    {
        let has_range = self.selection.is_some_and(|s| s.is_active());
        let group = self.selected_group_ids();
        if !has_range && group.len() > 1 {
            self.push_history(undo_label);
            let mut any = false;
            for cid in &group {
                any |= transform_clip_region(
                    &mut self.project,
                    &mut self.assets,
                    *cid,
                    None,
                    suffix,
                    &mut op,
                );
            }
            if any {
                self.spectrogram_cache.clear();
                self.engine.sync_project(&self.project, &self.assets);
                self.toast(format!("{undo_label} ({} clips)", group.len()), None);
            } else {
                let _ = self.history.undo(&self.project, &self.assets);
            }
            return;
        }
        let Some(cid) = self.active_target_clip_id() else {
            self.toast("Select a clip or drag a range first.", None);
            return;
        };
        self.push_history(undo_label);
        if transform_clip_region(
            &mut self.project,
            &mut self.assets,
            cid,
            self.selection,
            suffix,
            op,
        ) {
            self.spectrogram_cache.clear();
            self.engine.sync_project(&self.project, &self.assets);
        }
    }

    fn sync_paused_recording_preview(&mut self) {
        let mut preview_proj = self.project.clone();
        let mut preview_assets = self.assets.clone();
        if let Some(asset) = self
            .engine
            .peek_recording_asset(u64::MAX - 1, "Recording preview")
        {
            let asset = asset.resampled(preview_proj.sample_rate);
            let dur = asset.duration_secs();
            let asset_id = preview_assets.insert(asset);
            let tid = self
                .rec_track_id
                .or(self.selected_track_id)
                .or_else(|| preview_proj.tracks.first().map(|t| t.id));
            if let Some(t) = tid.and_then(|id| preview_proj.track_mut(id)) {
                t.clips.push(Clip {
                    id: u64::MAX - 1,
                    name: "Recording preview".into(),
                    asset_id,
                    start_secs: self.rec_start_secs,
                    source_offset_secs: 0.0,
                    duration_secs: dur,
                    ..Default::default()
                });
            }
        }
        self.engine.sync_project(&preview_proj, &preview_assets);
    }

    fn finish_recording(&mut self) {
        self.engine.pause();
        let asset_id = self.project.alloc_id();
        let take_num = self
            .project
            .tracks
            .iter()
            .map(|t| t.clips.len())
            .sum::<usize>()
            + 1;
        if let Some(asset) = self
            .engine
            .stop_recording_mic(asset_id, &format!("Take {take_num}"))
        {
            let asset = asset.resampled(self.project.sample_rate);
            let dur = asset.duration_secs();
            let name = asset.name.clone();
            self.push_history("Record take");
            self.assets.insert(asset);
            let tid = self
                .rec_track_id
                .or(self.selected_track_id)
                .unwrap_or_else(|| self.project.add_track("Recording"));
            let cid = self.project.alloc_id();
            if let Some(t) = self.project.track_mut(tid) {
                t.clips.push(Clip {
                    id: cid,
                    name,
                    asset_id,
                    start_secs: self.rec_start_secs,
                    source_offset_secs: 0.0,
                    duration_secs: dur,
                    ..Default::default()
                });
            }
            self.selected_track_id = Some(tid);
            self.selected_clip_id = Some(cid);
            self.engine.sync_project(&self.project, &self.assets);
            self.toast("Take recorded", None);
        } else {
            self.toast("Recording too short — kept timeline unchanged.", None);
        }
        self.rec_track_id = None;
    }

    fn save(&mut self, save_as: bool) {
        let path = if save_as || self.project_path.is_none() {
            let name = format!("{}.thrum", self.project.title.trim().replace('/', "-"));
            rfd::FileDialog::new()
                .set_title("Save Thrum project")
                .set_file_name(&name)
                .add_filter("Thrum Project", &["thrum"])
                .save_file()
        } else {
            self.project_path.clone()
        };
        let Some(path) = path else {
            return;
        };
        match save_thrum(&path, &self.project, &self.assets) {
            Ok(()) => {
                self.project_path = Some(path.clone());
                self.dirty = false;
                self.settings.record_recent(path.clone());
                self.settings.save(&self.paths.config);
                self.toast("Project saved", path.parent().map(|p| p.to_path_buf()));
            }
            Err(e) => self.toast(e, None),
        }
    }
}
