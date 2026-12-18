# 测试夹具

`audio/*.wav` 是 16 kHz / 单声道 / 16-bit PCM 的真实短语音，来自 Google FLEURS validation 集的 `cmn_hans_cn` 与 `en_us` 分片（CC BY 4.0，https://huggingface.co/datasets/google/fleurs ）：

- `audio/en_short.wav` ← `en_fleurs_02.wav`：7.92 s，参考转写 "The U.N. also hopes to finalize a fund to help countries affected by global warming to cope with the impacts."
- `audio/zh_short.wav` ← `zh_fleurs_02.wav`：7.56 s，参考转写「亚马逊河也是地球上最宽的河流，有些河段的宽度可达6英里。」

`golden/*.md` 是内置 Zipformer 流式模型对上述夹具的实际输出（由 `AUDIOSCRIPT_UPDATE_GOLDEN=1 cargo test --test fixture_golden` 生成），用于金样回归；模型更新或端点默认值变化时才重新生成。
