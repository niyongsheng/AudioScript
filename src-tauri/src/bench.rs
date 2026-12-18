use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use app_lib::asr::streaming::StreamingAdapter;
use app_lib::asr::{AsrEngine, TARGET_SAMPLE_RATE};
use app_lib::config::{AsrConfig, AsrModelTier, EndpointConfig, EngineType};
use app_lib::models::catalog;
use app_lib::transcript::{to_markdown, MarkdownMeta, SegmentState, TranscriptSegment};

const SAMPLE_RATE: u32 = TARGET_SAMPLE_RATE;

#[derive(Debug)]
struct Args {
    wav: PathBuf,
    lang: String,
    model_dir: Option<PathBuf>,
    tier: String,
    chunk_ms: u64,
    realtime: bool,
    out: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut wav: Option<PathBuf> = None;
    let mut lang = "en".to_owned();
    let mut model_dir = None;
    let mut tier = "builtin".to_owned();
    let mut chunk_ms = 100u64;
    let mut realtime = true;
    let mut out = None;
    let mut iter = std::env::args().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--lang" => lang = iter.next().ok_or("--lang needs a value")?,
            "--model-dir" => {
                model_dir = Some(PathBuf::from(
                    iter.next().ok_or("--model-dir needs a value")?,
                ))
            }
            "--tier" => tier = iter.next().ok_or("--tier needs a value")?,
            "--chunk-ms" => {
                chunk_ms = iter
                    .next()
                    .ok_or("--chunk-ms needs a value")?
                    .parse()
                    .map_err(|_| "--chunk-ms must be a number")?;
            }
            "--fast" => realtime = false,
            "--out" => out = Some(PathBuf::from(iter.next().ok_or("--out needs a value")?)),
            "-h" | "--help" => {
                println!(
                    "audioscript-bench <file.wav> [--lang en] [--tier builtin] [--model-dir DIR] [--chunk-ms 100] [--fast] [--out FILE]"
                );
                std::process::exit(0);
            }
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            other => {
                if wav.is_some() {
                    return Err(format!("unexpected extra argument {other}"));
                }
                wav = Some(PathBuf::from(other));
            }
        }
    }
    if chunk_ms == 0 || chunk_ms > 2000 {
        return Err("--chunk-ms must be between 1 and 2000".into());
    }
    Ok(Args {
        wav: wav.ok_or("missing WAV path")?,
        lang,
        model_dir,
        tier,
        chunk_ms,
        realtime,
        out,
    })
}

fn read_u16(data: &[u8], pos: usize) -> Result<u16, String> {
    data.get(pos..pos + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| "truncated WAV header".to_owned())
}

fn read_u32(data: &[u8], pos: usize) -> Result<u32, String> {
    data.get(pos..pos + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| "truncated WAV header".to_owned())
}

fn load_wav(path: &Path) -> Result<Vec<f32>, String> {
    let data = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err("not a RIFF/WAVE file".into());
    }
    let mut pos = 12usize;
    let mut sample_rate = 0u32;
    let mut channels = 0u16;
    let mut bits = 0u16;
    let mut format = 0u16;
    let mut samples: Option<Vec<f32>> = None;
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = read_u32(&data, pos + 4)? as usize;
        let body = pos + 8;
        let end = body.saturating_add(size).min(data.len());
        if id == b"fmt " {
            format = read_u16(&data, body)?;
            channels = read_u16(&data, body + 2)?;
            sample_rate = read_u32(&data, body + 4)?;
            bits = read_u16(&data, body + 14)?;
        } else if id == b"data" {
            let bytes = &data[body..end];
            if format != 1 || bits != 16 || channels != 1 || sample_rate != SAMPLE_RATE {
                return Err(format!(
                    "unsupported WAV: format={format} bits={bits} channels={channels} rate={sample_rate}; need 16-bit PCM mono {SAMPLE_RATE} Hz"
                ));
            }
            let mut out = Vec::with_capacity(bytes.len() / 2);
            for pair in bytes.chunks_exact(2) {
                out.push(i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0);
            }
            samples = Some(out);
        }
        pos = body + size + (size & 1);
    }
    samples.ok_or_else(|| "WAV has no data chunk".into())
}

#[cfg(unix)]
fn process_cpu_secs() -> f64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts) };
    if rc == 0 {
        ts.tv_sec as f64 + ts.tv_nsec as f64 / 1e9
    } else {
        0.0
    }
}

#[cfg(not(unix))]
fn process_cpu_secs() -> f64 {
    0.0
}

#[cfg(unix)]
fn peak_rss_bytes() -> u64 {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
    if rc != 0 {
        return 0;
    }
    #[cfg(target_os = "macos")]
    {
        usage.ru_maxrss as u64
    }
    #[cfg(not(target_os = "macos"))]
    {
        usage.ru_maxrss as u64 * 1024
    }
}

#[cfg(not(unix))]
fn peak_rss_bytes() -> u64 {
    0
}

fn resolve_model_dir(args: &Args, entry: &catalog::CatalogEntry) -> Result<PathBuf, String> {
    if let Some(dir) = &args.model_dir {
        return Ok(dir.clone());
    }
    if let Ok(dir) = std::env::var("AUDIOSCRIPT_BENCH_MODEL_DIR") {
        return Ok(PathBuf::from(dir));
    }
    let dev = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/models")
        .join(&entry.install.dir);
    if dev.is_dir() {
        return Ok(dev);
    }
    Err(format!(
        "model directory not found: {} (pass --model-dir)",
        dev.display()
    ))
}

