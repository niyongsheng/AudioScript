use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender, SyncSender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::language_guard::LanguageAlert;
use crate::library::Library;
use crate::transcript::{MarkdownMeta, TranscriptSegment};

const AUDIO_SYNC_INTERVAL: Duration = Duration::from_secs(5);

fn wav_header(data_bytes: u64) -> [u8; 44] {
    let data = data_bytes.min(u32::MAX as u64 - 36) as u32;
    let riff_size = data + 36;
    let mut header = [0u8; 44];
    header[0..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&riff_size.to_le_bytes());
    header[8..12].copy_from_slice(b"WAVE");
    header[12..16].copy_from_slice(b"fmt ");
    header[16..20].copy_from_slice(&16u32.to_le_bytes());
    header[20..22].copy_from_slice(&1u16.to_le_bytes());
    header[22..24].copy_from_slice(&1u16.to_le_bytes());
    header[24..28].copy_from_slice(&(crate::asr::TARGET_SAMPLE_RATE).to_le_bytes());
    let byte_rate = crate::asr::TARGET_SAMPLE_RATE * 2;
    header[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    header[32..34].copy_from_slice(&2u16.to_le_bytes());
    header[34..36].copy_from_slice(&16u16.to_le_bytes());
    header[36..40].copy_from_slice(b"data");
    header[40..44].copy_from_slice(&data.to_le_bytes());
    header
}

struct WavWriter {
    file: File,
    data_bytes: u64,
    last_sync: Instant,
}

impl WavWriter {
    fn create(path: &Path) -> Result<Self, String> {
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(path)
            .map_err(|e| format!("failed to create session audio {}: {e}", path.display()))?;
        file.write_all(&wav_header(0))
            .map_err(|e| format!("failed to write session audio header: {e}"))?;
        file.sync_data()
            .map_err(|e| format!("failed to sync session audio header: {e}"))?;
        Ok(Self {
            file,
            data_bytes: 0,
            last_sync: Instant::now(),
        })
    }

    fn sync_header(&mut self) -> Result<(), String> {
        let position = self
            .file
            .stream_position()
            .map_err(|e| format!("failed to query audio position: {e}"))?;
        self.file
            .seek(SeekFrom::Start(0))
            .map_err(|e| format!("failed to seek audio header: {e}"))?;
        self.file
            .write_all(&wav_header(self.data_bytes))
            .map_err(|e| format!("failed to update audio header: {e}"))?;
        self.file
            .seek(SeekFrom::Start(position))
            .map_err(|e| format!("failed to restore audio position: {e}"))?;
        Ok(())
    }

    fn append(&mut self, samples: &[i16]) -> Result<(), String> {
        let mut bytes = Vec::with_capacity(samples.len() * 2);
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        self.file
            .write_all(&bytes)
            .map_err(|e| format!("failed to write session audio samples: {e}"))?;
        self.data_bytes += bytes.len() as u64;
        if self.last_sync.elapsed() >= AUDIO_SYNC_INTERVAL {
            self.sync_header()?;
            self.file
                .sync_data()
                .map_err(|e| format!("failed to sync session audio: {e}"))?;
            self.last_sync = Instant::now();
        }
        Ok(())
    }

    fn close(mut self) -> Result<(), String> {
        self.sync_header()?;
        self.file
            .sync_data()
            .map_err(|e| format!("failed to sync session audio: {e}"))
    }
}

struct DebugDump {
    file: File,
    path: PathBuf,
    started: Instant,
}

impl DebugDump {
    fn create(dir: &Path, session_id: &str, meta: &MarkdownMeta) -> Result<Self, String> {
        fs::create_dir_all(dir)
            .map_err(|e| format!("failed to create debug directory {}: {e}", dir.display()))?;
        let path = dir.join(format!("{session_id}.jsonl"));
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&path)
            .map_err(|e| format!("failed to create debug file {}: {e}", path.display()))?;
        let started = Instant::now();
        let header = json!({"ms": 0, "type": "session", "meta": meta});
        writeln!(file, "{header}").map_err(|e| format!("failed to write debug file: {e}"))?;
        Ok(Self {
            file,
            path,
            started,
        })
    }

    fn write(&mut self, kind: &str, mut payload: Value) {
        let ms = self.started.elapsed().as_millis() as u64;
        if let Some(object) = payload.as_object_mut() {
            object.insert("ms".into(), json!(ms));
            object.insert("type".into(), json!(kind));
        }
        if let Err(e) = writeln!(self.file, "{payload}") {
            tracing::debug!("failed to write debug record: {e}");
        }
    }
}

