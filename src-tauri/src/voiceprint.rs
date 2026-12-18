use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use typeshare::typeshare;

pub const EMBEDDING_MODEL: &str = "sherpa-onnx/3dspeaker-campplus-zh-cn-16k@1";
pub const MIN_SPEECH_SECONDS: f32 = 10.0;
pub const MAX_COSINE_DISTANCE: f64 = 0.30;
pub const MIN_MARGIN: f64 = 0.10;
pub const RECENT_KEPT: usize = 3;
pub const LIVE_MIN_SPEECH_SECONDS: f32 = 1.0;
pub const LIVE_MAX_COSINE_DISTANCE: f64 = 0.35;
pub const LIVE_MIN_MARGIN: f64 = 0.08;

const FILE_NAME: &str = "voiceprints.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VoicePrint {
    pub id: String,
    pub name: String,
    pub model: String,
    pub centroid: Vec<f32>,
    #[serde(default)]
    pub recent: Vec<Vec<f32>>,
    #[serde(default)]
    pub meetings: u32,
    pub created_at: String,
    pub last_heard_at: String,
}

#[typeshare]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VoicePrintSummary {
    pub id: String,
    pub name: String,
    pub meetings: u32,
    pub last_heard_at: String,
    pub created_at: String,
    pub model: String,
    pub compatible: bool,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum VoicePrintError {
    #[error("voiceprint not found: {0}")]
    NotFound(String),
    #[error("invalid voiceprint name")]
    InvalidName,
    #[error("duplicate voiceprint name: {0}")]
    DuplicateName(String),
    #[error("voiceprint I/O failed: {0}")]
    Io(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct VoicePrintFile {
    #[serde(default = "file_version")]
    version: u32,
    #[serde(default)]
    prints: Vec<VoicePrint>,
}

fn file_version() -> u32 {
    1
}

pub fn normalize(vector: &[f32]) -> Vec<f32> {
    let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm <= 0.0 {
        return vec![0.0; vector.len()];
    }
    vector.iter().map(|v| v / norm).collect()
}

pub fn cosine_distance(a: &[f32], b: &[f32]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return f64::INFINITY;
    }
    let mut dot = 0.0f64;
    let mut norm_a = 0.0f64;
    let mut norm_b = 0.0f64;
    for (x, y) in a.iter().zip(b.iter()) {
        let (x, y) = (*x as f64, *y as f64);
        dot += x * y;
        norm_a += x * x;
        norm_b += y * y;
    }
    if norm_a <= 0.0 || norm_b <= 0.0 {
        return f64::INFINITY;
    }
    1.0 - dot / (norm_a.sqrt() * norm_b.sqrt())
}

impl VoicePrint {
    pub fn new(id: String, name: &str, model: &str, embedding: &[f32], at: &str) -> Self {
        Self {
            id,
            name: name.to_owned(),
            model: model.to_owned(),
            centroid: normalize(embedding),
            recent: Vec::new(),
            meetings: 1,
            created_at: at.to_owned(),
            last_heard_at: at.to_owned(),
        }
    }

    pub fn hear(&mut self, embedding: &[f32], at: &str, is_new_meeting: bool) {
        if embedding.is_empty() || embedding.len() != self.centroid.len() {
            return;
        }
        self.recent.push(embedding.to_vec());
        if self.recent.len() > RECENT_KEPT {
            let excess = self.recent.len() - RECENT_KEPT;
            self.recent.drain(..excess);
        }
        let mut sum = vec![0.0f32; self.centroid.len()];
        for vector in std::iter::once(&self.centroid).chain(self.recent.iter()) {
            for (slot, value) in sum.iter_mut().zip(vector.iter()) {
                *slot += *value;
            }
        }
        self.centroid = normalize(&sum);
        if is_new_meeting {
            self.meetings += 1;
        }
        if at > self.last_heard_at.as_str() {
            self.last_heard_at = at.to_owned();
        }
    }

    pub fn unhear(&mut self, embedding: &[f32]) -> bool {
        if embedding.is_empty() || embedding.len() != self.centroid.len() {
            return false;
        }
        let Some(position) = self.recent.iter().rposition(|vector| vector == embedding) else {
            return false;
        };
        let mut sum = vec![0.0f64; self.centroid.len()];
        for vector in &self.recent[..=position] {
            for (slot, value) in sum.iter_mut().zip(vector.iter()) {
                *slot += *value as f64;
            }
        }
        self.recent.remove(position);
        let along: f64 = self
            .centroid
            .iter()
            .zip(sum.iter())
            .map(|(a, b)| *a as f64 * *b)
            .sum();
        let sum_sq: f64 = sum.iter().map(|v| v * v).sum();
        let discriminant = along * along - sum_sq + 1.0;
        if discriminant < 0.0 {
            return false;
        }
        let scale = along + discriminant.sqrt();
        let rebuilt: Vec<f32> = self
            .centroid
            .iter()
            .zip(sum.iter())
            .map(|(c, s)| (scale * *c as f64 - *s) as f32)
            .collect();
        self.centroid = normalize(&rebuilt);
        if self.meetings > 0 {
            self.meetings -= 1;
        }
        true
    }
}

pub fn enroll_or_update(
    prints: &mut Vec<VoicePrint>,
    name: &str,
    model: &str,
    embedding: &[f32],
    at: &str,
) -> String {
    if let Some(position) = prints
        .iter()
        .position(|print| print.model == model && print.name.to_lowercase() == name.to_lowercase())
    {
        prints[position].hear(embedding, at, true);
        return prints[position].id.clone();
    }
    let id = uuid::Uuid::new_v4().to_string();
    prints.push(VoicePrint::new(id.clone(), name, model, embedding, at));
    id
}

#[derive(Debug, Clone, PartialEq)]
pub struct MatchResult {
    pub print_id: Option<String>,
    pub distance: f64,
}

pub struct MatchInput<'a> {
    pub key: &'a str,
    pub speech_seconds: f32,
    pub voice: Option<&'a [f32]>,
}

