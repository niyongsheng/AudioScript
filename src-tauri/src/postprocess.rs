use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::OnceLock;
use std::time::Instant;

use tauri::{AppHandle, Emitter};

use crate::asr::slice::{self, SliceTranscriber};
use crate::config::{
    base_lang, effective_target_lang, Preferences, TranslateConfig, TranslateEngine,
};
use crate::diarization::{self, Diarization, SpeakerTurn};
use crate::library::{self, Library, SpeakerRecord};
use crate::paths;
use crate::transcript::{
    to_markdown, MarkdownMeta, SegmentState, TranscriptSegment, TranslationState,
};
use crate::translate::Translator;
use crate::voiceprint::{self, MatchInput, VoicePrintStore, EMBEDDING_MODEL};

pub const EVENT_LIBRARY_UPDATED: &str = "transcript://library-updated";

const SAMPLE_RATE: u32 = 16_000;
const DECODE_PAD_MS: u64 = 100;

#[derive(Debug)]
pub struct PostJob {
    pub library: Library,
    pub meta: MarkdownMeta,
    pub audio: Option<PathBuf>,
    pub remember_voices: bool,
    pub speaker_count: u32,
    pub snapshot: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedTurn {
    pub start_ms: u64,
    pub end_ms: u64,
    pub speaker: i32,
    pub text: String,
    pub translation: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ProcessReport {
    pub assigned: usize,
    pub updated_markdown: bool,
    pub audio_kept: Option<String>,
}

fn build_speakers(
    job: &PostJob,
    diarization: &Diarization,
) -> (HashMap<i32, String>, Vec<SpeakerRecord>) {
    let letters = diarization::speaker_letters(diarization);
    let store = VoicePrintStore::new(job.library.data_dir());
    let mut prints = if job.remember_voices {
        store.load()
    } else {
        Vec::new()
    };
    let inputs: Vec<MatchInput<'_>> = diarization
        .clusters
        .iter()
        .filter_map(|cluster| {
            let letter = letters.get(&cluster.speaker)?;
            Some(MatchInput {
                key: letter.as_str(),
                speech_seconds: cluster.speech_seconds,
                voice: cluster.voice.as_deref(),
            })
        })
        .collect();
    let matches = voiceprint::match_prints(&inputs, &prints, EMBEDDING_MODEL);
    let mut labels: HashMap<i32, String> = HashMap::new();
    let mut records: Vec<SpeakerRecord> = Vec::new();
    let mut heard: Vec<(String, Vec<f32>)> = Vec::new();
    for cluster in &diarization.clusters {
        let Some(letter) = letters.get(&cluster.speaker) else {
            continue;
        };
        let result = matches.get(letter);
        let matched = result
            .and_then(|result| result.print_id.clone())
            .and_then(|print_id| {
                prints
                    .iter()
                    .find(|print| print.id == print_id)
                    .map(|print| (print_id, print.name.clone()))
            });
        let (label, voice_print_id, match_kind) = match matched {
            Some((print_id, name)) => {
                if let Some(voice) = &cluster.voice {
                    heard.push((print_id.clone(), voice.clone()));
                }
                (name, Some(print_id), Some("auto".to_owned()))
            }
            None => (format!("Speaker {letter}"), None, None),
        };
        labels.insert(cluster.speaker, label.clone());
        records.push(SpeakerRecord {
            label,
            speech_seconds: cluster.speech_seconds,
            voice_print_id,
            match_kind,
            distance: result.map(|result| result.distance),
            voice: cluster.voice.clone(),
        });
    }
    if job.remember_voices && !heard.is_empty() {
        let now = library::now_iso8601();
        for (print_id, voice) in heard {
            if let Some(position) = prints.iter().position(|print| print.id == print_id) {
                prints[position].hear(&voice, &now, true);
            }
        }
        if let Err(e) = store.save(&prints) {
            tracing::warn!("failed to save updated voice prints: {e}");
        }
    }
    (labels, records)
}

fn turn_samples(samples: &[f32], start_ms: u64, end_ms: u64) -> &[f32] {
    let to_sample = |ms: u64| -> usize {
        (ms.saturating_mul(SAMPLE_RATE as u64) / 1000).min(samples.len() as u64) as usize
    };
    let start = to_sample(start_ms.saturating_sub(DECODE_PAD_MS));
    let end = to_sample(end_ms.saturating_add(DECODE_PAD_MS)).max(start);
    &samples[start..end]
}

pub fn decode_turns(
    turns: &[SpeakerTurn],
    samples: &[f32],
    transcriber: &mut dyn SliceTranscriber,
) -> Result<Vec<DecodedTurn>, String> {
    let mut out = Vec::with_capacity(turns.len());
    for turn in turns {
        let slice = turn_samples(samples, turn.start_ms, turn.end_ms);
        let text = transcriber.transcribe(slice)?;
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        out.push(DecodedTurn {
            start_ms: turn.start_ms,
            end_ms: turn.end_ms,
            speaker: turn.speaker,
            text: crate::asr::latin_case::restore_sentence_case(text),
            translation: None,
        });
    }
    Ok(out)
}

fn translate_turns(
    decoded: &mut [DecodedTurn],
    translator: &mut dyn Translator,
    source_lang: &str,
    target_lang: &str,
    glossary: &crate::glossary::GlossaryStore,
) {
    for turn in decoded.iter_mut() {
        match crate::translate::glossary::translate_with_glossary(
            translator,
            glossary,
            source_lang,
            target_lang,
            &turn.text,
        ) {
            Ok(text) => {
                let text = text.trim();
                if !text.is_empty() {
                    turn.translation = Some(text.to_owned());
                }
            }
            Err(e) => tracing::warn!(
                speaker = turn.speaker,
                start_ms = turn.start_ms,
                "post-processing translation failed: {e}"
            ),
        }
    }
}

pub fn prepare_session(
    library: &Library,
    meta: &MarkdownMeta,
    segments: &[TranscriptSegment],
    audio: &Path,
) -> Result<(), String> {
    let mut snapshot_meta = meta.clone();
    let max_end = segments
        .iter()
        .filter(|segment| segment.is_persistable())
        .map(|segment| segment.end_ms)
        .max()
        .unwrap_or(0);
    snapshot_meta.duration_ms = snapshot_meta.duration_ms.max(max_end);
    library
        .attach_audio(&meta.id, audio)
        .map_err(|e| e.to_string())?;
    library
        .write_postprocess_snapshot(&snapshot_meta, segments)
        .map_err(|e| e.to_string())?;
    library
        .mark_postprocess_pending(&meta.id, true)
        .map_err(|e| e.to_string())?;
    tracing::info!(
        id = %meta.id,
        "session audio saved; waiting for manual voice separation"
    );
    Ok(())
}

pub fn process(job: &PostJob, diarization: &Diarization, decoded: &[DecodedTurn]) -> ProcessReport {
    let mut report = ProcessReport::default();
    let (labels, speakers) = build_speakers(job, diarization);
    let mut segments: Vec<TranscriptSegment> = Vec::new();
    for turn in decoded {
        let Some(label) = labels.get(&turn.speaker) else {
            continue;
        };
        let text = turn.text.trim();
        if text.is_empty() {
            continue;
        }
        segments.push(TranscriptSegment {
            id: uuid::Uuid::new_v4().to_string(),
            start_ms: turn.start_ms,
            end_ms: turn.end_ms,
            text: text.to_owned(),
            translation: turn.translation.clone(),
            translation_state: if turn.translation.is_some() {
                TranslationState::Done
            } else {
                TranslationState::Idle
            },
            state: SegmentState::Final,
            revision: 1,
            speaker: Some(label.clone()),
        });
    }
    report.assigned = segments.len();
    if !segments.is_empty() {
        if let Err(e) = job.library.set_speakers(&job.meta.id, speakers) {
            tracing::warn!(
                id = %job.meta.id,
                "failed to store speaker metadata: {e}"
            );
        }
        let edited = job.library.locally_edited(&job.meta.id).unwrap_or(false);
        if edited {
            tracing::info!(
                id = %job.meta.id,
                "skipping reprocessed transcript: transcript was locally edited"
            );
        } else {
            let mut final_meta = job.meta.clone();
            let max_end = segments
                .iter()
                .map(|segment| segment.end_ms)
                .max()
                .unwrap_or(0);
            final_meta.duration_ms = final_meta.duration_ms.max(max_end);
            let markdown = to_markdown(&segments, &final_meta);
            match job.library.save_markdown(&job.meta.id, &markdown) {
                Ok(()) => report.updated_markdown = true,
                Err(e) => tracing::error!(
                    id = %job.meta.id,
                    "failed to write reprocessed transcript: {e}"
                ),
            }
        }
    }
    if let Some(audio) = &job.audio {
        if audio.is_file() {
            match job.library.attach_audio(&job.meta.id, audio) {
                Ok(relative) => {
                    tracing::info!(file = %relative, "audio kept in transcript library");
                    report.audio_kept = Some(relative);
                }
                Err(e) => tracing::error!("failed to keep session audio: {e}"),
            }
        }
    }
    if let Some(snapshot) = &job.snapshot {
        let _ = std::fs::remove_file(snapshot);
    }
    if let Err(e) = job.library.mark_postprocess_pending(&job.meta.id, false) {
        tracing::warn!("failed to clear postprocess pending flag: {e}");
    }
    report
}

fn build_translator(
    roots: &paths::ModelSearchRoots,
    prefs: &Preferences,
    meta: &MarkdownMeta,
    source_lang: &str,
) -> Option<(Box<dyn Translator>, String)> {
    let target = meta.target_language.as_deref()?.trim();
    if target.is_empty() || prefs.translate_engine == TranslateEngine::Off {
        return None;
    }
    if base_lang(source_lang) == base_lang(target) {
        return None;
    }
    let mut cfg = TranslateConfig {
        engine: prefs.translate_engine,
        source_lang: source_lang.to_owned(),
        target_lang: target.to_owned(),
        zh_script: prefs.zh_script,
        model_dir: None,
        mt_model_tier: prefs.mt_model_tier,
    };
    cfg.target_lang = effective_target_lang(
        cfg.engine,
        cfg.mt_model_tier,
        &cfg.source_lang,
        &cfg.target_lang,
    )
    .to_owned();
    let mut translator = match crate::session::create_translator(roots, &cfg) {
        Ok(translator) => translator,
        Err(e) => {
            tracing::warn!("post-processing translation unavailable: {e}");
            return None;
        }
    };
    if let Err(e) = translator.init(&cfg) {
        tracing::warn!("post-processing translation init failed: {e}");
        translator.shutdown();
        return None;
    }
    Some((translator, cfg.target_lang.clone()))
}

fn run_job(app: &AppHandle, job: &PostJob) -> Result<ProcessReport, String> {
    let audio = job
        .audio
        .as_ref()
        .ok_or_else(|| "audio path missing".to_owned())?;
    if !audio.is_file() {
        return Err(format!("audio file is missing: {}", audio.display()));
    }
    let roots = paths::search_roots(app);
    let prefs = crate::prefs::load(app);
    let source_lang = if job.meta.language.trim().is_empty() {
        prefs.source_lang.clone()
    } else {
        job.meta.language.clone()
    };
    let models = diarization::resolve_models(&roots)?;
    let samples = diarization::load_wav_pcm16(audio)?;
    let requested_speakers = (job.speaker_count > 0).then_some(job.speaker_count);
    let diarization = diarization::diarize_samples(&models, &samples, requested_speakers)?;
    let turns = diarization::build_turns(&diarization);
    if turns.is_empty() {
        return Err("diarization found no speech turns".into());
    }
    tracing::info!(
        id = %job.meta.id,
        turns = turns.len(),
        speakers = diarization::speaker_letters(&diarization).len(),
        requested_speakers = requested_speakers.unwrap_or(0),
        "voice separation turns prepared"
    );
    let mut decoded = {
        let mut transcriber = slice::create(&roots, prefs.asr_model_tier, &source_lang)?;
        decode_turns(&turns, &samples, &mut *transcriber)?
    };
    if decoded.is_empty() {
        return Err("no speech was recognized in the recorded audio".into());
    }
    if let Some((mut translator, target_lang)) =
        build_translator(&roots, &prefs, &job.meta, &source_lang)
    {
        let glossary = crate::glossary::GlossaryStore::new(job.library.data_dir());
        translate_turns(
            &mut decoded,
            &mut *translator,
            &source_lang,
            &target_lang,
            &glossary,
        );
        translator.shutdown();
    }
    Ok(process(job, &diarization, &decoded))
}

static POST_TX: OnceLock<Sender<PostJob>> = OnceLock::new();

pub fn init_worker(app: &AppHandle) -> Result<(), String> {
    if POST_TX.get().is_some() {
        return Ok(());
    }
    let (tx, rx) = mpsc::channel::<PostJob>();
    let app = app.clone();
    std::thread::Builder::new()
        .name("postprocess-worker".into())
        .spawn(move || {
            while let Ok(job) = rx.recv() {
                let started = Instant::now();
                let outcome =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_job(&app, &job)));
                match outcome {
                    Ok(Ok(report)) => tracing::info!(
                        id = %job.meta.id,
                        segments = report.assigned,
                        updated_markdown = report.updated_markdown,
                        ms = started.elapsed().as_millis(),
                        "voice separation finished"
                    ),
                    Ok(Err(e)) => tracing::warn!(
                        id = %job.meta.id,
                        reason = %e,
                        "voice separation failed; audio kept pending for retry"
                    ),
                    Err(_) => tracing::error!(id = %job.meta.id, "voice separation panicked"),
                }
                let _ = app.emit(EVENT_LIBRARY_UPDATED, job.meta.id.clone());
            }
            tracing::debug!("post-process worker exited");
        })
        .map_err(|e| format!("failed to start post-process worker: {e}"))?;
    let _ = POST_TX.set(tx);
    Ok(())
}