pub struct SessionRecorder {
    audio: Option<WavWriter>,
    audio_path: Option<PathBuf>,
    debug: Option<DebugDump>,
    debug_enabled: bool,
    closed: bool,
}

impl SessionRecorder {
    pub fn start(
        library: &Library,
        meta: &MarkdownMeta,
        debug_enabled: bool,
        started_at_ms: u64,
        record_audio: bool,
    ) -> Self {
        let (audio, audio_path) = if record_audio {
            let dir = library.in_progress_dir();
            if let Err(e) = fs::create_dir_all(&dir) {
                tracing::error!(path = %dir.display(), "failed to create session audio directory: {e}");
            }
            let audio_path = dir.join(format!("{}.wav", meta.id));
            match WavWriter::create(&audio_path) {
                Ok(writer) => {
                    tracing::info!(path = %audio_path.display(), "session audio recording started");
                    (Some(writer), Some(audio_path))
                }
                Err(e) => {
                    tracing::error!("failed to start session audio recording: {e}");
                    (None, None)
                }
            }
        } else {
            (None, None)
        };
        let debug = if debug_enabled {
            match DebugDump::create(&library.debug_dir(), &meta.id, meta) {
                Ok(mut dump) => {
                    dump.write(
                        "start",
                        json!({
                            "startedAtMs": started_at_ms,
                            "sourceLang": meta.language,
                            "targetLang": meta.target_language,
                        }),
                    );
                    tracing::info!(path = %dump.path.display(), "debug dump enabled");
                    Some(dump)
                }
                Err(e) => {
                    tracing::error!("failed to create debug dump: {e}");
                    None
                }
            }
        } else {
            None
        };
        Self {
            audio,
            audio_path,
            debug,
            debug_enabled,
            closed: false,
        }
    }

    pub fn debug_enabled(&self) -> bool {
        self.debug_enabled
    }

    pub fn record_pcm(&mut self, samples: &[i16]) {
        if self.closed || samples.is_empty() {
            return;
        }
        let Some(writer) = self.audio.as_mut() else {
            return;
        };
        if let Err(e) = writer.append(samples) {
            tracing::error!("failed to append session audio: {e}");
            self.audio = None;
            if let Some(path) = self.audio_path.take() {
                let _ = fs::remove_file(path);
            }
        }
    }

    pub fn record_segment(&mut self, segment: &TranscriptSegment) {
        if self.closed {
            return;
        }
        if let Some(debug) = self.debug.as_mut() {
            debug.write(
                "segment",
                json!({
                    "id": segment.id,
                    "state": segment.state,
                    "revision": segment.revision,
                    "startMs": segment.start_ms,
                    "endMs": segment.end_ms,
                    "text": segment.text,
                    "translation": segment.translation,
                    "translationState": segment.translation_state,
                }),
            );
        }
    }

    pub fn record_translation(&mut self, segment: &TranscriptSegment) {
        self.record_segment(segment);
    }

    pub fn record_audio(&mut self, rms: f64, silent: bool, segments: usize) {
        if self.closed {
            return;
        }
        if let Some(debug) = self.debug.as_mut() {
            debug.write(
                "audio",
                json!({
                    "rms": (rms * 1_000_000.0).round() / 1_000_000.0,
                    "silent": silent,
                    "segments": segments,
                }),
            );
        }
    }

    pub fn record_language(&mut self, alert: Option<&LanguageAlert>, detail: Value) {
        if self.closed {
            return;
        }
        if let Some(debug) = self.debug.as_mut() {
            let mut payload = detail;
            if let Some(object) = payload.as_object_mut() {
                if let Some(alert) = alert {
                    if let Ok(value) = serde_json::to_value(alert) {
                        object.insert("alert".into(), value);
                    }
                }
            }
            debug.write("language", payload);
        }
    }

    pub fn record_event(&mut self, event: &str, detail: Value) {
        if self.closed {
            return;
        }
        if let Some(debug) = self.debug.as_mut() {
            let mut payload = detail;
            if let Some(object) = payload.as_object_mut() {
                object.insert("event".into(), json!(event));
            }
            debug.write("event", payload);
        }
    }

