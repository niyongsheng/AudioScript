use std::collections::{HashMap, VecDeque};

use serde::{Deserialize, Serialize};
use typeshare::typeshare;

pub const SOUND_RMS: f64 = 3.2e-3;

pub const CHUNK_MIN_UNITS: f64 = 8.0;

pub const VOTE_WINDOW: usize = 4;

pub const VOTE_REQUIRED: usize = 3;

pub const GUARD_MIN_SPEECH_MS: u64 = 20_000;

pub const GUARD_WINDOW_MS: u64 = 30_000;

pub const GUARD_MIN_WINDOW_SPEECH_MS: u64 = 8_000;

pub const GUARD_RATE: f64 = 1.0;

pub const GUARD_MIN_TOTAL_UNITS: f64 = 3.0;

pub const GUARD_CHECK_INTERVAL_MS: u64 = 5_000;

pub const ALERT_COOLDOWN_MS: u64 = 60_000;

pub const HISTORY_MS: u64 = 120_000;

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LanguageAlertReason {
    Lexical,
    Rate,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanguageAlert {
    pub detected: Option<String>,
    pub reason: LanguageAlertReason,
    pub rate: Option<f64>,
    pub share: Option<f64>,
}

fn iso3_to_base(code: &str) -> Option<&'static str> {
    Some(match code {
        "eng" => "en",
        "cmn" => "zh",
        "jpn" => "ja",
        "kor" => "ko",
        "ara" => "ar",
        "deu" => "de",
        "fra" => "fr",
        "spa" => "es",
        "por" => "pt",
        "ind" => "id",
        "ita" => "it",
        "rus" => "ru",
        "tha" => "th",
        "vie" => "vi",
        "tur" => "tr",
        "hin" => "hi",
        "nld" => "nl",
        "swe" => "sv",
        "dan" => "da",
        "fin" => "fi",
        "pol" => "pl",
        "ces" => "cs",
        "tgl" => "fil",
        "pes" => "fa",
        "ell" => "el",
        "hun" => "hu",
        "mkd" => "mk",
        "ron" => "ro",
        "ukr" => "uk",
        "nob" => "nb",
        "bul" => "bg",
        "hrv" => "hr",
        "slk" => "sk",
        "est" => "et",
        _ => return None,
    })
}

pub fn base_to_iso3(base: &str) -> Option<&'static str> {
    Some(match base {
        "en" => "eng",
        "zh" | "yue" => "cmn",
        "ja" => "jpn",
        "ko" => "kor",
        "ar" => "ara",
        "de" => "deu",
        "fr" => "fra",
        "es" => "spa",
        "pt" => "por",
        "id" | "ms" => "ind",
        "it" => "ita",
        "ru" => "rus",
        "th" => "tha",
        "vi" => "vie",
        "tr" => "tur",
        "hi" => "hin",
        "nl" => "nld",
        "sv" => "swe",
        "da" => "dan",
        "fi" => "fin",
        "pl" => "pol",
        "cs" => "ces",
        "fil" | "tl" => "tgl",
        "fa" => "pes",
        "el" => "ell",
        "hu" => "hun",
        "mk" => "mkd",
        "ro" => "ron",
        "uk" => "ukr",
        "nb" | "no" => "nob",
        "bg" => "bul",
        "hr" => "hrv",
        "sk" => "slk",
        "et" => "est",
        _ => return None,
    })
}

fn is_han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}')
}

fn is_kana(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}')
}

fn is_hangul(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' | '\u{AC00}'..='\u{D7AF}')
}

fn is_cjk(c: char) -> bool {
    is_han(c) || is_kana(c) || is_hangul(c)
}

pub fn speech_units(text: &str) -> f64 {
    let mut units = 0.0;
    for token in text.split_whitespace() {
        if token.chars().any(|c| c.is_alphabetic() && !is_cjk(c)) {
            units += 1.0;
        }
        units += token.chars().filter(|c| is_cjk(*c)).count() as f64 * 0.5;
    }
    units
}

