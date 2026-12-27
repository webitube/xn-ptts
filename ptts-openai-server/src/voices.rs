//! Voice cloning: `POST /v1/audio/voices`, a multipart upload of a name and an audio sample
//! (or a precomputed `.safetensors` voice embedding). The voice is registered on the loaded
//! model and saved to the voice directory, so it survives restarts and model swaps.

use crate::api::{error, json, not_served};
use crate::tts_model::{TtsApp, TtsManager};
use axum::body::Bytes;
use axum::extract::{Multipart, State};
use axum::http::StatusCode;
use axum::response::Response;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The longest voice name accepted.
const MAX_NAME_CHARS: usize = 64;

/// A request that passed every check.
struct Upload {
    name: String,
    file: Bytes,
    filename: Option<String>,
    overwrite: bool,
}

/// Why a request failed: the status, the field at fault, and what to say.
type Failure = (StatusCode, Option<&'static str>, String);

fn bad(field: &'static str, message: impl Into<String>) -> Failure {
    (StatusCode::BAD_REQUEST, Some(field), message.into())
}

fn internal(message: impl Into<String>) -> Failure {
    (StatusCode::INTERNAL_SERVER_ERROR, None, message.into())
}

/// What a successful registration returns.
struct Done {
    name: String,
    voices: Vec<String>,
    saved: Option<PathBuf>,
    replaced: bool,
    cloning: bool,
}

pub async fn clone_voice(State(tts): State<TtsManager>, multipart: Multipart) -> Response {
    let Some(app) = tts.current().await else {
        return not_served("text-to-speech", "--model");
    };
    let upload = match read(multipart).await {
        Ok(upload) => upload,
        Err((status, field, message)) => return error(status, field, message),
    };
    let save_dir = tts.loader().cloned_voices_dir();
    let worker = app.clone();
    let result = tokio::task::spawn_blocking(move || register(&worker, &save_dir, upload)).await;
    match result {
        Ok(Ok(done)) => json(
            StatusCode::OK,
            serde_json::json!({
                "voice": done.name,
                "voices": done.voices,
                "aliases": app.aliases.to_json(),
                "saved": done.saved.map(|p| p.to_string_lossy().into_owned()),
                "replaced": done.replaced,
                "cloning": done.cloning,
            }),
        ),
        Ok(Err((status, field, message))) => error(status, field, message),
        Err(e) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            None,
            format!("the voice cloning task failed: {e}"),
        ),
    }
}