    pub fn finalize(
        &mut self,
        library: &Library,
        meta: &MarkdownMeta,
        segments: &[TranscriptSegment],
    ) -> Option<FinalizeOutcome> {
        self.closed = true;
        let persistable: Vec<TranscriptSegment> = segments
            .iter()
            .filter(|s| s.is_persistable() && s.has_text())
            .cloned()
            .collect();
        let some_text = !persistable.is_empty();
        if let Some(audio) = self.audio.take() {
            if let Err(e) = audio.close() {
                tracing::error!("failed to close session audio: {e}");
            }
        }
        let audio_path = self.audio_path.take();
        self.debug = None;

        let mut saved = None;
        if some_text {
            let mut final_meta = meta.clone();
            let max_end = persistable.iter().map(|s| s.end_ms).max().unwrap_or(0);
            final_meta.duration_ms = final_meta.duration_ms.max(max_end);
            match library.create(&final_meta, &persistable) {
                Ok(path) => {
                    tracing::info!(
                        path = %path.display(),
                        segments = persistable.len(),
                        "transcript saved to library"
                    );
                    saved = Some(path);
                }
                Err(e) => {
                    tracing::error!("failed to save transcript: {e}");
                    return None;
                }
            }
        }
        match saved {
            Some(path) => Some(FinalizeOutcome {
                saved: path,
                audio: audio_path.filter(|path| path.is_file()),
            }),
            None => {
                if let Some(path) = audio_path {
                    let _ = fs::remove_file(path);
                }
                None
            }
        }
    }

    pub fn abort(&mut self) {
        self.closed = true;
        self.audio.take();
        self.debug.take();
        let audio_path = self.audio_path.take();
        if let Some(path) = audio_path {
            let _ = fs::remove_file(path);
        }
    }
}

#[derive(Debug, Clone)]
pub struct FinalizeOutcome {
    pub saved: PathBuf,
    pub audio: Option<PathBuf>,
}

pub enum RecorderCommand {
    Start {
        session_id: String,
        library: Library,
        meta: MarkdownMeta,
        debug_enabled: bool,
        started_at_ms: u64,
        record_audio: bool,
    },
    Pcm {
        session_id: String,
        samples: Vec<i16>,
    },
    Segment {
        session_id: String,
        segment: TranscriptSegment,
    },
    Translation {
        session_id: String,
        segment: TranscriptSegment,
    },
    Audio {
        session_id: String,
        rms: f64,
        silent: bool,
        segments: usize,
    },
    Language {
        session_id: String,
        alert: Option<LanguageAlert>,
        detail: Value,
    },
    Event {
        session_id: String,
        event: String,
        detail: Value,
    },
    Finalize {
        session_id: String,
        library: Library,
        meta: MarkdownMeta,
        segments: Vec<TranscriptSegment>,
        reply: SyncSender<Option<FinalizeOutcome>>,
    },
    Cancel {
        session_id: String,
    },
}

static RECORDER_TX: OnceLock<Sender<RecorderCommand>> = OnceLock::new();

pub fn init_worker() -> Result<(), String> {
    if RECORDER_TX.get().is_some() {
        return Ok(());
    }
    let (tx, rx) = mpsc::channel::<RecorderCommand>();
    std::thread::Builder::new()
        .name("session-recorder".into())
        .spawn(move || {
            let mut active: HashMap<String, SessionRecorder> = HashMap::new();
            while let Ok(command) = rx.recv() {
                match command {
                    RecorderCommand::Start {
                        session_id,
                        library,
                        meta,
                        debug_enabled,
                        started_at_ms,
                        record_audio,
                    } => {
                        let recorder = SessionRecorder::start(
                            &library,
                            &meta,
                            debug_enabled,
                            started_at_ms,
                            record_audio,
                        );
                        active.insert(session_id, recorder);
                    }
                    RecorderCommand::Pcm {
                        session_id,
                        samples,
                    } => {
                        if let Some(recorder) = active.get_mut(&session_id) {
                            recorder.record_pcm(&samples);
                        }
                    }
                    RecorderCommand::Segment {
                        session_id,
                        segment,
                    } => {
                        if let Some(recorder) = active.get_mut(&session_id) {
                            recorder.record_segment(&segment);
                        }
                    }
                    RecorderCommand::Translation {
                        session_id,
                        segment,
                    } => {
                        if let Some(recorder) = active.get_mut(&session_id) {
                            recorder.record_translation(&segment);
                        }
                    }
                    RecorderCommand::Audio {
                        session_id,
                        rms,
                        silent,
                        segments,
                    } => {
                        if let Some(recorder) = active.get_mut(&session_id) {
                            recorder.record_audio(rms, silent, segments);
                        }
                    }
                    RecorderCommand::Language {
                        session_id,
                        alert,
                        detail,
                    } => {
                        if let Some(recorder) = active.get_mut(&session_id) {
                            recorder.record_language(alert.as_ref(), detail);
                        }
                    }
                    RecorderCommand::Event {
                        session_id,
                        event,
                        detail,
                    } => {
                        if let Some(recorder) = active.get_mut(&session_id) {
                            recorder.record_event(&event, detail);
                        }
                    }
                    RecorderCommand::Finalize {
                        session_id,
                        library,
                        meta,
                        segments,
                        reply,
                    } => {
                        let saved = active
                            .remove(&session_id)
                            .and_then(|mut recorder| recorder.finalize(&library, &meta, &segments));
                        let _ = reply.send(saved);
                    }
                    RecorderCommand::Cancel { session_id } => {
                        if let Some(mut recorder) = active.remove(&session_id) {
                            recorder.abort();
                        }
                    }
                }
            }
        })
        .map_err(|e| format!("failed to start session recorder thread: {e}"))?;
    let _ = RECORDER_TX.set(tx);
    Ok(())
}