pub fn match_prints(
    inputs: &[MatchInput],
    prints: &[VoicePrint],
    model: &str,
) -> HashMap<String, MatchResult> {
    let eligible: Vec<&VoicePrint> = prints.iter().filter(|print| print.model == model).collect();
    let mut matches = HashMap::new();
    let mut candidates: Vec<(&str, &str, f64)> = Vec::new();
    for input in inputs {
        if input.speech_seconds < MIN_SPEECH_SECONDS {
            continue;
        }
        let Some(voice) = input.voice.filter(|voice| !voice.is_empty()) else {
            continue;
        };
        let mut ranked: Vec<(&VoicePrint, f64)> = eligible
            .iter()
            .map(|print| (*print, cosine_distance(voice, &print.centroid)))
            .filter(|(_, distance)| distance.is_finite())
            .collect();
        ranked.sort_by(|a, b| a.1.total_cmp(&b.1));
        let Some((best, distance)) = ranked.first().copied() else {
            continue;
        };
        let rounded = (distance * 1000.0).round() / 1000.0;
        matches.insert(
            input.key.to_owned(),
            MatchResult {
                print_id: None,
                distance: rounded,
            },
        );
        let margin = if ranked.len() > 1 {
            ranked[1].1 - distance
        } else {
            f64::INFINITY
        };
        if distance < MAX_COSINE_DISTANCE && margin >= MIN_MARGIN {
            candidates.push((input.key, best.id.as_str(), distance));
        }
    }
    candidates.sort_by(|a, b| a.2.total_cmp(&b.2));
    let mut taken: Vec<&str> = Vec::new();
    for (key, print_id, _) in candidates {
        if taken.contains(&print_id) {
            continue;
        }
        taken.push(print_id);
        if let Some(entry) = matches.get_mut(key) {
            entry.print_id = Some(print_id.to_owned());
        }
    }
    matches
}

#[derive(Debug, Clone, PartialEq)]
pub struct LiveMatch {
    pub name: String,
    pub distance: f64,
}

