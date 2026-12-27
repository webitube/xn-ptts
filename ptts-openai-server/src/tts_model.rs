//! Register the server's voices and hold the loaded model and request defaults.

use crate::compat::{Aliases, Compat};
use anyhow::{Context as _, Result};
use ptts::comp::{GainConfig, LimiterConfig, ModuleConfig};
use ptts::preprocess::{Normalize, Rules};
use ptts::synth::{DeviceKind, Quant, Synth};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[path = "../../ptts-server-common/catalog.rs"]
mod catalog;

/// The loaded model and the request defaults, shared by every request.
#[derive(Clone)]
pub struct TtsApp(Arc<Inner>);

pub struct Inner {
    /// The loaded model. Locked so a voice can be registered at runtime; readers hold it only
    /// while a generation is set up, not while it streams.
    pub synth: std::sync::RwLock<Synth>,
    pub requests: Arc<tokio::sync::Semaphore>,
    /// Set when the model is swapped out: in-flight requests stop and release their slot.
    pub cancel: Arc<AtomicBool>,
    /// The number of request slots, so a swap can wait for all of them.
    pub max_concurrent: usize,
    /// The checkpoint that loaded: its repo id, or for a local config the name of its folder.
    pub model_name: String,
    /// Where the checkpoint is from: its Hub page, or this repository for a local folder.
    pub model_url: String,
    /// How text is normalized. Wyoming lists the voices in its language.
    pub normalize: Normalize,
    /// The rewrites of a request that names its own language.
    pub rewrites: Rules,
    /// Registered voice names, sorted. Replaced when a voice is added at runtime.
    pub voices: std::sync::RwLock<Vec<String>>,
    /// The language the voice catalog gives each of its voices served, by voice name.
    pub voice_languages: HashMap<String, String>,
    /// The voice of requests that name none, or name `default`: `--voice`, else the
    /// checkpoint's.
    pub default_voice: String,
    /// Other names requests may give for those voices.
    pub aliases: Aliases,
    /// Accept a `speed` other than 1 and speak at the normal rate.
    pub ignore_speed: bool,
    pub seed_base: u64,
    pub sample_rate: u32,
    pub frame_size: u32,
}

impl std::ops::Deref for TtsApp {
    type Target = Inner;

    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl TtsApp {
    /// The loaded model, locked for reading.
    pub fn synth(&self) -> std::sync::RwLockReadGuard<'_, Synth> {
        self.synth.read().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The registered voice names, sorted.
    pub fn voice_names(&self) -> Vec<String> {
        self.voices.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }
}

/// The audio modules that apply `--gain-db`: none at 0 dB, a gain alone when it lowers the
/// level, and a gain followed by a limiter at -1 dBFS when it raises it, so that peaks the gain
/// pushes over the ceiling are turned down rather than clipped.
fn output_level(gain_db: f32) -> Result<Vec<ModuleConfig>> {
    anyhow::ensure!(gain_db.is_finite(), "--gain-db must be a number, got {gain_db}");
    let mut modules = Vec::new();
    if gain_db != 0.0 {
        modules.push(ModuleConfig::Gain(GainConfig { gain_db }));
    }
    if gain_db > 0.0 {
        modules.push(ModuleConfig::Limiter(LimiterConfig {
            lookahead_ms: 5.0,
            headroom_db: 1.0,
            release_ms: 50.0,
        }));
    }
    Ok(modules)
}

/// Load the model named by `model`. The source is required.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub async fn load(
    model: &str,
    voice_dir: Option<&std::path::PathBuf>,
    voice_catalog: Option<&str>,
    default_voice: Option<&str>,
    device: DeviceKind,
    quant: Quant,
    temperature: f32,
    seed_base: u64,
    normalize: Normalize,
    rewrites: Rules,
    conditions: &[(String, String)],
    gain_db: f32,
    max_concurrent_requests: std::num::NonZeroUsize,
    compat: &Compat,
) -> Result<TtsApp> {
    let (m, source) =
        crate::startup::locate_tts(model, quant, device, max_concurrent_requests).await?;
    load_located(
        m,
        source,
        voice_dir,
        voice_catalog,
        default_voice,
        device,
        temperature,
        seed_base,
        normalize,
        rewrites,
        conditions,
        gain_db,
        max_concurrent_requests,
        compat,
    )
    .await
}