pub fn submit(job: PostJob) {
    let Some(tx) = POST_TX.get() else {
        tracing::warn!("post-process worker not initialized; voice separation skipped");
        return;
    };
    if tx.send(job).is_err() {
        tracing::warn!("post-process worker exited; job dropped");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diarization::DiarizationSegment;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "audioscript-postprocess-{tag}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn meta(id: &str) -> MarkdownMeta {
        MarkdownMeta {
            id: id.into(),
            date: "2026-12-18T09:30:00+08:00".into(),
            title: "2026-12-18 09:30".into(),
            duration_ms: 12_000,
            language: "zh".into(),
            target_language: None,
            audio_source: Some("loopback".into()),
            asr_engine: Some("local-streaming".into()),
            translate_engine: Some("off".into()),
        }
    }

    fn seg(id: &str, text: &str, start_ms: u64, end_ms: u64) -> TranscriptSegment {
        TranscriptSegment {
            id: id.into(),
            start_ms,
            end_ms,
            text: text.into(),
            translation: None,
            translation_state: TranslationState::Idle,
            state: SegmentState::Final,
            revision: 1,
            speaker: None,
        }
    }

    fn diarization() -> Diarization {
        Diarization {
            segments: vec![
                DiarizationSegment {
                    start: 0.5,
                    end: 2.5,
                    speaker: 0,
                },
                DiarizationSegment {
                    start: 3.5,
                    end: 6.0,
                    speaker: 1,
                },
            ],
            clusters: vec![
                crate::diarization::DiarizationCluster {
                    speaker: 0,
                    centroid: vec![1.0, 0.0],
                    voice: Some(vec![1.0, 0.0]),
                    speech_seconds: 12.0,
                },
                crate::diarization::DiarizationCluster {
                    speaker: 1,
                    centroid: vec![0.0, 1.0],
                    voice: Some(vec![0.0, 1.0]),
                    speech_seconds: 12.0,
                },
            ],
        }
    }

    fn decoded() -> Vec<DecodedTurn> {
        vec![
            DecodedTurn {
                start_ms: 500,
                end_ms: 2_500,
                speaker: 0,
                text: "first sentence".into(),
                translation: None,
            },
            DecodedTurn {
                start_ms: 3_500,
                end_ms: 6_000,
                speaker: 1,
                text: "second sentence".into(),
                translation: None,
            },
        ]
    }

    fn setup(
        tag: &str,
    ) -> (
        Library,
        PathBuf,
        MarkdownMeta,
        Vec<TranscriptSegment>,
        PathBuf,
    ) {
        let root = temp_root(tag);
        let library = Library::new(root.join("AudioScript"), root.join("data"));
        let meta = meta("id-1");
        let segments = vec![
            seg("a", "first sentence", 500, 2_500),
            seg("b", "second sentence", 3_600, 6_000),
        ];
        library.create(&meta, &segments).unwrap();
        let audio = library.in_progress_dir().join("id-1.wav");
        std::fs::create_dir_all(audio.parent().unwrap()).unwrap();
        std::fs::write(&audio, b"RIFFDATA").unwrap();
        (library, root, meta, segments, audio)
    }

    struct MockTranscriber {
        texts: Vec<&'static str>,
        calls: Vec<usize>,
    }

    impl SliceTranscriber for MockTranscriber {
        fn transcribe(&mut self, samples: &[f32]) -> Result<String, String> {
            self.calls.push(samples.len());
            Ok(self.texts.remove(0).to_owned())
        }
    }

    #[test]
    fn decode_turns_slices_with_padding_and_skips_empty_text() {
        let samples: Vec<f32> = (0..(SAMPLE_RATE as usize * 4))
            .map(|index| index as f32)
            .collect();
        let turns = vec![
            SpeakerTurn {
                start_ms: 500,
                end_ms: 1_500,
                speaker: 0,
            },
            SpeakerTurn {
                start_ms: 2_000,
                end_ms: 3_000,
                speaker: 1,
            },
        ];
        let mut mock = MockTranscriber {
            texts: vec!["hello world", "   "],
            calls: Vec::new(),
        };
        let out = decode_turns(&turns, &samples, &mut mock).unwrap();
        assert_eq!(mock.calls, vec![19_200, 19_200], "每段解码应前后各留 100ms");
        assert_eq!(out.len(), 1, "空文本不应生成段落");
        assert_eq!(out[0].text, "hello world");
        assert_eq!(out[0].speaker, 0);
        assert_eq!(out[0].start_ms, 500);
    }

    #[test]
    fn diarization_rewrites_markdown_with_speakers_and_keeps_audio() {
        let (library, root, meta, _, audio) = setup("speakers");
        let job = PostJob {
            library: library.clone(),
            meta,
            audio: Some(audio.clone()),
            remember_voices: false,
            speaker_count: 0,
            snapshot: None,
        };
        let report = process(&job, &diarization(), &decoded());
        assert_eq!(report.assigned, 2);
        assert!(report.updated_markdown);
        let kept = report.audio_kept.expect("录音默认保留");
        assert!(library.folder().join(&kept).is_file());
        assert!(!audio.exists(), "临时音频应移入转写库");
        let content = library.read("id-1").unwrap();
        assert!(content.contains("**Speaker A** [00:00] first sentence"));
        assert!(content.contains("**Speaker B** [00:03] second sentence"));
        assert!(!content.contains("**[00:00]**"));
        assert_eq!(
            library.load_index().entries[0].audio.as_deref(),
            Some(kept.as_str())
        );
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn reprocessed_translations_are_written_to_markdown() {
        let (library, root, meta, _, audio) = setup("translation");
        let mut decoded = decoded();
        decoded[0].translation = Some("第一句".into());
        let job = PostJob {
            library: library.clone(),
            meta,
            audio: Some(audio),
            remember_voices: false,
            speaker_count: 0,
            snapshot: None,
        };
        let report = process(&job, &diarization(), &decoded);
        assert!(report.updated_markdown);
        let content = library.read("id-1").unwrap();
        assert!(content.contains("> 第一句"), "{content}");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn keep_audio_moves_recording_into_library() {
        let (library, root, meta, _, audio) = setup("keep");
        let job = PostJob {
            library: library.clone(),
            meta,
            audio: Some(audio.clone()),
            remember_voices: false,
            speaker_count: 0,
            snapshot: None,
        };
        let report = process(&job, &diarization(), &[]);
        assert_eq!(report.assigned, 0);
        let kept = report.audio_kept.expect("应保留音频");
        assert!(library.folder().join(&kept).is_file());
        assert!(!audio.exists());
        assert_eq!(
            library.load_index().entries[0].audio.as_deref(),
            Some(kept.as_str())
        );
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn locally_edited_transcript_is_not_overwritten() {
        let (library, root, meta, _, audio) = setup("edited");
        let original = library.read("id-1").unwrap();
        let edited = original.replace("first sentence", "用户改过的第一句");
        let file = library.load_index().entries[0].file.clone();
        std::fs::write(library.folder().join(file), &edited).unwrap();
        let job = PostJob {
            library: library.clone(),
            meta,
            audio: Some(audio),
            remember_voices: false,
            speaker_count: 0,
            snapshot: None,
        };
        let report = process(&job, &diarization(), &decoded());
        assert_eq!(report.assigned, 2);
        assert!(!report.updated_markdown, "手改过的文件不得被重写");
        assert_eq!(library.read("id-1").unwrap(), edited);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn matched_voice_print_names_speaker_and_updates_print() {
        let (library, root, meta, _, audio) = setup("voiceprint-match");
        let store = VoicePrintStore::new(library.data_dir());
        let prints = vec![voiceprint::VoicePrint::new(
            "p1".into(),
            "Alice",
            EMBEDDING_MODEL,
            &[1.0, 0.0],
            "2026-12-18T09:00:00+08:00",
        )];
        store.save(&prints).unwrap();
        let job = PostJob {
            library: library.clone(),
            meta,
            audio: Some(audio),
            remember_voices: true,
            speaker_count: 0,
            snapshot: None,
        };
        let report = process(&job, &diarization(), &decoded());
        assert_eq!(report.assigned, 2);
        let content = library.read("id-1").unwrap();
        assert!(content.contains("**Alice** [00:00] first sentence"));
        assert!(content.contains("**Speaker B** [00:03] second sentence"));
        let speakers = library.speakers("id-1").unwrap();
        assert_eq!(speakers.len(), 2);
        assert_eq!(speakers[0].label, "Alice");
        assert_eq!(speakers[0].match_kind.as_deref(), Some("auto"));
        assert_eq!(speakers[0].voice_print_id.as_deref(), Some("p1"));
        assert_eq!(speakers[1].label, "Speaker B");
        assert!(speakers[1].voice_print_id.is_none());
        let updated = store.load();
        assert_eq!(updated.len(), 1);
        assert_eq!(updated[0].meetings, 2, "匹配后应更新声纹出现次数");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn prepare_session_moves_audio_saves_snapshot_and_awaits_manual_trigger() {
        let (library, root, meta, segments, audio) = setup("manual-pending");
        prepare_session(&library, &meta, &segments, &audio).unwrap();
        assert!(!audio.exists(), "临时音频应移入转写库");
        let entry = library.load_index().entries[0].clone();
        assert!(entry.postprocess_pending, "应等待手动触发人声分离");
        let audio_rel = entry.audio.clone().expect("索引应记录音频");
        let audio_path = library.folder().join(&audio_rel);
        assert!(audio_path.is_file());
        let snapshot = library.read_postprocess_snapshot("id-1").unwrap();
        assert_eq!(snapshot.segments.len(), 2);
        assert_eq!(library.speakers("id-1").unwrap().len(), 0);

        let snapshot_path = library.postprocess_snapshot_path("id-1");
        let job = PostJob {
            library: library.clone(),
            meta: snapshot.meta,
            audio: Some(audio_path.clone()),
            remember_voices: false,
            speaker_count: 0,
            snapshot: Some(snapshot_path.clone()),
        };
        let report = process(&job, &diarization(), &decoded());
        assert_eq!(report.assigned, 2);
        assert!(report.updated_markdown);
        assert!(audio_path.is_file(), "录音默认保留");
        assert!(!snapshot_path.exists(), "人声分离完成后删除快照");
        let entry = library.load_index().entries[0].clone();
        assert!(!entry.postprocess_pending);
        assert!(entry.audio.is_some());
        assert!(library.read("id-1").unwrap().contains("**Speaker A**"));
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn manual_postprocess_keeps_audio_when_requested() {
        let (library, root, meta, segments, audio) = setup("manual-keep");
        prepare_session(&library, &meta, &segments, &audio).unwrap();
        let entry = library.load_index().entries[0].clone();
        let audio_path = library.folder().join(entry.audio.clone().unwrap());
        let snapshot = library.read_postprocess_snapshot("id-1").unwrap();
        let job = PostJob {
            library: library.clone(),
            meta: snapshot.meta,
            audio: Some(audio_path.clone()),
            remember_voices: false,
            speaker_count: 0,
            snapshot: Some(library.postprocess_snapshot_path("id-1")),
        };
        process(&job, &diarization(), &decoded());
        assert!(audio_path.is_file(), "人声分离后保留音频");
        let entry = library.load_index().entries[0].clone();
        assert!(!entry.postprocess_pending);
        assert!(entry.audio.is_some());
        std::fs::remove_dir_all(root).ok();
    }
}
