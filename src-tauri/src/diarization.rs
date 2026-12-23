use std::collections::HashMap;
use std::path::{Path, PathBuf};

use sherpa_onnx::{
    FastClusteringConfig, OfflineSpeakerDiarization, OfflineSpeakerDiarizationConfig,
    OfflineSpeakerSegmentationModelConfig, OfflineSpeakerSegmentationPyannoteModelConfig,
    SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig,
};

use crate::models::catalog::{self, CatalogEntry};
use crate::paths::ModelSearchRoots;
use crate::transcript::TranscriptSegment;

pub const SEGMENTATION_MODEL_ID: &str = "diarization-segmentation";
pub const EMBEDDING_MODEL_ID: &str = "diarization-embedding";

const CLUSTERING_THRESHOLD: f32 = 0.6;
const SAMPLE_RATE: u32 = 16_000;
const NEAREST_REACH_MS: u64 = 1_000;

#[derive(Debug, Clone, PartialEq)]
pub struct DiarizationSegment {
    pub start: f32,
    pub end: f32,
    pub speaker: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiarizationCluster {
    pub speaker: i32,
    pub centroid: Vec<f32>,
    pub voice: Option<Vec<f32>>,
    pub speech_seconds: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Diarization {
    pub segments: Vec<DiarizationSegment>,
    pub clusters: Vec<DiarizationCluster>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeakerTurn {
    pub start_ms: u64,
    pub end_ms: u64,
    pub speaker: i32,
}

const TURN_MERGE_GAP_MS: u64 = 800;
const MAX_TURN_MS: u64 = 15_000;

#[derive(Debug, Clone)]
pub struct DiarizationModels {
    pub segmentation: PathBuf,
    pub embedding: PathBuf,
}

fn model_file(roots: &ModelSearchRoots, entry: &CatalogEntry) -> Result<PathBuf, String> {
    let dir = crate::paths::locate_diarization(roots, entry)?.path;
    let file = entry
        .required
        .diarization
        .as_ref()
        .and_then(|required| required.files.first())
        .ok_or_else(|| format!("model {} has no diarization file", entry.id))?;
    let path = dir.join(file);
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!("missing model file {}", path.display()))
    }
}

pub fn resolve_embedding_model(roots: &ModelSearchRoots) -> Result<PathBuf, String> {
    let entry = catalog::entry(EMBEDDING_MODEL_ID)
        .ok_or_else(|| "diarization embedding model is not in the catalog".to_owned())?;
    model_file(roots, entry)
}

pub fn resolve_models(roots: &ModelSearchRoots) -> Result<DiarizationModels, String> {
    let segmentation_entry = catalog::entry(SEGMENTATION_MODEL_ID)
        .ok_or_else(|| "diarization segmentation model is not in the catalog".to_owned())?;
    let embedding_entry = catalog::entry(EMBEDDING_MODEL_ID)
        .ok_or_else(|| "diarization embedding model is not in the catalog".to_owned())?;
    Ok(DiarizationModels {
        segmentation: model_file(roots, segmentation_entry)?,
        embedding: model_file(roots, embedding_entry)?,
    })
}

pub fn extract_speaker_embedding(
    embedding_model: &Path,
    samples: &[f32],
) -> Result<Vec<f32>, String> {
    const MAX_SAMPLE_SECONDS: usize = 30;
    let extractor = SpeakerEmbeddingExtractor::create(&SpeakerEmbeddingExtractorConfig {
        model: Some(embedding_model.to_string_lossy().into_owned()),
        num_threads: 1,
        debug: false,
        provider: Some("cpu".into()),
    })
    .ok_or_else(|| "failed to create speaker embedding extractor".to_owned())?;
    let limit = samples.len().min(SAMPLE_RATE as usize * MAX_SAMPLE_SECONDS);
    let stream = extractor
        .create_stream()
        .ok_or_else(|| "failed to create speaker embedding stream".to_owned())?;
    stream.accept_waveform(SAMPLE_RATE as i32, &samples[..limit]);
    stream.input_finished();
    if !extractor.is_ready(&stream) {
        return Err("audio sample is too short for speaker embedding".to_owned());
    }
    let embedding = extractor
        .compute(&stream)
        .ok_or_else(|| "failed to compute speaker embedding".to_owned())?;
    if embedding.is_empty() {
        return Err("empty speaker embedding".to_owned());
    }
    Ok(normalize_local(&embedding))
}

pub fn load_wav_pcm16(path: &Path) -> Result<Vec<f32>, String> {
    let data =
        std::fs::read(path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err(format!("{} is not a RIFF/WAVE file", path.display()));
    }
    let mut pos = 12usize;
    let mut format = 0u16;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits = 0u16;
    let mut samples: Option<Vec<f32>> = None;
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]])
            as usize;
        let body = pos + 8;
        let end = body.saturating_add(size).min(data.len());
        if id == b"fmt " && end >= body + 16 {
            format = u16::from_le_bytes([data[body], data[body + 1]]);
            channels = u16::from_le_bytes([data[body + 2], data[body + 3]]);
            sample_rate = u32::from_le_bytes([
                data[body + 4],
                data[body + 5],
                data[body + 6],
                data[body + 7],
            ]);
            bits = u16::from_le_bytes([data[body + 14], data[body + 15]]);
        } else if id == b"data" {
            if format != 1 || channels != 1 || bits != 16 || sample_rate != SAMPLE_RATE {
                return Err(format!(
                    "unsupported WAV {}: format={format} bits={bits} channels={channels} rate={sample_rate}",
                    path.display()
                ));
            }
            let mut out = Vec::with_capacity((end - body) / 2);
            for pair in data[body..end].chunks_exact(2) {
                out.push(i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0);
            }
            samples = Some(out);
        }
        pos = body + size + (size & 1);
    }
    samples.ok_or_else(|| format!("WAV {} has no data chunk", path.display()))
}

