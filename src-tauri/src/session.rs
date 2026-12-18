use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};

use crate::asr::{AsrEngine, TARGET_SAMPLE_RATE};
use crate::audio::{self, CaptureHandle, SILENCE_RMS};
use crate::config::{
    effective_target_lang, AsrConfig, AsrModelTier, EngineType, MtModelTier, SessionConfig,
    TranslateConfig, TranslateEngine, ZhScript,
};
use crate::error::CmdError;
use crate::i18n::{tf, tr, Key};
use crate::language_guard::LanguageAlert;
use crate::library;
use crate::models::catalog;
use crate::paths;
use crate::session_core::{CoreConfig, CoreOutcome, SessionCore};
use crate::session_recorder::RecorderHandle;
use crate::transcript::{MarkdownMeta, SegmentState, TranscriptSegment, TranslationState};
use crate::translate::queue::JobQueue;
use crate::translate::Translator;

const TRANSLATE_QUEUE_CAPACITY: usize = 32;

pub(crate) fn create_translator(
    roots: &paths::ModelSearchRoots,
    cfg: &TranslateConfig,
) -> Result<Box<dyn Translator>, String> {
    let engine: Box<dyn Translator> = match cfg.engine {
        TranslateEngine::LocalNmt => {
            let entry = catalog::mt_entry(cfg.mt_model_tier);
            let resolved = paths::locate_mt_root(roots, entry)?;
            tracing::info!(
                via = resolved.via.as_str(),
                path = %resolved.path.display(),
                model = %entry.id,
                "translation model directory"
            );
            let missing = paths::missing_mt_files(&resolved.path, entry)?;
            if !missing.is_empty() {
                return Err(tf(
                    Key::TranslateSessionModelMissing,
                    &[
                        &entry.localized_title(),
                        &resolved.path.display().to_string(),
                        &missing.join(", "),
                    ],
                ));
            }
            match entry.mt_format() {
                Some(catalog::MtFormat::Marian) => {
                    Box::new(crate::translate::local_nmt::LocalNmt::new(resolved.path))
                }
                Some(catalog::MtFormat::Nllb) => {
                    Box::new(crate::translate::nllb::NllbTranslator::new(resolved.path))
                }
                Some(catalog::MtFormat::Lmt) => Box::new(
                    crate::translate::lmt::LmtTranslator::new(resolved.path, cfg.mt_model_tier),
                ),
                None => return Err(tf(Key::TranslateEngineNotWired, &[&entry.id])),
            }
        }
        TranslateEngine::MacTranslation => {
            #[cfg(target_os = "macos")]
            {
                Box::new(crate::translate::mac_translation::MacTranslator::new())
            }
            #[cfg(not(target_os = "macos"))]
            {
                return Err(tf(Key::TranslateEngineNotWired, &[cfg.engine.as_str()]));
            }
        }
        TranslateEngine::Mock => {
            let fail_every = std::env::var(crate::translate::mock::ENV_FAIL_EVERY)
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            Box::new(crate::translate::mock::MockTranslator::new(
                crate::translate::mock::DEFAULT_DELAY,
                fail_every,
            ))
        }
        TranslateEngine::Off => Box::new(crate::translate::mock::MockTranslator::new(
            std::time::Duration::ZERO,
            0,
        )),
        TranslateEngine::RemoteApi => {
            return Err(tf(Key::TranslateEngineNotWired, &[cfg.engine.as_str()]));
        }
    };

    Ok(engine)
}

#[derive(Debug, PartialEq)]
struct TranslatorKey {
    engine: TranslateEngine,
    mt_tier: MtModelTier,
    source_lang: String,
    target_lang: String,
    zh_script: ZhScript,
    model_dir: Option<PathBuf>,
}

struct CachedTranslator {
    key: TranslatorKey,
    translator: Arc<Mutex<Box<dyn Translator>>>,
}

static TRANSLATOR_CACHE: Mutex<Option<CachedTranslator>> = Mutex::new(None);

fn translator_key(
    roots: &paths::ModelSearchRoots,
    cfg: &TranslateConfig,
) -> Result<TranslatorKey, String> {
    let model_dir = if cfg.engine == TranslateEngine::LocalNmt {
        Some(paths::locate_mt_root(roots, catalog::mt_entry(cfg.mt_model_tier))?.path)
    } else {
        None
    };
    Ok(TranslatorKey {
        engine: cfg.engine,
        mt_tier: cfg.mt_model_tier,
        source_lang: cfg.source_lang.clone(),
        target_lang: cfg.target_lang.clone(),
        zh_script: cfg.zh_script,
        model_dir,
    })
}

fn cached_translator(key: &TranslatorKey) -> Option<Arc<Mutex<Box<dyn Translator>>>> {
    let slot = TRANSLATOR_CACHE
        .lock()
        .expect("translator cache mutex poisoned");
    slot.as_ref()
        .filter(|cached| &cached.key == key)
        .map(|cached| Arc::clone(&cached.translator))
}

fn evict_translator() {
    let cached = TRANSLATOR_CACHE
        .lock()
        .expect("translator cache mutex poisoned")
        .take();
    if let Some(cached) = cached {
        cached
            .translator
            .lock()
            .expect("translator mutex poisoned")
            .shutdown();
    }
}

fn translator_for(
    roots: &paths::ModelSearchRoots,
    cfg: &TranslateConfig,
) -> Result<Arc<Mutex<Box<dyn Translator>>>, CmdError> {
    let key = translator_key(roots, cfg)?;
    if let Some(translator) = cached_translator(&key) {
        tracing::info!(engine = cfg.engine.as_str(), "translation engine cache hit");
        return Ok(translator);
    }

    evict_translator();
    let mut translator = create_translator(roots, cfg)?;
    translator.init(cfg).map_err(translate_init_error)?;
    let translator = Arc::new(Mutex::new(translator));
    *TRANSLATOR_CACHE
        .lock()
        .expect("translator cache mutex poisoned") = Some(CachedTranslator {
        key,
        translator: Arc::clone(&translator),
    });
    Ok(translator)
}

