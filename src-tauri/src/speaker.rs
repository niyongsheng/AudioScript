use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};

use sherpa_onnx::{SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig};

use crate::asr::TARGET_SAMPLE_RATE;
use crate::session::UiEvent;
use crate::session_core::SessionCore;
use crate::session_recorder::RecorderHandle;
use crate::voiceprint::{self, VoicePrintStore, EMBEDDING_MODEL};

const RING_SECONDS: u32 = 30;

pub struct AudioRing {
    buf: Vec<f32>,
    write: usize,
    total: u64,
    sample_rate: u32,
}

impl AudioRing {
    pub fn new() -> Self {
        Self::with_capacity(
            TARGET_SAMPLE_RATE as usize * RING_SECONDS as usize,
            TARGET_SAMPLE_RATE,
        )
    }

    fn with_capacity(capacity: usize, sample_rate: u32) -> Self {
        Self {
            buf: vec![0.0; capacity.max(1)],
            write: 0,
            total: 0,
            sample_rate,
        }
    }

    pub fn push(&mut self, chunk: &[f32]) {
        if chunk.is_empty() {
            return;
        }
        let cap = self.buf.len();
        if chunk.len() >= cap {
            let tail = &chunk[chunk.len() - cap..];
            let start = ((self.total + chunk.len() as u64) % cap as u64) as usize;
            let first = (cap - start).min(tail.len());
            self.buf[start..start + first].copy_from_slice(&tail[..first]);
            if first < tail.len() {
                let rest = tail.len() - first;
                self.buf[..rest].copy_from_slice(&tail[first..]);
            }
            self.write = start;
        } else {
            let first = (cap - self.write).min(chunk.len());
            self.buf[self.write..self.write + first].copy_from_slice(&chunk[..first]);
            if first < chunk.len() {
                let rest = chunk.len() - first;
                self.buf[..rest].copy_from_slice(&chunk[first..]);
            }
            self.write = (self.write + chunk.len()) % cap;
        }
        self.total = self.total.saturating_add(chunk.len() as u64);
    }

    pub fn slice_ms(&self, start_ms: u64, end_ms: u64) -> Vec<f32> {
        let cap = self.buf.len();
        let to_sample = |ms: u64| ms.saturating_mul(self.sample_rate as u64) / 1000;
        let filled = self.total.min(cap as u64);
        let oldest = self.total.saturating_sub(filled);
        let start = to_sample(start_ms).max(oldest).min(self.total);
        let end = to_sample(end_ms).min(self.total).max(start);
        if end <= start {
            return Vec::new();
        }
        let mut out = Vec::with_capacity((end - start) as usize);
        let mut position = (start % cap as u64) as usize;
        let mut remaining = (end - start) as usize;
        while remaining > 0 {
            let take = (cap - position).min(remaining);
            out.extend_from_slice(&self.buf[position..position + take]);
            remaining -= take;
            position = (position + take) % cap;
        }
        out
    }
}

pub struct SpeakerJob {
    pub segment_id: String,
    pub samples: Vec<f32>,
    pub speech_seconds: f32,
    pub model: PathBuf,
    pub voiceprints: VoicePrintStore,
    pub core: Arc<Mutex<SessionCore>>,
    pub events: Sender<UiEvent>,
    pub recorder: RecorderHandle,
}

static SPEAKER_TX: OnceLock<Sender<SpeakerJob>> = OnceLock::new();

pub fn init_worker() -> Result<(), String> {
    if SPEAKER_TX.get().is_some() {
        return Ok(());
    }
    let (tx, rx) = mpsc::channel::<SpeakerJob>();
    std::thread::Builder::new()
        .name("speaker-worker".into())
        .spawn(move || {
            let mut extractor: Option<(PathBuf, SpeakerEmbeddingExtractor)> = None;
            while let Ok(job) = rx.recv() {
                let needs_load = extractor
                    .as_ref()
                    .is_none_or(|(path, _)| path != &job.model);
                if needs_load {
                    let config = SpeakerEmbeddingExtractorConfig {
                        model: Some(job.model.to_string_lossy().into_owned()),
                        num_threads: 1,
                        debug: false,
                        provider: Some("cpu".into()),
                    };
                    match SpeakerEmbeddingExtractor::create(&config) {
                        Some(created) => extractor = Some((job.model.clone(), created)),
                        None => {
                            tracing::warn!(
                                path = %job.model.display(),
                                "failed to load speaker embedding model for live identification"
                            );
                            extractor = None;
                            continue;
                        }
                    }
                }
                let Some((_, extractor)) = extractor.as_ref() else {
                    continue;
                };
                let Some(stream) = extractor.create_stream() else {
                    continue;
                };
                stream.accept_waveform(TARGET_SAMPLE_RATE as i32, &job.samples);
                stream.input_finished();
                if !extractor.is_ready(&stream) {
                    continue;
                }
                let Some(embedding) = extractor.compute(&stream) else {
                    continue;
                };
                let prints = job.voiceprints.load();
                if prints.is_empty() {
                    continue;
                }
                let Some(matched) = voiceprint::match_live_utterance(
                    &embedding,
                    job.speech_seconds,
                    &prints,
                    EMBEDDING_MODEL,
                ) else {
                    continue;
                };
                let changed = {
                    let mut core = job.core.lock().expect("session core mutex poisoned");
                    core.on_speaker(&job.segment_id, &matched.name)
                };
                if let Some(seg) = changed {
                    tracing::info!(
                        segment = %job.segment_id,
                        speaker = %matched.name,
                        distance = matched.distance,
                        "live speaker identified"
                    );
                    job.recorder.segment(&seg);
                    let _ = job.events.send(UiEvent::Segments(vec![seg]));
                }
            }
            tracing::debug!("speaker worker exited");
        })
        .map_err(|e| format!("failed to start speaker worker: {e}"))?;
    let _ = SPEAKER_TX.set(tx);
    Ok(())
}

pub fn submit(job: SpeakerJob) {
    let Some(tx) = SPEAKER_TX.get() else {
        tracing::warn!("speaker worker not initialized; live speaker job dropped");
        return;
    };
    if tx.send(job).is_err() {
        tracing::warn!("speaker worker exited; live speaker job dropped");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_buffer_slices_absolute_times_with_wraparound() {
        let mut ring = AudioRing::with_capacity(8, 1_000);
        ring.push(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        let all = ring.slice_ms(0, 6);
        assert_eq!(all, vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        ring.push(&[7.0, 8.0, 9.0, 10.0]);
        let tail = ring.slice_ms(2, 10);
        assert_eq!(tail, vec![3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0]);
        let clamped = ring.slice_ms(0, 4);
        assert_eq!(clamped, vec![3.0, 4.0]);
        assert!(ring.slice_ms(2_000, 3_000).is_empty());
    }
}
