//! Downloadable analysis-model files other than the separately managed ONNX Runtime.
//!
//! The manifests remain the source of truth for model identity, companions, licensing and checksums.

use std::path::Path;

use dj_models::{ModelEntry, Store, parse_manifest};

const MANIFESTS: &[(&str, &str)] = &[
    ("beat_this", include_str!("../../../models/model.toml")),
    ("openkeyscan3", include_str!("../../../models/key.toml")),
    ("clap2_audio", include_str!("../../../models/clap2.toml")),
    ("stems", include_str!("../../../models/stems.toml")),
];

fn entries() -> Vec<ModelEntry> {
    MANIFESTS
        .iter()
        .filter_map(|(name, text)| match parse_manifest(text) {
            Ok(manifest) => Some(manifest.model),
            Err(error) => {
                eprintln!("dj-engine: model manifest {name} could not be read: {error}");
                None
            }
        })
        .flatten()
        .collect()
}

/// Status for every downloadable model entry, including required companion files.
pub fn catalog_at(root: &Path) -> Vec<dj_domain::ModelAssetStatus> {
    let store = Store::new(root);
    entries()
        .into_iter()
        .map(|entry| {
            let mut files = if entry.files.is_empty() {
                vec!["model.onnx".to_owned()]
            } else {
                entry.files.clone()
            };
            files.extend(
                entry
                    .companions
                    .iter()
                    .map(|companion| companion.filename.clone()),
            );
            dj_domain::ModelAssetStatus {
                id: entry.id.clone(),
                variant: entry.variant.clone(),
                title: entry.title.clone(),
                files,
                license: entry.license.clone(),
                license_url: entry.license_url.clone(),
                attribution: entry.attribution.clone(),
                bytes: entry.bytes.saturating_add(
                    entry
                        .companions
                        .iter()
                        .map(|companion| companion.bytes)
                        .sum(),
                ),
                installed: store.is_installed(&entry),
                busy: false,
                error: String::new(),
            }
        })
        .collect()
}

/// Download one manifest entry; the store verifies all bytes and companions before installation.
pub fn download(id: &str, variant: &str) -> Result<(), String> {
    let entry = entries()
        .into_iter()
        .find(|entry| entry.id == id && entry.variant == variant)
        .ok_or_else(|| format!("no downloadable model {id}/{variant}"))?;
    let store = Store::new(Store::default_root());
    if store.is_installed(&entry) {
        return Ok(());
    }
    dj_models::install(&entry, &store).map_err(|error| format!("{}: {error}", entry.title))?;
    Ok(())
}
