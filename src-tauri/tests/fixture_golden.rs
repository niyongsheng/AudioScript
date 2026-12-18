use std::path::{Path, PathBuf};

use app_lib::asr::streaming::StreamingAdapter;
use app_lib::asr::{AsrEngine, TARGET_SAMPLE_RATE};
use app_lib::config::{AsrConfig, AsrModelTier, EndpointConfig, EngineType};
use app_lib::models::catalog;
use app_lib::session_core::{CoreConfig, SessionCore};
use app_lib::transcript::{to_markdown, MarkdownMeta};

const SAMPLE_RATE: u32 = TARGET_SAMPLE_RATE;

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn builtin_model_dir() -> Option<PathBuf> {
    let entry = catalog::asr_entry(AsrModelTier::Builtin);
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/models")
        .join(&entry.install.dir);
    dir.join("tokens.txt").is_file().then_some(dir)
}

fn load_wav(path: &Path) -> Vec<f32> {
    let data = std::fs::read(path).expect("读取 WAV 夹具失败");
    assert_eq!(&data[0..4], b"RIFF");
    assert_eq!(&data[8..12], b"WAVE");
    let mut pos = 12usize;
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]])
            as usize;
        let body = pos + 8;
        if id == b"data" {
            let end = (body + size).min(data.len());
            return data[body..end]
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
                .collect();
        }
        pos = body + size + (size & 1);
    }
    panic!("WAV 缺少 data chunk");
}

fn transcribe(lang: &str, wav: &Path, model_dir: &Path) -> String {
    let entry = catalog::asr_entry(AsrModelTier::Builtin);
    let mut engine = StreamingAdapter::new(entry);
    let cfg = AsrConfig {
        engine_type: EngineType::LocalStreaming,
        source_lang: lang.into(),
        target_lang: lang.into(),
        model_dir: Some(model_dir.to_string_lossy().into_owned()),
        remote_api: None,
        endpoint: EndpointConfig::default(),
    };
    engine.init(&cfg).expect("初始化内置流式模型失败");

    let samples = load_wav(wav);
    let mut core = SessionCore::new(CoreConfig {
        source_lang: lang.into(),
        translate_enabled: false,
    });
    let chunk = 1600usize;
    let mut audio_ms = 0u64;
    for part in samples.chunks(chunk) {
        let deltas = engine.feed_pcm(part).expect("解码失败");
        audio_ms += (part.len() as u64 * 1000) / SAMPLE_RATE as u64;
        let outcome = core.apply_deltas(deltas, audio_ms).expect("状态机拒绝输出");
        assert!(outcome.jobs.is_empty());
    }
    let tail = engine.flush().expect("冲刷失败");
    core.apply_deltas(tail, audio_ms).expect("状态机拒绝尾段");
    engine.shutdown();

    let meta = MarkdownMeta {
        id: format!("fixture-{lang}"),
        date: "2026-01-01T00:00:00+08:00".into(),
        title: "fixture".into(),
        duration_ms: (samples.len() as u64 * 1000) / SAMPLE_RATE as u64,
        language: lang.into(),
        audio_source: Some("fixture".into()),
        asr_engine: Some("local-streaming".into()),
        ..Default::default()
    };
    to_markdown(&core.snapshot(), &meta)
}

#[test]
fn real_short_speech_matches_golden_markdown() {
    let Some(model_dir) = builtin_model_dir() else {
        eprintln!("跳过真实语音金样测试：内置 ASR 模型尚未下载");
        return;
    };
    let update = std::env::var("AUDIOSCRIPT_UPDATE_GOLDEN").is_ok();
    for (lang, name) in [("en", "en_short"), ("zh", "zh_short")] {
        let wav = fixture_dir().join("audio").join(format!("{name}.wav"));
        let golden_path = fixture_dir().join("golden").join(format!("{name}.md"));
        let actual = transcribe(lang, &wav, &model_dir);
        if update {
            std::fs::create_dir_all(golden_path.parent().unwrap()).unwrap();
            std::fs::write(&golden_path, &actual).unwrap();
            continue;
        }
        let expected = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "缺少金样 {}：{e}；首次生成请设置 AUDIOSCRIPT_UPDATE_GOLDEN=1",
                golden_path.display()
            )
        });
        assert_eq!(actual, expected, "{name} 的输出与金样不一致");
    }
}