pub fn match_live_utterance(
    voice: &[f32],
    speech_seconds: f32,
    prints: &[VoicePrint],
    model: &str,
) -> Option<LiveMatch> {
    if speech_seconds < LIVE_MIN_SPEECH_SECONDS || voice.is_empty() {
        return None;
    }
    let mut ranked: Vec<(&VoicePrint, f64)> = prints
        .iter()
        .filter(|print| print.model == model)
        .map(|print| (print, cosine_distance(voice, &print.centroid)))
        .filter(|(_, distance)| distance.is_finite())
        .collect();
    ranked.sort_by(|a, b| a.1.total_cmp(&b.1));
    let (best, distance) = ranked.first().copied()?;
    if distance >= LIVE_MAX_COSINE_DISTANCE {
        return None;
    }
    if let Some((_, second)) = ranked.get(1) {
        if second - distance < LIVE_MIN_MARGIN {
            return None;
        }
    }
    Some(LiveMatch {
        name: best.name.clone(),
        distance,
    })
}

#[derive(Debug, Clone)]
pub struct VoicePrintStore {
    path: PathBuf,
}

impl VoicePrintStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(FILE_NAME),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Vec<VoicePrint> {
        match fs::read(&self.path) {
            Ok(bytes) => match serde_json::from_slice::<VoicePrintFile>(&bytes) {
                Ok(mut file) => {
                    file.prints
                        .sort_by(|a, b| b.last_heard_at.cmp(&a.last_heard_at));
                    file.prints
                }
                Err(e) => {
                    tracing::warn!(
                        path = %self.path.display(),
                        "failed to parse voice prints file; treating as empty: {e}"
                    );
                    Vec::new()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => {
                tracing::warn!(
                    path = %self.path.display(),
                    "failed to read voice prints file: {e}"
                );
                Vec::new()
            }
        }
    }

    pub fn save(&self, prints: &[VoicePrint]) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create voice print directory: {e}"))?;
        }
        let mut sorted = prints.to_vec();
        sorted.sort_by(|a, b| b.last_heard_at.cmp(&a.last_heard_at));
        let json = serde_json::to_string_pretty(&VoicePrintFile {
            version: 1,
            prints: sorted,
        })
        .map_err(|e| format!("failed to serialize voice prints: {e}"))?;
        let tmp = self.path.with_extension("json.tmp");
        {
            let mut file = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&tmp)
                .map_err(|e| format!("failed to write voice prints temp file: {e}"))?;
            file.write_all(json.as_bytes())
                .map_err(|e| format!("failed to write voice prints: {e}"))?;
            file.sync_data()
                .map_err(|e| format!("failed to sync voice prints: {e}"))?;
        }
        fs::rename(&tmp, &self.path)
            .map_err(|e| format!("failed to replace voice prints file: {e}"))?;
        Ok(())
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        let mut prints = self.load();
        prints.retain(|print| print.id != id);
        self.save(&prints)
    }

    pub fn delete_all(&self) -> Result<(), String> {
        self.save(&[])
    }

    pub fn add_manual(
        &self,
        name: &str,
        embedding: &[f32],
        at: &str,
    ) -> Result<(), VoicePrintError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 80 || name.contains(['\r', '\n']) {
            return Err(VoicePrintError::InvalidName);
        }
        let mut prints = self.load();
        let lowered = name.to_lowercase();
        if prints
            .iter()
            .any(|print| print.name.to_lowercase() == lowered)
        {
            return Err(VoicePrintError::DuplicateName(name.to_owned()));
        }
        let id = uuid::Uuid::new_v4().to_string();
        prints.push(VoicePrint {
            id,
            name: name.to_owned(),
            model: EMBEDDING_MODEL.to_owned(),
            centroid: normalize(embedding),
            recent: Vec::new(),
            meetings: 0,
            created_at: at.to_owned(),
            last_heard_at: at.to_owned(),
        });
        self.save(&prints).map_err(VoicePrintError::Io)
    }

    pub fn rename(&self, id: &str, new_name: &str) -> Result<(), VoicePrintError> {
        let name = new_name.trim();
        if name.is_empty() || name.chars().count() > 80 || name.contains(['\r', '\n']) {
            return Err(VoicePrintError::InvalidName);
        }
        let mut prints = self.load();
        let position = prints
            .iter()
            .position(|print| print.id == id)
            .ok_or_else(|| VoicePrintError::NotFound(id.to_owned()))?;
        let lowered = name.to_lowercase();
        if prints
            .iter()
            .enumerate()
            .any(|(index, print)| index != position && print.name.to_lowercase() == lowered)
        {
            return Err(VoicePrintError::DuplicateName(name.to_owned()));
        }
        prints[position].name = name.to_owned();
        self.save(&prints).map_err(VoicePrintError::Io)
    }

    pub fn summaries(&self) -> Vec<VoicePrintSummary> {
        self.load()
            .into_iter()
            .map(|print| VoicePrintSummary {
                id: print.id,
                name: print.name,
                meetings: print.meetings,
                last_heard_at: print.last_heard_at,
                created_at: print.created_at,
                compatible: print.model == EMBEDDING_MODEL,
                model: print.model,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn print(name: &str, centroid: &[f32]) -> VoicePrint {
        VoicePrint::new(
            "id-1".into(),
            name,
            EMBEDDING_MODEL,
            centroid,
            "2026-12-18T09:00:00+08:00",
        )
    }

    #[test]
    fn distance_is_zero_for_same_direction_and_one_for_opposite() {
        assert!(cosine_distance(&[1.0, 0.0], &[1.0, 0.0]).abs() < 1e-6);
        assert!((cosine_distance(&[1.0, 0.0], &[-1.0, 0.0]) - 2.0).abs() < 1e-6);
        assert!(cosine_distance(&[1.0], &[1.0, 0.0]).is_infinite());
    }

    #[test]
    fn hear_moves_centroid_and_unhear_restores_approximately() {
        let mut p = print("Alice", &[1.0, 0.0]);
        let before = p.centroid.clone();
        p.hear(&[0.0, 1.0], "2026-12-19T09:00:00+08:00", true);
        assert_eq!(p.meetings, 2);
        assert!((p.centroid[0] - p.centroid[1]).abs() < 1e-6);
        assert!(p.unhear(&[0.0, 1.0]));
        assert_eq!(p.meetings, 1);
        assert!((p.centroid[0] - before[0]).abs() < 1e-4);
        assert!((p.centroid[1] - before[1]).abs() < 1e-4);
    }

    #[test]
    fn matching_requires_confidence_margin_and_speech_duration() {
        let prints = vec![
            print("Alice", &[1.0, 0.0]),
            VoicePrint::new(
                "id-2".into(),
                "Bob",
                EMBEDDING_MODEL,
                &[0.0, 1.0],
                "2026-12-18T09:00:00+08:00",
            ),
        ];
        let voice = [0.99f32, 0.141];
        let inputs = [
            MatchInput {
                key: "a",
                speech_seconds: 12.0,
                voice: Some(&voice),
            },
            MatchInput {
                key: "short",
                speech_seconds: 3.0,
                voice: Some(&voice),
            },
        ];
        let matches = match_prints(&inputs, &prints, EMBEDDING_MODEL);
        assert_eq!(
            matches.get("a").and_then(|m| m.print_id.as_deref()),
            Some("id-1")
        );
        assert!(!matches.contains_key("short"), "不足 10 秒不参与匹配");

        let ambiguous = [0.7071f32, 0.7071];
        let inputs = [MatchInput {
            key: "b",
            speech_seconds: 12.0,
            voice: Some(&ambiguous),
        }];
        let matches = match_prints(&inputs, &prints, EMBEDDING_MODEL);
        assert!(matches["b"].print_id.is_none(), "差距不足 margin 时不命名");
    }

    #[test]
    fn one_print_only_names_one_cluster() {
        let prints = vec![print("Alice", &[1.0, 0.0])];
        let voice = [1.0f32, 0.0];
        let inputs = [
            MatchInput {
                key: "a",
                speech_seconds: 12.0,
                voice: Some(&voice),
            },
            MatchInput {
                key: "b",
                speech_seconds: 12.0,
                voice: Some(&voice),
            },
        ];
        let matches = match_prints(&inputs, &prints, EMBEDDING_MODEL);
        let named: Vec<_> = matches.values().filter(|m| m.print_id.is_some()).collect();
        assert_eq!(named.len(), 1, "同一个声纹不能同时命名两个说话人");
    }

    #[test]
    fn live_match_requires_duration_threshold_and_margin() {
        let prints = vec![
            print("Alice", &[1.0, 0.0]),
            VoicePrint::new(
                "id-2".into(),
                "Bob",
                EMBEDDING_MODEL,
                &[0.0, 1.0],
                "2026-12-18T09:00:00+08:00",
            ),
        ];
        let voice = [0.99f32, 0.141];
        let matched = match_live_utterance(&voice, 2.0, &prints, EMBEDDING_MODEL).unwrap();
        assert_eq!(matched.name, "Alice");
        assert!(
            match_live_utterance(&voice, 0.5, &prints, EMBEDDING_MODEL).is_none(),
            "过短语音不参与实时匹配"
        );
        let ambiguous = [0.7071f32, 0.7071];
        assert!(
            match_live_utterance(&ambiguous, 2.0, &prints, EMBEDDING_MODEL).is_none(),
            "与次佳声纹太接近时不显示名字"
        );
        let far = [-1.0f32, 0.0];
        assert!(match_live_utterance(&far, 2.0, &prints, EMBEDDING_MODEL).is_none());
    }

    #[test]
    fn rename_validates_and_updates_dictionary_only() {
        let root = std::env::temp_dir().join(format!("vp-rename-{}", uuid::Uuid::new_v4()));
        let store = VoicePrintStore::new(&root);
        let prints = vec![
            VoicePrint::new(
                "id-1".into(),
                "Alice",
                EMBEDDING_MODEL,
                &[1.0, 0.0],
                "2026-12-18T09:00:00+08:00",
            ),
            VoicePrint::new(
                "id-2".into(),
                "Bob",
                EMBEDDING_MODEL,
                &[0.0, 1.0],
                "2026-12-18T09:00:00+08:00",
            ),
        ];
        store.save(&prints).unwrap();
        store.rename("id-1", "Carol").unwrap();
        assert_eq!(store.load()[0].name, "Carol");
        assert!(matches!(
            store.rename("id-1", "bob"),
            Err(VoicePrintError::DuplicateName(_))
        ));
        assert!(matches!(
            store.rename("id-1", "  "),
            Err(VoicePrintError::InvalidName)
        ));
        assert!(matches!(
            store.rename("missing", "X"),
            Err(VoicePrintError::NotFound(_))
        ));
        assert_eq!(store.load().len(), 2, "改名只影响字典");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn add_manual_validates_and_persists() {
        let root = std::env::temp_dir().join(format!("vp-add-{}", uuid::Uuid::new_v4()));
        let store = VoicePrintStore::new(&root);
        store
            .add_manual("Alice", &[0.6, 0.8], "2026-12-18T09:00:00+08:00")
            .unwrap();
        let prints = store.load();
        assert_eq!(prints.len(), 1);
        assert_eq!(prints[0].name, "Alice");
        assert_eq!(prints[0].meetings, 0);
        assert!(prints[0].model == EMBEDDING_MODEL);
        assert!(matches!(
            store.add_manual("alice", &[1.0, 0.0], "2026-12-18T09:00:00+08:00"),
            Err(VoicePrintError::DuplicateName(_))
        ));
        assert!(matches!(
            store.add_manual("  ", &[1.0, 0.0], "2026-12-18T09:00:00+08:00"),
            Err(VoicePrintError::InvalidName)
        ));
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn store_roundtrips_and_deletes() {
        let root = std::env::temp_dir().join(format!("vp-store-{}", uuid::Uuid::new_v4()));
        let store = VoicePrintStore::new(&root);
        let mut prints = Vec::new();
        enroll_or_update(
            &mut prints,
            "Alice",
            EMBEDDING_MODEL,
            &[1.0, 0.0],
            "2026-12-18T09:00:00+08:00",
        );
        enroll_or_update(
            &mut prints,
            "alice",
            EMBEDDING_MODEL,
            &[0.0, 1.0],
            "2026-12-19T09:00:00+08:00",
        );
        assert_eq!(prints.len(), 1, "同名同模型应更新已有声纹");
        assert_eq!(prints[0].meetings, 2);
        store.save(&prints).unwrap();
        let loaded = store.load();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "Alice");
        assert_eq!(store.summaries().len(), 1);
        store.delete_all().unwrap();
        assert!(store.load().is_empty());
        std::fs::remove_dir_all(root).ok();
    }
}