fn translate_init_error(e: crate::translate::TranslateError) -> CmdError {
    let message = tf(Key::SessionTranslateInitFailed, &[&e.to_string()]);
    match e {
        crate::translate::TranslateError::PlatformUnavailable(_) => CmdError::Settings {
            pane: "translation",
            message,
        },
        _ => CmdError::Failed(message),
    }
}

pub const EVENT_SEGMENTS: &str = "transcript://segments";
pub const EVENT_TASK_STATE: &str = "transcript://state";
pub const EVENT_AUDIO: &str = "transcript://audio";
pub const EVENT_LEVEL: &str = "transcript://level";
pub const EVENT_LANGUAGE_MISMATCH: &str = "transcript://language-mismatch";
pub const EVENT_DEVICE_FALLBACK: &str = "transcript://device-fallback";
pub const EVENT_ECHO_RISK: &str = "transcript://echo-risk";
pub const EVENT_SAVED: &str = "transcript://saved";

const FIRST_TEXT_BUDGET_MS: u128 = 200;

#[typeshare::typeshare]
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioStatus {
    pub silent: bool,
    pub rms: f64,
    pub segments: u32,
}

const EMIT_INTERVAL: Duration = Duration::from_millis(100);

const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);

const LEVEL_INTERVAL: Duration = Duration::from_millis(200);

#[typeshare::typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskStatus {
    #[default]
    Ready,
    Capturing,
    Error,
}

struct RunningSession {
    capture: CaptureHandle,
    engine: Arc<Mutex<Box<dyn AsrEngine>>>,
    device: String,
    device_sample_rate: u32,
    source: audio::AudioSourceKind,
    asr_tier: AsrModelTier,
    asr_engine: EngineType,
    translate_engine: TranslateEngine,
    mt_tier: MtModelTier,
    meta: MarkdownMeta,
    recorder: RecorderHandle,

    queue: Arc<JobQueue>,
    events: Sender<UiEvent>,
}

struct QueueGuard {
    queue: Option<Arc<JobQueue>>,
}

impl QueueGuard {
    fn new(queue: Arc<JobQueue>) -> Self {
        Self { queue: Some(queue) }
    }

    fn disarm(&mut self) {
        self.queue = None;
    }
}

impl Drop for QueueGuard {
    fn drop(&mut self) {
        if let Some(queue) = self.queue.take() {
            queue.close();
        }
    }
}

pub(crate) enum UiEvent {
    Status(TaskStatus),
    Level(f64),
    Audio(AudioStatus),
    Segments(Vec<TranscriptSegment>),
    LanguageMismatch(LanguageAlert),
    EchoRisk(bool),
    Saved(String),
    DeviceFallback(DeviceFallbackEvent),
}

#[typeshare::typeshare]
#[derive(Debug, Clone, serde::Serialize)]
pub struct DeviceFallbackEvent {
    pub requested: Vec<String>,
    pub actual: String,
}

static EVENT_SENDER: std::sync::OnceLock<Sender<UiEvent>> = std::sync::OnceLock::new();

pub fn init_emitter(app: &AppHandle) -> Result<(), String> {
    let (tx, rx) = std::sync::mpsc::channel::<UiEvent>();
    let app = app.clone();

    std::thread::Builder::new()
        .name("session-events".into())
        .spawn(move || {
            loop {
                let event = match rx.recv_timeout(Duration::from_secs(5)) {
                    Ok(event) => event,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => break,
                };

                let t0 = Instant::now();
                match event {
                    UiEvent::Status(status) => emit_status(&app, status),
                    UiEvent::Segments(segments) => emit_segments(&app, segments),
                    UiEvent::Level(level) => {
                        if let Err(e) = app.emit(EVENT_LEVEL, level) {
                            tracing::debug!("failed to broadcast level (no window listening): {e}");
                        }
                    }
                    UiEvent::Audio(status) => {
                        if let Err(e) = app.emit(EVENT_AUDIO, status) {
                            tracing::debug!("failed to broadcast audio status (no window listening): {e}");
                        }
                    }
                    UiEvent::LanguageMismatch(alert) => {
                        if let Err(e) = app.emit(EVENT_LANGUAGE_MISMATCH, alert) {
                            tracing::debug!("failed to broadcast language mismatch alert (no window listening): {e}");
                        }
                    }
                    UiEvent::EchoRisk(risk) => {
                        if let Err(e) = app.emit(EVENT_ECHO_RISK, risk) {
                            tracing::debug!("failed to broadcast echo risk notice (no window listening): {e}");
                        }
                    }
                    UiEvent::Saved(path) => {
                        if let Err(e) = app.emit(EVENT_SAVED, path) {
                            tracing::debug!("failed to broadcast saved transcript path (no window listening): {e}");
                        }
                    }
                    UiEvent::DeviceFallback(fallback) => {
                        if let Err(e) = app.emit(EVENT_DEVICE_FALLBACK, fallback) {
                            tracing::debug!("failed to broadcast device fallback notice (no window listening): {e}");
                        }
                    }
                }

                let ms = t0.elapsed().as_millis();
                if ms >= 300 {
                    tracing::warn!(ms, "event broadcast took too long");
                }
            }
            tracing::debug!("event thread exited");
        })
        .map_err(|e| tf(Key::SessionEventThreadStartFailed, &[&e.to_string()]))?;

    let _ = EVENT_SENDER.set(tx);
    Ok(())
}

fn events_sender() -> Result<Sender<UiEvent>, String> {
    EVENT_SENDER
        .get()
        .cloned()
        .ok_or_else(|| tr(Key::SessionEventThreadMissing).to_string())
}