/// Read the multipart fields: `name`, `file` (an audio sample or a `.safetensors` voice file),
/// and `overwrite` (`true` to replace an existing voice of the same name).
async fn read(mut multipart: Multipart) -> Result<Upload, Failure> {
    let (mut name, mut file, mut filename, mut overwrite) = (None, None, None, false);
    while let Some(field) =
        multipart.next_field().await.map_err(|e| (StatusCode::BAD_REQUEST, None, e.body_text()))?
    {
        let field_name = field.name().unwrap_or_default().to_string();
        if field_name == "file" {
            filename = field.file_name().map(str::to_string);
            file = Some(field.bytes().await.map_err(|e| bad("file", e.body_text()))?);
            continue;
        }
        let value =
            field.text().await.map_err(|e| (StatusCode::BAD_REQUEST, None, e.body_text()))?;
        match field_name.as_str() {
            "name" => name = Some(value),
            "overwrite" => {
                overwrite =
                    matches!(value.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes")
            }
            _ => {}
        }
    }
    let name = name.unwrap_or_default().trim().to_string();
    if name.is_empty() {
        return Err(bad("name", "no voice name was given as `name`"));
    }
    validate_name(&name).map_err(|message| bad("name", message))?;
    let Some(file) = file.filter(|f| !f.is_empty()) else {
        return Err(bad("file", "no audio sample or voice file was uploaded as `file`"));
    };
    Ok(Upload { name, file, filename, overwrite })
}

/// Register the voice on the loaded model and save it to `save_dir`.
fn register(app: &TtsApp, save_dir: &Path, upload: Upload) -> Result<Done, Failure> {
    let Upload { name, file, filename, overwrite } = upload;
    let embedding = is_safetensors(filename.as_deref(), &file);
    let mut synth = app.synth.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    let existing = app.voice_names();
    let existing_name = existing.iter().find(|v| v.eq_ignore_ascii_case(&name)).cloned();
    let replaced = existing_name.is_some();
    if replaced && !overwrite {
        return Err((
            StatusCode::CONFLICT,
            Some("name"),
            format!("a voice named '{name}' already exists; send overwrite=true to replace it"),
        ));
    }
    // Replace the existing entry even when the request spells its name in another case.
    let name = existing_name.unwrap_or(name);
    let saved = if embedding {
        register_embedding(&mut synth, save_dir, &name, &file)?
    } else {
        if !synth.supports_voice_cloning() {
            return Err(bad(
                "file",
                "this model has no speaker encoder, so it cannot clone a voice from audio; upload \
                 a .safetensors voice embedding instead (create_voice makes one from a checkpoint \
                 that has the speaker encoder)",
            ));
        }
        let (pcm, rate) = ptts::audio::decode_bytes(file.to_vec())
            .map_err(|e| bad("file", format!("cannot decode the audio sample: {e}")))?;
        let target = synth.voice_prompt_sample_rate();
        let pcm = ptts::audio::resample(pcm, rate as usize, target as usize)
            .map_err(|e| bad("file", format!("cannot resample the audio sample: {e}")))?;
        synth.add_voice_from_pcm(&name, &pcm).map_err(|e| ptts_failure("file", e))?;
        save_embedding(&synth, save_dir, &name)
    };
    let voices = synth.voices();
    *app.voices.write().unwrap_or_else(std::sync::PoisonError::into_inner) = voices.clone();
    let cloning = synth.supports_voice_cloning();
    Ok(Done { name, voices, saved, replaced, cloning })
}

/// Load an uploaded `.safetensors` voice file and save it to `save_dir`.
fn register_embedding(
    synth: &mut ptts::synth::Synth,
    save_dir: &Path,
    name: &str,
    bytes: &[u8],
) -> Result<Option<PathBuf>, Failure> {
    // `add_voice_file` takes a path: stage the upload in the system temp dir, then save it
    // beside the other voices once it has loaded.
    let tmp = temp_path();
    std::fs::write(&tmp, bytes)
        .map_err(|e| internal(format!("cannot write the voice file: {e}")))?;
    let result = synth.add_voice_file(name, &tmp);
    let _ = std::fs::remove_file(&tmp);
    result.map_err(|e| ptts_failure("file", e))?;
    Ok(save_bytes(save_dir, name, bytes))
}

/// A unique temporary path for an uploaded voice file.
fn temp_path() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("ptts-voice-{}-{n}.safetensors", std::process::id()))
}

/// Save an uploaded voice file as `save_dir/<name>.safetensors`. A failure is logged and the
/// voice stays registered in memory until the server restarts.
fn save_bytes(dir: &Path, name: &str, bytes: &[u8]) -> Option<PathBuf> {
    let path = dir.join(format!("{name}.safetensors"));
    match std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&path, bytes)) {
        Ok(()) => Some(path),
        Err(e) => {
            tracing::warn!(
                voice = name,
                dir = %dir.display(),
                error = %e,
                "could not save the voice file; it will be lost on restart"
            );
            None
        }
    }
}

