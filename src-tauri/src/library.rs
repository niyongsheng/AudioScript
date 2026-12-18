use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::transcript::{to_markdown, MarkdownMeta, TranscriptSegment};

pub const LIBRARY_FOLDER_NAME: &str = "AudioScript";

pub const IN_PROGRESS_DIR: &str = "in_progress";

pub const DEBUG_DIR: &str = "debug";

const INDEX_FILE: &str = "library.json";

const INDEX_VERSION: u32 = 1;

pub fn default_library_folder(home: &Path) -> PathBuf {
    home.join(LIBRARY_FOLDER_NAME)
}

pub fn now_iso8601() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

pub fn session_title_now() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M").to_string()
}

pub fn meeting_title_now() -> String {
    format!("Meeting {}", session_title_now())
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SpeakerRecord {
    pub label: String,
    pub speech_seconds: f32,
    #[serde(default)]
    pub voice_print_id: Option<String>,
    #[serde(default)]
    pub match_kind: Option<String>,
    #[serde(default)]
    pub distance: Option<f64>,
    #[serde(default)]
    pub voice: Option<Vec<f32>>,
}

#[typeshare::typeshare]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SpeakerSummary {
    pub label: String,
    pub speech_seconds: f32,
    pub voice_print_id: Option<String>,
    pub match_kind: Option<String>,
    pub distance: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct IndexEntry {
    pub id: String,
    pub file: String,
    pub title: String,
    pub date: String,
    pub duration_ms: u64,
    pub language: String,
    pub target_language: Option<String>,
    pub source: Option<String>,
    pub asr_engine: Option<String>,
    pub translate_engine: Option<String>,
    pub written_hash: String,
    #[serde(default)]
    pub audio: Option<String>,
    #[serde(default)]
    pub speakers: Vec<SpeakerRecord>,
    #[serde(default)]
    pub postprocess_pending: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostprocessSnapshot {
    pub meta: MarkdownMeta,
    pub segments: Vec<TranscriptSegment>,
}

#[typeshare::typeshare]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LibraryItem {
    pub id: String,
    pub title: String,
    pub date: String,
    #[typeshare(serialized_as = "number")]
    pub duration_ms: u64,
    pub language: String,
    pub target_language: Option<String>,
    pub source: Option<String>,
    pub asr_engine: Option<String>,
    pub translate_engine: Option<String>,
    pub path: String,
    pub audio_path: Option<String>,
    pub postprocess_pending: bool,
}

#[typeshare::typeshare]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySearchHit {
    pub item: LibraryItem,
    pub snippet: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("transcript not found: {0}")]
    NotFound(String),
    #[error("frontmatter id must stay {0}")]
    InvalidId(String),
    #[error("unknown speaker: {0}")]
    UnknownSpeaker(String),
    #[error("invalid speaker name: {0}")]
    InvalidSpeakerName(String),
    #[error("{0}")]
    Io(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Tombstone {
    pub id: String,
    pub deleted_at: String,
}

fn index_version() -> u32 {
    INDEX_VERSION
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LibraryIndex {
    #[serde(default = "index_version")]
    pub version: u32,
    #[serde(default)]
    pub entries: Vec<IndexEntry>,
    #[serde(default)]
    pub deleted: Vec<Tombstone>,
}

impl Default for LibraryIndex {
    fn default() -> Self {
        Self {
            version: INDEX_VERSION,
            entries: Vec::new(),
            deleted: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReconcileStats {
    pub moved: usize,
    pub removed: usize,
}

#[derive(Debug, Clone)]
pub struct Library {
    folder: PathBuf,
    data_dir: PathBuf,
}

impl Library {
    pub fn new(folder: PathBuf, data_dir: PathBuf) -> Self {
        Self { folder, data_dir }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn index_path(&self) -> PathBuf {
        self.data_dir.join(INDEX_FILE)
    }

    pub fn in_progress_dir(&self) -> PathBuf {
        self.data_dir.join(IN_PROGRESS_DIR)
    }

    pub fn cleanup_stale_in_progress(&self) {
        let dir = self.in_progress_dir();
        if dir.exists() {
            if let Err(e) = fs::remove_dir_all(&dir) {
                tracing::warn!(path = %dir.display(), "failed to clean up stale in-progress files: {e}");
            } else {
                tracing::info!(path = %dir.display(), "removed stale in-progress files");
            }
        }
    }

    pub fn debug_dir(&self) -> PathBuf {
        self.data_dir.join(DEBUG_DIR)
    }

    fn read_index(&self) -> Option<LibraryIndex> {
        let bytes = fs::read(self.index_path()).ok()?;
        let index: LibraryIndex = serde_json::from_slice(&bytes).ok()?;
        (index.version == INDEX_VERSION).then_some(index)
    }

    pub fn load_index(&self) -> LibraryIndex {
        if let Some(index) = self.read_index() {
            return index;
        }
        let rebuilt = self.rebuild_index();
        if !rebuilt.entries.is_empty() {
            if let Err(e) = self.save_index(&rebuilt) {
                tracing::warn!("failed to write back rebuilt transcript library index: {e}");
            }
        }
        rebuilt
    }

    pub fn rebuild_index(&self) -> LibraryIndex {
        let mut index = LibraryIndex::default();
        let mut files = Vec::new();
        collect_markdown_files(&self.folder, &self.folder, &mut files);
        for (relative, path) in files {
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            let Some(meta) = parse_meta(&content) else {
                continue;
            };
            if meta.id.is_empty() {
                continue;
            }
            if index.entries.iter().any(|e| e.id == meta.id) {
                continue;
            }
            let audio_relative = Path::new(&relative)
                .with_extension("wav")
                .to_string_lossy()
                .replace('\\', "/");
            let audio = self
                .folder
                .join(&audio_relative)
                .is_file()
                .then_some(audio_relative);
            index.entries.push(IndexEntry {
                id: meta.id.clone(),
                file: relative,
                title: meta.title.clone(),
                date: meta.date.clone(),
                duration_ms: meta.duration_ms,
                language: meta.language.clone(),
                target_language: meta.target_language.clone(),
                source: meta.audio_source.clone(),
                asr_engine: meta.asr_engine.clone(),
                translate_engine: meta.translate_engine.clone(),
                written_hash: sha256_hex(content.as_bytes()),
                audio,
                speakers: Vec::new(),
                postprocess_pending: false,
            });
        }
        index
    }

    pub fn save_index(&self, index: &LibraryIndex) -> Result<(), String> {
        fs::create_dir_all(&self.data_dir).map_err(|e| {
            format!(
                "failed to create index directory {}: {e}",
                self.data_dir.display()
            )
        })?;
        let json = serde_json::to_string_pretty(index)
            .map_err(|e| format!("failed to serialize index: {e}"))?;
        let path = self.index_path();
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json)
            .map_err(|e| format!("failed to write index temp file {}: {e}", tmp.display()))?;
        fs::rename(&tmp, &path)
            .map_err(|e| format!("failed to replace index {}: {e}", path.display()))?;
        Ok(())
    }

    fn unique_relative_path(&self, meta: &MarkdownMeta) -> String {
        let parsed = chrono::DateTime::parse_from_rfc3339(&meta.date).ok();
        let (year, stem) = match parsed {
            Some(dt) => (
                dt.format("%Y").to_string(),
                dt.format("%Y-%m-%d-%H%M%S").to_string(),
            ),
            None => {
                let safe: String = meta
                    .id
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                    .take(8)
                    .collect();
                (
                    "sessions".to_owned(),
                    if safe.is_empty() {
                        "session".to_owned()
                    } else {
                        safe
                    },
                )
            }
        };
        let mut candidate = format!("{year}/{stem}.md");
        let mut n = 2u32;
        while self.folder.join(&candidate).exists() {
            candidate = format!("{year}/{stem}-{n}.md");
            n += 1;
        }
        candidate
    }

    pub fn create(
        &self,
        meta: &MarkdownMeta,
        segments: &[TranscriptSegment],
    ) -> Result<PathBuf, String> {
        fs::create_dir_all(&self.folder).map_err(|e| {
            format!(
                "failed to create library directory {}: {e}",
                self.folder.display()
            )
        })?;
        let mut index = self.load_index();
        if let Some(entry) = index.entries.iter().find(|e| e.id == meta.id) {
            return Ok(self.folder.join(&entry.file));
        }

        let relative = self.unique_relative_path(meta);
        let path = self.folder.join(&relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;
        }
        let markdown = to_markdown(segments, meta);
        {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(|e| format!("failed to create transcript file {}: {e}", path.display()))?;
            file.write_all(markdown.as_bytes())
                .map_err(|e| format!("failed to write transcript file {}: {e}", path.display()))?;
        }

        index.entries.push(IndexEntry {
            id: meta.id.clone(),
            file: relative,
            title: meta.title.clone(),
            date: meta.date.clone(),
            duration_ms: meta.duration_ms,
            language: meta.language.clone(),
            target_language: meta.target_language.clone(),
            source: meta.audio_source.clone(),
            asr_engine: meta.asr_engine.clone(),
            translate_engine: meta.translate_engine.clone(),
            written_hash: sha256_hex(markdown.as_bytes()),
            audio: None,
            speakers: Vec::new(),
            postprocess_pending: false,
        });
        self.save_index(&index)?;
        Ok(path)
    }

    pub fn attach_audio(&self, id: &str, audio_source: &Path) -> Result<String, String> {
        let mut index = self.load_index();
        let position = index
            .entries
            .iter()
            .position(|e| e.id == id)
            .ok_or_else(|| format!("no transcript with id={id} in library"))?;
        if let Some(existing) = index.entries[position].audio.clone() {
            let existing_path = self.folder.join(&existing);
            if existing_path.is_file() {
                if existing_path != audio_source {
                    let _ = fs::remove_file(audio_source);
                }
                return Ok(existing);
            }
        }
        let md_relative = PathBuf::from(&index.entries[position].file);
        let mut audio_relative = md_relative.with_extension("wav");
        let mut n = 2u32;
        while self.folder.join(&audio_relative).exists() {
            let stem = md_relative
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "audio".to_owned());
            audio_relative = md_relative.with_file_name(format!("{stem}-{n}.wav"));
            n += 1;
        }
        let dest = self.folder.join(&audio_relative);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                format!("failed to create audio directory {}: {e}", parent.display())
            })?;
        }
        if fs::rename(audio_source, &dest).is_err() {
            fs::copy(audio_source, &dest)
                .map_err(|e| format!("failed to copy audio to {}: {e}", dest.display()))?;
            let _ = fs::remove_file(audio_source);
        }
        let relative = audio_relative.to_string_lossy().replace('\\', "/");
        index.entries[position].audio = Some(relative.clone());
        self.save_index(&index)?;
        Ok(relative)
    }

    pub fn list_items(&self) -> Vec<LibraryItem> {
        let index = self.load_index();
        let mut items: Vec<LibraryItem> = index
            .entries
            .iter()
            .map(|entry| LibraryItem {
                id: entry.id.clone(),
                title: entry.title.clone(),
                date: entry.date.clone(),
                duration_ms: entry.duration_ms,
                language: entry.language.clone(),
                target_language: entry.target_language.clone(),
                source: entry.source.clone(),
                asr_engine: entry.asr_engine.clone(),
                translate_engine: entry.translate_engine.clone(),
                path: self.folder.join(&entry.file).display().to_string(),
                audio_path: entry
                    .audio
                    .as_ref()
                    .map(|audio| self.folder.join(audio).display().to_string()),
                postprocess_pending: entry.postprocess_pending,
            })
            .collect();
        items.sort_by(|a, b| b.date.cmp(&a.date));
        items
    }

    pub fn read(&self, id: &str) -> Result<String, String> {
        let index = self.load_index();
        let entry = index
            .entries
            .iter()
            .find(|e| e.id == id)
            .ok_or_else(|| format!("no transcript with id={id} in library"))?;
        let path = self.folder.join(&entry.file);
        fs::read_to_string(&path).map_err(|e| format!("failed to read {}: {e}", path.display()))
    }

    pub fn meta(&self, id: &str) -> Result<MarkdownMeta, LibraryError> {
        let index = self.load_index();
        let entry = index
            .entries
            .iter()
            .find(|e| e.id == id)
            .ok_or_else(|| LibraryError::NotFound(id.to_owned()))?;
        let path = self.folder.join(&entry.file);
        let content = fs::read_to_string(&path)
            .map_err(|e| LibraryError::Io(format!("failed to read {}: {e}", path.display())))?;
        parse_meta(&content).ok_or_else(|| {
            LibraryError::Io(format!("failed to parse frontmatter in {}", path.display()))
        })
    }

    pub fn save_markdown(&self, id: &str, content: &str) -> Result<(), LibraryError> {
        let mut index = self.load_index();
        let position = index
            .entries
            .iter()
            .position(|e| e.id == id)
            .ok_or_else(|| LibraryError::NotFound(id.to_owned()))?;
        let Some(meta) = parse_meta(content) else {
            return Err(LibraryError::InvalidId(id.to_owned()));
        };
        if meta.id != id {
            return Err(LibraryError::InvalidId(id.to_owned()));
        }
        let path = self.folder.join(&index.entries[position].file);
        let tmp = path.with_extension("md.tmp");
        fs::write(&tmp, content.as_bytes())
            .map_err(|e| LibraryError::Io(format!("failed to write {}: {e}", tmp.display())))?;
        fs::rename(&tmp, &path)
            .map_err(|e| LibraryError::Io(format!("failed to replace {}: {e}", path.display())))?;
        let entry = &mut index.entries[position];
        if !meta.title.is_empty() {
            entry.title = meta.title.clone();
        }
        if !meta.date.is_empty() {
            entry.date = meta.date.clone();
        }
        entry.duration_ms = meta.duration_ms;
        if !meta.language.is_empty() {
            entry.language = meta.language.clone();
        }
        entry.target_language = meta.target_language.clone();
        entry.source = meta.audio_source.clone();
        entry.asr_engine = meta.asr_engine.clone();
        entry.translate_engine = meta.translate_engine.clone();
        entry.written_hash = sha256_hex(content.as_bytes());
        self.save_index(&index).map_err(LibraryError::Io)?;
        Ok(())
    }

    pub fn set_speakers(&self, id: &str, speakers: Vec<SpeakerRecord>) -> Result<(), LibraryError> {
        let mut index = self.load_index();
        let position = index
            .entries
            .iter()
            .position(|entry| entry.id == id)
            .ok_or_else(|| LibraryError::NotFound(id.to_owned()))?;
        index.entries[position].speakers = speakers;
        self.save_index(&index).map_err(LibraryError::Io)
    }

    pub fn speaker_records(&self, id: &str) -> Result<Vec<SpeakerRecord>, LibraryError> {
        let index = self.load_index();
        let entry = index
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .ok_or_else(|| LibraryError::NotFound(id.to_owned()))?;
        Ok(entry.speakers.clone())
    }

    pub fn speakers(&self, id: &str) -> Result<Vec<SpeakerSummary>, LibraryError> {
        Ok(self
            .speaker_records(id)?
            .into_iter()
            .map(|record| SpeakerSummary {
                label: record.label,
                speech_seconds: record.speech_seconds,
                voice_print_id: record.voice_print_id,
                match_kind: record.match_kind,
                distance: record.distance,
            })
            .collect())
    }

    pub fn rename_speaker(
        &self,
        id: &str,
        old_label: &str,
        new_name: &str,
        remember_voice: bool,
        model: &str,
    ) -> Result<Vec<SpeakerSummary>, LibraryError> {
        let new_name = new_name.trim();
        if new_name.is_empty()
            || new_name.contains('\n')
            || new_name.contains("**")
            || new_name.contains('[')
            || new_name.contains(']')
        {
            return Err(LibraryError::InvalidSpeakerName(new_name.to_owned()));
        }
        let mut index = self.load_index();
        let position = index
            .entries
            .iter()
            .position(|entry| entry.id == id)
            .ok_or_else(|| LibraryError::NotFound(id.to_owned()))?;
        let matches: Vec<usize> = index.entries[position]
            .speakers
            .iter()
            .enumerate()
            .filter(|(_, speaker)| speaker.label == old_label)
            .map(|(index, _)| index)
            .collect();
        if matches.is_empty() {
            return Err(LibraryError::UnknownSpeaker(old_label.to_owned()));
        }
        let store = crate::voiceprint::VoicePrintStore::new(self.data_dir());
        let mut prints = if remember_voice {
            store.load()
        } else {
            Vec::new()
        };
        let mut prints_changed = false;
        let now = now_iso8601();
        for &speaker_index in &matches {
            let record = &mut index.entries[position].speakers[speaker_index];
            if !remember_voice {
                record.label = new_name.to_owned();
                record.match_kind = Some("user".into());
                continue;
            }
            let same_person = record
                .voice_print_id
                .as_ref()
                .and_then(|print_id| prints.iter().find(|print| &print.id == print_id))
                .is_some_and(|print| {
                    print.model == model && print.name.to_lowercase() == new_name.to_lowercase()
                });
            if same_person {
                record.label = new_name.to_owned();
                record.match_kind = Some("user".into());
                continue;
            }
            if let Some(old_id) = record.voice_print_id.clone() {
                if let Some(old_pos) = prints.iter().position(|print| print.id == old_id) {
                    let removed = record
                        .voice
                        .as_ref()
                        .is_some_and(|voice| prints[old_pos].unhear(voice));
                    if !removed && prints[old_pos].meetings <= 1 {
                        prints.remove(old_pos);
                    } else if !removed {
                        prints[old_pos].meetings -= 1;
                    } else if prints[old_pos].meetings == 0 {
                        prints.remove(old_pos);
                    }
                    prints_changed = true;
                }
                record.voice_print_id = None;
            }
            record.label = new_name.to_owned();
            record.match_kind = Some("user".into());
            if remember_voice && record.speech_seconds >= crate::voiceprint::MIN_SPEECH_SECONDS {
                if let Some(voice) = &record.voice {
                    let print_id = crate::voiceprint::enroll_or_update(
                        &mut prints,
                        new_name,
                        model,
                        voice,
                        &now,
                    );
                    record.voice_print_id = Some(print_id);
                    prints_changed = true;
                }
            }
        }
        if remember_voice && prints_changed {
            store.save(&prints).map_err(LibraryError::Io)?;
        }
        let entry = &mut index.entries[position];
        let file = self.folder.join(&entry.file);
        if old_label != new_name {
            let content = fs::read_to_string(&file)
                .map_err(|e| LibraryError::Io(format!("failed to read {}: {e}", file.display())))?;
            let old_header = format!("**{old_label}** [");
            let new_header = format!("**{new_name}** [");
            let mut changed = false;
            let replaced: String = content
                .split_inclusive('\n')
                .map(|line| {
                    if line.starts_with(&old_header) {
                        changed = true;
                        format!("{new_header}{}", &line[old_header.len()..])
                    } else {
                        line.to_owned()
                    }
                })
                .collect();
            if changed {
                let was_untouched = sha256_hex(content.as_bytes()) == entry.written_hash;
                let tmp = file.with_extension("md.tmp");
                fs::write(&tmp, replaced.as_bytes()).map_err(|e| {
                    LibraryError::Io(format!("failed to write {}: {e}", tmp.display()))
                })?;
                fs::rename(&tmp, &file).map_err(|e| {
                    LibraryError::Io(format!("failed to replace {}: {e}", file.display()))
                })?;
                if was_untouched {
                    entry.written_hash = sha256_hex(replaced.as_bytes());
                }
            }
        }
        let summaries = entry
            .speakers
            .iter()
            .map(|record| SpeakerSummary {
                label: record.label.clone(),
                speech_seconds: record.speech_seconds,
                voice_print_id: record.voice_print_id.clone(),
                match_kind: record.match_kind.clone(),
                distance: record.distance,
            })
            .collect();
        self.save_index(&index).map_err(LibraryError::Io)?;
        Ok(summaries)
    }

    pub fn postprocess_snapshot_path(&self, id: &str) -> PathBuf {
        self.data_dir.join("postprocess").join(format!("{id}.json"))
    }

    pub fn write_postprocess_snapshot(
        &self,
        meta: &MarkdownMeta,
        segments: &[TranscriptSegment],
    ) -> Result<(), LibraryError> {
        let path = self.postprocess_snapshot_path(&meta.id);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                LibraryError::Io(format!(
                    "failed to create postprocess directory {}: {e}",
                    parent.display()
                ))
            })?;
        }
        let bytes = serde_json::to_vec(&PostprocessSnapshot {
            meta: meta.clone(),
            segments: segments.to_vec(),
        })
        .map_err(|e| LibraryError::Io(format!("failed to serialize postprocess snapshot: {e}")))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, &bytes)
            .map_err(|e| LibraryError::Io(format!("failed to write {}: {e}", tmp.display())))?;
        fs::rename(&tmp, &path)
            .map_err(|e| LibraryError::Io(format!("failed to replace {}: {e}", path.display())))?;
        Ok(())
    }

    pub fn read_postprocess_snapshot(&self, id: &str) -> Result<PostprocessSnapshot, LibraryError> {
        let path = self.postprocess_snapshot_path(id);
        let bytes = fs::read(&path)
            .map_err(|e| LibraryError::Io(format!("failed to read {}: {e}", path.display())))?;
        serde_json::from_slice(&bytes)
            .map_err(|e| LibraryError::Io(format!("failed to parse {}: {e}", path.display())))
    }

    pub fn mark_postprocess_pending(&self, id: &str, pending: bool) -> Result<(), LibraryError> {
        let mut index = self.load_index();
        let position = index
            .entries
            .iter()
            .position(|entry| entry.id == id)
            .ok_or_else(|| LibraryError::NotFound(id.to_owned()))?;
        index.entries[position].postprocess_pending = pending;
        self.save_index(&index).map_err(LibraryError::Io)
    }

    pub fn delete(&self, id: &str) -> Result<(), LibraryError> {
        self.delete_with(id, |path| {
            trash::delete(path)
                .map_err(|e| format!("failed to move {} to trash: {e}", path.display()))
        })
    }

    pub fn delete_with<F>(&self, id: &str, mut move_to_trash: F) -> Result<(), LibraryError>
    where
        F: FnMut(&Path) -> Result<(), String>,
    {
        let mut index = self.load_index();
        let position = index
            .entries
            .iter()
            .position(|e| e.id == id)
            .ok_or_else(|| LibraryError::NotFound(id.to_owned()))?;
        let entry = index.entries[position].clone();
        let mut paths = vec![self.folder.join(&entry.file)];
        if let Some(audio) = &entry.audio {
            paths.push(self.folder.join(audio));
        }
        paths.push(self.debug_dir().join(format!("{}.jsonl", id)));
        paths.push(self.postprocess_snapshot_path(id));
        for path in paths {
            if path.exists() {
                move_to_trash(&path).map_err(LibraryError::Io)?;
            }
        }
        index.entries.remove(position);
        index.deleted.push(Tombstone {
            id: id.to_owned(),
            deleted_at: now_iso8601(),
        });
        self.save_index(&index).map_err(LibraryError::Io)?;
        Ok(())
    }

    pub fn search(&self, query: &str) -> Vec<LibrarySearchHit> {
        let needle = query.trim().to_lowercase();
        let items = self.list_items();
        if needle.is_empty() {
            return items
                .into_iter()
                .map(|item| LibrarySearchHit {
                    item,
                    snippet: None,
                })
                .collect();
        }
        items
            .into_iter()
            .filter_map(|item| {
                if item.title.to_lowercase().contains(&needle) {
                    return Some(LibrarySearchHit {
                        item,
                        snippet: None,
                    });
                }
                let content = fs::read_to_string(&item.path).ok()?;
                let body = body_after_frontmatter(&content);
                let snippet = line_snippet(body, &needle)?;
                Some(LibrarySearchHit {
                    item,
                    snippet: Some(snippet),
                })
            })
            .collect()
    }

    fn markdown_files_by_id(&self) -> HashMap<String, String> {
        let mut files = Vec::new();
        collect_markdown_files(&self.folder, &self.folder, &mut files);
        let mut found = HashMap::new();
        for (relative, path) in files {
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            let Some(id) = frontmatter_value(&content, "id") else {
                continue;
            };
            if !id.is_empty() {
                found.entry(id).or_insert(relative);
            }
        }
        found
    }

    pub fn reconcile(&self) -> ReconcileStats {
        let mut index = self.load_index();
        let missing: Vec<usize> = index
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| !self.folder.join(&e.file).is_file())
            .map(|(i, _)| i)
            .collect();
        let mut stats = ReconcileStats::default();
        if missing.is_empty() {
            return stats;
        }

        let found = self.markdown_files_by_id();
        let deleted_at = now_iso8601();
        let mut removed_ids = HashSet::new();
        for position in missing {
            let id = index.entries[position].id.clone();
            if let Some(file) = found.get(&id) {
                index.entries[position].file = file.clone();
                stats.moved += 1;
            } else {
                index.deleted.push(Tombstone {
                    id: id.clone(),
                    deleted_at: deleted_at.clone(),
                });
                removed_ids.insert(id);
                stats.removed += 1;
            }
        }
        index.entries.retain(|e| !removed_ids.contains(&e.id));
        if let Err(e) = self.save_index(&index) {
            tracing::warn!("failed to write back transcript library index after reconcile: {e}");
        }
        stats
    }

    pub fn locally_edited(&self, id: &str) -> Result<bool, String> {
        let index = self.load_index();
        let entry = index
            .entries
            .iter()
            .find(|e| e.id == id)
            .ok_or_else(|| format!("no transcript with id={id} in library"))?;
        let path = self.folder.join(&entry.file);
        let bytes =
            fs::read(&path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        Ok(sha256_hex(&bytes) != entry.written_hash)
    }

    pub fn update_title(&self, id: &str, title: &str) -> Result<(), LibraryError> {
        let mut index = self.load_index();
        let position = index
            .entries
            .iter()
            .position(|e| e.id == id)
            .ok_or_else(|| LibraryError::NotFound(id.to_owned()))?;
        let path = self.folder.join(&index.entries[position].file);
        let content = fs::read_to_string(&path)
            .map_err(|e| LibraryError::Io(format!("failed to read {}: {e}", path.display())))?;
        index.entries[position].title = title.to_owned();
        if let Some(rewritten) = replace_frontmatter_title(&content, title) {
            if rewritten != content {
                let was_untouched =
                    sha256_hex(content.as_bytes()) == index.entries[position].written_hash;
                fs::write(&path, &rewritten).map_err(|e| {
                    LibraryError::Io(format!("failed to write {}: {e}", path.display()))
                })?;
                if was_untouched {
                    index.entries[position].written_hash = sha256_hex(rewritten.as_bytes());
                }
            }
        }
        self.save_index(&index).map_err(LibraryError::Io)
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn collect_markdown_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            collect_markdown_files(root, &path, out);
        } else if file_type.is_file() && path.extension().is_some_and(|e| e == "md") {
            if let Ok(relative) = path.strip_prefix(root) {
                out.push((relative.to_string_lossy().replace('\\', "/"), path));
            }
        }
    }
}