enum TranslateCommand {
    Start {
        queue: Arc<JobQueue>,
        translator: Arc<Mutex<Box<dyn Translator>>>,
        core: Arc<Mutex<SessionCore>>,
        events: Sender<UiEvent>,
        recorder: RecorderHandle,
        source_lang: String,
        target_lang: String,
        glossary: crate::glossary::GlossaryStore,
    },
}

static TRANSLATE_TX: std::sync::OnceLock<Sender<TranslateCommand>> = std::sync::OnceLock::new();

pub fn init_translate_worker() -> Result<(), String> {
    let (tx, rx) = std::sync::mpsc::channel::<TranslateCommand>();
    std::thread::Builder::new()
        .name("translate-worker".into())
        .spawn(move || {
            while let Ok(TranslateCommand::Start {
                queue,
                translator,
                core,
                events,
                recorder,
                source_lang,
                target_lang,
                glossary,
            }) = rx.recv()
            {
                while let Some(job) = queue.pop_blocking() {
                    let result = {
                        let mut guard = translator.lock().expect("translator mutex poisoned");
                        crate::translate::glossary::translate_with_glossary(
                            &mut **guard,
                            &glossary,
                            &source_lang,
                            &target_lang,
                            &job.text,
                        )
                        .map_err(|e| e.to_string())
                    };

                    let outcome = {
                        let mut session = core.lock().expect("session core mutex poisoned");
                        session.on_translation(&job.segment_id, result)
                    };

                    let Some(seg) = outcome.changed.into_iter().next() else {
                        continue;
                    };
                    recorder.translation(&seg);
                    match seg.translation_state {
                        TranslationState::Done => {
                            tracing::info!(
                                "[translation] {}",
                                seg.translation.as_deref().unwrap_or("")
                            )
                        }
                        TranslationState::Failed => {
                            tracing::warn!(id = %seg.id, "[translation] failed; showing source text only for this segment")
                        }
                        _ => {}
                    }
                    let _ = events.send(UiEvent::Segments(vec![seg]));
                }
                tracing::info!("translate worker idle");
            }
            tracing::debug!("translate thread exited");
        })
        .map_err(|e| tf(Key::SessionTranslateThreadStartFailed, &[&e.to_string()]))?;
    let _ = TRANSLATE_TX.set(tx);
    Ok(())
}

#[typeshare::typeshare]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub status: TaskStatus,
    pub device: Option<String>,
    pub device_sample_rate: Option<u32>,
}

pub struct SessionState {
    core: Arc<Mutex<SessionCore>>,
    running: Mutex<Option<RunningSession>>,
    status: Mutex<TaskStatus>,
    started_at: Mutex<Option<Instant>>,
    first_text_logged: AtomicBool,
    audio_started_at: Arc<Mutex<Option<Instant>>>,
    teardown_active: AtomicBool,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            core: Arc::new(Mutex::new(SessionCore::default())),
            running: Mutex::new(None),
            status: Mutex::new(TaskStatus::default()),
            started_at: Mutex::new(None),
            first_text_logged: AtomicBool::new(false),
            audio_started_at: Arc::new(Mutex::new(None)),
            teardown_active: AtomicBool::new(false),
        }
    }
}

impl SessionState {
    fn note_first_text(&self, app: &AppHandle) {
        if self.first_text_logged.swap(true, Ordering::SeqCst) {
            return;
        }
        let t0 = *self
            .started_at
            .lock()
            .expect("session start mutex poisoned");
        let Some(t0) = t0 else {
            return;
        };
        let ms = t0.elapsed().as_millis();
        let within_budget = ms <= FIRST_TEXT_BUDGET_MS;
        if within_budget {
            tracing::info!(
                ms,
                budget = FIRST_TEXT_BUDGET_MS,
                "first text: within budget"
            );
        } else {
            tracing::warn!(
                ms,
                budget = FIRST_TEXT_BUDGET_MS,
                "first text: **over budget** (includes engine loading; models load when Start is clicked)"
            );
        }
        let asr_tier = self
            .running
            .lock()
            .expect("session running mutex poisoned")
            .as_ref()
            .map_or("unknown", |session| session.asr_tier.as_str());
        let segments = self
            .core
            .lock()
            .expect("session core mutex poisoned")
            .segment_count() as u64;
        crate::telemetry::track(
            app,
            "first_transcript",
            Some(serde_json::json!({
                "latency_bucket": crate::telemetry::first_text_bucket(ms as u64),
                "within_budget": if within_budget { 1 } else { 0 },
                "segments": segments,
                "asr_model_tier": asr_tier,
            })),
        );
    }
}

impl SessionState {
    pub fn status(&self) -> TaskStatus {
        *self.status.lock().expect("session status mutex poisoned")
    }

    fn set_status(&self, s: TaskStatus) {
        *self.status.lock().expect("session status mutex poisoned") = s;
    }

    pub fn snapshot(&self) -> Vec<TranscriptSegment> {
        self.core
            .lock()
            .expect("session core mutex poisoned")
            .snapshot()
    }

    pub fn is_running(&self) -> bool {
        self.running
            .lock()
            .expect("session running mutex poisoned")
            .is_some()
    }

    pub(crate) fn wait_until_idle(&self, timeout: Duration) -> bool {
        let limit = timeout.as_millis() as u64;
        let mut waited_ms = 0u64;
        while self.teardown_active.load(Ordering::SeqCst) && waited_ms < limit {
            std::thread::sleep(Duration::from_millis(100));
            waited_ms += 100;
        }
        let idle = !self.teardown_active.load(Ordering::SeqCst);
        if waited_ms > 0 {
            tracing::info!(
                ms = waited_ms,
                "waiting for previous session teardown to finish"
            );
        }
        idle
    }

    pub fn info(&self) -> SessionInfo {
        let guard = self.running.lock().expect("session running mutex poisoned");
        let status = self.status();
        match guard.as_ref() {
            Some(r) => SessionInfo {
                status,
                device: Some(r.device.clone()),
                device_sample_rate: Some(r.device_sample_rate),
            },
            None => SessionInfo {
                status,
                device: None,
                device_sample_rate: None,
            },
        }
    }
}