fn detect_script_lang(text: &str) -> Option<(&'static str, &'static str, f64)> {
    let mut han = 0usize;
    let mut kana = 0usize;
    let mut hangul = 0usize;
    let mut other_alpha = 0usize;
    for c in text.chars() {
        if is_han(c) {
            han += 1;
        } else if is_kana(c) {
            kana += 1;
        } else if is_hangul(c) {
            hangul += 1;
        } else if c.is_alphabetic() {
            other_alpha += 1;
        }
    }
    let alpha = han + kana + hangul + other_alpha;
    if alpha < 2 {
        return None;
    }
    if kana > 0 && kana + han >= 2 && kana + han >= other_alpha {
        return Some(("ja", "jpn", 0.95));
    }
    if hangul > 0 && hangul >= han && hangul >= other_alpha {
        return Some(("ko", "kor", 0.95));
    }
    if han > 0 && han * 2 >= alpha {
        return Some(("zh", "cmn", 0.9));
    }
    None
}

pub fn detect_text_lang(text: &str) -> Option<(&'static str, &'static str, f64)> {
    if let Some(found) = detect_script_lang(text) {
        return Some(found);
    }
    let alpha_count = text.chars().filter(|c| c.is_alphabetic()).count();
    if alpha_count < 8 {
        return None;
    }
    let info = whatlang::detect(text)?;
    if info.confidence() < 0.8 {
        return None;
    }
    let code = info.lang().code();
    let base = iso3_to_base(code)?;
    Some((base, code, info.confidence()))
}

fn script_counts(text: &str) -> (usize, usize, usize, usize, usize) {
    let mut han = 0usize;
    let mut kana = 0usize;
    let mut hangul = 0usize;
    let mut latin = 0usize;
    let mut other = 0usize;
    for c in text.chars() {
        if is_han(c) {
            han += 1;
        } else if is_kana(c) {
            kana += 1;
        } else if is_hangul(c) {
            hangul += 1;
        } else if c.is_ascii_alphabetic() {
            latin += 1;
        } else if c.is_alphabetic() {
            other += 1;
        }
    }
    (han, kana, hangul, latin, other)
}

fn script_mismatch(text: &str, source_base: &str) -> bool {
    let (han, kana, hangul, latin, other) = script_counts(text);
    let cjk = han + kana + hangul;
    let total = cjk + latin + other;
    if total < 2 {
        return false;
    }
    match source_base {
        "zh" | "yue" => {
            if kana >= 2 && kana + han >= total * 8 / 10 {
                return true;
            }
            if hangul >= 2 && hangul >= total * 8 / 10 {
                return true;
            }
            latin >= 3 && latin * 10 >= total * 9
        }
        "ja" => {
            (hangul > 0 && hangul >= han.max(latin))
                || (kana == 0 && latin >= 3 && latin * 10 >= total * 9)
        }
        "ko" => {
            (kana > 0 && kana >= hangul.max(latin))
                || (hangul == 0 && latin >= 3 && latin * 10 >= total * 9)
                || (hangul == 0 && kana == 0 && han >= 3 && han * 10 >= total * 9)
        }
        base if matches!(
            base,
            "en" | "fr"
                | "de"
                | "es"
                | "pt"
                | "it"
                | "id"
                | "ms"
                | "fil"
                | "tl"
                | "tr"
                | "vi"
                | "pl"
                | "cs"
                | "sv"
                | "da"
                | "fi"
                | "nb"
                | "no"
                | "hr"
                | "sk"
                | "et"
                | "hu"
                | "ro"
        ) =>
        {
            let non_latin = total - latin;
            non_latin >= 2 && non_latin * 4 >= total * 3 && latin < total
        }
        _ => {
            if matches!(
                source_base,
                "ru" | "uk" | "bg" | "ar" | "fa" | "hi" | "th" | "el" | "he"
            ) {
                (cjk >= 2 && cjk * 4 >= total * 3) || (latin >= 3 && latin * 10 >= total * 9)
            } else {
                cjk >= 2 && cjk * 4 >= total * 3 && latin < total
            }
        }
    }
}

pub fn segment_mismatched(text: &str, source_lang: &str) -> bool {
    let base = crate::config::base_lang(source_lang);
    if script_mismatch(text, base) {
        return true;
    }
    let expected = base_to_iso3(base);
    let Some(expected) = expected else {
        return false;
    };
    match detect_text_lang(text) {
        Some((_, iso3, confidence)) => {
            if base == "ja" && iso3 == "cmn" && !text.chars().any(is_kana) {
                return false;
            }
            confidence >= 0.8 && iso3 != expected
        }
        None => false,
    }
}

