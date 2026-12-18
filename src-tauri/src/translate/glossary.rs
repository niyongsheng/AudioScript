use crate::config::base_lang;
use crate::glossary::{GlossaryStore, GlossaryTerm};

use super::{TranslateError, Translator};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermMatch {
    pub start: usize,
    pub end: usize,
    pub target: String,
}

struct PreparedTerm<'a> {
    chars: Vec<char>,
    target: &'a str,
    case_sensitive: bool,
    key: String,
}

fn char_eq(a: char, b: char, case_sensitive: bool) -> bool {
    if case_sensitive {
        a == b
    } else {
        a == b || a.to_lowercase().eq(b.to_lowercase())
    }
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn boundary_ok(chars: &[char], start: usize, len: usize, first: char, last: char) -> bool {
    if is_word_char(first) && start > 0 && is_word_char(chars[start - 1]) {
        return false;
    }
    let end = start + len;
    if is_word_char(last) && end < chars.len() && is_word_char(chars[end]) {
        return false;
    }
    true
}

pub fn match_terms(
    text: &str,
    terms: &[GlossaryTerm],
    source_lang: &str,
    target_lang: &str,
) -> Vec<TermMatch> {
    let src = base_lang(source_lang);
    let target_lang = base_lang(target_lang);
    let mut prepared: Vec<PreparedTerm<'_>> = terms
        .iter()
        .filter(|term| {
            term.enabled
                && base_lang(&term.source_lang) == src
                && base_lang(&term.target_lang) == target_lang
        })
        .filter_map(|term| {
            let source = term.source.trim();
            let target = term.target.trim();
            if source.is_empty() || target.is_empty() {
                return None;
            }
            let chars: Vec<char> = source.chars().collect();
            Some(PreparedTerm {
                key: source.to_lowercase(),
                chars,
                target,
                case_sensitive: term.case_sensitive,
            })
        })
        .collect();
    if prepared.is_empty() || text.is_empty() {
        return Vec::new();
    }
    prepared.sort_by(|a, b| {
        b.chars
            .len()
            .cmp(&a.chars.len())
            .then_with(|| a.key.cmp(&b.key))
    });

    let chars: Vec<char> = text.chars().collect();
    let mut byte_of_char: Vec<usize> = text.char_indices().map(|(index, _)| index).collect();
    byte_of_char.push(text.len());

    let mut out = Vec::new();
    let mut position = 0usize;
    while position < chars.len() {
        let mut found: Option<(usize, &str)> = None;
        for term in &prepared {
            let len = term.chars.len();
            if position + len > chars.len() {
                continue;
            }
            let mut matches = true;
            for offset in 0..len {
                if !char_eq(
                    chars[position + offset],
                    term.chars[offset],
                    term.case_sensitive,
                ) {
                    matches = false;
                    break;
                }
            }
            if !matches {
                continue;
            }
            let Some(&first) = term.chars.first() else {
                continue;
            };
            let Some(&last) = term.chars.last() else {
                continue;
            };
            if !boundary_ok(&chars, position, len, first, last) {
                continue;
            }
            found = Some((len, term.target));
            break;
        }
        if let Some((len, target)) = found {
            out.push(TermMatch {
                start: byte_of_char[position],
                end: byte_of_char[position + len],
                target: target.to_owned(),
            });
            position += len;
        } else {
            position += 1;
        }
    }
    out
}

pub fn translate_with_glossary(
    translator: &mut dyn Translator,
    store: &GlossaryStore,
    source_lang: &str,
    target_lang: &str,
    text: &str,
) -> Result<String, TranslateError> {
    let terms = store.load();
    let matches = match_terms(text, &terms, source_lang, target_lang);
    if matches.is_empty() {
        return translator.translate(text);
    }

    let mut prefix = "GLOSSARY".to_owned();
    while text.contains(&prefix) {
        prefix.push('_');
    }
    let mut protected = String::with_capacity(text.len() + matches.len() * 14);
    let mut replacements: Vec<(String, String)> = Vec::with_capacity(matches.len());
    let mut cursor = 0usize;
    for (index, matched) in matches.iter().enumerate() {
        protected.push_str(&text[cursor..matched.start]);
        let placeholder = format!("[[{prefix}{index}]]");
        protected.push_str(&placeholder);
        replacements.push((placeholder, matched.target.clone()));
        cursor = matched.end;
    }
    protected.push_str(&text[cursor..]);

    match translator.translate(&protected) {
        Ok(output)
            if replacements
                .iter()
                .all(|(placeholder, _)| output.contains(placeholder)) =>
        {
            let mut restored = output;
            for (placeholder, target) in &replacements {
                restored = restored.replace(placeholder, target);
            }
            Ok(restored)
        }
        Ok(_) => {
            tracing::warn!(
                "glossary placeholders were not preserved by the translator; falling back to plain translation"
            );
            translator.translate(text)
        }
        Err(e) => {
            tracing::warn!(
                "glossary-protected translation failed ({e}); retrying without glossary"
            );
            translator.translate(text)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::TranslateConfig;
    use crate::translate::TranslateCaps;
    use std::time::Duration;

    fn term(source: &str, target: &str, source_lang: &str, target_lang: &str) -> GlossaryTerm {
        GlossaryTerm {
            id: uuid::Uuid::new_v4().to_string(),
            source: source.into(),
            target: target.into(),
            source_lang: source_lang.into(),
            target_lang: target_lang.into(),
            note: None,
            enabled: true,
            case_sensitive: false,
            created_at: "2026-12-18T09:00:00+08:00".into(),
            updated_at: "2026-12-18T09:00:00+08:00".into(),
        }
    }

    struct EchoTranslator {
        calls: usize,
        keep_placeholders: bool,
    }

    impl Translator for EchoTranslator {
        fn init(&mut self, _cfg: &TranslateConfig) -> Result<(), TranslateError> {
            Ok(())
        }

        fn capabilities(&self) -> TranslateCaps {
            TranslateCaps::LOCAL_NMT
        }

        fn translate(&mut self, text: &str) -> Result<String, TranslateError> {
            self.calls += 1;
            if self.keep_placeholders {
                Ok(format!("译:{text}"))
            } else {
                Ok("译".into())
            }
        }

        fn shutdown(&mut self) {}
    }

    #[test]
    fn longest_match_wins_and_respects_word_boundaries() {
        let terms = vec![
            term("latency", "延迟", "en", "zh"),
            term("latency budget", "延迟预算", "en", "zh"),
        ];
        let matches = match_terms("the latency budget and latency.", &terms, "en", "zh");
        assert_eq!(matches.len(), 2, "应合并为长词并在边界匹配");
        assert_eq!(matches[0].target, "延迟预算");
        assert_eq!(matches[1].target, "延迟");

        let inside = match_terms("latencies", &terms, "en", "zh");
        assert!(inside.is_empty(), "英文术语不应匹配单词内部片段");
    }

    #[test]
    fn filters_by_enabled_and_direction_and_honors_case() {
        let mut disabled = term("AudioScript", "声稿", "en", "zh");
        disabled.enabled = false;
        let mut sensitive = term("API", "接口", "en", "zh");
        sensitive.case_sensitive = true;
        let terms = vec![
            term("latency", "延迟", "en", "zh"),
            term("latency", "遅延", "en", "ja"),
            disabled,
            sensitive,
        ];
        let matches = match_terms("Latency and api and API", &terms, "en-US", "zh-CN");
        assert_eq!(matches.len(), 2, "只匹配启用且方向一致的术语");
        assert_eq!(matches[0].target, "延迟");
        assert_eq!(matches[1].target, "接口");
        assert!(match_terms("Latency", &terms, "zh", "en").is_empty());
    }

    #[test]
    fn translates_with_placeholder_restoration() {
        let dir = std::env::temp_dir().join(format!("glossary-tr-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = GlossaryStore::new(&dir);
        store
            .upsert(&crate::glossary::GlossaryInput {
                id: None,
                source: "AudioScript".into(),
                target: "声稿".into(),
                source_lang: "en".into(),
                target_lang: "zh".into(),
                note: None,
                enabled: true,
                case_sensitive: false,
            })
            .unwrap();
        let mut translator = EchoTranslator {
            calls: 0,
            keep_placeholders: true,
        };
        let out = translate_with_glossary(&mut translator, &store, "en", "zh", "AudioScript rocks")
            .unwrap();
        assert!(out.contains("声稿"), "{out}");
        assert!(!out.contains("[[GLOSSARY"), "{out}");
        assert_eq!(translator.calls, 1);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn falls_back_when_placeholders_are_lost() {
        let dir = std::env::temp_dir().join(format!("glossary-fb-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = GlossaryStore::new(&dir);
        store
            .upsert(&crate::glossary::GlossaryInput {
                id: None,
                source: "latency".into(),
                target: "延迟".into(),
                source_lang: "en".into(),
                target_lang: "zh".into(),
                note: None,
                enabled: true,
                case_sensitive: false,
            })
            .unwrap();
        let mut translator = EchoTranslator {
            calls: 0,
            keep_placeholders: false,
        };
        let out = translate_with_glossary(&mut translator, &store, "en", "zh", "latency").unwrap();
        assert_eq!(out, "译", "占位符丢失时应回退为普通翻译");
        assert_eq!(translator.calls, 2, "回退应重新翻译原文一次");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn plain_translation_when_no_terms_match() {
        let dir = std::env::temp_dir().join(format!("glossary-none-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = GlossaryStore::new(&dir);
        let mut translator = EchoTranslator {
            calls: 0,
            keep_placeholders: true,
        };
        let out = translate_with_glossary(&mut translator, &store, "en", "zh", "hello").unwrap();
        assert_eq!(out, "译:hello");
        assert_eq!(translator.calls, 1);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn mock_translator_preserves_glossary_terms() {
        let dir = std::env::temp_dir().join(format!("glossary-mock-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = GlossaryStore::new(&dir);
        store
            .upsert(&crate::glossary::GlossaryInput {
                id: None,
                source: "latency".into(),
                target: "延迟".into(),
                source_lang: "en".into(),
                target_lang: "zh".into(),
                note: None,
                enabled: true,
                case_sensitive: false,
            })
            .unwrap();
        let mut translator = crate::translate::mock::MockTranslator::new(Duration::ZERO, 0);
        translator.init(&TranslateConfig::default()).unwrap();
        let out =
            translate_with_glossary(&mut translator, &store, "en", "zh", "low latency").unwrap();
        assert!(out.contains("延迟"), "{out}");
        assert!(!out.contains("[[GLOSSARY"), "{out}");
        std::fs::remove_dir_all(dir).ok();
    }
}
