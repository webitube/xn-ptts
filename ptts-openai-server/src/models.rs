//! The selectable models and the endpoint that swaps the loaded one.

use crate::api::{error, json};
use crate::tts_model::TtsManager;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;
use std::path::Path;

/// The known public Phonon checkpoints: id and the languages its config lists.
const KNOWN: &[(&str, &[&str])] = &[
    ("phonon-31m-en", &["en"]),
    ("phonon-4.5m-en-9voices", &["en"]),
    ("phonon-6.8m-en", &["en"]),
    ("phonon-13.3m-en", &["en"]),
    ("phonon-40m-multilingual", &["en", "fr", "de", "pt", "es"]),
    ("phonon-40m-en", &["en"]),
    ("phonon-40m-fr", &["fr"]),
    ("phonon-40m-de", &["de"]),
    ("phonon-40m-es", &["es"]),
    ("phonon-40m-pt", &["pt"]),
    ("phonon-40m-ar", &["ar"]),
    ("phonon-40m-nl", &["nl"]),
    ("phonon-40m-fi", &["fi"]),
    ("phonon-40m-hi", &["hi"]),
    ("phonon-40m-it", &["it"]),
    ("phonon-40m-ja", &["ja"]),
    ("phonon-40m-ko", &["ko"]),
    ("phonon-40m-no", &["no"]),
    ("phonon-40m-pl", &["pl"]),
    ("phonon-40m-sv", &["sv"]),
];

#[derive(Clone, Debug, serde::Serialize)]
pub struct Choice {
    pub id: String,
    pub source: String,
    pub languages: Vec<String>,
    pub local: bool,
    pub loaded: bool,
}

/// The models the UI can load: the known checkpoints, with a local folder under `models_dir`
/// preferred when one exists, plus any other local folder there.
pub fn choices(models_dir: &Path, loaded: Option<&str>) -> Vec<Choice> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (id, languages) in KNOWN {
        let local = models_dir.join(id);
        let (source, local) = if local.join("config.json").is_file() {
            (local.to_string_lossy().into_owned(), true)
        } else if *id == "phonon-31m-en" {
            (ptts::checkpoint::DEFAULT_MODEL.to_string(), false)
        } else {
            (format!("hf://gradium/{id}"), false)
        };
        let is_loaded = loaded
            .is_some_and(|name| name == *id || name == format!("gradium/{id}") || name == source);
        out.push(Choice {
            id: (*id).to_string(),
            source,
            languages: languages.iter().map(|l| (*l).to_string()).collect(),
            local,
            loaded: is_loaded,
        });
        seen.insert((*id).to_string());
    }
    // Local folders not in the known list.
    if let Ok(entries) = std::fs::read_dir(models_dir) {
        let mut extra: Vec<_> = entries.filter_map(|e| e.ok()).collect();
        extra.sort_by_key(|e| e.file_name());
        for entry in extra {
            let path = entry.path();
            if !path.join("config.json").is_file() {
                continue;
            }
            let id = entry.file_name().to_string_lossy().into_owned();
            if seen.contains(&id) {
                continue;
            }
            let languages = std::fs::read_to_string(path.join("config.json"))
                .ok()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .and_then(|v| v.get("languages").and_then(|l| l.as_array()).cloned())
                .map(|a| a.iter().filter_map(|l| l.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let source = path.to_string_lossy().into_owned();
            let is_loaded = loaded.is_some_and(|name| name == id || name == source);
            out.push(Choice { id, source, languages, local: true, loaded: is_loaded });
        }
    }
    out
}

pub async fn available(State(tts): State<TtsManager>) -> Response {
    let loaded = tts.current().await.map(|app| app.model_name.clone());
    let choices = choices(&tts.loader().models_dir, loaded.as_deref());
    json(StatusCode::OK, serde_json::json!({ "models": choices }))
}

#[derive(Deserialize)]
pub struct LoadRequest {
    /// A model id from `/v1/models/available`, a local folder, or `hf://owner/name[@revision]`.
    pub model: String,
    /// Normalize as this language; defaults to the model's only language, else `--lang`.
    #[serde(default)]
    pub lang: Option<String>,
}

pub async fn load(State(tts): State<TtsManager>, body: axum::body::Bytes) -> Response {
    let req: LoadRequest = match serde_json::from_slice(&body) {
        Ok(req) => req,
        Err(e) => return error(StatusCode::BAD_REQUEST, None, format!("invalid request: {e}")),
    };
    let model = req.model.trim();
    if model.is_empty() {
        return error(StatusCode::BAD_REQUEST, Some("model"), "model is empty");
    }
    let source = resolve_source(model, &tts.loader().models_dir);
    let lang = req.lang.as_deref().map(str::trim).filter(|l| !l.is_empty());
    match tts.swap(&source, lang).await {
        Ok(app) => json(
            StatusCode::OK,
            serde_json::json!({
                "id": app.model_name,
                "languages": app.synth().languages().to_vec(),
            }),
        ),
        Err(e) => error(StatusCode::BAD_REQUEST, Some("model"), e.to_string()),
    }
}

/// Map a known id to its local folder or Hub repo; pass a path or `hf://` through.
fn resolve_source(model: &str, models_dir: &Path) -> String {
    if model.starts_with("hf://") || model.contains('/') || model.contains('\\') {
        return model.to_string();
    }
    let local = models_dir.join(model);
    if local.join("config.json").is_file() {
        return local.to_string_lossy().into_owned();
    }
    if KNOWN.iter().any(|(id, _)| *id == model) {
        if model == "phonon-31m-en" {
            return ptts::checkpoint::DEFAULT_MODEL.to_string();
        }
        return format!("hf://gradium/{model}");
    }
    model.to_string()
}