#[derive(Debug, Clone)]
struct VoteChunk {
    iso3: &'static str,
    base: &'static str,
    expected: bool,
}

#[derive(Debug, Clone, Copy)]
struct WordSample {
    end_ms: u64,
    units: f64,
}

struct LastAlert {
    detected: Option<String>,
    at_sound_ms: u64,
}

#[derive(Debug, Default)]
struct SecondBucket {
    sec: u64,
    sound_ms: u64,
}

pub struct LanguageGuard {
    source_base: String,
    expected_iso3: Option<&'static str>,
    pending_text: String,
    pending_units: f64,
    votes: VecDeque<VoteChunk>,
    buckets: VecDeque<SecondBucket>,
    samples: VecDeque<WordSample>,
    total_sound_ms: u64,
    total_units: f64,
    last_guard_check_ms: u64,
    last_alert: Option<LastAlert>,
}

impl LanguageGuard {
    pub fn new(source_lang: &str) -> Self {
        let source_base = crate::config::base_lang(source_lang).to_owned();
        let expected_iso3 = base_to_iso3(&source_base);
        Self {
            source_base,
            expected_iso3,
            pending_text: String::new(),
            pending_units: 0.0,
            votes: VecDeque::new(),
            buckets: VecDeque::new(),
            samples: VecDeque::new(),
            total_sound_ms: 0,
            total_units: 0.0,
            last_guard_check_ms: 0,
            last_alert: None,
        }
    }

    pub fn source_base(&self) -> &str {
        &self.source_base
    }

    pub fn observe_audio(
        &mut self,
        rms: f64,
        chunk_ms: u64,
        audio_ms: u64,
    ) -> Option<LanguageAlert> {
        let sound = rms >= SOUND_RMS;
        if sound {
            self.total_sound_ms += chunk_ms;
        }
        let sec = audio_ms / 1000;
        match self.buckets.back_mut() {
            Some(last) if last.sec == sec => {
                if sound {
                    last.sound_ms += chunk_ms;
                }
            }
            _ => self.buckets.push_back(SecondBucket {
                sec,
                sound_ms: if sound { chunk_ms } else { 0 },
            }),
        }
        let cutoff = audio_ms.saturating_sub(HISTORY_MS) / 1000;
        while self.buckets.front().is_some_and(|b| b.sec < cutoff) {
            self.buckets.pop_front();
        }
        while self
            .samples
            .front()
            .is_some_and(|s| s.end_ms < audio_ms.saturating_sub(HISTORY_MS))
        {
            self.samples.pop_front();
        }

        if audio_ms
            >= self
                .last_guard_check_ms
                .saturating_add(GUARD_CHECK_INTERVAL_MS)
        {
            self.last_guard_check_ms = audio_ms;
            return self.check_rate_guard(audio_ms);
        }
        None
    }

    pub fn observe_final(
        &mut self,
        text: &str,
        end_ms: u64,
        audio_ms: u64,
    ) -> Option<LanguageAlert> {
        let units = speech_units(text);
        if units <= 0.0 {
            return None;
        }
        self.total_units += units;
        self.samples.push_back(WordSample { end_ms, units });
        while self
            .samples
            .front()
            .is_some_and(|s| s.end_ms < audio_ms.saturating_sub(HISTORY_MS))
        {
            self.samples.pop_front();
        }

        if !self.pending_text.is_empty() {
            self.pending_text.push(' ');
        }
        self.pending_text.push_str(text);
        self.pending_units += units;
        if self.pending_units >= CHUNK_MIN_UNITS {
            let chunk_text = std::mem::take(&mut self.pending_text);
            self.pending_units = 0.0;
            if let Some(alert) = self.vote_chunk(&chunk_text) {
                return Some(alert);
            }
        }
        self.last_guard_check_ms = self.last_guard_check_ms.max(audio_ms);
        self.check_rate_guard(audio_ms)
    }

