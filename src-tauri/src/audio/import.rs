use std::fs::{self, File};
use std::path::Path;

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    Async, FixedAsync, Indexing, Resampler as _, SincInterpolationParameters,
    SincInterpolationType, WindowFunction,
};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::default::{get_codecs, get_probe};

use crate::asr::TARGET_SAMPLE_RATE;
use crate::i18n::{tf, Key};

fn decode_error(detail: impl AsRef<str>) -> String {
    tf(Key::LibraryImportDecodeFailed, &[detail.as_ref()])
}

pub fn decode_to_16k_mono(path: &Path) -> Result<Vec<f32>, String> {
    let file = File::open(path).map_err(|e| decode_error(format!("{}: {e}", path.display())))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|ext| ext.to_str()) {
        hint.with_extension(ext);
    }
    let probed = get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions {
                enable_gapless: true,
                ..Default::default()
            },
            &MetadataOptions::default(),
        )
        .map_err(|e| decode_error(format!("{}: {e}", path.display())))?;
    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|track| {
            track.codec_params.codec != CODEC_TYPE_NULL && track.codec_params.sample_rate.is_some()
        })
        .or_else(|| format.default_track())
        .ok_or_else(|| decode_error(format!("{}: no audio track", path.display())))?;
    let track_id = track.id;
    let params = track.codec_params.clone();
    let mut decoder = get_codecs()
        .make(&params, &DecoderOptions::default())
        .map_err(|e| decode_error(format!("{}: {e}", path.display())))?;

    let mut sample_buf: Option<SampleBuffer<f32>> = None;
    let mut resampler: Option<FileResampler> = None;
    let mut source_rate = params.sample_rate.unwrap_or(0);
    let mut samples: Vec<f32> = Vec::new();

    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(e) => return Err(decode_error(format!("{}: {e}", path.display()))),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(e) => return Err(decode_error(format!("{}: {e}", path.display()))),
        };
        let spec = *decoded.spec();
        let channels = spec.channels.count().max(1);
        let frames = decoded.frames();
        if frames == 0 {
            continue;
        }
        if source_rate == 0 {
            source_rate = spec.rate;
        }
        let needed = frames.saturating_mul(channels);
        if sample_buf
            .as_ref()
            .is_none_or(|buffer| buffer.capacity() < needed)
        {
            let capacity = decoded.capacity().max(frames) as u64;
            sample_buf = Some(SampleBuffer::<f32>::new(capacity, spec));
        }
        let Some(buffer) = sample_buf.as_mut() else {
            continue;
        };
        buffer.copy_interleaved_ref(decoded);
        let interleaved = &buffer.samples()[..needed];
        let mut mono = Vec::with_capacity(frames);
        if channels == 1 {
            mono.extend_from_slice(interleaved);
        } else {
            for frame in interleaved.chunks_exact(channels) {
                let sum: f32 = frame.iter().sum();
                mono.push(sum / channels as f32);
            }
        }
        if source_rate == TARGET_SAMPLE_RATE {
            samples.extend_from_slice(&mono);
        } else {
            if resampler.is_none() {
                resampler = Some(FileResampler::new(source_rate)?);
            }
            let out = resampler
                .as_mut()
                .expect("resampler initialized above")
                .push(&mono)?;
            samples.extend(out);
        }
    }

    if samples.is_empty() {
        return Err(tf(Key::LibraryImportEmpty, &[&path.display().to_string()]));
    }
    if let Some(resampler) = resampler.as_mut() {
        samples.extend(resampler.flush()?);
    }
    if samples.is_empty() {
        return Err(tf(Key::LibraryImportEmpty, &[&path.display().to_string()]));
    }
    Ok(samples)
}