impl std::fmt::Debug for SessionState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionState")
            .field("status", &self.status())
            .field("running", &self.is_running())
            .field("segments", &self.snapshot().len())
            .finish()
    }
}

pub fn start(
    app: &AppHandle,
    cfg: SessionConfig,
    source: audio::AudioSourceKind,
    devices: audio::DeviceSelection,
    record_audio: bool,
) -> Result<audio::DeviceSelection, CmdError> {
    let mut cfg = cfg;
    let prefs = crate::prefs::load(app);
    cfg.translate.mt_model_tier = prefs.mt_model_tier;
    let target_lang = effective_target_lang(
        cfg.translate.engine,
        cfg.translate.mt_model_tier,
        &cfg.translate.source_lang,
        &cfg.translate.target_lang,
    )
    .to_owned();
    cfg.translate.target_lang = target_lang;

    tracing::info!("start: command received");
    let state = app.state::<SessionState>();

    if state.is_running() {
        return Err(tr(Key::SessionAlreadyCapturing).into());
    }

    if !state.wait_until_idle(Duration::from_secs(5)) {
        return Err(tr(Key::SessionTeardownBusy).into());
    }

    if cfg.translate.engine == TranslateEngine::LocalNmt && !crate::cpu::ct2_usable() {
        return Err(tr(Key::TranslateCpuUnsupported).into());
    }

    let t0 = Instant::now();
    *state
        .started_at
        .lock()
        .expect("session start mutex poisoned") = Some(t0);
    state.first_text_logged.store(false, Ordering::SeqCst);
    *state
        .audio_started_at
        .lock()
        .expect("audio start mutex poisoned") = None;

    let roots = paths::search_roots(app);
    let library = paths::library(app)
        .ok_or_else(|| CmdError::Failed(tf(Key::SessionLibraryDirMissing, &[])))?;

    let (mut engine, engine_cfg): (Box<dyn AsrEngine>, AsrConfig) = match cfg.asr.engine_type {
        EngineType::MacNative => {
            let engine_cfg = AsrConfig {
                model_dir: None,
                source_lang: cfg.translate.source_lang.clone(),
                ..cfg.asr.clone()
            };
            (
                Box::new(crate::asr::mac_native::MacNativeAdapter::new()),
                engine_cfg,
            )
        }
        EngineType::LocalStreaming => {
            let asr_entry = catalog::asr_entry(prefs.asr_model_tier);
            let asr_dir = if let Some(custom) = cfg
                .asr
                .model_dir
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let dir = dunce::simplified(std::path::Path::new(custom)).to_path_buf();
                if !dir.is_dir() {
                    return Err(
                        tf(Key::SessionCustomAsrMissing, &[&dir.display().to_string()]).into(),
                    );
                }
                let missing = paths::missing_asr_files(&dir, asr_entry)?;
                if !missing.is_empty() {
                    return Err(tf(
                        Key::SessionCustomAsrIncomplete,
                        &[&dir.display().to_string(), &missing.join(", ")],
                    )
                    .into());
                }
                tracing::info!(path = %dir.display(), "using custom ASR model directory");
                dir
            } else {
                let resolved = paths::locate_asr(&roots, prefs.asr_model_tier)?;
                tracing::info!(
                    tier = prefs.asr_model_tier.as_str(),
                    via = resolved.via.as_str(),
                    path = %resolved.path.display(),
                    "session using ASR model"
                );
                let missing = paths::missing_asr_files(&resolved.path, asr_entry)?;
                if !missing.is_empty() {
                    return Err(tf(
                        Key::SessionAsrModelIncomplete,
                        &[
                            &asr_entry.localized_title(),
                            &resolved.path.display().to_string(),
                            &missing.join(", "),
                        ],
                    )
                    .into());
                }
                resolved.path
            };

            let engine: Box<dyn AsrEngine> = match asr_entry.asr_format() {
                Some(catalog::AsrFormat::Transducer) => {
                    Box::new(crate::asr::streaming::StreamingAdapter::new(asr_entry))
                }
                Some(catalog::AsrFormat::Qwen3Asr) => {
                    let vad = paths::vad_model_path(&roots)
                        .ok_or_else(|| tf(Key::AsrVadModelMissing, &[paths::VAD_MODEL_FILE]))?;
                    Box::new(crate::asr::offline::Qwen3OfflineAdapter::new(
                        vad, asr_entry,
                    ))
                }
                None => return Err(tf(Key::AsrInvalidConfig, &[&asr_entry.id]).into()),
            };
            let engine_cfg = AsrConfig {
                model_dir: Some(asr_dir.to_string_lossy().into_owned()),
                ..cfg.asr.clone()
            };
            (engine, engine_cfg)
        }
        other => {
            return Err(tf(Key::SessionEngineNotWired, &[other.as_str()]).into());
        }
    };
    engine
        .init(&engine_cfg)
        .map_err(|e| tf(Key::SessionAsrInitFailed, &[&e.to_string()]))?;
    tracing::info!(
        engine = cfg.asr.engine_type.as_str(),
        caps = ?engine.capabilities(),
        ms = t0.elapsed().as_millis(),
        "ASR engine ready"
    );

    let engine: Arc<Mutex<Box<dyn AsrEngine>>> = Arc::new(Mutex::new(engine));

    let translator = translator_for(&roots, &cfg.translate)?;

    let translate_enabled = cfg.translate.engine != TranslateEngine::Off;
    let meta = MarkdownMeta {
        id: uuid::Uuid::new_v4().to_string(),
        date: library::now_iso8601(),
        title: if record_audio {
            library::meeting_title_now()
        } else {
            library::session_title_now()
        },
        duration_ms: 0,
        language: cfg.translate.source_lang.clone(),
        target_language: if translate_enabled
            && crate::config::base_lang(&cfg.translate.target_lang)
                != crate::config::base_lang(&cfg.translate.source_lang)
        {
            Some(cfg.translate.target_lang.clone())
        } else {
            None
        },
        audio_source: Some(source.as_str().to_owned()),
        asr_engine: Some(cfg.asr.engine_type.as_str().to_owned()),
        translate_engine: Some(cfg.translate.engine.as_str().to_owned()),
    };
    let events = events_sender()?;
    let translate_tx = TRANSLATE_TX
        .get()
        .ok_or_else(|| tr(Key::SessionTranslateThreadMissing))?
        .clone();
    let recorder = RecorderHandle::start(
        library.clone(),
        &meta,
        prefs.debug_dump,
        library::now_ms(),
        record_audio,
    );
    {
        let mut core = state.core.lock().expect("session core mutex poisoned");
        *core = SessionCore::new(CoreConfig {
            source_lang: cfg.translate.source_lang.clone(),
            translate_enabled,
        });
    }
    let queue = Arc::new(JobQueue::new(TRANSLATE_QUEUE_CAPACITY));
    let mut queue_guard = QueueGuard::new(Arc::clone(&queue));
    let _ = events.send(UiEvent::Segments(Vec::new()));
    if translate_tx
        .send(TranslateCommand::Start {
            queue: Arc::clone(&queue),
            translator: Arc::clone(&translator),
            core: Arc::clone(&state.core),
            events: events.clone(),
            recorder: recorder.clone(),
            source_lang: cfg.translate.source_lang.clone(),
            target_lang: cfg.translate.target_lang.clone(),
            glossary: crate::glossary::GlossaryStore::new(library.data_dir()),
        })
        .is_err()
    {
        recorder.cancel();
        return Err(tr(Key::SessionTranslateThreadExited).to_string().into());
    }

    let caps = translator
        .lock()
        .expect("translator mutex poisoned")
        .capabilities();
    tracing::info!(
        engine = cfg.translate.engine.as_str(),
        ?caps,
        ms = t0.elapsed().as_millis(),
        "translation engine ready"
    );

    if source == audio::AudioSourceKind::Mix {
        let route = audio::route::current_output_route();
        let echo_risk = route == audio::OutputRoute::Speakers;
        tracing::info!(route = ?route, echo_risk, "mix audio output route detected");
        recorder.event(
            "output_route",
            serde_json::json!({ "route": format!("{route:?}"), "echoRisk": echo_risk }),
        );
        let _ = events.send(UiEvent::EchoRisk(echo_risk));
    }

    let live_speaker = if crate::overlay::config(app).show_speaker {
        let store = crate::voiceprint::VoicePrintStore::new(library.data_dir());
        if store.load().is_empty() {
            tracing::info!("live speaker identification skipped: no voiceprints stored");
            None
        } else {
            match crate::diarization::resolve_embedding_model(&roots) {
                Ok(model) => Some((model, store)),
                Err(e) => {
                    tracing::warn!("live speaker identification disabled: {e}");
                    None
                }
            }
        }
    } else {
        None
    };
    if live_speaker.is_some() {
        tracing::info!("live speaker identification enabled");
    }
    let speaker_ctx = live_speaker;
    let mut speaker_ring = speaker_ctx
        .as_ref()
        .map(|_| crate::speaker::AudioRing::new());
    let mut speaker_seen: HashSet<String> = HashSet::new();

    let core_for_sink = Arc::clone(&state.core);
    let engine_for_sink = Arc::clone(&engine);
    let queue_for_sink = Arc::clone(&queue);
    let events_for_sink = events.clone();
    let recorder_for_sink = recorder.clone();

    let mut last_emit = Instant::now()
        .checked_sub(EMIT_INTERVAL)
        .unwrap_or_else(Instant::now);
    let mut pending: Vec<TranscriptSegment> = Vec::new();

    let mut last_beat = Instant::now();
    let mut energy = 0.0f64;
    let mut energy_n = 0usize;
    let mut was_silent: Option<bool> = None;
    let mut last_level = Instant::now();
    let mut level_sq = 0.0f64;
    let mut level_n = 0usize;
    let mut level_emit_failed = false;

    tracing::info!("starting capture");
    let translate_source_is_zh = cfg.translate.source_lang.starts_with("zh");
    let zh_script = cfg.translate.zh_script;
    let audio_clock = Arc::clone(&state.audio_started_at);
    let capture = audio::start(source, &devices, move |chunk: &[f32]| {
        let audio_ms = {
            let mut clock = audio_clock.lock().expect("audio start mutex poisoned");
            let started = *clock.get_or_insert_with(Instant::now);
            started.elapsed().as_millis() as u64
        };

        let sum_sq = chunk.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>();
        let chunk_rms = audio::rms(sum_sq, chunk.len());
        let chunk_ms = (chunk.len() as u64 * 1000) / TARGET_SAMPLE_RATE as u64;
        recorder_for_sink.pcm(chunk);
        if let Some(ring) = speaker_ring.as_mut() {
            ring.push(chunk);
        }
        energy += sum_sq;
        energy_n += chunk.len();
        level_sq += sum_sq;
        level_n += chunk.len();

        if last_level.elapsed() >= LEVEL_INTERVAL {
            let level = audio::rms(level_sq, level_n);
            if events_for_sink.send(UiEvent::Level(level)).is_err() && !level_emit_failed {
                level_emit_failed = true;
                tracing::error!("event thread has exited; level updates will no longer be broadcast");
            }
            last_level = Instant::now();
            level_sq = 0.0;
            level_n = 0;
        }

        if last_beat.elapsed() >= HEARTBEAT_INTERVAL {
            let rms = audio::rms(energy, energy_n);
            let count = core_for_sink
                .lock()
                .expect("session core mutex poisoned")
                .segment_count();
            let silent = rms < SILENCE_RMS;

            if silent {
                let hint = if count > 0 {
                    "text has been transcribed already; there is probably just no audio right now (paused or silent passage), not necessarily a fault"
                } else if matches!(
                    source,
                    audio::AudioSourceKind::Loopback
                        | audio::AudioSourceKind::Mix
                        | audio::AudioSourceKind::App
                ) {
                    "no text transcribed yet. Make sure the player is outputting sound; if it is, check the Screen & System Audio Recording permission"
                } else {
                    "no text transcribed yet; the microphone may be unauthorized or in use, or the selected device is a virtual loopback"
                };

                if count > 0 {
                    if was_silent != Some(true) {
                        tracing::debug!(
                            rms = format!("{rms:.6}"),
                            segments = count,
                            source = source.as_str(),
                            "audio level near zero: {hint}"
                        );
                    }
                } else {
                    tracing::warn!(
                        rms = format!("{rms:.6}"),
                        segments = count,
                        source = source.as_str(),
                        "**audio level near zero**: {hint}"
                    );
                }
            } else {
                tracing::info!(
                    rms = format!("{rms:.4}"),
                    segments = count,
                    source = source.as_str(),
                    "heartbeat"
                );
            }

            recorder_for_sink.audio(rms, silent, count);

            if was_silent != Some(silent) {
                was_silent = Some(silent);
                let _ = events_for_sink.send(UiEvent::Audio(AudioStatus {
                    silent,
                    rms,
                    segments: count as u32,
                }));
            }

            last_beat = Instant::now();
            energy = 0.0;
            energy_n = 0;
        }

        let mut deltas = {
            let mut eng = engine_for_sink.lock().expect("engine mutex poisoned");
            match eng.feed_pcm(chunk) {
                Ok(d) => d,
                Err(e) => {
                    tracing::error!("engine failed to process audio: {e}");
                    return;
                }
            }
        };
        if translate_source_is_zh && zh_script == ZhScript::Traditional {
            for d in &mut deltas {
                d.text = crate::translate::script::to_traditional(&d.text);
            }
        }

        let (audio_alert, outcome) = {
            let mut core = core_for_sink
                .lock()
                .expect("session core mutex poisoned");
            let audio_alert = core.on_audio(chunk_rms, chunk_ms, audio_ms);
            let outcome = if deltas.is_empty() {
                None
            } else {
                Some(core.apply_deltas(deltas, audio_ms))
            };
            (audio_alert, outcome)
        };
        if let Some(alert) = &audio_alert {
            report_language_alert(alert, &events_for_sink, &recorder_for_sink);
        }
        let Some(outcome) = outcome else {
            return;
        };
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(e) => {
                tracing::error!("segment state machine rejected engine output: {e}");
                return;
            }
        };
        if let Some(alert) = &outcome.language_alert {
            report_language_alert(alert, &events_for_sink, &recorder_for_sink);
        }
        let CoreOutcome {
            changed, jobs, ..
        } = outcome;
        for seg in &changed {
            if seg.state != SegmentState::Partial {
                tracing::info!(
                    start_ms = seg.start_ms,
                    end_ms = seg.end_ms,
                    gap_ms = audio_ms as i128 - seg.end_ms as i128,
                    "[final] {}",
                    seg.text
                );
            }
            recorder_for_sink.segment(seg);
            if let (Some((model, store)), Some(ring)) = (&speaker_ctx, speaker_ring.as_ref()) {
                if seg.state == SegmentState::Final
                    && seg.speaker.is_none()
                    && speaker_seen.insert(seg.id.clone())
                {
                    let samples = ring.slice_ms(seg.start_ms, seg.end_ms);
                    let speech_seconds = samples.len() as f32 / TARGET_SAMPLE_RATE as f32;
                    if speech_seconds >= crate::voiceprint::LIVE_MIN_SPEECH_SECONDS {
                        crate::speaker::submit(crate::speaker::SpeakerJob {
                            segment_id: seg.id.clone(),
                            samples,
                            speech_seconds,
                            model: model.clone(),
                            voiceprints: store.clone(),
                            core: Arc::clone(&core_for_sink),
                            events: events_for_sink.clone(),
                            recorder: recorder_for_sink.clone(),
                        });
                    }
                }
            }
        }
        for job in jobs {
            let dropped = queue_for_sink.push(job);
            if let Some(d) = dropped {
                tracing::warn!(
                    dropped_ms = d.segment_id,
                    "translation queue overflowed; dropped oldest job (translation can't keep up in real time)"
                );
            }
        }
        pending.extend(changed);
        if last_emit.elapsed() >= EMIT_INTERVAL && !pending.is_empty() {
            let batch = coalesce(std::mem::take(&mut pending));
            let _ = events_for_sink.send(UiEvent::Segments(batch));
            last_emit = Instant::now();
        }
    })
    .map_err(|e| {
        recorder.cancel();
        tf(Key::SessionStartCaptureFailed, &[&e.to_string()])
    })?;

    if !capture.fell_back_from().is_empty() {
        let _ = events.send(UiEvent::DeviceFallback(DeviceFallbackEvent {
            requested: capture.fell_back_from().to_vec(),
            actual: capture.device_name().to_string(),
        }));
    }

    let effective = capture.effective_selection().clone();
    let device_name = capture.device_name().to_string();
    let device_sample_rate = capture.device_sample_rate();

    tracing::info!(
        device = %device_name,
        device_sample_rate,
        target_sample_rate = TARGET_SAMPLE_RATE,
        setup_ms = t0.elapsed().as_millis(),
        "transcription session started"
    );

    let _ = events.send(UiEvent::Status(TaskStatus::Capturing));

    *state
        .running
        .lock()
        .expect("session running mutex poisoned") = Some(RunningSession {
        capture,
        engine,
        device: device_name,
        device_sample_rate,
        source,
        asr_tier: prefs.asr_model_tier,
        asr_engine: cfg.asr.engine_type,
        translate_engine: cfg.translate.engine,
        mt_tier: cfg.translate.mt_model_tier,
        meta,
        recorder,
        queue,
        events,
    });
    queue_guard.disarm();
    state.set_status(TaskStatus::Capturing);
    crate::power::acquire("transcribing");

    crate::telemetry::track(
        app,
        "session_started",
        Some(serde_json::json!({
            "audio_source": source.as_str(),
            "translate_engine": cfg.translate.engine.as_str(),
            "translate_enabled": if cfg.translate.engine != TranslateEngine::Off { 1 } else { 0 },
            "source_lang": cfg.translate.source_lang,
            "target_lang": cfg.translate.target_lang,
            "zh_script": cfg.translate.zh_script.as_str(),
            "asr_engine": cfg.asr.engine_type.as_str(),
            "asr_model_tier": prefs.asr_model_tier.as_str(),
            "mt_model_tier": cfg.translate.mt_model_tier.as_str(),
            "custom_asr_model": if cfg.asr.model_dir.as_deref().is_some_and(|s| !s.trim().is_empty()) { 1 } else { 0 },
            "device_sample_rate": crate::telemetry::sample_rate_bucket(device_sample_rate),
        })),
    );

    Ok(effective)
}

