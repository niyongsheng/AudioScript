<p align="center">
  <strong>English</strong> &nbsp;|&nbsp; <a href="README.zh-CN.md">简体中文</a>
</p>

<div align="center">

<img src="src-tauri/icons/128x128@2x.png" width="128" height="128" alt="AudioScript">

<h1>AudioScript</h1>

<p>Turn system audio, app audio, and your microphone into live bilingual subtitles for foreign podcasts, videos, and meetings: source text plus translation. Meeting mode records locally and runs voice analysis offline afterwards, with transcripts saved locally. Chinese and English models work out of the box, with 29+ languages supported; on macOS 26+, system translation is also available.</p>

<p>
  <a href="https://audioscript.looplooptech.com/">Website</a> ·
  <a href="https://audioscript.looplooptech.com/#download">Download</a>
</p>

<p>
  <img src="https://img.shields.io/badge/macOS-14.2%2B-111111?style=flat-square&logo=apple&logoColor=white" alt="macOS 14.2+">
  <img src="https://img.shields.io/badge/Windows-10%2B-111111?style=flat-square&logo=windows&logoColor=white" alt="Windows 10+">
  <img src="https://img.shields.io/badge/Ubuntu-24-111111?style=flat-square&logo=ubuntu&logoColor=white" alt="Ubuntu 24">
  <img src="https://img.shields.io/badge/Tauri-2-24C8DB?style=flat-square&logo=tauri&logoColor=white" alt="Tauri 2">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-555555?style=flat-square" alt="MIT"></a>
</p>

<p>
  <a href="https://trendshift.io/repositories/312558?utm_source=trendshift-badge&amp;utm_medium=badge&amp;utm_campaign=badge-trendshift-312558" target="_blank" rel="noopener noreferrer"><img src="https://trendshift.io/api/badge/trendshift/repositories/312558/daily?language=Rust" alt="niyongsheng%2FAudioScript | Trendshift" width="250" height="55" /></a>
</p>

</div>

<br>

https://github.com/user-attachments/assets/b1f88a82-b3fe-4721-8736-af6a9e4d828e

## Features

- **Capture**: per-app audio / system audio / microphone / system + microphone mixed.
- **Meeting**: local 16 kHz WAV recording; manual offline voice separation (pyannote segmentation + 3D-Speaker voiceprints), rename speakers to remember their voiceprints, optional speaker names in the overlay; open local recordings (MP3 / AAC / M4A / FLAC / WAV / OGG) to transcribe and process.
- **Library**: every transcript is saved as Markdown under `~/AudioScript`; search, read or edit the Markdown source, rename titles, and delete to the system trash.
- **Dictionary**: local voiceprint dictionary and per-direction glossary that pins translations in live and post-meeting translation.
- **Background**: tray-resident, closing the window does not quit, single instance, launch at login, prevents idle sleep during sessions.
- **Recognition**: bundled Zipformer streaming bilingual recognition; optional X-ASR, Nemotron 3.5, and Qwen3-ASR.
- **Translation**: bundled Opus-MT en ↔ zh; optional LMT-60 and NLLB-200; glossary terms enforced.
- **Overlay**: bilingual source and translation; optional speaker names; adjustable font size, opacity, line count, and a colorful flowing border.
- **Internationalization**: zh-CN / zh-TW / en / ja / ko / fr / de / es / pt-BR / ru / it / id / ar.

## Privacy

* Speech recognition, translation, and speaker separation run entirely on-device and work offline.
* Transcripts, meeting recordings, voiceprints, and glossaries stay local.
* Anonymous usage analytics via Aptabase and crash reports via Sentry; disable both under General → Privacy.

## Requirements

* macOS 14.2+ on Apple Silicon, Windows 10+, or Ubuntu 24 (x64).
* x86-64 CPUs need SSE4.1. Intel MKL acceleration is on by default and can be turned off under Settings → Translation; CPUs without AVX2 (Pentium / Celeron, some VMs) use the portable backend automatically.

## Build

```bash
pnpm install          # deps + ASR model and Silero VAD (≈ 59 MB)
pnpm fetch:mt         # fetch models
pnpm tauri dev        # dev mode
pnpm tauri build      # package
```


## Contact

- X: [@niyongsheng](https://x.com/niyongsheng)
- E-mail: niyongsheng@Outlook.com

## License

- [MIT](LICENSE)  

- [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) Apache-2.0, [X-ASR](https://huggingface.co/GilgameshWind/X-ASR-zh-en) Apache-2.0, [Nemotron 3.5 ASR](https://huggingface.co/nvidia/nemotron-3.5-asr-streaming-0.6b) OpenMDW-1.1 (optional), [Qwen3-ASR](https://huggingface.co/Qwen/Qwen3-ASR-0.6B) Apache-2.0, [pyannote segmentation](https://huggingface.co/pyannote/segmentation-3.0) MIT (optional), [3D-Speaker CAM++](https://github.com/modelscope/3D-Speaker) Apache-2.0 (optional), [Silero VAD](https://github.com/snakers4/silero-vad) MIT, [CTranslate2](https://github.com/OpenNMT/CTranslate2) MIT, [opus-mt](https://github.com/Helsinki-NLP), [LMT-60](https://huggingface.co/NiuTrans/LMT-60-0.6B) Apache-2.0 (optional), [NLLB-200](https://huggingface.co/facebook/nllb-200-distilled-600M) CC-BY-NC-4.0 (optional), [translation-rs](https://github.com/doom-fish/translation-rs) MIT OR Apache-2.0, [flexaudio](https://crates.io/crates/flexaudio) MIT, [symphonia](https://github.com/pdeljanov/Symphonia) MPL-2.0, [tauri-nspanel](https://github.com/ahkohd/tauri-nspanel) MIT OR Apache-2.0

[![Star History Chart](https://api.star-history.com/svg?repos=niyongsheng/AudioScript&type=Date)](https://star-history.com/#niyongsheng/AudioScript&Date)
