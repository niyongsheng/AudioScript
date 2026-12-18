use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::config::{base_lang, is_language_tag};
use crate::library::now_iso8601;

const FILE_NAME: &str = "glossary.json";
const MAX_TERMS: usize = 5_000;
const MAX_SOURCE_CHARS: usize = 120;
const MAX_TARGET_CHARS: usize = 200;
const MAX_NOTE_CHARS: usize = 500;

fn default_true() -> bool {
    true
}

#[typeshare]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GlossaryTerm {
    pub id: String,
    pub source: String,
    pub target: String,
    pub source_lang: String,
    pub target_lang: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub case_sensitive: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[typeshare]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GlossaryInput {
    #[serde(default)]
    pub id: Option<String>,
    pub source: String,
    pub target: String,
    pub source_lang: String,
    pub target_lang: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub case_sensitive: bool,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum GlossaryError {
    #[error("glossary term not found: {0}")]
    NotFound(String),
    #[error("invalid glossary term: {0}")]
    Invalid(String),
    #[error("duplicate glossary term: {0}")]
    Duplicate(String),
    #[error("glossary I/O failed: {0}")]
    Io(String),
}

#[derive(Debug, Serialize, Deserialize)]
struct GlossaryFile {
    #[serde(default = "file_version")]
    version: u32,
    #[serde(default)]
    terms: Vec<GlossaryTerm>,
}

fn file_version() -> u32 {
    1
}

fn sort_terms(terms: &mut [GlossaryTerm]) {
    terms.sort_by(|a, b| {
        base_lang(&a.source_lang)
            .cmp(base_lang(&b.source_lang))
            .then_with(|| base_lang(&a.target_lang).cmp(base_lang(&b.target_lang)))
            .then_with(|| a.source.to_lowercase().cmp(&b.source.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
}

fn validate(
    input: &GlossaryInput,
) -> Result<(String, String, String, String, Option<String>), GlossaryError> {
    let source = input.source.trim();
    let target = input.target.trim();
    let source_lang = input.source_lang.trim();
    let target_lang = input.target_lang.trim();
    if source.is_empty() || source.chars().count() > MAX_SOURCE_CHARS {
        return Err(GlossaryError::Invalid(format!(
            "source must be 1-{MAX_SOURCE_CHARS} characters"
        )));
    }
    if target.is_empty() || target.chars().count() > MAX_TARGET_CHARS {
        return Err(GlossaryError::Invalid(format!(
            "target must be 1-{MAX_TARGET_CHARS} characters"
        )));
    }
    if source.contains(['\r', '\n']) || target.contains(['\r', '\n']) {
        return Err(GlossaryError::Invalid(
            "terms must not contain line breaks".into(),
        ));
    }
    if !is_language_tag(source_lang) || !is_language_tag(target_lang) {
        return Err(GlossaryError::Invalid("invalid language tag".into()));
    }
    if base_lang(source_lang) == base_lang(target_lang) {
        return Err(GlossaryError::Invalid(
            "source and target languages must differ".into(),
        ));
    }
    let note = input
        .note
        .as_deref()
        .map(str::trim)
        .filter(|note| !note.is_empty())
        .map(str::to_owned);
    if note
        .as_deref()
        .is_some_and(|note| note.chars().count() > MAX_NOTE_CHARS)
    {
        return Err(GlossaryError::Invalid(format!(
            "note must be at most {MAX_NOTE_CHARS} characters"
        )));
    }
    Ok((
        source.to_owned(),
        target.to_owned(),
        source_lang.to_owned(),
        target_lang.to_owned(),
        note,
    ))
}

pub struct GlossaryStore {
    path: PathBuf,
}

impl GlossaryStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(FILE_NAME),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Vec<GlossaryTerm> {
        let mut terms = match fs::read(&self.path) {
            Ok(bytes) => match serde_json::from_slice::<GlossaryFile>(&bytes) {
                Ok(file) => file.terms,
                Err(e) => {
                    tracing::warn!(
                        path = %self.path.display(),
                        "failed to parse glossary file; treating as empty: {e}"
                    );
                    Vec::new()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => {
                tracing::warn!(
                    path = %self.path.display(),
                    "failed to read glossary file: {e}"
                );
                Vec::new()
            }
        };
        sort_terms(&mut terms);
        terms
    }

    pub fn save(&self, terms: &[GlossaryTerm]) -> Result<(), GlossaryError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                GlossaryError::Io(format!("failed to create glossary directory: {e}"))
            })?;
        }
        let mut sorted = terms.to_vec();
        sort_terms(&mut sorted);
        let json = serde_json::to_string_pretty(&GlossaryFile {
            version: 1,
            terms: sorted,
        })
        .map_err(|e| GlossaryError::Io(format!("failed to serialize glossary: {e}")))?;
        let tmp = self.path.with_extension("json.tmp");
        {
            let mut file = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&tmp)
                .map_err(|e| {
                    GlossaryError::Io(format!("failed to write glossary temp file: {e}"))
                })?;
            file.write_all(json.as_bytes())
                .map_err(|e| GlossaryError::Io(format!("failed to write glossary: {e}")))?;
            file.sync_data()
                .map_err(|e| GlossaryError::Io(format!("failed to sync glossary: {e}")))?;
        }
        fs::rename(&tmp, &self.path)
            .map_err(|e| GlossaryError::Io(format!("failed to replace glossary file: {e}")))?;
        Ok(())
    }

    pub fn upsert(&self, input: &GlossaryInput) -> Result<GlossaryTerm, GlossaryError> {
        let (source, target, source_lang, target_lang, note) = validate(input)?;
        let edit_id = input
            .id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        let mut terms = self.load();
        if let Some(id) = &edit_id {
            if !terms.iter().any(|term| &term.id == id) {
                return Err(GlossaryError::NotFound(id.clone()));
            }
        }
        let duplicate = terms.iter().any(|term| {
            Some(&term.id) != edit_id.as_ref()
                && base_lang(&term.source_lang) == base_lang(&source_lang)
                && base_lang(&term.target_lang) == base_lang(&target_lang)
                && term.source.to_lowercase() == source.to_lowercase()
        });
        if duplicate {
            return Err(GlossaryError::Duplicate(source));
        }
        let now = now_iso8601();
        let term = if let Some(id) = edit_id {
            let position = terms
                .iter()
                .position(|term| term.id == id)
                .ok_or_else(|| GlossaryError::NotFound(id.clone()))?;
            let existing = &mut terms[position];
            existing.source = source;
            existing.target = target;
            existing.source_lang = source_lang;
            existing.target_lang = target_lang;
            existing.note = note;
            existing.enabled = input.enabled;
            existing.case_sensitive = input.case_sensitive;
            existing.updated_at = now;
            existing.clone()
        } else {
            if terms.len() >= MAX_TERMS {
                return Err(GlossaryError::Invalid(format!(
                    "at most {MAX_TERMS} glossary terms are supported"
                )));
            }
            let term = GlossaryTerm {
                id: uuid::Uuid::new_v4().to_string(),
                source,
                target,
                source_lang,
                target_lang,
                note,
                enabled: input.enabled,
                case_sensitive: input.case_sensitive,
                created_at: now.clone(),
                updated_at: now,
            };
            terms.push(term.clone());
            term
        };
        self.save(&terms)?;
        Ok(term)
    }

    pub fn delete(&self, id: &str) -> Result<(), GlossaryError> {
        let mut terms = self.load();
        let position = terms
            .iter()
            .position(|term| term.id == id)
            .ok_or_else(|| GlossaryError::NotFound(id.to_owned()))?;
        terms.remove(position);
        self.save(&terms)
    }

    pub fn delete_all(&self) -> Result<(), GlossaryError> {
        self.save(&[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_store(tag: &str) -> (GlossaryStore, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "audioscript-glossary-{tag}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        (GlossaryStore::new(&dir), dir)
    }

    fn input(source: &str, target: &str) -> GlossaryInput {
        GlossaryInput {
            id: None,
            source: source.into(),
            target: target.into(),
            source_lang: "en".into(),
            target_lang: "zh".into(),
            note: None,
            enabled: true,
            case_sensitive: false,
        }
    }

    #[test]
    fn upsert_edit_delete_roundtrip() {
        let (store, dir) = temp_store("crud");
        let term = store.upsert(&input(" latency ", "延迟")).unwrap();
        assert_eq!(term.source, "latency");
        assert_eq!(store.load().len(), 1);

        let mut edit = input("latency", "时延");
        edit.id = Some(term.id.clone());
        edit.enabled = false;
        let edited = store.upsert(&edit).unwrap();
        assert_eq!(edited.id, term.id);
        assert_eq!(edited.target, "时延");
        assert!(!edited.enabled);
        assert_eq!(edited.created_at, term.created_at);

        assert!(store.upsert(&input("LATENCY", "延迟")).is_err());
        store.delete(&term.id).unwrap();
        assert!(store.load().is_empty());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn rejects_invalid_and_duplicate_terms() {
        let (store, dir) = temp_store("invalid");
        let mut bad = input("", "译");
        assert!(matches!(store.upsert(&bad), Err(GlossaryError::Invalid(_))));
        bad = input("word", "词");
        bad.source_lang = "zh".into();
        bad.target_lang = "zh".into();
        assert!(matches!(store.upsert(&bad), Err(GlossaryError::Invalid(_))));

        store.upsert(&input("AudioScript", "声稿")).unwrap();
        let duplicate = input("audioscript", "其他");
        assert!(
            matches!(store.upsert(&duplicate), Err(GlossaryError::Duplicate(_))),
            "同方向同源术语不应重复"
        );
        let mut other_direction = input("audioscript", "音本");
        other_direction.source_lang = "en".into();
        other_direction.target_lang = "ja".into();
        assert!(store.upsert(&other_direction).is_ok(), "不同语言方向可同名");
        fs::remove_dir_all(dir).ok();
    }
}
