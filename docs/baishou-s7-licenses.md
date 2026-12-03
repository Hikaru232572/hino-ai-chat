# BaiShou S7 分发许可清单

**当前结论为内部候选。** 公开分发的工程材料已补到下表所列范围。模型权重的再分发依据和缺失的依赖声明仍需确认。

| 项目 | 结论 | S7 证据与交付 |
| --- | --- | --- |
| BaiShou-Next 与 vendored 上游 | ✅ 安装包材料齐备 | `aca7c89` 的 Git 源码归档含 vendored 代码、AGPL 文本、构建入口及依赖锁。安装器许可页与 `THIRD_PARTY_NOTICES` 都写明归档位置。分发主体仍需核对整体 AGPL 义务。 |
| `@ai-sdk/provider-utils@4.0.69` | ✅ 已补正文 | Vercel 发布提交 `213cc8dad3d0492d2340f64783d3ad0a09a978ce` 的包元数据与锁定版本一致。纳入该提交的版权声明、Apache-2.0 正文，以及包内 vendored `zod3-to-json-schema` 的 ISC 声明。 |
| `onnxruntime-common@1.30.0` | ✅ 已补稳定版正文和声明 | 使用微软发布的同版本 NuGet 中的 MIT 正文与 `ThirdPartyNotices.txt`。该 npm 包是共享 JS/类型层。 |
| `onnxruntime-node@1.30.0` | 🟥 稳定版正文与声明已补，npm 原生构建仍需确认 | 微软同版本 NuGet 的 `win-x64` DLL SHA-256 为 `7E39E2BD…FAB0DA`，包内 npm DLL 为 `508C362F…7AF67`。需确认 Node 原生发行是否还有专属声明。 |
| `onnxruntime-common@1.31.0-dev.20260911-2a43ec07e` | 🟥 精确 nightly 声明缺失 | npm 包声明 MIT。以 `2a43ec07e` 查询上游正文、第三方声明未取得文件。 |
| `onnxruntime-web@1.31.0-dev.20260914-8d85527a0` | 🟥 精确 nightly 声明缺失 | npm 包声明 MIT。以 `8d85527a0` 查询上游正文、第三方声明未取得文件，WASM 发行内容也需核对。 |
| `tr46@0.0.3` | 🟥 版权正文缺失 | npm 声明 MIT，元数据提交 `a8009f9ce80ff5dbe71dd71e203afe4e4c878d28` 可取得对应 `package.json`，该 ref 无 `LICENSE` / `LICENSE.md`。当前主分支有正文，尚未确认它覆盖这个旧版本及随包 Unicode 数据。 |
| `promise-limit@2.7.0` | 🟥 版权正文缺失 | npm 与 `5b911ce33253ec0a7ea9cf079d8c0434efbe3244` 的 `package.json` 声明 ISC，该 ref 无 `LICENSE` / `LICENSE.md`。 |
| `guid-typescript@1.0.9` | 🟥 版权正文缺失 | npm 声明 ISC，发布元数据 `1870de806c3db7ba46c5b8a1387c60fc9dda9284` 在当前上游未查到。 |

[Vercel 版本元数据](https://github.com/vercel/ai/blob/213cc8d/packages/provider-utils/package.json) · [Apache 正文](https://www.apache.org/licenses/LICENSE-2.0) · [微软同版本 NuGet](https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime/1.30.0) · [tr46 当前许可](https://github.com/jsdom/tr46/blob/main/LICENSE.md) · [promise-limit 发布提交](https://github.com/featurist/promise-limit/blob/5b911ce33253ec0a7ea9cf079d8c0434efbe3244/package.json) · [guid-typescript 上游](https://github.com/snico-dev/guid-typescript)

## ONNX 权重

- 🟥 当前 `model.onnx` SHA-256 为 `d6ea442ff6a891daefed7c83b2f596fc5dc66bf697e4d006236f64f34bbcf4c8`。Xenova 将该系列标为上游 MiniLM 的 ONNX 转换，仓库没有明确许可标记。上游基础模型卡的 Apache-2.0 标记与导出历史都已核对，仍未找到覆盖包内这一精确权重的声明。 [Xenova 模型卡](https://huggingface.co/Xenova/paraphrase-multilingual-MiniLM-L12-v2) · [导出历史](https://huggingface.co/Xenova/paraphrase-multilingual-MiniLM-L12-v2/commits/main) · [基础模型](https://huggingface.co/sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2)
- 可审议的替换候选为原模型作者发布的 `onnx/model_quint8_avx2.onnx`，导出提交 `a281789`，模型仓库标注 Apache-2.0，单权重文件约 118 MB。上游 SHA-256 为 `98a01d88b7de996cdea58c32ca71208c09968d143798814b2ea09d3439dc334f`。本轮只核对了来源、许可标记和指针，保留现有权重。替换前需同批固定分词与配置文件，验收 AVX2 CPU、离线 ONNX 和旧库重建向量索引。 [官方 ONNX 权重与指针](https://huggingface.co/sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2/blob/main/onnx/model_quint8_avx2.onnx)
