# NanoChonker Station

![NanoChonker Station — a sleeping orange tabby on a GPU server](docs/assets/og-preview.png)

Run **NemoChonk Nano 95B** (Mistral 5 Nano Preview) on a single **RTX 5090** from a Windows desktop console. The station starts [Basalt v0.11.0](https://github.com/jesdga95/basalt/releases/tag/v0.11.0) directly and serves text, images and tool calls through a local API.

[Windows x64 installer](https://github.com/GustavBlack/nanochonker-station/releases/download/v0.1.0/nanochonker-station-0.1.0-windows-x64-setup.exe) · [Portable ZIP](https://github.com/GustavBlack/nanochonker-station/releases/download/v0.1.0/nanochonker-station-0.1.0-windows-x64-portable.zip) · [SHA-256 checksums](https://github.com/GustavBlack/nanochonker-station/releases/download/v0.1.0/SHA256SUMS.txt) · [Setup](#setup) · [Benchmarks](#rtx-5090-benchmarks)

## Choose a VRAM profile

**Start with Desktop.** It left about 3.15 GiB more GPU memory free than Performance at the lowest sampled point in our engine tests. A 1,200-token conversational reply took an estimated 4.4 seconds of generation on Desktop versus 4.0 on Performance.

| Profile | VRAM reserve | When to use it |
| --- | ---: | --- |
| **Desktop · recommended default** | **4 GiB** | Keep your browser, editor and everyday apps open while the model runs. |
| Workstation | 6 GiB | Choose this when other GPU apps need more memory. Conversation ran about 9% slower than Desktop. |
| Performance | 1 GiB | **Dedicated inference systems only.** Fastest generation, with very little room for other GPU workloads. |

In **Settings**, choose a profile and select **Save**. If a server is running, let requests finish and select **Restart server**. The main window shows the active profile until restart.

Only `--vram-reserve-mib` changes. Basalt keeps fewer expert copies on the GPU when you request more headroom, so more work can fall to the CPU. The reserve is a target. Free memory varies with other apps, the driver and temporary allocations.

![Main console showing Desktop selected](docs/assets/ui-main-idle.png)

<details>
<summary>See the three profiles in Settings</summary>

![Settings with Desktop selected, Workstation and Performance alternatives](docs/assets/ui-settings.png)

These interface previews use sample paths and idle data.

</details>

## Setup

### Requirements

- Windows 10 or 11 x64, WebView2, Windows PowerShell, `curl.exe` and [uv](https://docs.astral.sh/uv/getting-started/installation/).
- One RTX 5090 with 32 GB VRAM, a current NVIDIA driver and [CUDA 13 cuBLAS libraries](https://github.com/jesdga95/basalt/blob/v0.11.0/docs/platforms.md) on PATH or beside `basalt.exe`.
- Aim for **64 GiB of free system RAM** before launch for placement comparable to the benchmark machine (95 GiB total). The 55.15 GiB pack uses both GPU and host memory. If the log shows file-backed experts, close memory-heavy programs and restart.
- Allow at least 65 GB free on disk for the 59.2 GB pack, runtime and setup files. Review the [Mistral 5 Ecosystem Open-Weight License](https://huggingface.co/mistralai/NemoChonk-Nano-95B-A7B-Preview/blob/main/LICENSE.md) before downloading.

### First launch

1. Install the Windows app or extract the portable ZIP. The builds are unsigned and Windows may display a SmartScreen prompt. The app, installer and ZIP exclude the engine and weights.
2. Open PowerShell in the app directory (by default `%LOCALAPPDATA%\NanoChonker Station` for the installer), extracted ZIP or repository. Install Basalt and its pinned Python environment.

   ```powershell
   powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\setup.ps1 -SkipModel
   ```

3. Open **NanoChonker Station**. If you already have the native pack, set its full path in **Settings** and save. You can also select an existing Basalt v0.11.0 `bin\basalt.exe` with its sibling environment in the engine root and skip step 2.
4. Make sure port 8080 is free. Select **Start server**. If the pack is missing, the station downloads it from [jesdga on Hugging Face](https://huggingface.co/jesdga/Mistral-5-Nano-Basalt) and verifies its size and SHA-256 before serving. **Stop** during transfer keeps a resumable `.part` file. Select **Start server** again to resume.
5. When the status reads **Serving**, click the address to copy the API base URL. Click the log strip for diagnostics.

To download and verify both the engine archive and model up front, omit `-SkipModel` in step 2. Setup installs under `%LOCALAPPDATA%\NanoChonkerStation`. Existing packs selected in the app get a size check at startup. Compare their hash with [the published checksums](THIRD_PARTY_NOTICES.md) using `Get-FileHash -Algorithm SHA256` before use. Settings and logs live in `%APPDATA%\io.github.nanochonker-station`.

### Connect a client

| Setting | Value |
| --- | --- |
| OpenAI base URL | `http://127.0.0.1:8080/v1` |
| Anthropic Messages endpoint | `http://127.0.0.1:8080/v1/messages` |
| Model ID for all profiles | `Mistral NemoChonk Nano 95B (Basalt v0.11)` |
| Basalt statistics | [http://127.0.0.1:8080/](http://127.0.0.1:8080/) |
| Context | 1,024 to **262,144** tokens including the reply, default 262,144 |
| Serving | GPU 0, one active request, later requests queued |
| Recipe | INT8 KV, growing KV pool, native MTP (`--spec 4`), automatic expert placement, 2,048 MiB RAM reserve, dynamic vision |

The default is loopback only. Optional LAN mode binds to all interfaces and requests approval for a Windows Firewall rule on TCP 8080. Enable a key before sharing on a trusted network. Use `Authorization: Bearer <key>` or `x-api-key`. The app stores the key in plain text in local settings and passes it on the engine command line. The HTTP endpoint is unencrypted.

## RTX 5090 benchmarks

These are the original Windows recipe measurements from December 28–29, 2026, before the standalone app was packaged. The test machine had one RTX 5090 (32,607 MiB, 575 W limit), 95.27 GiB system RAM, NVIDIA driver 621.47 and CUDA driver support for 13.5. The engine was Basalt v0.11.0 (`14a54d7236`) with the [pinned MXFP4 pack](THIRD_PARTY_NOTICES.md).

### Engine comparison at 131,072 tokens

| Measurement | Desktop | Workstation | Performance |
| --- | ---: | ---: | ---: |
| Lowest sampled free VRAM | **4,428 MiB** | 6,364 MiB | 1,203 MiB |
| Conversation, tokens/s | **271.0** | 247.1 | 296.5 |
| Prose, tokens/s | 269.4 | 246.7 | 299.6 |
| Structured output, tokens/s | 1,368 | 1,229 | 1,591 |
| Prompt read, 14,856 tokens, tokens/s | 14,096 | 12,774 | 13,920 |
| Prompt read, 59,331 tokens, tokens/s | 16,631 | 16,374 | 16,992 |
| Time to first token, 59,331 tokens | 3.90 s | 3.95 s | 3.75 s |
| Conversation GPU expert hit rate | 89.6% | 88.0% | 93.5% |

Each column averages two cold starts. Reserve order was 1, 4, 6, 6, 4, 1 GiB. Each process ran the Mistral 5 conversation, structured and prose fixtures, then both prefill depths, with seed 1, vision enabled, one slot and identical cache settings. All experts had RAM homes. NVIDIA SMI sampled whole-card free memory roughly once per second. The table reports the lowest sample per profile. Starting free VRAM varied by 615 MiB, so small rate differences may be noise. [All six runs](benchmarks/results.csv)

### HTTP checks at 131,072 tokens

One fresh server per profile passed arithmetic, JSON, tool calls, image identification and exact retrieval at 16,437, 65,589 and 130,101 prompt tokens. Each follow-up reused 130,144 tokens. [Per-request data](benchmarks/http.csv)

| Measurement | Desktop | Workstation | Performance |
| --- | ---: | ---: | ---: |
| Median idle free VRAM | 4,377 MiB | 6,408 MiB | 1,419 MiB |
| Lowest free VRAM during timed requests | 4,253 MiB | 6,286 MiB | 1,280 MiB |
| Coding, 1,024 generated tokens including reasoning | 4.12 s | 4.34 s | 3.86 s |
| Retrieval at 130,101 tokens | 8.69 s | 8.70 s | 8.74 s |
| Cached follow-up | 0.25 s | 0.31 s | 0.23 s |

The coding request measured elapsed time to the output cap. The program was never executed. A second CUDA process successfully allocated, filled and read back **2 GiB alongside Desktop** and **4 GiB alongside Workstation** while the server answered a short arithmetic question. This tested memory sharing. Rendering or other active compute also competes for GPU time.

### Separate 262,144-token validation

With the **Performance** reserve, the server retrieved the correct code from 261,173 input tokens in 17.25 s. Its follow-up reused 261,217 tokens and finished in 0.28 s. Peak whole-card memory use was 30,879 MiB. The three-profile comparison above used the smaller 131,072-token context.

### Repeat the engine benchmark

Stop the server first. With Python 3.10+ and the default install paths, run the following from the repository or portable ZIP. Give each run a new log directory. Use `--dry-run` to print the command or `--engine` and `--model` for custom paths.

```powershell
python tools\bench.py desktop --logs runs\desktop-1
python tools\bench.py workstation --logs runs\workstation-1
python tools\bench.py performance --logs runs\performance-1
```

## Build from source

Install Node.js with npm, stable Rust with the Windows MSVC toolchain, Visual Studio C++ Build Tools and WebView2. From the repo root run

```powershell
npm ci
cargo test --locked --manifest-path src-tauri\Cargo.toml
npm run build
```

The NSIS installer appears in `src-tauri\target\release\bundle\nsis`. For an optional service lifecycle test set `BASALT_BIN` and `BASALT_PACK` to the full paths, then append `-- --include-ignored` to the test command. This uses the real Basalt HTTP service with mock inference on loopback port 19449.

## Credits and license

- **Mistral AI**, jointly pretrained with **NVIDIA** through the Nemotron Coalition — [Mistral 5 Nano Preview / NemoChonk Nano 95B A7B](https://huggingface.co/mistralai/NemoChonk-Nano-95B-A7B-Preview). Attribution notice: 2026 - Mistral.
- **jesdga** — [MXFP4 Basalt pack](https://huggingface.co/jesdga/Mistral-5-Nano-Basalt), including tokenizer, vision encoder and MTP.
- **Jesús Gulfo (jesdga95) and contributors** — [Basalt](https://github.com/jesdga95/basalt) engine, API and benchmark fixtures.
- **Gustav RLo and station contributors** — Tech Moca and the [Glimmer](https://github.com/GustavBlack/glimmer-station) and [Inkling](https://github.com/GustavBlack/inkling-station) stations. Built with [Tauri](https://tauri.app/) and Rust. Inter, JetBrains Mono and Saira Condensed are bundled under the SIL Open Font License.

The station source is [MIT licensed](LICENSE). The model and pack follow the [Mistral 5 Ecosystem Open-Weight License](https://huggingface.co/mistralai/NemoChonk-Nano-95B-A7B-Preview/blob/main/LICENSE.md). See [third-party notices](THIRD_PARTY_NOTICES.md) for upstream terms and pinned hashes. This independent release is open to forks. See [contribution policy](CONTRIBUTING.md).