#[derive(Clone)]
pub struct RecorderHandle {
    session_id: String,
    tx: Option<Sender<RecorderCommand>>,
    debug: bool,
}

impl RecorderHandle {
    pub fn start(
        library: Library,
        meta: &MarkdownMeta,
        debug_enabled: bool,
        started_at_ms: u64,
        record_audio: bool,
    ) -> Self {
        let session_id = meta.id.clone();
        let tx = RECORDER_TX.get().cloned();
        if let Some(tx) = &tx {
            let _ = tx.send(RecorderCommand::Start {
                session_id: session_id.clone(),
                library,
                meta: meta.clone(),
                debug_enabled,
                started_at_ms,
                record_audio,
            });
        } else {
            tracing::warn!(
                "session recorder thread not initialized; this transcription will not be persisted"
            );
        }
        Self {
            session_id,
            tx,
            debug: debug_enabled,
        }
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn debug_enabled(&self) -> bool {
        self.debug
    }

    pub fn wants_record(&self, segment: &TranscriptSegment) -> bool {
        self.debug || segment.is_persistable()
    }

    pub fn segment(&self, segment: &TranscriptSegment) {
        if !self.wants_record(segment) {
            return;
        }
        self.send(RecorderCommand::Segment {
            session_id: self.session_id.clone(),
            segment: segment.clone(),
        });
    }

    pub fn pcm(&self, chunk: &[f32]) {
        if chunk.is_empty() {
            return;
        }
        let samples: Vec<i16> = chunk
            .iter()
            .map(|&s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16)
            .collect();
        self.send(RecorderCommand::Pcm {
            session_id: self.session_id.clone(),
            samples,
        });
    }

    pub fn translation(&self, segment: &TranscriptSegment) {
        self.send(RecorderCommand::Translation {
            session_id: self.session_id.clone(),
            segment: segment.clone(),
        });
    }

    pub fn audio(&self, rms: f64, silent: bool, segments: usize) {
        if !self.debug {
            return;
        }
        self.send(RecorderCommand::Audio {
            session_id: self.session_id.clone(),
            rms,
            silent,
            segments,
        });
    }

    pub fn language(&self, alert: Option<&LanguageAlert>, detail: Value) {
        if !self.debug {
            return;
        }
        self.send(RecorderCommand::Language {
            session_id: self.session_id.clone(),
            alert: alert.cloned(),
            detail,
        });
    }

    pub fn event(&self, event: &str, detail: Value) {
        if !self.debug {
            return;
        }
        self.send(RecorderCommand::Event {
            session_id: self.session_id.clone(),
            event: event.to_owned(),
            detail,
        });
    }

    pub fn finish(
        &self,
        library: Library,
        meta: &MarkdownMeta,
        segments: &[TranscriptSegment],
    ) -> Option<FinalizeOutcome> {
        let tx = self.tx.as_ref()?;
        let (reply, rx) = mpsc::sync_channel(1);
        tx.send(RecorderCommand::Finalize {
            session_id: self.session_id.clone(),
            library,
            meta: meta.clone(),
            segments: segments.to_vec(),
            reply,
        })
        .ok()?;
        rx.recv().ok().flatten()
    }

    pub fn cancel(&self) {
        self.send(RecorderCommand::Cancel {
            session_id: self.session_id.clone(),
        });
    }

    fn send(&self, command: RecorderCommand) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(command);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::{SegmentState, TranslationState};

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "audioscript-recorder-{tag}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn meta() -> MarkdownMeta {
        MarkdownMeta {
            id: "sess-1".into(),
            date: "2026-12-18T09:30:00+08:00".into(),
            title: "2026-12-18 09:30".into(),
            duration_ms: 0,
            language: "en".into(),
            target_language: Some("zh".into()),
            audio_source: Some("loopback".into()),
            asr_engine: Some("local-streaming".into()),
            translate_engine: Some("local-nmt".into()),
        }
    }