pub fn stop(app: &AppHandle) -> Result<(), String> {
    stop_with_reason(app, "user")
}

pub fn stop_with_reason(app: &AppHandle, reason: &'static str) -> Result<(), String> {
    tracing::info!("stop: command received");
    let state = app.state::<SessionState>();

    let Some(session) = state
        .running
        .lock()
        .expect("session running mutex poisoned")
        .take()
    else {
        state.set_status(TaskStatus::Ready);
        tracing::info!("stop: no running session; returning immediately");
        return Ok(());
    };
    tracing::info!("stop: detached running session");

    let audio_ms = {
        let clock = state
            .audio_started_at
            .lock()
            .expect("audio start mutex poisoned");
        (*clock)
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(0)
    };
    session.capture.request_stop();
    session.queue.close();
    crate::power::release();

    let (segments, had_text) = {
        let core = state.core.lock().expect("session core mutex poisoned");
        (
            core.segment_count() as u64,
            core.snapshot().iter().any(TranscriptSegment::has_text),
        )
    };
    crate::telemetry::track(
        app,
        "session_stopped",
        Some(serde_json::json!({
            "duration_bucket": crate::telemetry::duration_bucket(audio_ms),
            "segments": segments,
            "had_text": if had_text { 1 } else { 0 },
            "stop_reason": reason,
            "audio_source": session.source.as_str(),
            "asr_model_tier": session.asr_tier.as_str(),
            "asr_engine": session.asr_engine.as_str(),
            "translate_engine": session.translate_engine.as_str(),
            "mt_model_tier": session.mt_tier.as_str(),
        })),
    );

    state.set_status(TaskStatus::Ready);
    let _ = session.events.send(UiEvent::Status(TaskStatus::Ready));
    tracing::info!("stop: status ready; teardown moved to background");

    state.teardown_active.store(true, Ordering::SeqCst);

    let app_for_teardown = app.clone();
    let task: TeardownTask = Box::new(move || finish_teardown(&app_for_teardown, session));

    match TEARDOWN_TX.get() {
        Some(tx) => {
            if let Err(err) = tx.send(task) {
                tracing::error!(
                    "teardown thread has exited; running teardown on the command thread"
                );
                (err.0)();
            }
        }
        None => {
            tracing::error!(
                "teardown thread not initialized; running teardown on the command thread"
            );
            task();
        }
    }

    Ok(())
}