    fn vote_chunk(&mut self, text: &str) -> Option<LanguageAlert> {
        let Some((base, iso3, _confidence)) = detect_text_lang(text) else {
            return None;
        };
        let Some(expected_iso3) = self.expected_iso3 else {
            return None;
        };
        let expected = iso3 == expected_iso3
            || (self.source_base == "ja" && iso3 == "cmn" && !text.chars().any(is_kana));
        self.votes.push_back(VoteChunk {
            iso3,
            base,
            expected,
        });
        while self.votes.len() > VOTE_WINDOW {
            self.votes.pop_front();
        }
        let considered = self.votes.len();
        if considered < VOTE_REQUIRED {
            return None;
        }
        let mut counts: HashMap<&'static str, usize> = HashMap::new();
        for vote in &self.votes {
            if !vote.expected {
                *counts.entry(vote.iso3).or_default() += 1;
            }
        }
        let (winner, count) = counts.into_iter().max_by_key(|(_, c)| *c)?;
        if count < VOTE_REQUIRED {
            return None;
        }
        let Some(base) = self.votes.iter().find(|v| v.iso3 == winner).map(|v| v.base) else {
            return None;
        };
        let share = count as f64 / considered as f64;
        self.raise(
            Some(base.to_owned()),
            LanguageAlertReason::Lexical,
            None,
            Some(share),
        )
    }

    fn check_rate_guard(&mut self, audio_ms: u64) -> Option<LanguageAlert> {
        if self.total_sound_ms < GUARD_MIN_SPEECH_MS {
            return None;
        }
        let window_start = audio_ms.saturating_sub(GUARD_WINDOW_MS);
        let first_sec = window_start / 1000;
        let speech_ms: u64 = self
            .buckets
            .iter()
            .filter(|b| b.sec >= first_sec)
            .map(|b| b.sound_ms)
            .sum();
        if speech_ms < GUARD_MIN_WINDOW_SPEECH_MS {
            return None;
        }
        let units: f64 = self
            .samples
            .iter()
            .filter(|s| s.end_ms >= window_start && s.end_ms <= audio_ms)
            .map(|s| s.units)
            .sum();
        if self.total_units < GUARD_MIN_TOTAL_UNITS || units < GUARD_MIN_TOTAL_UNITS {
            return None;
        }
        let rate = units / (speech_ms as f64 / 1000.0);
        if rate >= GUARD_RATE {
            return None;
        }
        self.raise(None, LanguageAlertReason::Rate, Some(rate), None)
    }