pub fn diarize_file(models: &DiarizationModels, wav: &Path) -> Result<Diarization, String> {
    let samples = load_wav_pcm16(wav)?;
    diarize_samples(models, &samples, None)
}

fn cluster_count(num_speakers: Option<u32>) -> i32 {
    num_speakers
        .filter(|n| *n > 0)
        .map_or(-1, |n| i32::try_from(n).unwrap_or(i32::MAX))
}

pub fn diarize_samples(
    models: &DiarizationModels,
    samples: &[f32],
    num_speakers: Option<u32>,
) -> Result<Diarization, String> {
    let config = OfflineSpeakerDiarizationConfig {
        segmentation: OfflineSpeakerSegmentationModelConfig {
            pyannote: OfflineSpeakerSegmentationPyannoteModelConfig {
                model: Some(models.segmentation.to_string_lossy().into_owned()),
                window_shift_ratio: 0.1,
            },
            num_threads: 1,
            debug: false,
            provider: Some("cpu".into()),
        },
        embedding: SpeakerEmbeddingExtractorConfig {
            model: Some(models.embedding.to_string_lossy().into_owned()),
            num_threads: 1,
            debug: false,
            provider: Some("cpu".into()),
        },
        clustering: FastClusteringConfig {
            num_clusters: cluster_count(num_speakers),
            threshold: CLUSTERING_THRESHOLD,
            compute_confidence: false,
        },
        min_duration_on: 0.3,
        min_duration_off: 0.5,
    };
    let diarizer = OfflineSpeakerDiarization::create(&config)
        .ok_or_else(|| "failed to create offline speaker diarizer".to_owned())?;
    if diarizer.sample_rate() != SAMPLE_RATE as i32 {
        return Err(format!(
            "diarization model expects {} Hz, got {SAMPLE_RATE}",
            diarizer.sample_rate()
        ));
    }
    let result = diarizer
        .process(samples)
        .ok_or_else(|| "speaker diarization failed".to_owned())?;
    let segments: Vec<DiarizationSegment> = result
        .sort_by_start_time()
        .into_iter()
        .map(|segment| DiarizationSegment {
            start: segment.start,
            end: segment.end,
            speaker: segment.speaker,
        })
        .collect();
    let clusters = cluster_embeddings(&segments, samples, &models.embedding);
    Ok(Diarization { segments, clusters })
}