type TeardownTask = Box<dyn FnOnce() + Send>;

static TEARDOWN_TX: std::sync::OnceLock<std::sync::mpsc::Sender<TeardownTask>> =
    std::sync::OnceLock::new();

pub fn init_teardown_executor() -> Result<(), String> {
    let (tx, rx) = std::sync::mpsc::channel::<TeardownTask>();
    std::thread::Builder::new()
        .name("session-teardown".into())
        .spawn(move || {
            while let Ok(task) = rx.recv() {
                task();
            }
            tracing::debug!("teardown thread exited");
        })
        .map_err(|e| tf(Key::SessionTeardownThreadStartFailed, &[&e.to_string()]))?;
    let _ = TEARDOWN_TX.set(tx);
    Ok(())
}

fn finish_teardown(app: &AppHandle, session: RunningSession) {
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        teardown(app, session);
    }));
    if outcome.is_err() {
        tracing::error!("teardown thread exited unexpectedly");
    }
    app.state::<SessionState>()
        .teardown_active
        .store(false, Ordering::SeqCst);
}

fn teardown(app: &AppHandle, session: RunningSession) {
    let RunningSession {
        capture,
        engine,
        queue,
        events,
        meta,
        recorder,
        ..
    } = session;
    let t0 = Instant::now();

    tracing::info!("teardown: waiting for capture thread to exit");
    drop(capture);
    tracing::info!(
        ms = t0.elapsed().as_millis(),
        "teardown: capture thread exited"
    );

    let dropped = queue.clear();
    if dropped > 0 {
        tracing::info!(dropped, "dropped queued translation jobs on stop");
    }
    queue.close();
    tracing::info!(
        ms = t0.elapsed().as_millis(),
        "teardown: translation queue closed; translation engine kept in cache"
    );

    tracing::info!("teardown: flushing engine");
    let tail = {
        let mut eng = engine.lock().expect("engine mutex poisoned");
        let flushed = eng.flush();
        eng.shutdown();
        flushed
    };
    let state = app.state::<SessionState>();
    let audio_ms = state
        .audio_started_at
        .lock()
        .expect("audio start mutex poisoned")
        .map(|t| t.elapsed().as_millis() as u64)
        .unwrap_or(0);
    let changed = match tail {
        Ok(tail) if !tail.is_empty() => {
            let outcome = {
                let mut core = state.core.lock().expect("session core mutex poisoned");
                core.apply_deltas(tail, audio_ms)
            };
            match outcome {
                Ok(outcome) => {
                    for seg in &outcome.changed {
                        recorder.segment(seg);
                    }
                    outcome.changed
                }
                Err(e) => {
                    tracing::error!("teardown segment rejected by state machine: {e}");
                    Vec::new()
                }
            }
        }
        Ok(_) => Vec::new(),
        Err(e) => {
            tracing::error!("failed to flush engine: {e}");
            Vec::new()
        }
    };
    tracing::info!(ms = t0.elapsed().as_millis(), "teardown: engine closed");

    if !changed.is_empty() {
        let _ = events.send(UiEvent::Segments(changed));
    }

    let segments = state
        .core
        .lock()
        .expect("session core mutex poisoned")
        .snapshot();
    if let Some(library) = paths::library(app) {
        if let Some(outcome) = recorder.finish(library.clone(), &meta, &segments) {
            if let Some(audio) = outcome.audio {
                if let Err(e) =
                    crate::postprocess::prepare_session(&library, &meta, &segments, &audio)
                {
                    tracing::error!("failed to prepare manual speaker post-processing: {e}");
                }
            }
            let _ = events.send(UiEvent::Saved(outcome.saved.display().to_string()));
        }
    } else {
        tracing::error!("teardown could not determine the transcript library directory; transcript not saved to library");
        recorder.cancel();
    }
    crate::power::release();
}