/// Load an already located checkpoint.
#[allow(clippy::too_many_arguments)]
async fn load_located(
    m: ptts::checkpoint::Checkpoint,
    source: crate::startup::ModelSource,
    voice_dir: Option<&std::path::PathBuf>,
    voice_catalog: Option<&str>,
    default_voice: Option<&str>,
    device: DeviceKind,
    temperature: f32,
    seed_base: u64,
    normalize: Normalize,
    rewrites: Rules,
    conditions: &[(String, String)],
    gain_db: f32,
    max_concurrent_requests: std::num::NonZeroUsize,
    compat: &Compat,
) -> Result<TtsApp> {
    let post_process = output_level(gain_db)?;
    let extra = catalog::discover(&m.config, normalize.as_str(), voice_dir, voice_catalog).await?;
    let frame_rate = m.config.mimi.frame_rate;
    let mut builder = m
        .builder(normalize)
        .device(device)
        .temperature(temperature)
        .concurrent_generations(max_concurrent_requests.get());
    for (name, value) in conditions {
        builder = builder.condition(name, value);
    }
    let mut synth = builder.post_process(post_process).build()?;
    m.register_voices(&mut synth);
    // Additional user voices remain optional and override names from the checkpoint.
    let mut voices_missing = extra.missing;
    let mut voice_languages = HashMap::new();
    let files = extra.files.into_iter().map(|(voice, path)| {
        if let Some(language) = voice.language {
            voice_languages.insert(voice.name.clone(), language);
        }
        (voice.name, path)
    });
    for (name, path) in extra.directory.into_iter().chain(files) {
        if let Err(e) = synth.add_voice_file(&name, &path) {
            tracing::warn!(voice = %name, error = %e, "failed to load additional voice embedding");
            voices_missing = true;
        }
    }
    for (entry, voice) in extra.aliases {
        synth.add_voice_alias(&entry.name, &voice)?;
    }

    let voices = synth.voices();
    let default_voice =
        pick_default_voice(default_voice, &voices, voices_missing, || synth.default_voice())?;
    let aliases = Aliases::new(compat, &voices)?;
    let sample_rate = synth.sample_rate();
    let frame_size = (sample_rate as f64 / frame_rate).round() as u32;
    tracing::info!(
        device = %synth.device_name(),
        weights = %synth.quant().as_str(),
        num_voices = voices.len(),
        %default_voice,
        lang = normalize.as_str(),
        "model loaded"
    );

    Ok(TtsApp(Arc::new(Inner {
        synth: std::sync::RwLock::new(synth),
        requests: Arc::new(tokio::sync::Semaphore::new(max_concurrent_requests.get())),
        cancel: Arc::new(AtomicBool::new(false)),
        max_concurrent: max_concurrent_requests.get(),
        model_name: source.name().to_owned(),
        model_url: source.url(),
        normalize,
        rewrites,
        voice_languages: voice_languages.into_iter().filter(|(v, _)| voices.contains(v)).collect(),
        voices: std::sync::RwLock::new(voices),
        default_voice,
        aliases,
        ignore_speed: compat.ignore_speed,
        seed_base,
        sample_rate,
        frame_size,
    })))
}

/// The settings a reload reuses: everything except the model and its language.
pub struct TtsLoader {
    pub device: DeviceKind,
    pub quant: Quant,
    pub voice_dir: Option<PathBuf>,
    pub voice_catalog: Option<String>,
    pub default_voice: Option<String>,
    pub temperature: f32,
    pub seed_base: u64,
    pub rewrites: Rules,
    /// The language `--lang` names, used when a model lists several languages.
    pub base_normalize: Normalize,
    pub conditions: Vec<(String, String)>,
    pub gain_db: f32,
    pub max_concurrent_requests: std::num::NonZeroUsize,
    pub compat: Compat,
    /// Folder of local checkpoints the UI can switch to.
    pub models_dir: PathBuf,
}

impl TtsLoader {
    /// Where cloned voices are saved: `--voice-dir`, else `<models-dir>/voices`.
    pub fn cloned_voices_dir(&self) -> PathBuf {
        self.voice_dir.clone().unwrap_or_else(|| self.models_dir.join("voices"))
    }