    fn seg(id: &str, text: &str, state: SegmentState) -> TranscriptSegment {
        TranscriptSegment {
            id: id.into(),
            start_ms: 1_000,
            end_ms: 2_500,
            text: text.into(),
            translation: None,
            translation_state: TranslationState::Idle,
            state,
            revision: 1,
            speaker: None,
        }
    }

    #[test]
    fn debug_dump_records_segments_audio_and_language() {
        let root = temp_root("debug");
        let library = Library::new(root.join("AudioScript"), root.join("data"));
        let mut recorder = SessionRecorder::start(&library, &meta(), true, 123, false);
        recorder.record_segment(&seg("a", "hello", SegmentState::Partial));
        recorder.record_audio(0.02, false, 1);
        recorder.record_language(None, json!({"rate": 0.2, "reason": "why"}));
        recorder.record_event("stop", json!({"reason": "user"}));
        let path = library.debug_dir().join("sess-1.jsonl");
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains("\"type\":\"session\""));
        assert!(content.contains("\"type\":\"segment\""));
        assert!(content.contains("\"type\":\"audio\""));
        assert!(content.contains("\"type\":\"language\""));
        assert!(content.contains("\"event\":\"stop\""));
        recorder.finalize(&library, &meta(), &[]);
        assert!(path.is_file(), "调试转储独立于转写库，结束不清空");
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn finalize_writes_markdown() {
        let root = temp_root("finalize");
        let library = Library::new(root.join("AudioScript"), root.join("data"));
        let mut recorder = SessionRecorder::start(&library, &meta(), false, 0, false);

        let mut s = seg("a", "hello world", SegmentState::Final);
        s.translation = Some("你好世界".into());
        s.translation_state = TranslationState::Done;
        let outcome = recorder
            .finalize(&library, &meta(), &[s])
            .expect("应写入转写库");
        let path = outcome.saved;
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains("hello world"));
        assert!(content.contains("> 你好世界"));
        assert!(content.contains("duration: 00:02"));
        assert!(!library.in_progress_dir().join("sess-1.jsonl").exists());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn finalize_without_text_leaves_library_empty() {
        let root = temp_root("empty");
        let library = Library::new(root.join("AudioScript"), root.join("data"));
        let mut recorder = SessionRecorder::start(&library, &meta(), false, 0, false);
        assert!(recorder.finalize(&library, &meta(), &[]).is_none());
        assert!(library.load_index().entries.is_empty());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn finalize_leaves_wav_for_postprocessing() {
        let root = temp_root("postprocess-audio");
        let library = Library::new(root.join("AudioScript"), root.join("data"));
        let mut recorder = SessionRecorder::start(&library, &meta(), false, 0, true);
        let temp_wav = library.in_progress_dir().join("sess-1.wav");
        recorder.record_pcm(&[100, -100, 200]);
        let s = seg("a", "hello world", SegmentState::Final);
        let outcome = recorder
            .finalize(&library, &meta(), &[s])
            .expect("应写入转写库");
        assert!(outcome.saved.is_file());
        let audio = outcome.audio.expect("音频应交由后处理收尾");
        assert_eq!(audio, temp_wav);
        assert!(audio.is_file(), "收尾前临时 WAV 不能提前删除");
        let bytes = fs::read(&audio).unwrap();
        assert_eq!(bytes.len(), 44 + 6, "WAV 头加 3 个采样");
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 6);
        assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 16000);
        assert!(library.load_index().entries[0].audio.is_none());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn abort_removes_audio() {
        let root = temp_root("abort");
        let library = Library::new(root.join("AudioScript"), root.join("data"));
        let mut recorder = SessionRecorder::start(&library, &meta(), true, 0, true);
        recorder.record_pcm(&[1, 2, 3]);
        let wav = library.in_progress_dir().join("sess-1.wav");
        assert!(wav.is_file());
        recorder.abort();
        assert!(!wav.exists());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn disabling_recording_writes_no_wav() {
        let root = temp_root("no-record");
        let library = Library::new(root.join("AudioScript"), root.join("data"));
        let mut recorder = SessionRecorder::start(&library, &meta(), false, 0, false);
        let wav = library.in_progress_dir().join("sess-1.wav");
        recorder.record_pcm(&[100, -100, 200]);
        assert!(!wav.exists(), "未选择录音时不得创建临时 WAV");
        let outcome = recorder
            .finalize(
                &library,
                &meta(),
                &[seg("a", "hello world", SegmentState::Final)],
            )
            .expect("应写入转写库");
        assert!(outcome.audio.is_none());
        assert!(!wav.exists());
        fs::remove_dir_all(root).ok();
    }
}