pub fn clear(app: &AppHandle) {
    let state = app.state::<SessionState>();
    state
        .core
        .lock()
        .expect("session core mutex poisoned")
        .clear();
    emit_segments(app, Vec::new());
}

fn report_language_alert(
    alert: &LanguageAlert,
    events: &Sender<UiEvent>,
    recorder: &RecorderHandle,
) {
    tracing::warn!(
        detected = ?alert.detected,
        reason = ?alert.reason,
        rate = ?alert.rate,
        share = ?alert.share,
        "detected language does not match the source language setting; prompting user to switch"
    );
    recorder.language(
        Some(alert),
        serde_json::json!({
            "trigger": "language_alert",
            "detected": alert.detected,
            "reason": alert.reason,
            "rate": alert.rate,
            "share": alert.share,
        }),
    );
    let _ = events.send(UiEvent::LanguageMismatch(alert.clone()));
}

fn coalesce(batch: Vec<TranscriptSegment>) -> Vec<TranscriptSegment> {
    let mut latest: HashMap<String, TranscriptSegment> = HashMap::new();
    let mut order: Vec<String> = Vec::new();

    for seg in batch {
        if !latest.contains_key(&seg.id) {
            order.push(seg.id.clone());
        }
        let keep = latest
            .get(&seg.id)
            .is_none_or(|e| seg.revision >= e.revision);
        if keep {
            latest.insert(seg.id.clone(), seg);
        }
    }

    order
        .into_iter()
        .filter_map(|id| latest.remove(&id))
        .collect()
}