fn tier_from_str(value: &str) -> Result<AsrModelTier, String> {
    match value {
        "builtin" => Ok(AsrModelTier::Builtin),
        "high-accuracy" => Ok(AsrModelTier::HighAccuracy),
        "x-asr" => Ok(AsrModelTier::XAsr),
        "nemotron" => Ok(AsrModelTier::Nemotron),
        other => Err(format!("unsupported tier {other}")),
    }
}

fn main() {
    std::env::set_var("MKL_NUM_THREADS", "1");
    std::env::set_var("MKL_THREADING_LAYER", "SEQUENTIAL");
    std::env::set_var("OMP_NUM_THREADS", "1");
    if let Err(e) = run() {
        eprintln!("bench failed: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args = parse_args()?;
    let samples = load_wav(&args.wav)?;
    let audio_ms = samples.len() as f64 / (SAMPLE_RATE as f64 / 1000.0);

    let tier = tier_from_str(&args.tier)?;
    let entry = catalog::asr_entry(tier);
    let model_dir = resolve_model_dir(&args, entry)?;
    let mut engine = StreamingAdapter::new(entry);
    let cfg = AsrConfig {
        engine_type: EngineType::LocalStreaming,
        source_lang: args.lang.clone(),
        target_lang: args.lang.clone(),
        model_dir: Some(model_dir.to_string_lossy().into_owned()),
        remote_api: None,
        endpoint: EndpointConfig::default(),
    };

    let total_start = Instant::now();
    let load_start = Instant::now();
    engine.init(&cfg).map_err(|e| e.to_string())?;
    let load_ms = load_start.elapsed().as_millis() as u64;

    let cpu_start = process_cpu_secs();
    let chunk_samples = ((SAMPLE_RATE as u64 * args.chunk_ms) / 1000) as usize;
    let chunk_samples = chunk_samples.max(1);
    let mut finals: HashMap<String, TranscriptSegment> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut partials = 0u32;
    let mut first_partial_ms: Option<u64> = None;
    let mut first_final_ms: Option<u64> = None;

    let mut offset = 0usize;
    let mut chunk_index = 0u64;
    while offset < samples.len() {
        if args.realtime {
            let target = Duration::from_millis(chunk_index * args.chunk_ms);
            let elapsed = total_start.elapsed();
            if target > elapsed {
                std::thread::sleep(target - elapsed);
            }
        }
        let end = (offset + chunk_samples).min(samples.len());
        let deltas = engine
            .feed_pcm(&samples[offset..end])
            .map_err(|e| e.to_string())?;
        let elapsed = total_start.elapsed().as_millis() as u64;
        for seg in deltas {
            if seg.state == SegmentState::Partial {
                partials += 1;
                if first_partial_ms.is_none() && seg.has_text() {
                    first_partial_ms = Some(elapsed);
                }
            } else {
                if first_final_ms.is_none() && seg.has_text() {
                    first_final_ms = Some(elapsed);
                }
                if !finals.contains_key(&seg.id) {
                    order.push(seg.id.clone());
                }
                finals.insert(seg.id.clone(), seg);
            }
        }
        offset = end;
        chunk_index += 1;
    }

    let tail = engine.flush().map_err(|e| e.to_string())?;
    let elapsed = total_start.elapsed().as_millis() as u64;
    for seg in tail {
        if seg.state != SegmentState::Partial {
            if first_final_ms.is_none() && seg.has_text() {
                first_final_ms = Some(elapsed);
            }
            if !finals.contains_key(&seg.id) {
                order.push(seg.id.clone());
            }
            finals.insert(seg.id.clone(), seg);
        }
    }
    engine.shutdown();

    let wall_ms = total_start.elapsed().as_millis() as u64;
    let cpu_ms = (process_cpu_secs() - cpu_start) * 1000.0;
    let segments: Vec<TranscriptSegment> = order
        .into_iter()
        .filter_map(|id| finals.remove(&id))
        .collect();
    let text = segments
        .iter()
        .map(|s| s.text.trim())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let chars = text.chars().count();

    if let Some(out) = &args.out {
        let meta = MarkdownMeta {
            id: "bench".into(),
            date: "2026-01-01T00:00:00+00:00".into(),
            title: "bench".into(),
            duration_ms: audio_ms as u64,
            language: args.lang.clone(),
            ..Default::default()
        };
        std::fs::write(out, to_markdown(&segments, &meta))
            .map_err(|e| format!("cannot write {}: {e}", out.display()))?;
    }

    let report = serde_json::json!({
        "file": args.wav.display().to_string(),
        "lang": args.lang,
        "model": entry.id,
        "modelDir": model_dir.display().to_string(),
        "realtime": args.realtime,
        "chunkMs": args.chunk_ms,
        "audioMs": audio_ms,
        "wallMs": wall_ms,
        "cpuMs": (cpu_ms * 100.0).round() / 100.0,
        "cpuPercentOfCore": if wall_ms > 0 { (cpu_ms / wall_ms as f64 * 1000.0).round() / 10.0 } else { 0.0 },
        "realtimeFactor": if wall_ms > 0 { (audio_ms / wall_ms as f64 * 100.0).round() / 100.0 } else { 0.0 },
        "loadMs": load_ms,
        "firstPartialMs": first_partial_ms,
        "firstFinalMs": first_final_ms,
        "partialUpdates": partials,
        "finalSegments": segments.len(),
        "chars": chars,
        "peakRssBytes": peak_rss_bytes(),
        "text": text,
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
    Ok(())
}