pub fn build_turns(diarization: &Diarization) -> Vec<SpeakerTurn> {
    let mut segments = diarization.segments.clone();
    segments.sort_by(|a, b| {
        a.start
            .partial_cmp(&b.start)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(
                a.end
                    .partial_cmp(&b.end)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
    });
    let mut turns: Vec<SpeakerTurn> = Vec::new();
    for segment in segments {
        let start_ms = (segment.start.max(0.0) * 1000.0).round() as u64;
        let end_ms = (segment.end.max(segment.start) * 1000.0).round() as u64;
        if end_ms <= start_ms {
            continue;
        }
        let mut cursor = start_ms;
        while cursor < end_ms {
            let piece_end = end_ms.min(cursor.saturating_add(MAX_TURN_MS));
            let merge = turns.last().is_some_and(|last| {
                last.speaker == segment.speaker
                    && cursor <= last.end_ms.saturating_add(TURN_MERGE_GAP_MS)
                    && piece_end.saturating_sub(last.start_ms) <= MAX_TURN_MS
            });
            if merge {
                if let Some(last) = turns.last_mut() {
                    last.end_ms = last.end_ms.max(piece_end);
                }
            } else {
                turns.push(SpeakerTurn {
                    start_ms: cursor,
                    end_ms: piece_end,
                    speaker: segment.speaker,
                });
            }
            cursor = piece_end;
        }
    }
    turns.sort_by_key(|turn| (turn.start_ms, turn.end_ms));
    turns
}

fn overlap_seconds(a: &DiarizationSegment, b: &DiarizationSegment) -> f32 {
    (a.end.min(b.end) - a.start.max(b.start)).max(0.0)
}

fn normalize_local(vector: &[f32]) -> Vec<f32> {
    let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm <= 0.0 {
        return vec![0.0; vector.len()];
    }
    vector.iter().map(|v| v / norm).collect()
}

fn cluster_embeddings(
    segments: &[DiarizationSegment],
    samples: &[f32],
    embedding_model: &Path,
) -> Vec<DiarizationCluster> {
    let mut order: Vec<i32> = Vec::new();
    let mut speech: HashMap<i32, f32> = HashMap::new();
    for segment in segments {
        if !order.contains(&segment.speaker) {
            order.push(segment.speaker);
        }
        *speech.entry(segment.speaker).or_default() += (segment.end - segment.start).max(0.0);
    }
    let extractor = SpeakerEmbeddingExtractor::create(&SpeakerEmbeddingExtractorConfig {
        model: Some(embedding_model.to_string_lossy().into_owned()),
        num_threads: 1,
        debug: false,
        provider: Some("cpu".into()),
    });
    struct Accum {
        all: Vec<f32>,
        all_weight: f32,
        clean: Vec<f32>,
        clean_weight: f32,
        dim: usize,
    }
    let mut accum: HashMap<i32, Accum> = HashMap::new();
    if let Some(extractor) = extractor.as_ref() {
        let mixed: Vec<bool> = segments
            .iter()
            .map(|segment| {
                segments.iter().any(|other| {
                    other.speaker != segment.speaker && overlap_seconds(segment, other) > 0.05
                })
            })
            .collect();
        for (index, segment) in segments.iter().enumerate() {
            let start = (segment.start * SAMPLE_RATE as f32).round().max(0.0) as usize;
            let end =
                ((segment.end * SAMPLE_RATE as f32).round().max(0.0) as usize).min(samples.len());
            if end <= start + (SAMPLE_RATE as usize / 20) {
                continue;
            }
            let Some(stream) = extractor.create_stream() else {
                continue;
            };
            stream.accept_waveform(SAMPLE_RATE as i32, &samples[start..end]);
            stream.input_finished();
            if !extractor.is_ready(&stream) {
                continue;
            }
            let Some(embedding) = extractor.compute(&stream) else {
                continue;
            };
            let normalized = normalize_local(&embedding);
            let weight = (segment.end - segment.start).max(0.0);
            let entry = accum.entry(segment.speaker).or_insert_with(|| Accum {
                all: vec![0.0; normalized.len()],
                all_weight: 0.0,
                clean: vec![0.0; normalized.len()],
                clean_weight: 0.0,
                dim: normalized.len(),
            });
            if entry.dim != normalized.len() {
                continue;
            }
            for (slot, value) in entry.all.iter_mut().zip(normalized.iter()) {
                *slot += *value * weight;
            }
            entry.all_weight += weight;
            if !mixed[index] {
                for (slot, value) in entry.clean.iter_mut().zip(normalized.iter()) {
                    *slot += *value * weight;
                }
                entry.clean_weight += weight;
            }
        }
    }
    order
        .into_iter()
        .map(|speaker| {
            let (centroid, voice) = match accum.get(&speaker) {
                Some(acc) if acc.all_weight > 0.0 => (
                    normalize_local(&acc.all),
                    (acc.clean_weight > 0.0).then(|| normalize_local(&acc.clean)),
                ),
                _ => (Vec::new(), None),
            };
            DiarizationCluster {
                speaker,
                centroid,
                voice,
                speech_seconds: speech.get(&speaker).copied().unwrap_or(0.0),
            }
        })
        .collect()
}

fn letter(index: usize) -> String {
    const ALPHABET: &[u8; 26] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    if index < 26 {
        String::from_utf8_lossy(&ALPHABET[index..index + 1]).into_owned()
    } else {
        format!("{}{}", letter(index / 26 - 1), letter(index % 26))
    }
}

pub fn speaker_letters(diarization: &Diarization) -> HashMap<i32, String> {
    let mut first_seen: HashMap<i32, f32> = HashMap::new();
    for segment in &diarization.segments {
        first_seen
            .entry(segment.speaker)
            .and_modify(|start| *start = start.min(segment.start))
            .or_insert(segment.start);
    }
    let mut ordered: Vec<(i32, f32)> = first_seen.into_iter().collect();
    ordered.sort_by(|a, b| {
        a.1.partial_cmp(&b.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.0.cmp(&b.0))
    });
    ordered
        .into_iter()
        .enumerate()
        .map(|(index, (speaker, _))| (speaker, letter(index)))
        .collect()
}

pub fn speaker_at(diarization: &Diarization, start_ms: u64, end_ms: u64) -> Option<i32> {
    let start = start_ms as f32 / 1000.0;
    let end = end_ms as f32 / 1000.0;
    let mut best: Option<(f32, i32)> = None;
    for segment in &diarization.segments {
        let overlap = end.min(segment.end) - start.max(segment.start);
        if overlap > 0.0 && best.is_none_or(|(current, _)| overlap > current) {
            best = Some((overlap, segment.speaker));
        }
    }
    if let Some((_, speaker)) = best {
        return Some(speaker);
    }
    let middle = (start + end) / 2.0;
    let mut nearest: Option<(f32, i32)> = None;
    for segment in &diarization.segments {
        let distance = (segment.start - middle).max(middle - segment.end).max(0.0);
        if distance <= NEAREST_REACH_MS as f32 / 1000.0
            && nearest.is_none_or(|(current, _)| distance < current)
        {
            nearest = Some((distance, segment.speaker));
        }
    }
    nearest.map(|(_, speaker)| speaker)
}

pub fn assign_speakers(segments: &mut [TranscriptSegment], diarization: &Diarization) -> usize {
    let labels: HashMap<i32, String> = speaker_letters(diarization)
        .into_iter()
        .map(|(speaker, letter)| (speaker, format!("Speaker {letter}")))
        .collect();
    assign_speakers_with_labels(segments, diarization, &labels)
}

pub fn assign_speakers_with_labels(
    segments: &mut [TranscriptSegment],
    diarization: &Diarization,
    labels: &HashMap<i32, String>,
) -> usize {
    let mut assigned = 0usize;
    for segment in segments.iter_mut() {
        if let Some(speaker) = speaker_at(diarization, segment.start_ms, segment.end_ms) {
            if let Some(label) = labels.get(&speaker) {
                segment.speaker = Some(label.clone());
                assigned += 1;
            }
        }
    }
    assigned
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::{SegmentState, TranslationState};

    #[test]
    fn speaker_count_selects_num_clusters() {
        assert_eq!(cluster_count(None), -1);
        assert_eq!(cluster_count(Some(0)), -1);
        assert_eq!(cluster_count(Some(3)), 3);
    }

    fn seg(id: &str, start_ms: u64, end_ms: u64) -> TranscriptSegment {
        TranscriptSegment {
            id: id.into(),
            start_ms,
            end_ms,
            text: "hello".into(),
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
                    start: 2.0,
                    end: 4.0,
                    speaker: 7,
                },
                DiarizationSegment {
                    start: 0.0,
                    end: 1.5,
                    speaker: 3,
                },
                DiarizationSegment {
                    start: 5.0,
                    end: 6.0,
                    speaker: 3,
                },
            ],
            clusters: Vec::new(),
        }
    }

    #[test]
    fn letters_follow_first_spoken_time() {
        let letters = speaker_letters(&diarization());
        assert_eq!(letters.get(&3).map(String::as_str), Some("A"));
        assert_eq!(letters.get(&7).map(String::as_str), Some("B"));
    }

    #[test]
    fn speaker_at_prefers_largest_overlap() {
        assert_eq!(speaker_at(&diarization(), 1_200, 2_500), Some(7));
        assert_eq!(speaker_at(&diarization(), 200, 1_000), Some(3));
        assert_eq!(speaker_at(&diarization(), 10_000, 11_000), None);
    }

    #[test]
    fn speaker_at_falls_back_to_nearby_segment() {
        assert_eq!(speaker_at(&diarization(), 4_200, 4_800), Some(7));
        assert_eq!(speaker_at(&diarization(), 10_000, 11_000), None);
    }

    #[test]
    fn assign_speakers_labels_segments() {
        let mut segments = vec![
            seg("a", 200, 900),
            seg("b", 2_500, 3_000),
            seg("c", 20_000, 21_000),
        ];
        let assigned = assign_speakers(&mut segments, &diarization());
        assert_eq!(assigned, 2);
        assert_eq!(segments[0].speaker.as_deref(), Some("Speaker A"));
        assert_eq!(segments[1].speaker.as_deref(), Some("Speaker B"));
        assert_eq!(segments[2].speaker, None);
    }

    #[test]
    fn build_turns_merges_close_same_speaker_and_splits_long_audio() {
        let diarization = Diarization {
            segments: vec![
                DiarizationSegment {
                    start: 0.0,
                    end: 2.0,
                    speaker: 1,
                },
                DiarizationSegment {
                    start: 2.5,
                    end: 4.0,
                    speaker: 1,
                },
                DiarizationSegment {
                    start: 4.2,
                    end: 5.0,
                    speaker: 2,
                },
                DiarizationSegment {
                    start: 5.1,
                    end: 21.0,
                    speaker: 2,
                },
            ],
            clusters: Vec::new(),
        };
        let turns = build_turns(&diarization);
        assert_eq!(
            turns.len(),
            4,
            "同说话人近邻合并、异说话人分开、超长轮次切分"
        );
        assert_eq!(
            turns[0],
            SpeakerTurn {
                start_ms: 0,
                end_ms: 4_000,
                speaker: 1
            }
        );
        assert_eq!(
            turns[1],
            SpeakerTurn {
                start_ms: 4_200,
                end_ms: 5_000,
                speaker: 2
            }
        );
        assert_eq!(
            turns[2],
            SpeakerTurn {
                start_ms: 5_100,
                end_ms: 20_100,
                speaker: 2
            }
        );
        assert_eq!(
            turns[3],
            SpeakerTurn {
                start_ms: 20_100,
                end_ms: 21_000,
                speaker: 2
            }
        );
    }

    #[test]
    fn wav_loader_reads_pcm16_mono() {
        let dir = std::env::temp_dir().join(format!("diar-wav-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.wav");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36u32 + 4).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&16000u32.to_le_bytes());
        bytes.extend_from_slice(&32000u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&4u32.to_le_bytes());
        bytes.extend_from_slice(&16384i16.to_le_bytes());
        bytes.extend_from_slice(&(-16384i16).to_le_bytes());
        std::fs::write(&path, bytes).unwrap();
        let samples = load_wav_pcm16(&path).unwrap();
        assert_eq!(samples.len(), 2);
        assert!((samples[0] - 0.5).abs() < 0.001);
        assert!((samples[1] + 0.5).abs() < 0.001);
        std::fs::remove_dir_all(dir).ok();
    }
}
