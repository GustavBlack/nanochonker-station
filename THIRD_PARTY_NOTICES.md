# Credits and third-party notices

NanoChonker Station is an independent community release. Mistral, NVIDIA and the Basalt project have not endorsed this application.

## Model and pack

**Attribution notice: 2026 - Mistral**

[Mistral AI](https://huggingface.co/mistralai/NemoChonk-Nano-95B-A7B-Preview) released Mistral 5 Nano Preview (NemoChonk Nano 95B A7B Preview), jointly pretrained with NVIDIA through the Nemotron Coalition. The checkpoint includes the tokenizer, vision encoder and multi-token prediction (MTP) weights.

[jesdga](https://huggingface.co/jesdga/Mistral-5-Nano-Basalt/tree/3a5683425369909fd2b9cb48fb8793567c6e156b) prepared the Basalt pack from upstream revision `9cd610c3f4de49ebdaed5ca745acee74757713d6`. The pack retains the released MXFP4 expert weights and uses MXFP8 for dense projections. The model and pack are separate downloads governed by the [Mistral 5 Ecosystem Open-Weight License](https://huggingface.co/mistralai/NemoChonk-Nano-95B-A7B-Preview/blob/main/LICENSE.md). Review the terms, including sections 2 and 3 on commercial licensing and exceptions, before downloading or providing access to others.

| Artifact | Bytes | SHA-256 |
| --- | ---: | --- |
| `Mistral-5-Nano-Preview-MXFP4.basalt` | 59,214,119,810 | `a4112e8130f4ac34979a4e3b41ef93327786e5cb85a8ccc64d8a25a653fcc200` |
| `basalt-v0.11.0-windows-x64.zip` | 106,434,979 | `9858b53058cb57808cb44b49049cc90360767dee3efe430eceeefa06fdb1db65` |

## Runtime

[Basalt v0.11.0](https://github.com/jesdga95/basalt/releases/tag/v0.11.0) (commit `14a54d7236`) provides the inference engine, expert placement, HTTP API, web statistics and benchmark fixtures. Copyright (c) 2026 Jesús Gulfo. Credit to jesdga95 and Basalt contributors. See the [MIT license](https://github.com/jesdga95/basalt/blob/v0.11.0/LICENSE) and the bundled `engine/basalt-v0.11.0-windows-x64/THIRD_PARTY_LICENSES` file.

Release packages (`setup.exe` and `portable.zip`) bundle Basalt `v0.11.0` together with a self-contained **CPython 3.13.5** embeddable runtime (PSF License Version 2) and Basalt's pinned HTTP server packages (`numpy`, `jinja2`, `markupsafe`, `regex`, `pyyaml`, `tqdm`, `pillow`, `pypdf`, `psutil`, `colorama`). Model weights are downloaded separately on first run. If CUDA 13 cuBLAS DLLs are not already installed on the machine, the station downloads NVIDIA's official `libcublas` redistributable (`libcublas-windows-x86_64-13.1.0.3-archive.zip`, SHA-256 `4ac4847bbe4f7709b244956fcfc32197a2954ee70b155cb67eebd9ee26f7e339`) on first start; NVIDIA's CUDA EULA applies. External system components include [curl](https://curl.se/) and [Microsoft Edge WebView2](https://developer.microsoft.com/microsoft-edge/webview2/). Their respective licenses apply.

## Station and bundled components

- Adapted from [Glimmer Station](https://github.com/GustavBlack/glimmer-station/tree/2525ffa24335b9af57c76ff05f7829bf2a813b39) and the [Inkling Station](https://github.com/GustavBlack/inkling-station) family. The [MIT license](LICENSE) preserves the original notices. Tech Moca UI design by Gustav RLo.
- [Tauri 2](https://tauri.app/) by the Tauri Programme and contributors, MIT or Apache-2.0. The Rust application uses Serde, serde_json, reqwest and rustls. [Rust dependency licenses](RUST_LICENSES.txt) include versioned links to upstream source, including the unmodified MPL-2.0 components. The Windows installer is generated with [NSIS](https://nsis.sourceforge.io/License).
- Offline fonts are distributed under the SIL Open Font License 1.1. [Inter](src/tech-moca/fonts/LICENSE-inter.txt) © 2016 The Inter Project Authors, [JetBrains Mono](src/tech-moca/fonts/LICENSE-jetbrains-mono.txt) © 2020 The JetBrains Mono Project Authors and [Saira Condensed](src/tech-moca/fonts/LICENSE-saira-condensed.txt) © 2016 The Saira Project Authors. Installed copies of the font licenses are in `licenses`.
- The original orange tabby social preview was generated with OpenAI image generation. The [art direction](docs/og-prompt.md) is included in the repository.