fn emit_segments(app: &AppHandle, segments: Vec<TranscriptSegment>) {
    let has_text = segments.iter().any(TranscriptSegment::has_text);

    if let Err(e) = app.emit(EVENT_SEGMENTS, segments) {
        tracing::debug!("failed to broadcast segments (no window listening): {e}");
    }

    if has_text {
        app.state::<SessionState>().note_first_text(app);
    }
}

fn emit_status(app: &AppHandle, status: TaskStatus) {
    crate::tray::sync_task_state(app, status);
    if let Err(e) = app.emit(EVENT_TASK_STATE, status) {
        tracing::debug!("failed to broadcast task status (no window listening): {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::SegmentState;

    fn seg(id: &str, text: &str, rev: u32) -> TranscriptSegment {
        TranscriptSegment {
            id: id.into(),
            start_ms: 0,
            end_ms: 100,
            text: text.into(),
            translation: None,
            translation_state: crate::transcript::TranslationState::Idle,
            state: SegmentState::Partial,
            revision: rev,
            speaker: None,
        }
    }

    #[test]
    fn coalesce_keeps_latest_revision_per_id() {
        let batch = vec![
            seg("a", "今", 1),
            seg("a", "今天", 2),
            seg("b", "另", 1),
            seg("a", "今天下午", 3),
        ];
        let out = coalesce(batch);

        assert_eq!(out.len(), 2, "应按 id 去重");
        assert_eq!(out[0].id, "a");
        assert_eq!(out[0].text, "今天下午", "应保留最新 revision");
        assert_eq!(out[1].id, "b", "顺序应按首次出现");
    }

    #[test]
    fn coalesce_does_not_let_an_older_revision_win() {
        let out = coalesce(vec![seg("a", "新", 5), seg("a", "旧", 2)]);
        assert_eq!(out[0].text, "新");
    }

    #[test]
    fn platform_unavailable_points_at_the_translation_settings_pane() {
        let err = translate_init_error(crate::translate::TranslateError::PlatformUnavailable(
            "en -> ja language pack not installed".into(),
        ));
        assert!(matches!(
            err,
            CmdError::Settings {
                pane: "translation",
                ..
            }
        ));
        assert!(err.to_string().contains("language pack not installed"));
    }

    #[test]
    fn other_translate_errors_do_not_offer_the_settings_pane() {
        let err = translate_init_error(crate::translate::TranslateError::NotInitialized);
        assert!(matches!(err, CmdError::Failed(_)));
    }

    #[test]
    fn abandoned_queue_is_closed_so_the_worker_is_not_stranded() {
        let queue = Arc::new(JobQueue::new(4));
        {
            let _guard = QueueGuard::new(Arc::clone(&queue));
        }
        assert!(
            queue.is_closed(),
            "启动失败时必须关闭队列，否则翻译线程会永远卡在这个队列上"
        );
    }

    #[test]
    fn a_running_session_keeps_its_queue_open() {
        let queue = Arc::new(JobQueue::new(4));
        let mut guard = QueueGuard::new(Arc::clone(&queue));
        guard.disarm();
        drop(guard);
        assert!(!queue.is_closed(), "会话运行期间队列不能被关闭");
    }
}