    /// Load `model`, normalizing as `lang` when given, else as the model's only language,
    /// else as `--lang`.
    pub async fn load(&self, model: &str, lang: Option<&str>) -> Result<TtsApp> {
        let (m, source) = crate::startup::locate_tts(
            model,
            self.quant,
            self.device,
            self.max_concurrent_requests,
        )
        .await?;
        let normalize = match lang {
            Some(lang) => lang.parse::<Normalize>()?.with_rules(self.rewrites),
            None => match m.config.languages.as_slice() {
                [only] => only.parse::<Normalize>()?.with_rules(self.rewrites),
                _ => self.base_normalize,
            },
        };
        // Cloned voices are saved to `<models-dir>/voices` when --voice-dir is not set, so load
        // them from there too. A missing folder is not an error, and not worth a warning.
        let default_dir = self.models_dir.join("voices");
        let voice_dir =
            self.voice_dir.as_ref().or_else(|| default_dir.is_dir().then_some(&default_dir));
        load_located(
            m,
            source,
            voice_dir,
            self.voice_catalog.as_deref(),
            self.default_voice.as_deref(),
            self.device,
            self.temperature,
            self.seed_base,
            normalize,
            self.rewrites,
            &self.conditions,
            self.gain_db,
            self.max_concurrent_requests,
            &self.compat,
        )
        .await
    }
}

/// The loaded model, swappable at runtime, and the settings a reload reuses.
#[derive(Clone)]
pub struct TtsManager(Arc<ManagerInner>);

struct ManagerInner {
    slot: tokio::sync::RwLock<Option<TtsApp>>,
    loader: TtsLoader,
}

impl TtsManager {
    pub fn new(app: Option<TtsApp>, loader: TtsLoader) -> Self {
        Self(Arc::new(ManagerInner { slot: tokio::sync::RwLock::new(app), loader }))
    }

    /// The loaded model, cloned out of the lock. `None` when the server serves no TTS.
    pub async fn current(&self) -> Option<TtsApp> {
        self.0.slot.read().await.clone()
    }

    pub fn loader(&self) -> &TtsLoader {
        &self.0.loader
    }

    /// Unload the current model, cancelling its in-flight requests, and load `model`.
    /// Requests wait for the new model while this runs. On failure the old model is restored.
    pub async fn swap(&self, model: &str, lang: Option<&str>) -> Result<TtsApp> {
        let mut guard = self.0.slot.write().await;
        let old = guard.take();
        if let Some(old) = &old {
            old.cancel.store(true, Ordering::Relaxed);
            let sem = old.requests.clone();
            let mut held = Vec::new();
            while held.len() < old.max_concurrent {
                let want = (old.max_concurrent - held.len()).min(u32::MAX as usize) as u32;
                match sem.acquire_many(want).await {
                    Ok(permit) => held.push(permit),
                    Err(_) => break,
                }
            }
            drop(held);
        }
        match self.0.loader.load(model, lang).await {
            Ok(app) => {
                *guard = Some(app.clone());
                drop(old);
                Ok(app)
            }
            Err(e) => {
                if let Some(old) = &old {
                    old.cancel.store(false, Ordering::Relaxed);
                }
                *guard = old;
                Err(e)
            }
        }
    }
}

