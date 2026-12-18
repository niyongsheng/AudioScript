use std::path::PathBuf;

use super::offline::Qwen3SliceDecoder;
use super::streaming::StreamingSliceDecoder;
use crate::config::{AsrConfig, AsrModelTier};
use crate::models::catalog::{self, AsrFormat};
use crate::paths::{self, ModelSearchRoots};

pub trait SliceTranscriber {
    fn transcribe(&mut self, samples: &[f32]) -> Result<String, String>;
}

pub fn resolve_model(
    roots: &ModelSearchRoots,
    preferred: AsrModelTier,
    source_lang: &str,
) -> Result<(AsrModelTier, PathBuf), String> {
    let mut tiers = vec![preferred];
    for tier in [
        AsrModelTier::Builtin,
        AsrModelTier::HighAccuracy,
        AsrModelTier::XAsr,
        AsrModelTier::Nemotron,
        AsrModelTier::Qwen3,
    ] {
        if !tiers.contains(&tier) {
            tiers.push(tier);
        }
    }
    let mut tried = Vec::new();
    for tier in tiers {
        let entry = catalog::asr_entry(tier);
        if !source_lang.is_empty() && source_lang != "auto" && !entry.supports_language(source_lang)
        {
            continue;
        }
        let resolved = match paths::locate_asr(roots, tier) {
            Ok(resolved) => resolved,
            Err(e) => {
                tried.push(e);
                continue;
            }
        };
        match paths::missing_asr_files(&resolved.path, entry) {
            Ok(missing) if missing.is_empty() => return Ok((tier, resolved.path)),
            Ok(missing) => tried.push(format!("{}: missing {}", entry.id, missing.join(", "))),
            Err(e) => tried.push(e),
        }
    }
    Err(if tried.is_empty() {
        format!("no local ASR model supports {source_lang}")
    } else {
        tried.join("; ")
    })
}

struct TransducerSliceDecoder(StreamingSliceDecoder);

impl SliceTranscriber for TransducerSliceDecoder {
    fn transcribe(&mut self, samples: &[f32]) -> Result<String, String> {
        self.0.transcribe(samples).map_err(|e| e.to_string())
    }
}

struct Qwen3Decoder(Qwen3SliceDecoder);

impl SliceTranscriber for Qwen3Decoder {
    fn transcribe(&mut self, samples: &[f32]) -> Result<String, String> {
        self.0.transcribe(samples).map_err(|e| e.to_string())
    }
}

pub fn create(
    roots: &ModelSearchRoots,
    preferred: AsrModelTier,
    source_lang: &str,
) -> Result<Box<dyn SliceTranscriber>, String> {
    let (tier, dir) = resolve_model(roots, preferred, source_lang)?;
    let entry = catalog::asr_entry(tier);
    let cfg = AsrConfig {
        model_dir: Some(dir.to_string_lossy().into_owned()),
        source_lang: source_lang.to_owned(),
        ..Default::default()
    };
    tracing::info!(
        tier = tier.as_str(),
        path = %dir.display(),
        "post-processing ASR model resolved"
    );
    match entry.asr_format() {
        Some(AsrFormat::Transducer) => Ok(Box::new(TransducerSliceDecoder(
            StreamingSliceDecoder::new(&cfg, entry).map_err(|e| e.to_string())?,
        ))),
        Some(AsrFormat::Qwen3Asr) => Ok(Box::new(Qwen3Decoder(
            Qwen3SliceDecoder::new(&cfg, entry).map_err(|e| e.to_string())?,
        ))),
        None => Err(format!("ASR model {} has no recognizable format", entry.id)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_model_skips_unsupported_language() {
        let roots = ModelSearchRoots {
            env: None,
            bundled: None,
            dev: Some(PathBuf::from("/nonexistent/asr-model-dir")),
            user: None,
            user_fallback: None,
        };
        let err = resolve_model(&roots, AsrModelTier::Builtin, "tlh").unwrap_err();
        assert!(err.contains("tlh"), "{err}");
    }
}
