<p align="center">
  <a href="README.md">English</a> &nbsp;|&nbsp; <strong>简体中文</strong>
</p>

<div align="center">

<img src="src-tauri/icons/128x128@2x.png" width="128" height="128" alt="AudioScript">

<h1>AudioScript 声稿</h1>

<p>监听系统声音、应用与麦克风，把外语播客、视频与会议实时输出「原文 + 译文」双语悬浮字幕；会议转写可本地录音、会后离线人声分析，转写自动存入本地。内置中英文模型开箱即用，支持 29+ 种语言；macOS 26+ 还可使用系统翻译。</p>

<p>
  <a href="https://audioscript.looplooptech.com/">官网</a> ·
  <a href="https://audioscript.looplooptech.com/#download">下载</a>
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

## 功能

- **采集**：应用声音 / 系统声音 / 麦克风 / 系统 + 麦克风混合。
- **会议**：本地录制 16 kHz WAV；会后手动离线人声分离（pyannote 分段 + 3D-Speaker 声纹），给说话人改名会记住声纹，悬浮窗可选显示说话人；可打开本地录音（MP3 / AAC / M4A / FLAC / WAV / OGG）转写与处理。
- **转写库**：每次停止转写自动保存 Markdown 到 `~/AudioScript`，支持搜索、阅读 / 源码编辑、标题修改与回收站删除。
- **字典**：声纹字典与按语言方向的术语字典，实时翻译与会议转写后处理都固定使用术语译名。
- **常驻**：托盘、关窗不退出、单实例、开机自启，会话期间阻止空闲休眠。
- **识别**：内置 Zipformer 流式双语识别；可选 X-ASR、Nemotron 3.5、Qwen3-ASR。
- **翻译**：内置 Opus-MT 中英互译；可选 LMT-60、NLLB-200；术语字典生效。
- **悬浮窗**：双语对照，可选显示说话人，字号 / 不透明度 / 行数 / 彩色流光边框。
- **国际化**：zh-CN / zh-TW / en / ja / ko / fr / de / es / pt-BR / ru / it / id / ar。

## 隐私

* 语音识别、翻译与人声分离全部在本机完成，离线可用。
* 转写、会议录音、声纹与术语字典只保存在本机。
* Aptabase 匿名使用统计与 Sentry 崩溃报告，可在「通用 → 隐私」中关闭。

## 系统要求

* macOS 14.2 及以上的 Apple Silicon、Windows 10 及以上、Ubuntu 24（x64）。
* x86-64 CPU 需要 SSE4.1；默认启用 Intel MKL 加速，可在「设置 → 翻译」中关闭；没有 AVX2 的机型（Pentium / Celeron、部分虚拟机）会自动改用可移植后端。

## 构建

```bash
pnpm install          # 依赖 + ASR 模型与 Silero VAD（≈ 59 MB）
pnpm fetch:mt         # 模型拉取
pnpm tauri dev        # 开发模式
pnpm tauri build      # 打包
```

## 联系我

- X: [@niyongsheng](https://x.com/niyongsheng)
- E‑mail: niyongsheng@Outlook.com

## 许可证

- [MIT](LICENSE)  

- [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) Apache-2.0、[X-ASR](https://huggingface.co/GilgameshWind/X-ASR-zh-en) Apache-2.0、[Nemotron 3.5 ASR](https://huggingface.co/nvidia/nemotron-3.5-asr-streaming-0.6b) OpenMDW-1.1（可选）、[Qwen3-ASR](https://huggingface.co/Qwen/Qwen3-ASR-0.6B) Apache-2.0、[pyannote segmentation](https://huggingface.co/pyannote/segmentation-3.0) MIT（可选）、[3D-Speaker CAM++](https://github.com/modelscope/3D-Speaker) Apache-2.0（可选）、[Silero VAD](https://github.com/snakers4/silero-vad) MIT、[CTranslate2](https://github.com/OpenNMT/CTranslate2) MIT、[opus-mt](https://github.com/Helsinki-NLP)、[LMT-60](https://huggingface.co/NiuTrans/LMT-60-0.6B) Apache-2.0（可选）、[NLLB-200](https://huggingface.co/facebook/nllb-200-distilled-600M) CC-BY-NC-4.0（可选）、[translation-rs](https://github.com/doom-fish/translation-rs) MIT OR Apache-2.0、[flexaudio](https://crates.io/crates/flexaudio) MIT、[symphonia](https://github.com/pdeljanov/Symphonia) MPL-2.0、[tauri-nspanel](https://github.com/ahkohd/tauri-nspanel) MIT OR Apache-2.0

[![Star History Chart](https://api.star-history.com/svg?repos=niyongsheng/AudioScript&type=Date)](https://star-history.com/#niyongsheng/AudioScript&Date)
