//! Self-contained `.thrum` project archive (ZIP with `project.json` and `audio/<id>.wav`).

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::io_audio::{WavBitDepth, decode_wav_bytes, encode_wav_bytes};
use crate::model::{AssetStore, Project};

pub fn save_thrum(path: &Path, project: &Project, assets: &AssetStore) -> Result<(), String> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(dir) = parent {
        std::fs::create_dir_all(dir).map_err(|e| format!("Could not create folder: {e}"))?;
    }

    let mut used_ids = HashSet::new();
    for t in &project.tracks {
        for c in &t.clips {
            used_ids.insert(c.asset_id);
        }
    }

    let tmp_path = path.with_extension("thrum.tmp");
    {
        let file = File::create(&tmp_path)
            .map_err(|e| format!("Could not create project file: {e}"))?;
        let mut zip = ZipWriter::new(file);
        let json_opts =
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let wav_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

        let json = serde_json::to_string_pretty(project)
            .map_err(|e| format!("Could not encode project metadata: {e}"))?;
        zip.start_file("project.json", json_opts)
            .map_err(|e| format!("Could not write project.json: {e}"))?;
        zip.write_all(json.as_bytes())
            .map_err(|e| format!("Could not write project.json: {e}"))?;

        for id in used_ids {
            if let Some(asset) = assets.get(id) {
                let wav = encode_wav_bytes(&asset.samples, asset.sample_rate, WavBitDepth::Bits24, false);
                let meta_name = format!("audio/{id}.json");
                let meta_json = serde_json::to_string(&serde_json::json!({
                    "id": asset.id,
                    "name": asset.name,
                    "sample_rate": asset.sample_rate,
                }))
                .unwrap_or_default();
                zip.start_file(meta_name, json_opts)
                    .map_err(|e| format!("Could not write audio metadata: {e}"))?;
                zip.write_all(meta_json.as_bytes())
                    .map_err(|e| format!("Could not write audio metadata: {e}"))?;

                let wav_name = format!("audio/{id}.wav");
                zip.start_file(wav_name, wav_opts)
                    .map_err(|e| format!("Could not write audio data: {e}"))?;
                zip.write_all(&wav)
                    .map_err(|e| format!("Could not write audio data: {e}"))?;
            }
        }
        zip.finish()
            .map_err(|e| format!("Could not finalize project archive: {e}"))?;
    }

    std::fs::rename(&tmp_path, path)
        .map_err(|e| format!("Could not replace project file: {e}"))?;
    Ok(())
}

pub fn load_thrum(path: &Path) -> Result<(Project, AssetStore), String> {
    let file = File::open(path).map_err(|e| format!("Could not open project file: {e}"))?;
    let mut archive =
        ZipArchive::new(file).map_err(|e| format!("Not a valid .thrum project archive: {e}"))?;

    let mut project: Project = {
        let mut entry = archive
            .by_name("project.json")
            .map_err(|_| "Missing project.json inside .thrum archive.".to_string())?;
        let mut raw = String::new();
        entry
            .read_to_string(&mut raw)
            .map_err(|e| format!("Could not read project.json: {e}"))?;
        serde_json::from_str(&raw)
            .map_err(|e| format!("Could not parse project.json: {e}"))?
    };

    let mut assets = AssetStore::default();
    let mut ids = HashSet::new();
    for t in &project.tracks {
        for c in &t.clips {
            ids.insert(c.asset_id);
        }
    }

    for id in ids {
        let name = if let Ok(mut meta_entry) = archive.by_name(&format!("audio/{id}.json")) {
            let mut raw = String::new();
            let _ = meta_entry.read_to_string(&mut raw);
            serde_json::from_str::<serde_json::Value>(&raw)
                .ok()
                .and_then(|v| v.get("name").and_then(|n| n.as_str()).map(String::from))
                .unwrap_or_else(|| format!("Clip {id}"))
        } else {
            format!("Clip {id}")
        };

        if let Ok(mut wav_entry) = archive.by_name(&format!("audio/{id}.wav")) {
            let mut bytes = Vec::new();
            wav_entry
                .read_to_end(&mut bytes)
                .map_err(|e| format!("Could not read embedded audio {id}: {e}"))?;
            let asset = decode_wav_bytes(id, &bytes, name)?;
            assets.insert(asset);
        }
    }

    if project.next_id <= 1 {
        let mut max_id = 0u64;
        for t in &project.tracks {
            max_id = max_id.max(t.id);
            for c in &t.clips {
                max_id = max_id.max(c.id).max(c.asset_id);
            }
        }
        for m in &project.markers {
            max_id = max_id.max(m.id);
        }
        project.next_id = max_id + 1;
    }

    Ok((project, assets))
}