fn parse_scalar(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        let inner = &trimmed[1..trimmed.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        out
    } else {
        trimmed.to_owned()
    }
}

pub fn parse_frontmatter(markdown: &str) -> Option<Vec<(String, String)>> {
    let mut lines = markdown.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut pairs = Vec::new();
    for line in lines {
        if line.trim_end() == "---" {
            return Some(pairs);
        }
        if line.trim().is_empty() {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        pairs.push((key.trim().to_owned(), parse_scalar(value)));
    }
    None
}

pub fn frontmatter_value(markdown: &str, key: &str) -> Option<String> {
    parse_frontmatter(markdown)?
        .into_iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
}

fn parse_clock_ms(value: &str) -> u64 {
    let parts: Vec<&str> = value.split(':').collect();
    let nums: Vec<u64> = parts.iter().filter_map(|p| p.parse().ok()).collect();
    match nums.as_slice() {
        [m, s] => m * 60_000 + s * 1000,
        [h, m, s] => h * 3_600_000 + m * 60_000 + s * 1000,
        _ => 0,
    }
}

pub fn parse_meta(markdown: &str) -> Option<MarkdownMeta> {
    let pairs = parse_frontmatter(markdown)?;
    let get = |key: &str| pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    let id = get("id")?;
    Some(MarkdownMeta {
        id,
        date: get("date").unwrap_or_default(),
        title: get("title").unwrap_or_default(),
        duration_ms: get("duration").map(|v| parse_clock_ms(&v)).unwrap_or(0),
        language: get("language").unwrap_or_default(),
        target_language: get("target_language"),
        audio_source: get("source"),
        asr_engine: get("asr_engine"),
        translate_engine: get("translate_engine"),
    })
}

fn body_after_frontmatter(markdown: &str) -> &str {
    let mut lines = markdown.lines();
    if lines.next().map(|line| line.trim_end()) != Some("---") {
        return markdown;
    }
    let mut offset = markdown
        .find('\n')
        .map(|index| index + 1)
        .unwrap_or(markdown.len());
    for line in markdown[offset..].split_inclusive('\n') {
        let next = offset + line.len();
        if line.trim_end() == "---" {
            return &markdown[next..];
        }
        offset = next;
    }
    markdown
}

fn line_snippet(body: &str, needle: &str) -> Option<String> {
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_lowercase();
        let Some(byte_pos) = lower.find(needle) else {
            continue;
        };
        let source = if lower.len() == trimmed.len() {
            trimmed.to_owned()
        } else {
            lower
        };
        let before = source
            .char_indices()
            .take_while(|(index, _)| *index < byte_pos)
            .count();
        let total = source.chars().count();
        let start = before.saturating_sub(30);
        let end = (before + needle.chars().count() + 60).min(total);
        let mut snippet = String::new();
        if start > 0 {
            snippet.push('…');
        }
        snippet.extend(source.chars().skip(start).take(end - start));
        if end < total {
            snippet.push('…');
        }
        return Some(snippet);
    }
    None
}