/// Save a voice registered from audio as `save_dir/<name>.safetensors`, in the form
/// `create_voice` writes: an `emb` tensor and the checkpoint's `model_ext`.
fn save_embedding(synth: &ptts::synth::Synth, dir: &Path, name: &str) -> Option<PathBuf> {
    let (data, shape) = match synth.voice_embedding(name) {
        Ok(Some(embedding)) => embedding,
        Ok(None) => return None,
        Err(e) => {
            tracing::warn!(voice = name, error = %e, "could not read the voice embedding to save it");
            return None;
        }
    };
    let path = dir.join(format!("{name}.safetensors"));
    let saved: anyhow::Result<()> = (|| {
        std::fs::create_dir_all(dir)?;
        let tensor = xn::Tensor::from_vec(data, shape, &xn::CpuDevice)?;
        let tensors =
            std::collections::HashMap::from([("emb".to_string(), xn::TypedTensor::F32(tensor))]);
        let data_info = synth
            .config()
            .model_ext()
            .map(|ext| std::collections::HashMap::from([("model_ext".to_string(), ext)]));
        xn::safetensors::save_with_data_info(&tensors, data_info, &path)?;
        Ok(())
    })();
    match saved {
        Ok(()) => Some(path),
        Err(e) => {
            tracing::warn!(
                voice = name,
                dir = %dir.display(),
                error = %e,
                "could not save the voice embedding; it will be lost on restart"
            );
            None
        }
    }
}

/// Map a library error to a response: bad input is a 400, anything else a 500.
fn ptts_failure(field: &'static str, e: ptts::Error) -> Failure {
    let status = match e {
        ptts::Error::InvalidArgument(_)
        | ptts::Error::InvalidData(_)
        | ptts::Error::Unsupported(_)
        | ptts::Error::UnknownVoice { .. } => StatusCode::BAD_REQUEST,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Some(field), e.to_string())
}

/// Whether an upload is a `.safetensors` voice file rather than audio: by its file name, or by
/// its header (an 8-byte little-endian length followed by a JSON object).
fn is_safetensors(filename: Option<&str>, bytes: &[u8]) -> bool {
    if filename.is_some_and(|f| f.to_ascii_lowercase().ends_with(".safetensors")) {
        return true;
    }
    let Some(header) = bytes.get(..8).and_then(|b| b.try_into().ok()).map(u64::from_le_bytes)
    else {
        return false;
    };
    header <= 100 * 1024 * 1024 && bytes.get(8) == Some(&b'{')
}

/// A voice name becomes a file name in the voice directory, so it must be one on Windows too.
fn validate_name(name: &str) -> Result<(), String> {
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(format!("voice name is longer than {MAX_NAME_CHARS} characters"));
    }
    if name.eq_ignore_ascii_case("default") {
        return Err("'default' is reserved for the default voice; choose another name".into());
    }
    if name.chars().any(char::is_control) {
        return Err("voice name contains a control character".into());
    }
    if name.chars().any(|c| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')) {
        return Err(
            "voice name contains a character that cannot be in a file name: < > : \" / \\ | ? *"
                .into(),
        );
    }
    if name == "." || name == ".." || name.ends_with('.') || name.ends_with(' ') {
        return Err("voice name cannot be '.' or '..', or end with a dot or a space".into());
    }
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        return Err(format!("voice name '{name}' is a reserved Windows file name"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_checked_for_files_and_reserved_words() {
        assert!(validate_name("my-voice").is_ok());
        assert!(validate_name("Captain Silas Blackwater").is_ok());
        assert!(validate_name("default").is_err());
        assert!(validate_name("DEFAULT").is_err());
        assert!(validate_name("a/b").is_err());
        assert!(validate_name("a:b").is_err());
        assert!(validate_name("..").is_err());
        assert!(validate_name("CON").is_err());
        assert!(validate_name("con.txt").is_err());
        assert!(validate_name(&"x".repeat(65)).is_err());
        assert!(validate_name("tab\there").is_err());
    }

    #[test]
    fn safetensors_are_recognised_by_name_or_header() {
        let mut header = 2u64.to_le_bytes().to_vec();
        header.extend_from_slice(b"{}");
        assert!(is_safetensors(Some("voice.safetensors"), b"not audio"));
        assert!(is_safetensors(Some("voice.bin"), &header));
        assert!(!is_safetensors(Some("voice.wav"), b"RIFF....WAVE"));
        assert!(!is_safetensors(None, b"RIFF"));
    }
}
