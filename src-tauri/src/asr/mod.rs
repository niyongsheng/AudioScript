pub mod mac_native;
pub mod offline;
pub mod segment;
pub mod slice;
pub mod streaming;

use crate::config::AsrConfig;
use crate::i18n::{tf, tr, Key};
use crate::transcript::TranscriptSegment;

pub const TARGET_SAMPLE_RATE: u32 = 16_000;

pub mod latin_case;

#[derive(Debug, thiserror::Error)]
pub enum AsrError {
    #[error("{}", tr(Key::AsrNotInitialized))]
    NotInitialized,

    #[error("{}", tf(Key::AsrInvalidConfig, &[.0.as_str()]))]
    InvalidConfig(String),

    #[error("{}", tf(Key::AsrModelLoadFailed, &[.0.as_str()]))]
    ModelLoad(String),

    #[error("{}", tf(Key::AsrModelDirMissing, &[.0.as_str()]))]
    MissingModelFile(String),

    #[error("{}", tr(Key::AsrMacSpeechUnsupported))]
    MacSpeechUnsupported,

    #[error("{}", tr(Key::AsrMacSpeechUsageDescription))]
    MacSpeechUsageDescription,

    #[error("{}", tr(Key::AsrMacSpeechPermission))]
    MacSpeechPermission,

    #[error("{}", tf(Key::AsrMacSpeechLocaleUnavailable, &[.0.as_str()]))]
    MacSpeechLocaleUnavailable(String),

    #[error("{}", tf(Key::AsrMacSpeechAssetsMissing, &[.0.as_str()]))]
    MacSpeechAssetsMissing(String),

    #[error("{}", tf(Key::AsrMacSpeechFailed, &[.0.as_str()]))]
    MacSpeechFailed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineCaps {
    pub streaming: bool,
    pub produces_partial: bool,
    pub requires_full_utterance: bool,
    pub supports_endpoint: bool,
}

impl EngineCaps {
    pub const STREAMING_TRANSDUCER: Self = Self {
        streaming: true,
        produces_partial: true,
        requires_full_utterance: false,
        supports_endpoint: true,
    };

    pub const OFFLINE_QWEN3: Self = Self {
        streaming: false,
        produces_partial: false,
        requires_full_utterance: true,
        supports_endpoint: true,
    };

    pub const MAC_NATIVE: Self = Self {
        streaming: true,
        produces_partial: true,
        requires_full_utterance: false,
        supports_endpoint: false,
    };
}

pub trait AsrEngine: Send {
    fn init(&mut self, cfg: &AsrConfig) -> Result<(), AsrError>;

    fn capabilities(&self) -> EngineCaps;

    fn feed_pcm(&mut self, pcm: &[f32]) -> Result<Vec<TranscriptSegment>, AsrError>;

    fn flush(&mut self) -> Result<Vec<TranscriptSegment>, AsrError>;

    fn shutdown(&mut self);
}