fn replace_frontmatter_title(markdown: &str, title: &str) -> Option<String> {
    let mut lines: Vec<&str> = markdown.lines().collect();
    if lines.first()?.trim_end() != "---" {
        return None;
    }
    let end = lines.iter().skip(1).position(|l| l.trim_end() == "---")? + 1;
    let position = lines[1..end].iter().position(|l| l.starts_with("title:"))? + 1;
    let new_line = format!("title: {}", crate::transcript::yaml_scalar(title));
    lines[position] = &new_line;
    let mut out = lines.join("\n");
    if markdown.contains("\r\n") {
        out = out.replace('\n', "\r\n");
    }
    Some(out + if markdown.ends_with('\n') { "\n" } else { "" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::{SegmentState, TranslationState};

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "audioscript-library-{tag}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn meta(id: &str) -> MarkdownMeta {
        MarkdownMeta {
            id: id.into(),
            date: "2026-12-18T09:30:00+08:00".into(),
            title: "2026-12-18 09:30".into(),
            duration_ms: 12_000,
            language: "en".into(),
            target_language: Some("zh".into()),
            audio_source: Some("loopback".into()),
            asr_engine: Some("local-streaming".into()),
            translate_engine: Some("local-nmt".into()),
        }
    }

    fn seg(
        id: &str,
        text: &str,
        start_ms: u64,
        state: SegmentState,
        rev: u32,
    ) -> TranscriptSegment {
        TranscriptSegment {
            id: id.into(),
            start_ms,
            end_ms: start_ms + 1_000,
            text: text.into(),
            translation: None,
            translation_state: TranslationState::Idle,
            state,
            revision: rev,
            speaker: None,
        }
    }

    fn lib(tag: &str) -> (Library, PathBuf) {
        let root = temp_root(tag);
        let library = Library::new(root.join("AudioScript"), root.join("data"));
        (library, root)
    }

    #[test]
    fn frontmatter_roundtrip_keeps_special_characters() {
        let (library, root) = lib("roundtrip");
        let mut m = meta("id-1");
        m.title = "a: b \"quoted\"\nline".into();
        let segments = vec![seg("s1", "hello world", 0, SegmentState::Final, 1)];
        let path = library.create(&m, &segments).unwrap();
        assert!(path.starts_with(library.folder()));
        let content = fs::read_to_string(&path).unwrap();
        let parsed = parse_meta(&content).unwrap();
        assert_eq!(parsed, m);
        assert!(content.contains("## Transcript"));
        assert!(content.contains("**[00:00]** hello world"));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn session_titles_distinguish_live_and_meeting() {
        let live = session_title_now();
        let meeting = meeting_title_now();
        assert!(!live.starts_with("Meeting "), "即时转写标题不应带 Meeting 前缀");
        assert!(
            meeting.starts_with("Meeting "),
            "会议转写标题应带 Meeting 前缀"
        );
        assert_eq!(
            meeting.strip_prefix("Meeting "),
            Some(live.as_str()),
            "两种标题的时间部分应一致"
        );
    }

    #[test]
    fn create_is_idempotent_for_the_same_id() {
        let (library, root) = lib("idempotent");
        let segments = vec![seg("s1", "first", 0, SegmentState::Final, 1)];
        let p1 = library.create(&meta("id-1"), &segments).unwrap();
        let p2 = library.create(&meta("id-1"), &segments).unwrap();
        assert_eq!(p1, p2, "同一 id 不得重复建文件");
        assert_eq!(library.load_index().entries.len(), 1);
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn index_is_rebuilt_from_markdown_when_missing_or_corrupt() {
        let (library, root) = lib("rebuild");
        let path = library
            .create(
                &meta("id-1"),
                &[seg("s1", "hello", 0, SegmentState::Final, 1)],
            )
            .unwrap();
        fs::write(library.index_path(), "not json").unwrap();

        let index = library.load_index();
        assert_eq!(index.entries.len(), 1);
        assert_eq!(index.entries[0].id, "id-1");
        assert_eq!(index.entries[0].file, "2026/2026-12-18-093000.md");
        assert!(path.ends_with("2026/2026-12-18-093000.md"));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn reconcile_finds_moved_files_and_tombstones_missing_ones() {
        let (library, root) = lib("reconcile");
        let p1 = library
            .create(
                &meta("id-1"),
                &[seg("s1", "one", 0, SegmentState::Final, 1)],
            )
            .unwrap();
        let mut second = meta("id-2");
        second.date = "2026-12-18T09:30:01+08:00".into();
        let p2 = library
            .create(&second, &[seg("s2", "two", 0, SegmentState::Final, 1)])
            .unwrap();
        let moved = library.folder().join("2026/moved.md");
        fs::rename(&p1, &moved).unwrap();
        fs::remove_file(&p2).unwrap();
        fs::write(library.folder().join("my-notes.md"), "# 用户自己的笔记").unwrap();

        let stats = library.reconcile();
        assert_eq!(stats.moved, 1);
        assert_eq!(stats.removed, 1);
        let index = library.load_index();
        assert_eq!(index.entries.len(), 1);
        assert_eq!(index.entries[0].file, "2026/moved.md");
        assert_eq!(index.deleted.len(), 1);
        assert_eq!(index.deleted[0].id, "id-2");
        assert!(
            library.folder().join("my-notes.md").is_file(),
            "未知 md 文件必须原样保留"
        );
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn user_edit_is_reported_and_never_overwritten_by_title_update() {
        let (library, root) = lib("edit");
        let path = library
            .create(
                &meta("id-1"),
                &[seg("s1", "hello", 0, SegmentState::Final, 1)],
            )
            .unwrap();
        let edited = fs::read_to_string(&path)
            .unwrap()
            .replace("hello", "hello（用户改过）");
        fs::write(&path, &edited).unwrap();

        assert!(library.locally_edited("id-1").unwrap());
        library.update_title("id-1", "新标题").unwrap();
        let after = fs::read_to_string(&path).unwrap();
        assert!(after.contains("hello（用户改过）"), "用户正文必须保留");
        assert!(after.contains("title: 新标题"));
        assert!(
            library.locally_edited("id-1").unwrap(),
            "手改标记在标题手术更新后仍应保留"
        );
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn startup_cleanup_removes_stale_in_progress_files() {
        let (library, root) = lib("stale");
        let dir = library.in_progress_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("id-1.wav"), b"RIFFDATA").unwrap();
        fs::write(dir.join("id-1.jsonl"), "{}\n").unwrap();
        library.cleanup_stale_in_progress();
        assert!(!dir.exists(), "启动时应清理残留临时文件");
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn relocated_index_entry_finds_frontmatter_id() {
        let (library, root) = lib("relocate");
        let path = library
            .create(&meta("id-1"), &[seg("s1", "hi", 0, SegmentState::Final, 1)])
            .unwrap();
        let sub = library.folder().join("elsewhere/renamed.md");
        fs::create_dir_all(sub.parent().unwrap()).unwrap();
        fs::rename(&path, &sub).unwrap();
        fs::remove_file(library.index_path()).unwrap();
        assert_eq!(library.load_index().entries[0].file, "elsewhere/renamed.md");
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn list_and_read_return_saved_transcripts() {
        let (library, root) = lib("list");
        let path = library
            .create(
                &meta("id-1"),
                &[seg("s1", "hello library", 0, SegmentState::Final, 1)],
            )
            .unwrap();
        let items = library.list_items();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "id-1");
        assert_eq!(items[0].path, path.display().to_string());
        assert!(items[0].audio_path.is_none());
        assert!(library.read("id-1").unwrap().contains("hello library"));
        assert!(library.read("missing").is_err());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn attach_audio_moves_file_and_rebuild_detects_it() {
        let (library, root) = lib("attach");
        library
            .create(
                &meta("id-1"),
                &[seg("s1", "hello", 0, SegmentState::Final, 1)],
            )
            .unwrap();
        let temp = root.join("in.wav");
        fs::write(&temp, b"RIFFDATA").unwrap();
        let relative = library.attach_audio("id-1", &temp).unwrap();
        assert_eq!(relative, "2026/2026-12-18-093000.wav");
        assert!(!temp.exists());
        assert!(library.folder().join(&relative).is_file());
        let items = library.list_items();
        assert_eq!(
            items[0].audio_path.as_deref(),
            Some(library.folder().join(&relative).to_str().unwrap())
        );
        fs::remove_file(library.index_path()).unwrap();
        let rebuilt = library.load_index();
        assert_eq!(rebuilt.entries[0].audio.as_deref(), Some(relative.as_str()));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn save_markdown_updates_content_and_metadata() {
        let (library, root) = lib("save-edit");
        let path = library
            .create(
                &meta("id-1"),
                &[seg("s1", "hello world", 0, SegmentState::Final, 1)],
            )
            .unwrap();
        let original = fs::read_to_string(&path).unwrap();
        let edited = original
            .replace("title: 2026-12-18 09:30", "title: Budget review")
            .replace("hello world", "你好世界");
        library.save_markdown("id-1", &edited).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), edited);
        let entry = library.load_index().entries[0].clone();
        assert_eq!(entry.title, "Budget review");
        assert_eq!(entry.written_hash, sha256_hex(edited.as_bytes()));
        assert!(!library.locally_edited("id-1").unwrap());

        let bad = edited.replace("id: id-1", "id: other");
        let err = library.save_markdown("id-1", &bad).unwrap_err();
        assert!(matches!(err, LibraryError::InvalidId(_)));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            edited,
            "非法保存不得改动原文件"
        );
        assert!(matches!(
            library.save_markdown("missing", &edited).unwrap_err(),
            LibraryError::NotFound(_)
        ));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn delete_moves_files_and_leaves_tombstone() {
        let (library, root) = lib("delete");
        let md = library
            .create(
                &meta("id-1"),
                &[seg("s1", "hello", 0, SegmentState::Final, 1)],
            )
            .unwrap();
        let temp_audio = root.join("in.wav");
        fs::write(&temp_audio, b"RIFFDATA").unwrap();
        let audio_rel = library.attach_audio("id-1", &temp_audio).unwrap();
        let audio = library.folder().join(audio_rel);
        let debug_dir = library.debug_dir();
        fs::create_dir_all(&debug_dir).unwrap();
        let debug_file = debug_dir.join("id-1.jsonl");
        fs::write(&debug_file, "{}").unwrap();

        let trash_dir = root.join("trash");
        fs::create_dir_all(&trash_dir).unwrap();
        let mut moved = Vec::new();
        library
            .delete_with("id-1", |path| {
                moved.push(path.file_name().unwrap().to_string_lossy().into_owned());
                let dest = trash_dir.join(path.file_name().unwrap());
                fs::rename(path, dest).map_err(|e| e.to_string())
            })
            .unwrap();
        assert_eq!(moved.len(), 3, "md、音频与调试文件都应移入废纸篓");
        assert!(!md.exists() && !audio.exists() && !debug_file.exists());
        let index = library.load_index();
        assert!(index.entries.is_empty());
        assert_eq!(index.deleted.len(), 1);
        assert_eq!(index.deleted[0].id, "id-1");
        assert_eq!(library.reconcile().removed, 0);
        assert!(matches!(
            library.delete("missing").unwrap_err(),
            LibraryError::NotFound(_)
        ));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn search_matches_title_and_body_but_not_frontmatter_keys() {
        let (library, root) = lib("search");
        let mut first = meta("id-1");
        first.title = "Budget review".into();
        library
            .create(
                &first,
                &[seg(
                    "s1",
                    "亚马逊河也是地球上最宽的河流",
                    0,
                    SegmentState::Final,
                    1,
                )],
            )
            .unwrap();
        let mut second = meta("id-2");
        second.date = "2026-12-18T09:30:01+08:00".into();
        second.title = "UN call".into();
        library
            .create(
                &second,
                &[seg(
                    "s2",
                    "The U.N. hopes to finalize a fund for global warming",
                    0,
                    SegmentState::Final,
                    1,
                )],
            )
            .unwrap();

        let hits = library.search("budget");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].item.id, "id-1");
        assert!(hits[0].snippet.is_none());

        let hits = library.search("亚马逊");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].item.id, "id-1");
        assert!(hits[0].snippet.as_deref().unwrap().contains("亚马逊"));

        let hits = library.search("GLOBAL");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].item.id, "id-2");
        assert!(hits[0].snippet.as_deref().unwrap().contains("global"));

        assert!(
            library.search("language").is_empty(),
            "不应命中 frontmatter 字段"
        );
        assert_eq!(library.search("").len(), 2);
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn rename_speaker_updates_markdown_index_and_voiceprints() {
        let (library, root) = lib("rename");
        let m = meta("id-1");
        let mut s1 = seg("s1", "hello", 0, SegmentState::Final, 1);
        s1.speaker = Some("Speaker A".into());
        let mut s2 = seg("s2", "world", 1_000, SegmentState::Final, 1);
        s2.speaker = Some("Speaker B".into());
        library.create(&m, &[s1, s2]).unwrap();
        library
            .set_speakers(
                "id-1",
                vec![
                    SpeakerRecord {
                        label: "Speaker A".into(),
                        speech_seconds: 12.0,
                        voice_print_id: None,
                        match_kind: None,
                        distance: None,
                        voice: Some(vec![1.0, 0.0]),
                    },
                    SpeakerRecord {
                        label: "Speaker B".into(),
                        speech_seconds: 4.0,
                        voice_print_id: None,
                        match_kind: None,
                        distance: None,
                        voice: Some(vec![0.0, 1.0]),
                    },
                ],
            )
            .unwrap();
        let model = crate::voiceprint::EMBEDDING_MODEL;
        let speakers = library
            .rename_speaker("id-1", "Speaker A", "Alice", true, model)
            .unwrap();
        assert_eq!(speakers[0].label, "Alice");
        assert_eq!(speakers[0].match_kind.as_deref(), Some("user"));
        assert!(speakers[0].voice_print_id.is_some());
        let content = library.read("id-1").unwrap();
        assert!(content.contains("**Alice** [00:00] hello"));
        assert!(content.contains("**Speaker B** [00:01] world"));
        let store = crate::voiceprint::VoicePrintStore::new(library.data_dir());
        let prints = store.load();
        assert_eq!(prints.len(), 1);
        assert_eq!(prints[0].name, "Alice");

        let speakers = library
            .rename_speaker("id-1", "Speaker B", "Bob", true, model)
            .unwrap();
        assert_eq!(speakers[1].label, "Bob");
        assert!(speakers[1].voice_print_id.is_none());
        assert_eq!(store.load().len(), 1, "不足 10 秒不注册声纹");

        let speakers = library
            .rename_speaker("id-1", "Alice", "Carol", true, model)
            .unwrap();
        assert_eq!(speakers[0].label, "Carol");
        let prints = store.load();
        assert_eq!(prints.len(), 1);
        assert_eq!(prints[0].name, "Carol");
        assert!(library
            .read("id-1")
            .unwrap()
            .contains("**Carol** [00:00] hello"));
        assert!(matches!(
            library
                .rename_speaker("id-1", "Carol", "", true, model)
                .unwrap_err(),
            LibraryError::InvalidSpeakerName(_)
        ));
        assert!(matches!(
            library
                .rename_speaker("id-1", "Missing", "X", true, model)
                .unwrap_err(),
            LibraryError::UnknownSpeaker(_)
        ));
        fs::remove_dir_all(root).ok();
    }
}