pub fn write_wav_pcm16(path: &Path, samples: &[f32]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    let data_bytes = samples.len().saturating_mul(2) as u64;
    let data = data_bytes.min(u32::MAX as u64 - 36) as u32;
    let riff_size = data + 36;
    let mut bytes = Vec::with_capacity(44 + samples.len() * 2);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&riff_size.to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&TARGET_SAMPLE_RATE.to_le_bytes());
    bytes.extend_from_slice(&(TARGET_SAMPLE_RATE * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    for sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    fs::write(path, bytes).map_err(|e| format!("failed to write {}: {e}", path.display()))
}

struct FileResampler {
    inner: Async<f32>,
    chunk_in_frames: usize,
    max_out_frames: usize,
    in_accum: Vec<f32>,
    out_scratch: Vec<f32>,
}

impl FileResampler {
    fn new(in_rate: u32) -> Result<Self, String> {
        if in_rate == 0 {
            return Err("audio file has an invalid sample rate".into());
        }
        let ratio = f64::from(TARGET_SAMPLE_RATE) / f64::from(in_rate);
        let chunk_in_frames = (in_rate as usize / 50).max(64);
        let params = SincInterpolationParameters {
            sinc_len: 128,
            f_cutoff: 0.95,
            interpolation: SincInterpolationType::Linear,
            oversampling_factor: 128,
            window: WindowFunction::BlackmanHarris2,
        };
        let inner =
            Async::<f32>::new_sinc(ratio, 1.0, &params, chunk_in_frames, 1, FixedAsync::Input)
                .map_err(|e| format!("failed to initialize audio resampler: {e}"))?;
        let max_out_frames = inner.output_frames_max();
        Ok(Self {
            inner,
            chunk_in_frames,
            max_out_frames,
            in_accum: Vec::with_capacity(chunk_in_frames * 4),
            out_scratch: vec![0.0; max_out_frames],
        })
    }

    fn push(&mut self, samples: &[f32]) -> Result<Vec<f32>, String> {
        self.in_accum.extend_from_slice(samples);
        let mut out = Vec::new();
        while self.in_accum.len() >= self.chunk_in_frames {
            self.process(self.chunk_in_frames, None, &mut out)?;
        }
        Ok(out)
    }

    fn flush(&mut self) -> Result<Vec<f32>, String> {
        let mut out = Vec::new();
        let remaining = self.in_accum.len();
        if remaining == 0 {
            return Ok(out);
        }
        self.in_accum.resize(self.chunk_in_frames, 0.0);
        self.process(self.chunk_in_frames, Some(remaining), &mut out)?;
        Ok(out)
    }

    fn process(
        &mut self,
        frames: usize,
        partial_len: Option<usize>,
        out: &mut Vec<f32>,
    ) -> Result<(), String> {
        let in_adapter = InterleavedSlice::new(&self.in_accum[..frames], 1, frames)
            .map_err(|e| e.to_string())?;
        let mut out_adapter =
            InterleavedSlice::new_mut(&mut self.out_scratch, 1, self.max_out_frames)
                .map_err(|e| e.to_string())?;
        let indexing = Indexing {
            input_offset: 0,
            output_offset: 0,
            partial_len,
            active_channels_mask: None,
        };
        let (_used, written) = self
            .inner
            .process_into_buffer(&in_adapter, &mut out_adapter, Some(&indexing))
            .map_err(|e| e.to_string())?;
        out.extend_from_slice(&self.out_scratch[..written]);
        self.in_accum.drain(..frames);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/audio")
            .join(name)
    }

    #[test]
    fn decodes_pcm16_wav_fixture() {
        let samples = decode_to_16k_mono(&fixture("en_short.wav")).unwrap();
        assert!(!samples.is_empty(), "应解码出音频样本");
        assert!(samples.len() > 16_000 * 5, "样例应超过 5 秒");
    }

    #[test]
    fn resamples_and_writes_16k_pcm16_wav() {
        let dir = std::env::temp_dir().join(format!("audioscript-import-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let rate = 32_000u32;
        let frames = rate as usize;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        let data_bytes = (frames * 2) as u32;
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        for index in 0..frames {
            let phase = 2.0 * std::f32::consts::PI * 440.0 * index as f32 / rate as f32;
            let sample = (phase.sin() * 8000.0) as i16;
            wav.extend_from_slice(&sample.to_le_bytes());
        }
        let source = dir.join("tone.wav");
        fs::write(&source, wav).unwrap();
        let samples = decode_to_16k_mono(&source).unwrap();
        let expected = frames / 2;
        let drift = samples.len().abs_diff(expected);
        assert!(
            drift < 2_000,
            "32 kHz 重采样到 16 kHz 时长应近似减半：{} vs {expected}",
            samples.len()
        );

        let output = dir.join("out.wav");
        write_wav_pcm16(&output, &samples).unwrap();
        let bytes = fs::read(&output).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(
            u32::from_le_bytes(bytes[24..28].try_into().unwrap()),
            16_000
        );
        assert_eq!(bytes.len(), 44 + samples.len() * 2);
        let reloaded = crate::diarization::load_wav_pcm16(&output).unwrap();
        assert_eq!(reloaded.len(), samples.len());
        fs::remove_dir_all(dir).ok();
    }
}