/// The voice of requests that name none: `requested` (`--voice`) matched as a request's `voice`
/// is, else the checkpoint's own. An unknown name is an error, so a typo stops the server,
/// unless `voices_missing` says a voice failed to load: then it may be that one, and the server
/// starts in the checkpoint's voice rather than failing until the network is back.
fn pick_default_voice(
    requested: Option<&str>,
    voices: &[String],
    voices_missing: bool,
    checkpoint: impl FnOnce() -> Option<String>,
) -> Result<String> {
    let checkpoint = || checkpoint().context("no voice embeddings found in model");
    match requested.map(|name| crate::compat::resolve(name, voices)) {
        Some(Ok(Some(voice))) => Ok(voice),
        Some(Err(e)) if voices_missing => {
            let voice = checkpoint()?;
            tracing::warn!(
                "--voice: {e}. Some voices failed to load, so speaking in {voice} until a \
                 restart finds it"
            );
            Ok(voice)
        }
        Some(Err(e)) => anyhow::bail!("--voice: {e}"),
        // Not set, or `default`.
        Some(Ok(None)) | None => checkpoint(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_voice_flag_matches_in_any_case_and_refuses_unknown_names() {
        let voices = vec!["Jette".to_string(), "marius".to_string()];
        let pick = |requested, missing| {
            pick_default_voice(requested, &voices, missing, || Some("marius".to_string()))
        };
        assert_eq!(pick(Some("jette"), false).unwrap(), "Jette");
        assert_eq!(pick(Some("Default"), false).unwrap(), "marius");
        assert_eq!(pick(None, false).unwrap(), "marius");
        let err = pick(Some("Annika"), false).unwrap_err().to_string();
        assert!(err.contains("'Annika'") && err.contains("Jette"), "{err}");
        // Annika may be a catalog voice that could not be downloaded.
        assert_eq!(pick(Some("Annika"), true).unwrap(), "marius");
        assert!(pick_default_voice(None, &[], false, || None).is_err());
    }

    #[test]
    fn gain_raises_the_level_without_clipping() {
        assert!(output_level(0.0).unwrap().is_empty());
        assert!(output_level(f32::NAN).is_err());
        assert_eq!(output_level(-3.0).unwrap().len(), 1);

        // A 440 Hz tone peaking at -3 dBFS, raised by 6 dB: the limiter holds it at -1 dBFS.
        let rate = 24000;
        let peak = 10f32.powf(-3.0 / 20.0);
        let tone = |i: usize| (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * peak;
        let mut pcm: Vec<f32> = (0..rate as usize).map(tone).collect();
        use ptts::comp::AudioModule;
        let mut chain = ptts::comp::Chain::from_modules(rate, &output_level(6.0).unwrap());
        chain.process(&mut pcm);
        let ceiling = 10f32.powf(-1.0 / 20.0);
        assert!(pcm.iter().all(|x| x.abs() <= ceiling + 1e-6));
        // Past the limiter's attack, the tone is louder than it went in.
        let out_peak = pcm[rate as usize / 2..].iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(out_peak > peak * 1.2, "{out_peak} vs {peak}");
    }
}

#[cfg(test)]
mod checkpoint_tests {
    use super::*;
    use ptts::checkpoint::{Checkpoint, ResolveOptions};

    #[tokio::test]
    #[ignore = "requires PTTS_TEST_MODEL pointing to a private q8 checkpoint"]
    async fn private_checkpoint_loads_with_the_shared_default_voice() {
        let path = std::path::PathBuf::from(
            std::env::var("PTTS_TEST_MODEL").expect("set PTTS_TEST_MODEL"),
        );
        let checkpoint =
            Checkpoint::resolve(&path, ResolveOptions { quant: Quant::Q80, weights: None })
                .unwrap();
        let suffix =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let extra_dir =
            std::env::temp_dir().join(format!("ptts-extra-voices-{}-{suffix}", std::process::id()));
        std::fs::create_dir(&extra_dir).unwrap();
        std::fs::write(extra_dir.join("invalid.safetensors"), b"unreadable optional voice")
            .unwrap();
        let loaded = load(
            path.to_str().unwrap(),
            Some(&extra_dir),
            None,
            None,
            DeviceKind::Cpu,
            Quant::Q80,
            0.3,
            7,
            Normalize::OFF,
            Rules::NONE,
            &[],
            0.0,
            std::num::NonZeroUsize::new(1).unwrap(),
            &Default::default(),
        )
        .await;
        std::fs::remove_dir_all(extra_dir).unwrap();
        let state = loaded.unwrap();
        assert!(!state.voice_names().iter().any(|v| v == "invalid"));
        assert_eq!(state.synth().quant(), checkpoint.quant);
        assert_eq!(state.sample_rate, checkpoint.config.mimi.sample_rate as u32);
        let audio = state.synth().say("Hello from Phonon.").unwrap();
        assert!(audio.len() > state.sample_rate as usize / 4);
        assert!(audio.iter().all(|x| x.is_finite()));
        assert!(audio.iter().any(|x| x.abs() > 0.01));
    }
}