    fn raise(
        &mut self,
        detected: Option<String>,
        reason: LanguageAlertReason,
        rate: Option<f64>,
        share: Option<f64>,
    ) -> Option<LanguageAlert> {
        if let Some(last) = &self.last_alert {
            if last.detected == detected {
                return None;
            }
            let upgrade = last.detected.is_none() && detected.is_some();
            if !upgrade && self.total_sound_ms.saturating_sub(last.at_sound_ms) < ALERT_COOLDOWN_MS
            {
                return None;
            }
        }
        self.last_alert = Some(LastAlert {
            detected: detected.clone(),
            at_sound_ms: self.total_sound_ms,
        });
        Some(LanguageAlert {
            detected,
            reason,
            rate: rate.map(|r| (r * 1000.0).round() / 1000.0),
            share: share.map(|s| (s * 1000.0).round() / 1000.0),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_mismatch_is_detected_for_dominant_scripts() {
        assert!(segment_mismatched("你好，世界。", "en"));
        assert!(!segment_mismatched("hello world", "en"));
        assert!(segment_mismatched("hello world", "zh"));
        assert!(!segment_mismatched("你好，世界。", "zh"));
        assert!(
            !segment_mismatched("OpenAI 很好", "en"),
            "中英混说里夹中文不算不符"
        );
        assert!(segment_mismatched("这个方案不错", "en"));
        assert!(!segment_mismatched(
            "The meeting with 王伟 was productive",
            "en"
        ));
        assert!(!segment_mismatched("Hi", "zh"));
    }

    #[test]
    fn script_mismatch_covers_multilingual_sources() {
        assert!(segment_mismatched("hello world", "ja"));
        assert!(!segment_mismatched("こんにちは、元気ですか", "ja"));
        assert!(segment_mismatched("안녕하세요 반갑습니다", "ja"));
        assert!(segment_mismatched("hello world everyone", "ko"));
        assert!(!segment_mismatched("안녕하세요 반갑습니다", "ko"));
        assert!(!segment_mismatched(
            "bonjour tout le monde je suis très content de vous voir aujourd'hui",
            "fr"
        ));
        assert!(segment_mismatched(
            "bonjour tout le monde je suis très content de vous voir aujourd'hui",
            "en"
        ));
        assert!(segment_mismatched(
            "dies ist ein ganz normaler deutscher satz",
            "en"
        ));
    }

    #[test]
    fn lexical_vote_needs_three_of_four_chunks() {
        let mut guard = LanguageGuard::new("en");
        let fr = "bonjour tout le monde je suis très content de vous voir aujourd'hui";
        assert!(guard.observe_final(fr, 5_000, 5_000).is_none());
        assert!(guard.observe_final(fr, 10_000, 10_000).is_none());
        let alert = guard
            .observe_final(fr, 15_000, 15_000)
            .expect("连续三块法语应触发提示");
        assert_eq!(alert.reason, LanguageAlertReason::Lexical);
        assert_eq!(alert.detected.as_deref(), Some("fr"));
        assert!(alert.share.unwrap() >= 0.75);
    }

    #[test]
    fn lexical_vote_does_not_fire_on_two_chunks_or_mixed_speech() {
        let mut guard = LanguageGuard::new("en");
        let fr = "bonjour tout le monde je suis très content de vous voir aujourd'hui";
        let en = "this is a normal english sentence that should match the setting";
        assert!(guard.observe_final(fr, 5_000, 5_000).is_none());
        assert!(guard.observe_final(fr, 10_000, 10_000).is_none());
        assert!(guard.observe_final(en, 15_000, 15_000).is_none());
        assert!(guard.observe_final(en, 20_000, 20_000).is_none());
        assert!(guard.observe_final(fr, 25_000, 25_000).is_none());
    }

    #[test]
    fn alert_is_raised_once_until_evidence_changes_or_cooldown() {
        let mut guard = LanguageGuard::new("en");
        let fr = "bonjour tout le monde je suis très content de vous voir aujourd'hui";
        for i in 0..3 {
            guard.observe_final(fr, (i + 1) * 5_000, (i + 1) * 5_000);
        }
        assert!(
            guard.observe_final(fr, 20_000, 20_000).is_none(),
            "相同证据不重复弹"
        );
    }

    #[test]
    fn rate_guard_fires_only_after_enough_speech_and_some_words() {
        let mut guard = LanguageGuard::new("en");
        for i in 0..200 {
            let ms = i * 100;
            assert!(guard.observe_audio(0.05, 100, ms + 100).is_none());
        }
        assert!(
            guard.observe_final("what", 19_000, 20_000).is_none(),
            "总语音不足 20s"
        );
        let alert = guard.observe_final("what uh okay", 20_400, 20_500);
        assert_eq!(alert.map(|a| a.reason), Some(LanguageAlertReason::Rate));
    }

    #[test]
    fn rate_guard_ignores_silence_and_music_without_words() {
        let mut guard = LanguageGuard::new("en");
        for i in 0..400 {
            let ms = i * 100;
            assert!(guard.observe_audio(0.0001, 100, ms + 100).is_none());
        }
        for i in 0..400 {
            let ms = i * 100;
            assert!(guard.observe_audio(0.05, 100, ms + 40_100).is_none());
        }
        assert!(
            guard.observe_final("", 80_000, 80_000).is_none(),
            "没有文字时不应误报为模型听不懂"
        );
    }

    #[test]
    fn speech_units_count_latin_words_and_half_per_cjk_char() {
        assert_eq!(speech_units("hello world"), 2.0);
        assert_eq!(speech_units("你好世界"), 2.0);
        assert_eq!(speech_units("hello 你好"), 2.0);
        assert_eq!(speech_units("，。！"), 0.0);
    }

    #[test]
    fn untranslated_source_language_is_never_flagged() {
        assert!(!segment_mismatched("bonjour tout le monde", "unknown-lang"));
    }
}
