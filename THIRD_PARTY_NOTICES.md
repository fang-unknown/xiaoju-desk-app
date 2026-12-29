# 第三方模型与运行库

项目根目录的 PolyForm Noncommercial 1.0.0 仅适用于作者有权许可的部分。以下第三方文件保留各自的许可。许可证原文在 [licenses](apps/mobile-android/app/src/main/assets/licenses) 中，Android APK 内对应 assets/licenses。

| 文件 | 上游与许可 |
| --- | --- |
| kws-model 下 epoch-12 的 encoder、decoder、joiner 三个 int8 ONNX 及 tokens.txt | [pkufool / sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01](https://github.com/k2-fsa/sherpa-onnx/releases/tag/kws-models)，该同名 tar.bz2 内的 README.md 标明 Apache License 2.0 |
| vad-model/silero_vad.onnx | [Silero Team](https://github.com/snakers4/silero-vad)，MIT，取自 [sherpa-onnx asr-models](https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models) |
| sherpa-onnx C API、桌面运行库与 Android AAR | [k2-fsa/sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx)，Apache License 2.0 |
| ONNX Runtime | [Microsoft](https://github.com/microsoft/onnxruntime)，MIT |

以上四个 ONNX 文件均按上游原样使用。自行下载或接入其他模型时请查阅相应发布页的授权条件。
