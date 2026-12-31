#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod runtime;

use std::collections::VecDeque;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, State};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(not(test))]
const PORT: u16 = 8080;
#[cfg(test)]
const PORT: u16 = 19449;
const MIN_CONTEXT: u32 = 1024;
const MAX_CONTEXT: u32 = 262_144;
const MODEL_ID: &str = "Mistral NemoChonk Nano 95B (Basalt v0.11)";
const MAX_LOG_LINES: usize = 4000;

const OFFICIAL_PACK_NAME: &str = "Mistral-5-Nano-Preview-MXFP4.basalt";
const OFFICIAL_PACK_URL: &str =
    "https://huggingface.co/jesdga/Mistral-5-Nano-Basalt/resolve/3a5683425369909fd2b9cb48fb8793567c6e156b/Mistral-5-Nano-Preview-MXFP4.basalt";
const OFFICIAL_PACK_SHA256: &str =
    "a4112e8130f4ac34979a4e3b41ef93327786e5cb85a8ccc64d8a25a653fcc200";
const OFFICIAL_PACK_SIZE: u64 = 59_214_119_810;

const COMPAT_SPEC: runtime::CompatSpec = runtime::CompatSpec {
    docs_url: "https://github.com/GustavBlack/nanochonker-station#requirements",
    min_vram_mib: 30_000,
    min_ram_gib: 60,
    min_disk_gib: 65,
};

/// The elevated Windows Firewall helper, embedded at build time.
const LAN_PS1: &str = include_str!("../../tools/lan_repair.ps1");

#[cfg(windows)]
mod win {
    #[link(name = "kernel32")]
    extern "system" {
        pub fn FreeConsole() -> i32;
        pub fn AttachConsole(dw_process_id: u32) -> i32;
        pub fn GenerateConsoleCtrlEvent(dw_ctrl_event: u32, dw_process_group_id: u32) -> i32;
        pub fn SetConsoleCtrlHandler(
            handler: Option<extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
    }
}

// ---------------------------------------------------------------- paths

fn app_data_dir() -> PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join("io.github.nanochonker-station")
}

fn default_install_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| "C:\\NanoChonkerStation".into());
    PathBuf::from(base).join("NanoChonkerStation")
}

fn default_engine_bin() -> String {
    runtime::default_engine_bin(&default_install_dir())
}

fn default_model_path() -> String {
    default_install_dir()
        .join("weights")
        .join(OFFICIAL_PACK_NAME)
        .to_string_lossy()
        .into_owned()
}

fn settings_path() -> PathBuf {
    app_data_dir().join("settings.json")
}

fn server_log_path() -> PathBuf {
    app_data_dir().join("server.log")
}

fn lan_script_path() -> PathBuf {
    app_data_dir().join("lan_repair.ps1")
}

fn lan_result_path() -> PathBuf {
    app_data_dir().join("lan_repair.result")
}

/// Derives the bundled Basalt `.venv\Scripts\python.exe` path from `<root>\bin\basalt.exe`.
#[cfg(test)]
fn sibling_venv_python(engine_bin: &str) -> Option<PathBuf> {
    runtime::expected_venv_python(engine_bin)
}

// ---------------------------------------------------------------- settings

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
enum Profile {
    Workstation,
    Performance,
    #[default]
    #[serde(other)]
    Desktop,
}

impl Profile {
    fn reserve_mib(self) -> u32 {
        match self {
            Self::Desktop => 4096,
            Self::Workstation => 6144,
            Self::Performance => 1024,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    context_length: u32,
    profile: Profile,
    lan_exposure: bool,
    api_key_enabled: bool,
    api_key: String,
    engine_bin: String,
    model_path: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            context_length: MAX_CONTEXT,
            profile: Profile::default(),
            lan_exposure: false,
            api_key_enabled: false,
            api_key: String::new(),
            engine_bin: default_engine_bin(),
            model_path: default_model_path(),
        }
    }
}

fn is_valid_api_key(key: &str) -> bool {
    let bytes = key.as_bytes();
    (8..=256).contains(&bytes.len())
        && !key.starts_with('-')
        && bytes.iter().all(|&b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'-' | b'_' | b'.' | b'~' | b'+' | b'/' | b'=' | b':' | b'@'
                )
        })
}

fn validate_api_key(enabled: bool, key: &str) -> Result<(), String> {
    if enabled && !is_valid_api_key(key) {
        return Err(
            "API key must be 8–256 characters: letters, digits, or . _ ~ + / = : @ - (not starting with -).".into(),
        );
    }
    Ok(())
}

fn sanitize_settings(mut s: Settings) -> Settings {
    s.context_length = s.context_length.clamp(MIN_CONTEXT, MAX_CONTEXT);
    s.api_key = s.api_key.trim().to_string();
    if !s.api_key.is_empty() && !is_valid_api_key(&s.api_key) {
        s.api_key.clear();
    }
    if s.api_key_enabled && s.api_key.is_empty() {
        s.api_key_enabled = false;
    }
    s.engine_bin = runtime::resolve_engine_bin(&s.engine_bin, &default_install_dir());
    s.model_path = s.model_path.trim().to_string();
    if s.model_path.is_empty() {
        s.model_path = default_model_path();
    }
    s
}

fn load_settings() -> Settings {
    let raw = std::fs::read_to_string(settings_path())
        .ok()
        .and_then(|t| serde_json::from_str::<Settings>(&t).ok())
        .unwrap_or_default();
    sanitize_settings(raw)
}

fn save_settings(s: &Settings) -> Result<(), String> {
    let dir = app_data_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let tmp = dir.join("settings.json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(s).unwrap()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, settings_path()).map_err(|e| e.to_string())
}

/// Builds the exact `basalt.exe serve ...` argument vector for NemoChonk Nano on RTX 5090.
fn build_serve_args(s: &Settings) -> Vec<String> {
    let host = if s.lan_exposure {
        "0.0.0.0"
    } else {
        "127.0.0.1"
    };
    let ctx = s.context_length.clamp(MIN_CONTEXT, MAX_CONTEXT);
    let mut args = vec![
        "serve".into(),
        "--model".into(),
        s.model_path.clone(),
        "--alias".into(),
        MODEL_ID.into(),
        "--gpu".into(),
        "0".into(),
        "--host".into(),
        host.into(),
        "--port".into(),
        PORT.to_string(),
        "--max-context".into(),
        ctx.to_string(),
        "--max-running".into(),
        "1".into(),
        "--kv".into(),
        "int8".into(),
        "--kv-pool".into(),
        "on".into(),
        "--spec".into(),
        "4".into(),
        "--expert-cache".into(),
        "auto".into(),
        "--vram-reserve-mib".into(),
        s.profile.reserve_mib().to_string(),
        "--ram-reserve-mib".into(),
        "2048".into(),
        "--vision".into(),
        "dynamic".into(),
    ];
    if s.api_key_enabled && !s.api_key.is_empty() {
        args.push("--api-key".into());
        args.push(s.api_key.clone());
    }
    args
}

/// Builds resumable `curl.exe` arguments for fast weight downloads.
fn build_curl_download_args(url: &str, dest: &str) -> Vec<String> {
    vec![
        "-fL".into(),
        "-C".into(),
        "-".into(),
        "--retry".into(),
        "3".into(),
        "--retry-delay".into(),
        "2".into(),
        "--connect-timeout".into(),
        "15".into(),
        "-sS".into(),
        "-o".into(),
        dest.into(),
        url.into(),
    ]
}

fn verify_sha256(path: &str, expected_hex: &str) -> Result<String, String> {
    let escaped = path.replace('\'', "''");
    let script = format!(
        "(Get-FileHash -Algorithm SHA256 -LiteralPath '{}').Hash.ToLowerInvariant()",
        escaped
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("could not run SHA-256 check: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "SHA-256 check failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let actual = String::from_utf8_lossy(&out.stdout)
        .trim()
        .to_ascii_lowercase();
    if actual != expected_hex.to_ascii_lowercase() {
        return Err(format!(
            "SHA-256 mismatch for {path}: expected {expected_hex}, got {actual}"
        ));
    }
    Ok(actual)
}

fn download_weights_blocking(st: &Arc<AppState>, model_path: &str) -> Result<(), String> {
    let destination = model_path;
    if Path::new(destination).file_name().and_then(|f| f.to_str()) != Some(OFFICIAL_PACK_NAME) {
        return Err(format!(
            "Select the existing model or use {OFFICIAL_PACK_NAME} as the download filename."
        ));
    }
    // Never serve an unfinished or failed download, even if the size matches.
    let partial = format!("{destination}.part");
    let model_path = partial.as_str();
    if let Some(parent) = Path::new(model_path).parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            format!(
                "could not create weights directory {}: {e}",
                parent.display()
            )
        })?;
    }
    st.set_phase("downloading");
    push_log(
        st,
        format!("Downloading {OFFICIAL_PACK_NAME} (55.15 GiB) via curl to {model_path}..."),
    );

    if std::fs::metadata(model_path).map(|m| m.len()).unwrap_or(0) != OFFICIAL_PACK_SIZE {
        transfer_pack(st, model_path)?;
    }
    let len = std::fs::metadata(model_path).map(|m| m.len()).unwrap_or(0);
    if len != OFFICIAL_PACK_SIZE {
        return Err(format!(
            "Downloaded {len} bytes, expected {OFFICIAL_PACK_SIZE}. Click Start to resume."
        ));
    }
    push_log(st, "Download complete. Verifying SHA-256 checksum...");
    verify_sha256(model_path, OFFICIAL_PACK_SHA256)
        .map_err(|e| format!("{e}. Remove the invalid .part file to retry."))?;
    if Path::new(destination).exists() {
        return Err("Destination already exists.".into());
    }
    std::fs::rename(model_path, destination).map_err(|e| e.to_string())?;
    push_log(st, "Weights verified (SHA-256 OK). Ready to serve.");
    Ok(())
}

fn transfer_pack(st: &AppState, model_path: &str) -> Result<(), String> {
    let args = build_curl_download_args(OFFICIAL_PACK_URL, model_path);
    let mut cmd = Command::new("curl.exe");
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut download = st.download_child.lock().unwrap();
    if st.cancelled() {
        return Err("Cancelled.".into());
    }
    let child = cmd
        .spawn()
        .map_err(|e| format!("could not launch curl.exe: {e}"))?;
    *download = Some(child);
    drop(download);

    let mut last_bytes = std::fs::metadata(model_path).map(|m| m.len()).unwrap_or(0);
    let mut last_tick = Instant::now();
    let mut last_log = Instant::now() - Duration::from_secs(10);

    loop {
        thread::sleep(Duration::from_millis(750));
        let status_opt = {
            let mut g = st.download_child.lock().unwrap();
            match g.as_mut() {
                Some(c) => match c.try_wait() {
                    Ok(Some(status)) => {
                        let finished = g.take();
                        let mut err_text = String::new();
                        if let Some(mut c_done) = finished {
                            if let Some(mut se) = c_done.stderr.take() {
                                let _ = se.read_to_string(&mut err_text);
                            }
                        }
                        Some((status, err_text))
                    }
                    Ok(None) => None,
                    Err(e) => return Err(format!("download wait error: {e}")),
                },
                None => {
                    return Err("Download cancelled.".into());
                }
            }
        };

        if let Some((status, err_text)) = status_opt {
            if !status.success() {
                let detail = err_text.trim();
                return Err(if detail.is_empty() {
                    format!("curl.exe exited with {status} (re-run or click Start to resume).")
                } else {
                    format!("curl.exe failed ({status}): {detail}")
                });
            }
            break;
        }

        let now = Instant::now();
        let cur_bytes = std::fs::metadata(model_path).map(|m| m.len()).unwrap_or(0);
        if now.duration_since(last_log) >= Duration::from_secs(3) {
            let dt = now.duration_since(last_tick).as_secs_f64().max(0.1);
            let mb_s = (cur_bytes.saturating_sub(last_bytes) as f64) / (1024.0 * 1024.0) / dt;
            let gib = cur_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
            let total_gib = OFFICIAL_PACK_SIZE as f64 / (1024.0 * 1024.0 * 1024.0);
            let pct = (cur_bytes as f64 / OFFICIAL_PACK_SIZE as f64 * 100.0).min(100.0);
            push_log(
                st,
                format!("Downloading weights: {gib:.2} / {total_gib:.2} GiB ({pct:.1}% · {mb_s:.1} MB/s)"),
            );
            last_bytes = cur_bytes;
            last_tick = now;
            last_log = now;
        }
    }

    Ok(())
}

fn check_engine(engine_bin: &str) -> Result<(), String> {
    if !Path::new(engine_bin).is_file() {
        return Err(format!(
            "Bundled Basalt engine not found at {engine_bin}. Reinstall NanoChonker Station or select basalt.exe in Settings."
        ));
    }
    if runtime::sibling_python(engine_bin).is_none() {
        let fallback = runtime::expected_venv_python(engine_bin)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "engine Python runtime".into());
        return Err(format!(
            "Basalt Python runtime missing beside {engine_bin} (expected bundled python\\python.exe or {fallback})"
        ));
    }
    Ok(())
}

fn nanochonker_preflight(engine_bin: &str, model_path: &str) -> Result<String, String> {
    check_engine(engine_bin)?;
    let meta = std::fs::metadata(model_path)
        .map_err(|_| "Engine ready · click Start server to download the 59.2 GB model pack.")?;
    if !meta.is_file() || meta.len() != OFFICIAL_PACK_SIZE {
        return Err(format!(
            "Expected a {OFFICIAL_PACK_SIZE}-byte MXFP4 pack at {model_path}."
        ));
    }
    let cublas_note = if runtime::find_cublas_dir(engine_bin, &default_install_dir()).is_some() {
        "engine, cuBLAS 13, and MXFP4 pack ready"
    } else {
        "engine & pack ready (cuBLAS 13 auto-downloads on Start)"
    };
    Ok(format!("Ready · {cublas_note}"))
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ---------------------------------------------------------------- log

#[derive(Clone, Serialize)]
struct LogLine {
    seq: u64,
    text: String,
}

struct LogBuf {
    lines: VecDeque<LogLine>,
    seq: u64,
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if let Some('[') = chars.peek() {
                chars.next();
                while let Some(&n) = chars.peek() {
                    chars.next();
                    if n.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        if c == '\u{8}' || c == '\u{7}' {
            continue;
        }
        out.push(c);
    }
    out
}

fn push_log(st: &AppState, text: impl Into<String>) {
    let text: String = text.into();
    let clean = strip_ansi(&text).trim().to_string();
    if clean.is_empty() {
        return;
    }
    let mut log = st.log.lock().unwrap();
    log.seq += 1;
    let seq = log.seq;
    log.lines.push_back(LogLine { seq, text: clean });
    while log.lines.len() > MAX_LOG_LINES {
        log.lines.pop_front();
    }
}

fn last_error_line(st: &AppState) -> String {
    let log = st.log.lock().unwrap();
    log.lines
        .iter()
        .rev()
        .take(60)
        .find(|l| {
            let t = l.text.to_ascii_lowercase();
            t.contains("error") || t.contains("traceback") || t.contains("exception")
        })
        .map(|l| format!(" - {}", l.text))
        .unwrap_or_default()
}

// ---------------------------------------------------------------- state

struct AppState {
    phase: Mutex<String>,
    last_error: Mutex<Option<String>>,
    log: Mutex<LogBuf>,
    child: Mutex<Option<Child>>,
    download_child: Mutex<Option<Child>>,
    started_at: Mutex<Option<Instant>>,
    health: Mutex<bool>,
    settings: Mutex<Settings>,
    running: Mutex<Option<Settings>>,
    teardown_lock: Mutex<()>,
    client: reqwest::blocking::Client,
    log_offset: Mutex<u64>,
    cancel: std::sync::atomic::AtomicBool,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
    engine_max_context: Mutex<Option<u32>>,
    model_id: Mutex<String>,
    lan_ip_cache: Mutex<String>,
    firewall_ok: Mutex<bool>,
    lan_reachable: Mutex<bool>,
    lan_issue: Mutex<Option<String>>,
    compat: Mutex<runtime::CompatReport>,
}

impl AppState {
    fn new() -> Self {
        let initial_settings = load_settings();
        Self {
            phase: Mutex::new("idle".into()),
            last_error: Mutex::new(None),
            log: Mutex::new(LogBuf {
                lines: VecDeque::new(),
                seq: 0,
            }),
            child: Mutex::new(None),
            download_child: Mutex::new(None),
            started_at: Mutex::new(None),
            health: Mutex::new(false),
            settings: Mutex::new(initial_settings),
            running: Mutex::new(None),
            teardown_lock: Mutex::new(()),
            client: reqwest::blocking::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_millis(1500))
                .build()
                .expect("http client"),
            log_offset: Mutex::new(0),
            cancel: Default::default(),
            worker: Mutex::new(None),
            engine_max_context: Mutex::new(None),
            model_id: Mutex::new(MODEL_ID.into()),
            lan_ip_cache: Mutex::new(lan_ip()),
            firewall_ok: Mutex::new(firewall_rule_ok()),
            lan_reachable: Mutex::new(false),
            lan_issue: Mutex::new(None),
            compat: Mutex::new(runtime::CompatReport {
                ok: true,
                summary: None,
                reasons: Vec::new(),
                docs_url: COMPAT_SPEC.docs_url.to_string(),
            }),
        }
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn phase(&self) -> String {
        self.phase.lock().unwrap().clone()
    }

    fn set_phase(&self, p: &str) {
        *self.phase.lock().unwrap() = p.to_string();
    }

    fn is_health(&self) -> bool {
        *self.health.lock().unwrap()
    }
}

// ---------------------------------------------------------------- http

fn settings_api_key(s: &Settings) -> Option<String> {
    if s.api_key_enabled && !s.api_key.is_empty() {
        Some(s.api_key.clone())
    } else {
        None
    }
}

fn active_api_key(st: &AppState) -> Option<String> {
    let s = match st.running.lock().unwrap().clone() {
        Some(r) => r,
        None => st.settings.lock().unwrap().clone(),
    };
    settings_api_key(&s)
}

fn bearer_value(key: Option<&str>) -> Option<String> {
    key.filter(|k| !k.is_empty()).map(|k| format!("Bearer {k}"))
}

fn authed_get(
    st: &AppState,
    url: String,
    key: Option<&str>,
    timeout: Duration,
) -> reqwest::blocking::RequestBuilder {
    let rb = st.client.get(url).timeout(timeout);
    match bearer_value(key) {
        Some(v) => rb.header("Authorization", v),
        None => rb,
    }
}

fn http_json(st: &AppState, path: &str) -> Option<Value> {
    st.running.lock().unwrap().as_ref()?;
    let key = active_api_key(st);
    authed_get(
        st,
        format!("http://127.0.0.1:{PORT}{path}"),
        key.as_deref(),
        Duration::from_millis(2500),
    )
    .send()
    .ok()
    .filter(|r| r.status().is_success())
    .and_then(|r| r.json::<Value>().ok())
}

fn health_json(st: &AppState) -> Option<Value> {
    http_json(st, "/health")
}

fn metrics_json(st: &AppState) -> Option<Value> {
    http_json(st, "/metrics")
}

fn models_ok(st: &AppState) -> bool {
    let key = active_api_key(st);
    authed_get(
        st,
        format!("http://127.0.0.1:{PORT}/v1/models"),
        key.as_deref(),
        Duration::from_millis(2500),
    )
    .send()
    .map(|r| r.status().is_success())
    .unwrap_or(false)
}

fn check_port() -> Result<(), String> {
    check_local_port(PORT)
}

fn check_local_port(port: u16) -> Result<(), String> {
    std::net::TcpListener::bind(("127.0.0.1", port))
        .map(|_| ())
        .map_err(|_| {
            format!("Port {port} is busy. Stop the other server before starting NanoChonker.")
        })
}

fn num(v: &Value, path: &[&str]) -> Option<f64> {
    let mut cur = v;
    for k in path {
        cur = cur.get(*k)?;
    }
    cur.as_f64()
}

fn u32_of(v: &Value, path: &[&str]) -> Option<u32> {
    num(v, path).map(|n| n as u32)
}

fn u64_of(v: &Value, path: &[&str]) -> Option<u64> {
    num(v, path).map(|n| n as u64)
}

fn str_of(v: &Value, path: &[&str]) -> Option<String> {
    let mut cur = v;
    for k in path {
        cur = cur.get(*k)?;
    }
    cur.as_str().map(|s| s.to_string())
}

// ---------------------------------------------------------------- lan

fn lan_ip() -> String {
    for target in [
        "8.8.8.8:80",
        "1.1.1.1:80",
        "10.255.255.255:80",
        "192.168.0.1:80",
    ] {
        if let Some(ip) = std::net::UdpSocket::bind("0.0.0.0:0")
            .ok()
            .and_then(|s| {
                s.connect(target).ok()?;
                s.local_addr().ok()
            })
            .map(|a| a.ip().to_string())
            .filter(|ip| !ip.is_empty() && ip != "0.0.0.0" && !ip.starts_with("127."))
        {
            return ip;
        }
    }
    String::new()
}

fn firewall_rule_ok() -> bool {
    let rule = format!("name=NanoChonker Station {PORT}");
    let out = Command::new("netsh")
        .args(["advfirewall", "firewall", "show", "rule", rule.as_str()])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let Ok(out) = out else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
    let has_enabled = text
        .lines()
        .any(|l| l.starts_with("enabled:") && l.contains("yes"));
    let has_in = text
        .lines()
        .any(|l| l.starts_with("direction:") && l.contains("in"));
    let has_allow = text
        .lines()
        .any(|l| l.starts_with("action:") && l.contains("allow"));
    let has_port = text
        .lines()
        .any(|l| l.starts_with("localport:") && l.contains(&PORT.to_string()));
    has_enabled && has_in && has_allow && has_port
}

fn lan_set_inner(st: &AppState, enabled: bool) -> Result<String, String> {
    let dir = app_data_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(lan_script_path(), LAN_PS1).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(lan_result_path());
    let action = if enabled { "Add" } else { "Remove" };
    let inner = format!(
        "Start-Process powershell -WindowStyle Hidden -Verb RunAs -Wait -ArgumentList '-NoProfile -ExecutionPolicy Bypass -File \"{}\" -Port {} -Action {}'",
        lan_script_path().display(),
        PORT,
        action
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", inner.as_str()])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            "The elevated firewall change did not run (UAC prompt may have been declined).".into()
        } else {
            err
        });
    }
    thread::sleep(Duration::from_millis(500));
    let result = std::fs::read_to_string(lan_result_path())
        .unwrap_or_default()
        .trim()
        .to_string();
    if result != "ok" {
        return Err(if result.is_empty() {
            "The elevated firewall change ran but wrote no result.".into()
        } else {
            format!("The firewall change failed: {result}")
        });
    }
    let ok = firewall_rule_ok();
    *st.firewall_ok.lock().unwrap() = ok;
    *st.lan_ip_cache.lock().unwrap() = lan_ip();
    if enabled && !ok {
        return Err("The firewall rule was not found after the change.".into());
    }
    if !enabled && ok {
        return Err("The firewall rule is still present after removal.".into());
    }
    if enabled {
        Ok(format!(
            "LAN rule added: TCP {PORT} inbound allowed. Applies on the next start."
        ))
    } else {
        Ok("LAN rule removed. If serving on 0.0.0.0, restart to return to loopback.".into())
    }
}

// ---------------------------------------------------------------- processes

fn send_console_ctrl_c(pid: u32) -> bool {
    const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
    const CTRL_C_EVENT: u32 = 0;
    unsafe {
        win::FreeConsole();
        let attached = win::AttachConsole(pid) != 0;
        win::SetConsoleCtrlHandler(None, 1);
        let fired = if attached {
            win::GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0) != 0
        } else {
            false
        };
        if fired {
            thread::sleep(Duration::from_millis(600));
        }
        win::FreeConsole();
        win::AttachConsole(ATTACH_PARENT_PROCESS);
        win::SetConsoleCtrlHandler(None, 0);
        fired
    }
}

fn unload_model(st: &AppState) -> bool {
    let Some(h) = health_json(st) else {
        return false;
    };
    if h["model"] != MODEL_ID {
        return false;
    }
    let loaded = h.get("loaded").and_then(|v| v.as_bool()).unwrap_or(false);
    if !loaded {
        return true;
    }
    push_log(st, "Unloading NemoChonk Nano...");
    let key = active_api_key(st);
    let mut req = st
        .client
        .post(format!("http://127.0.0.1:{PORT}/unload"))
        .header("Content-Type", "application/json")
        .body("{}")
        .timeout(Duration::from_secs(60));
    if let Some(v) = bearer_value(key.as_deref()) {
        req = req.header("Authorization", v);
    }
    match req.send() {
        Ok(r) if r.status().is_success() => {
            push_log(st, "Model unloaded.");
            true
        }
        Ok(r) => {
            push_log(st, format!("Unload returned HTTP {}.", r.status()));
            false
        }
        Err(e) => {
            push_log(st, format!("Unload did not answer: {e}"));
            false
        }
    }
}

// Never enumerate or stop unrelated Basalt installations. Our native launcher
// owns a dedicated hidden console shared with its Python service.
fn stop_child(st: &AppState) {
    let Some(mut child) = st.child.lock().unwrap().take() else {
        return;
    };
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    unload_model(st);
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    let pid = child.id();
    if send_console_ctrl_c(pid) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if matches!(child.try_wait(), Ok(Some(_))) {
                push_log(st, "Server stopped gracefully.");
                return;
            }
            thread::sleep(Duration::from_millis(250));
        }
    }
    if matches!(child.try_wait(), Ok(None)) {
        push_log(st, "Stopping the remaining NanoChonker process tree.");
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn teardown(st: &Arc<AppState>) {
    let _guard = st.teardown_lock.lock().unwrap();
    st.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    st.set_phase("stopping");
    if let Some(mut dl) = st.download_child.lock().unwrap().take() {
        push_log(
            st,
            "Cancelling weight download (partial file kept for resume)...",
        );
        let _ = dl.kill();
        let _ = dl.wait();
    }
    if let Some(worker) = st.worker.lock().unwrap().take() {
        let _ = worker.join();
    }
    stop_child(st);
    *st.health.lock().unwrap() = false;
    *st.started_at.lock().unwrap() = None;
    *st.running.lock().unwrap() = None;
    *st.engine_max_context.lock().unwrap() = None;
    st.set_phase("idle");
}

// ---------------------------------------------------------------- start

fn start_inner(st: &Arc<AppState>) -> Result<(), String> {
    let s = st.settings.lock().unwrap().clone();
    check_port()?;
    check_engine(&s.engine_bin)?;
    let install_dir = default_install_dir();
    let cublas_dir = if let Some(dir) = runtime::find_cublas_dir(&s.engine_bin, &install_dir) {
        dir
    } else {
        st.set_phase("downloading");
        let dir = runtime::ensure_cublas(
            &install_dir,
            &s.engine_bin,
            &st.download_child,
            &st.cancel,
            verify_sha256,
            |msg| push_log(st, msg),
        )?;
        st.set_phase("checking");
        dir
    };
    if st.cancelled() {
        return Err("Cancelled.".into());
    }
    if !Path::new(&s.model_path).exists() {
        download_weights_blocking(st, &s.model_path)?;
        st.set_phase("checking");
    }
    if st.cancelled() {
        return Err("Cancelled.".into());
    }
    nanochonker_preflight(&s.engine_bin, &s.model_path)?;
    check_port()?;
    if s.lan_exposure && !firewall_rule_ok() {
        push_log(
            st,
            "LAN is on without a firewall rule; the server will bind 0.0.0.0 and may not be reachable until added.",
        );
    }
    let dir = app_data_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    let log_file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(server_log_path())
        .map_err(|e| format!("could not open server.log: {e}"))?;
    let log_err = log_file
        .try_clone()
        .map_err(|e| format!("could not clone server.log handle: {e}"))?;

    let mut args = build_serve_args(&s);
    if let Some(py) = runtime::sibling_python(&s.engine_bin) {
        args.splice(1..1, ["--python".into(), py.to_string_lossy().into_owned()]);
    }
    let mut cmd = Command::new(&s.engine_bin);
    cmd.args(&args);
    cmd.env("PATH", runtime::prepend_path_env(&cublas_dir));
    // Exercise the actual service in tests without allocating model memory.
    #[cfg(test)]
    cmd.arg("--mock-engine");
    cmd.stdin(Stdio::null())
        .stdout(Stdio::from(log_file))
        .stderr(Stdio::from(log_err));
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let child = cmd
        .spawn()
        .map_err(|e| format!("could not start basalt.exe: {e}"))?;
    *st.child.lock().unwrap() = Some(child);
    *st.running.lock().unwrap() = Some(s.clone());
    st.set_phase("starting");
    if s.api_key_enabled {
        push_log(
            st,
            format!("API key is ON: /v1 requires Authorization: Bearer <key> (port {PORT})."),
        );
    }
    push_log(
        st,
        format!(
            "Starting {:?} · {} MiB VRAM reserve · {} context · INT8 KV · MTP 4 · dynamic vision",
            s.profile,
            s.profile.reserve_mib(),
            s.context_length
        ),
    );

    let deadline = Instant::now() + Duration::from_secs(240);
    let mut warming_logged = false;
    loop {
        if st.cancelled() {
            return Err("Cancelled.".into());
        }
        if Instant::now() > deadline {
            return Err("The server did not answer /health within 4 minutes.".into());
        }
        if let Some(h) = health_json(st) {
            let loaded = h.get("loaded").and_then(|v| v.as_bool()).unwrap_or(false);
            let loading = h.get("loading").and_then(|v| v.as_bool()).unwrap_or(false);
            if loaded && h["model"] == MODEL_ID {
                *st.health.lock().unwrap() = true;
                *st.started_at.lock().unwrap() = Some(Instant::now());
                st.set_phase("running");
                push_log(st, format!("Serving at http://127.0.0.1:{PORT}/v1"));
                if s.lan_exposure {
                    let ip = lan_ip();
                    if !ip.is_empty() {
                        push_log(st, format!("LAN: http://{ip}:{PORT}/v1"));
                    }
                }
                return Ok(());
            }
            if loading {
                st.set_phase("warming");
                if !warming_logged {
                    push_log(st, "Loading NemoChonk Nano into VRAM...");
                    warming_logged = true;
                }
                if let Some(pct) = h.get("percent").and_then(|v| v.as_u64()) {
                    push_log(st, format!("Loading: {pct}%"));
                }
            }
        }
        let exited = {
            let mut g = st.child.lock().unwrap();
            match g.as_mut() {
                Some(c) => match c.try_wait() {
                    Ok(Some(status)) => {
                        g.take();
                        Some(status.to_string())
                    }
                    _ => None,
                },
                None => None,
            }
        };
        if let Some(status) = exited {
            return Err(format!(
                "The server exited during load ({status}){}",
                last_error_line(st)
            ));
        }
        thread::sleep(Duration::from_secs(1));
    }
}

// ---------------------------------------------------------------- commands

#[derive(Serialize)]
struct Preflight {
    port: u16,
    port_free: bool,
    server_running: bool,
    engine_bin: String,
    engine_bin_exists: bool,
    model_path: String,
    model_exists: bool,
    ready: bool,
    status_text: String,
    log_file: String,
    lan_ip: String,
    firewall_ok: bool,
    lan_exposure: bool,
    engine_max_context: Option<u32>,
    model_id: String,
    compat: runtime::CompatReport,
}

#[tauri::command]
async fn preflight(
    state: State<'_, Arc<AppState>>,
    engine_bin: Option<String>,
    model_path: Option<String>,
) -> Result<Preflight, String> {
    let st = state.inner().clone();
    let s = st.settings.lock().unwrap().clone();
    let bin = engine_bin.filter(|v| !v.is_empty()).unwrap_or(s.engine_bin);
    let model = model_path.filter(|v| !v.is_empty()).unwrap_or(s.model_path);
    let probe = st.clone();
    let health = tauri::async_runtime::spawn_blocking(move || health_json(&probe))
        .await
        .map_err(|e| e.to_string())?;
    let server_running = health.is_some();
    let engine_max_context = health
        .as_ref()
        .and_then(|h| h.get("max_context"))
        .and_then(|v| v.as_u64())
        .map(|v| v as u32);
    let model_id = health
        .as_ref()
        .and_then(|h| h.get("model"))
        .and_then(|v| v.as_str())
        .unwrap_or(MODEL_ID)
        .to_string();
    let (ready, status_text) = match nanochonker_preflight(&bin, &model) {
        Ok(msg) => (true, msg),
        Err(err) => (false, err),
    };
    let lan_ip = st.lan_ip_cache.lock().unwrap().clone();
    let firewall_ok = *st.firewall_ok.lock().unwrap();
    let compat = st.compat.lock().unwrap().clone();
    Ok(Preflight {
        port: PORT,
        port_free: !server_running && check_port().is_ok(),
        server_running,
        engine_bin_exists: Path::new(&bin).is_file(),
        engine_bin: bin,
        model_exists: Path::new(&model).is_file(),
        model_path: model,
        ready,
        status_text,
        log_file: server_log_path().to_string_lossy().into_owned(),
        lan_ip,
        firewall_ok,
        lan_exposure: s.lan_exposure,
        engine_max_context,
        model_id,
        compat,
    })
}

#[tauri::command]
async fn settings_get(state: State<'_, Arc<AppState>>) -> Result<Settings, String> {
    Ok(state.inner().settings.lock().unwrap().clone())
}

#[tauri::command]
async fn settings_set(
    state: State<'_, Arc<AppState>>,
    context_length: u32,
    profile: Profile,
    lan_exposure: bool,
    api_key_enabled: Option<bool>,
    api_key: Option<String>,
    engine_bin: Option<String>,
    model_path: Option<String>,
) -> Result<Settings, String> {
    let st = state.inner().clone();
    let mut s = st.settings.lock().unwrap().clone();
    s.context_length = context_length;
    s.profile = profile;
    s.lan_exposure = lan_exposure;
    if let Some(v) = api_key_enabled {
        s.api_key_enabled = v;
    }
    if let Some(k) = api_key {
        s.api_key = k.trim().to_string();
    }
    if let Some(b) = engine_bin {
        s.engine_bin = b.trim().to_string();
    }
    if let Some(m) = model_path {
        s.model_path = m.trim().to_string();
    }
    validate_api_key(s.api_key_enabled, &s.api_key)?;
    let s = sanitize_settings(s);
    save_settings(&s)?;
    *st.settings.lock().unwrap() = s.clone();
    Ok(s)
}

#[tauri::command]
async fn start_server(state: State<'_, Arc<AppState>>) -> Result<String, String> {
    begin_start(state.inner().clone())
}

fn begin_start(st: Arc<AppState>) -> Result<String, String> {
    let _guard = st.teardown_lock.lock().unwrap();
    {
        let mut p = st.phase.lock().unwrap();
        if !matches!(p.as_str(), "idle" | "error") {
            return Err(format!("Cannot start while the station is {p}."));
        }
        *p = "checking".to_string();
    }
    st.cancel.store(false, std::sync::atomic::Ordering::SeqCst);
    *st.last_error.lock().unwrap() = None;
    {
        let mut log = st.log.lock().unwrap();
        log.lines.clear();
    }
    if let Ok(meta) = std::fs::metadata(server_log_path()) {
        *st.log_offset.lock().unwrap() = meta.len();
    }
    let state = st.clone();
    *st.worker.lock().unwrap() = Some(thread::spawn(move || {
        if let Err(e) = start_inner(&state) {
            if state.cancelled() {
                return;
            }
            stop_child(&state);
            *state.running.lock().unwrap() = None;
            *state.last_error.lock().unwrap() = Some(e.clone());
            push_log(&state, format!("ERROR: {e}"));
            state.set_phase("error");
        }
    }));
    Ok("started".into())
}

#[tauri::command]
async fn stop_server(state: State<'_, Arc<AppState>>) -> Result<String, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        teardown(&st);
        "stopped".to_string()
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn restart_server(state: State<'_, Arc<AppState>>) -> Result<String, String> {
    let st = state.inner().clone();
    let s = st.settings.lock().unwrap().clone();
    nanochonker_preflight(&s.engine_bin, &s.model_path)?;
    if st.phase() != "running" {
        return Err("No running server to restart.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        teardown(&st);
        begin_start(st)
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok("restarting".into())
}

#[tauri::command]
async fn lan_set(state: State<'_, Arc<AppState>>, enabled: bool) -> Result<String, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || lan_set_inner(&st, enabled))
        .await
        .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
struct Snapshot {
    phase: String,
    health: bool,
    endpoint: String,
    lan_ip: String,
    lan_reachable: bool,
    lan_issue: Option<String>,
    firewall_ok: bool,
    lan_exposure: bool,
    port: u16,
    started_secs: u64,
    last_error: Option<String>,
    logs: Vec<LogLine>,
    log_seq: u64,
    settings: Settings,
    running_active: bool,
    running_profile: Option<Profile>,
    running_context_length: u32,
    running_lan_exposure: bool,
    running_api_key_enabled: bool,
    running_api_key: String,
    running_engine_bin: String,
    running_model_path: String,
    engine_max_context: Option<u32>,
    model_id: String,
    compat: runtime::CompatReport,
}

#[tauri::command]
async fn state(state: State<'_, Arc<AppState>>, after_seq: u64) -> Result<Snapshot, String> {
    let st = state.inner().clone();
    let s = st.settings.lock().unwrap().clone();
    let (logs, log_seq) = {
        let log = st.log.lock().unwrap();
        (
            log.lines
                .iter()
                .filter(|l| l.seq > after_seq)
                .cloned()
                .collect::<Vec<_>>(),
            log.seq,
        )
    };
    let started_secs = st
        .started_at
        .lock()
        .unwrap()
        .map(|t| t.elapsed().as_secs())
        .unwrap_or(0);
    let running = st.running.lock().unwrap().clone();
    let snap = Snapshot {
        phase: st.phase(),
        health: st.is_health(),
        endpoint: format!("http://127.0.0.1:{PORT}/v1"),
        lan_ip: st.lan_ip_cache.lock().unwrap().clone(),
        lan_reachable: *st.lan_reachable.lock().unwrap(),
        lan_issue: st.lan_issue.lock().unwrap().clone(),
        firewall_ok: *st.firewall_ok.lock().unwrap(),
        lan_exposure: s.lan_exposure,
        port: PORT,
        started_secs,
        last_error: st.last_error.lock().unwrap().clone(),
        logs,
        log_seq,
        settings: s,
        running_active: running.is_some(),
        running_profile: running.as_ref().map(|r| r.profile),
        running_context_length: running.as_ref().map(|r| r.context_length).unwrap_or(0),
        running_lan_exposure: running.as_ref().map(|r| r.lan_exposure).unwrap_or(false),
        running_api_key_enabled: running.as_ref().map(|r| r.api_key_enabled).unwrap_or(false),
        running_api_key: running
            .as_ref()
            .map(|r| {
                if r.api_key_enabled {
                    r.api_key.clone()
                } else {
                    String::new()
                }
            })
            .unwrap_or_default(),
        running_engine_bin: running
            .as_ref()
            .map(|r| r.engine_bin.clone())
            .unwrap_or_default(),
        running_model_path: running
            .as_ref()
            .map(|r| r.model_path.clone())
            .unwrap_or_default(),
        engine_max_context: *st.engine_max_context.lock().unwrap(),
        model_id: st.model_id.lock().unwrap().clone(),
        compat: st.compat.lock().unwrap().clone(),
    };
    Ok(snap)
}

fn gpu_stats_from_nvsmi(out: &mut Stats) {
    let Ok(o) = Command::new("nvidia-smi")
        .args([
            "--query-gpu=memory.used,memory.total,utilization.gpu,temperature.gpu,power.draw",
            "--format=csv,noheader,nounits",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return;
    };
    if !o.status.success() {
        return;
    }
    let stdout = String::from_utf8_lossy(&o.stdout);
    let Some(line) = stdout.lines().next() else {
        return;
    };
    let f: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
    if f.len() < 5 {
        return;
    }
    let mib = 1024u64 * 1024;
    out.vram_used = f[0].parse::<u64>().unwrap_or(0) * mib;
    out.vram_total = f[1].parse::<u64>().unwrap_or(0) * mib;
    out.gpu_util = f[2].parse::<f64>().ok().map(|v| v.round() as u32);
    out.gpu_temp = f[3].parse::<f64>().ok().map(|v| v.round() as u32);
    out.gpu_power = f[4].parse::<f64>().ok();
}

#[derive(Serialize, Default)]
struct Stats {
    tok_s: f64,
    best_decode_tok_s: Option<f64>,
    best_prefill_tok_s: Option<f64>,
    prefill_tok_s_mean: Option<f64>,
    slots_active: u32,
    slots_total: u32,
    queue_depth: u32,
    vram_used: u64,
    vram_total: u64,
    vram_parts: Option<Value>,
    gpu_util: Option<u32>,
    gpu_temp: Option<u32>,
    gpu_power: Option<f64>,
    uptime: u64,
    history_tok_s: Vec<f64>,
    live_state: Option<String>,
    engine_max_context: Option<u32>,
}

#[tauri::command]
async fn stats(state: State<'_, Arc<AppState>>) -> Result<Stats, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut out = Stats::default();
        let Some(m) = metrics_json(&st) else {
            gpu_stats_from_nvsmi(&mut out);
            return out;
        };
        out.tok_s = num(&m, &["live", "tok_s"]).unwrap_or(0.0);
        out.live_state = str_of(&m, &["live", "state"]);
        out.prefill_tok_s_mean = num(&m, &["live", "prefill_tok_s_mean"]);
        out.slots_active = u32_of(&m, &["live", "slots", "active"]).unwrap_or(0);
        out.slots_total = u32_of(&m, &["live", "slots", "total"]).unwrap_or(0);
        out.queue_depth = u32_of(&m, &["live", "slots", "queue_depth"]).unwrap_or(0);
        out.best_decode_tok_s = num(&m, &["best", "decode", "tok_s"]);
        out.best_prefill_tok_s = num(&m, &["best", "prefill", "tok_s"]);
        out.engine_max_context = u32_of(&m, &["engine", "max_context"]);
        if let Some(since) = u64_of(&m, &["totals", "since"]) {
            out.uptime = now_unix().saturating_sub(since);
        }
        if let Some(hist) = m
            .get("history")
            .and_then(|h| h.get("tok_s"))
            .and_then(|h| h.as_array())
        {
            out.history_tok_s = hist.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect();
        }
        if let Some(gpu) = m
            .get("hardware")
            .and_then(|h| h.get("gpus"))
            .and_then(|g| g.get(0))
        {
            out.vram_used = gpu.get("mem_used").and_then(|v| v.as_u64()).unwrap_or(0);
            out.vram_total = gpu.get("mem_total").and_then(|v| v.as_u64()).unwrap_or(0);
            out.gpu_util = gpu.get("util").and_then(|v| v.as_u64()).map(|v| v as u32);
            out.gpu_temp = gpu.get("temp").and_then(|v| v.as_u64()).map(|v| v as u32);
            out.gpu_power = gpu.get("power").and_then(|v| v.as_f64());
            out.vram_parts = gpu.get("vram_parts").cloned();
        }
        out
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn copy_text(text: String) -> Result<(), String> {
    let escaped = text.replace('\'', "''");
    let script = format!("Set-Clipboard -Value '{}'", escaped);
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", script.as_str()])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

#[tauri::command]
fn open_stats() -> Result<(), String> {
    let url = format!("http://127.0.0.1:{PORT}/");
    Command::new("cmd")
        .args(["/c", "start", "", url.as_str()])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn open_docs() -> Result<(), String> {
    Command::new("cmd")
        .args(["/c", "start", "", COMPAT_SPEC.docs_url])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn open_settings(app: AppHandle) {
    if let Some(w) = app.get_webview_window("settings") {
        let _ = w.emit("settings-opened", ());
        let _ = w.show();
        let _ = w.set_focus();
    }
}

#[tauri::command]
fn hide_settings(app: AppHandle) {
    if let Some(w) = app.get_webview_window("settings") {
        let _ = w.hide();
    }
}

#[tauri::command]
fn minimize_main(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.minimize();
    }
}

#[tauri::command]
fn close_app(app: AppHandle) {
    let handle = app.clone();
    thread::spawn(move || {
        let st = handle.state::<Arc<AppState>>().inner().clone();
        teardown(&st);
        handle.exit(0);
    });
}

// ---------------------------------------------------------------- background

fn start_log_tail(app: AppHandle) {
    thread::spawn(move || {
        let st = app.state::<Arc<AppState>>().inner().clone();
        let log_path = server_log_path();
        let mut offset = std::fs::metadata(&log_path).map(|m| m.len()).unwrap_or(0);
        *st.log_offset.lock().unwrap() = offset;
        loop {
            thread::sleep(Duration::from_millis(500));
            let Ok(meta) = std::fs::metadata(&log_path) else {
                continue;
            };
            let len = meta.len();
            if len < offset {
                offset = 0;
            }
            if len == offset {
                continue;
            }
            let Ok(mut f) = std::fs::File::open(&log_path) else {
                continue;
            };
            if f.seek(SeekFrom::Start(offset)).is_err() {
                continue;
            }
            let mut buf = Vec::new();
            if f.read_to_end(&mut buf).is_err() {
                continue;
            }
            offset = len;
            *st.log_offset.lock().unwrap() = offset;
            let text = String::from_utf8_lossy(&buf);
            for line in text.split(['\r', '\n']) {
                let clean = strip_ansi(line).trim().to_string();
                if !clean.is_empty() {
                    push_log(&st, clean);
                }
            }
        }
    });
}

fn start_monitor(app: AppHandle) {
    thread::spawn(move || {
        let st = app.state::<Arc<AppState>>().inner().clone();
        let mut tick: u64 = 0;
        loop {
            thread::sleep(Duration::from_millis(1000));
            tick = tick.wrapping_add(1);
            let p = st.phase();

            if p == "running" {
                let exited = {
                    let mut child = st.child.lock().unwrap();
                    child.as_mut().and_then(|c| c.try_wait().ok().flatten())
                };
                if let Some(status) = exited {
                    let _guard = st.teardown_lock.lock().unwrap();
                    if st.phase() != "running" {
                        continue;
                    }
                    st.child.lock().unwrap().take();
                    *st.running.lock().unwrap() = None;
                    *st.health.lock().unwrap() = false;
                    *st.last_error.lock().unwrap() = Some(format!(
                        "The server exited ({status}){}",
                        last_error_line(&st)
                    ));
                    st.set_phase("error");
                    continue;
                }
                if tick % 5 == 0 {
                    *st.health.lock().unwrap() = models_ok(&st);
                    if let Some(m) = metrics_json(&st) {
                        if let Some(ctx) = u32_of(&m, &["engine", "max_context"]) {
                            *st.engine_max_context.lock().unwrap() = Some(ctx);
                        }
                        if let Some(model) = str_of(&m, &["engine", "model"]) {
                            *st.model_id.lock().unwrap() = model;
                        }
                    }
                }
            }

            if tick % 10 == 0 {
                let ip = lan_ip();
                *st.lan_ip_cache.lock().unwrap() = ip.clone();
                let fw = firewall_rule_ok();
                *st.firewall_ok.lock().unwrap() = fw;
                let s = st.settings.lock().unwrap().clone();
                let (reachable, issue) = if !s.lan_exposure {
                    (false, None)
                } else if ip.is_empty() {
                    (
                        false,
                        Some("No LAN IPv4 address found on this machine.".into()),
                    )
                } else if !fw {
                    (false, Some(format!("Windows Firewall is not open on port {PORT}. Click the address chip to add the rule.")))
                } else if st.phase() == "running" {
                    let key = active_api_key(&st);
                    let ok = authed_get(
                        &st,
                        format!("http://{ip}:{PORT}/v1/models"),
                        key.as_deref(),
                        Duration::from_millis(2500),
                    )
                    .send()
                    .map(|r| r.status().is_success())
                    .unwrap_or(false);
                    if ok {
                        (true, None)
                    } else {
                        (
                            false,
                            Some(format!(
                                "Endpoint http://{ip}:{PORT}/v1/models did not answer."
                            )),
                        )
                    }
                } else {
                    (true, None)
                };
                *st.lan_reachable.lock().unwrap() = reachable;
                *st.lan_issue.lock().unwrap() = issue;
            }
        }
    });
}

// ---------------------------------------------------------------- main

fn main() {
    tauri::Builder::default()
        .manage(Arc::new(AppState::new()))
        .invoke_handler(tauri::generate_handler![
            preflight,
            settings_get,
            settings_set,
            start_server,
            stop_server,
            restart_server,
            state,
            stats,
            lan_set,
            open_settings,
            hide_settings,
            minimize_main,
            close_app,
            open_stats,
            open_docs,
            copy_text
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            start_log_tail(handle.clone());
            start_monitor(handle.clone());
            let st = handle.state::<Arc<AppState>>().inner().clone();
            thread::spawn(move || {
                let model = st.settings.lock().unwrap().model_path.clone();
                let report = runtime::check_system_compat(COMPAT_SPEC, &model);
                *st.compat.lock().unwrap() = report;
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let handle = window.app_handle().clone();
                    thread::spawn(move || {
                        let st = handle.state::<Arc<AppState>>().inner().clone();
                        teardown(&st);
                        handle.exit(0);
                    });
                } else if window.label() == "settings" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running NanoChonker Station");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_defaults_and_clamps() {
        let def = Settings::default();
        assert_eq!(def.context_length, 262144);
        assert_eq!(def.profile, Profile::Desktop);
        for raw in ["{}", r#"{"profile":"retired"}"#] {
            assert_eq!(
                serde_json::from_str::<Settings>(raw).unwrap().profile,
                Profile::Desktop
            );
        }
        for (context_length, expected) in [(1, 1024), (131072, 131072), (999999, 262144)] {
            assert_eq!(
                sanitize_settings(Settings {
                    context_length,
                    ..Settings::default()
                })
                .context_length,
                expected
            );
        }
    }

    #[test]
    fn profiles_round_trip_and_change_only_the_reserve() {
        for (profile, reserve) in [
            (Profile::Desktop, "4096"),
            (Profile::Workstation, "6144"),
            (Profile::Performance, "1024"),
        ] {
            let s = Settings {
                profile,
                ..Settings::default()
            };
            let loaded: Settings =
                serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
            assert_eq!(loaded.profile, profile);
            assert_eq!(
                build_serve_args(&loaded),
                [
                    "serve",
                    "--model",
                    &s.model_path,
                    "--alias",
                    MODEL_ID,
                    "--gpu",
                    "0",
                    "--host",
                    "127.0.0.1",
                    "--port",
                    &PORT.to_string(),
                    "--max-context",
                    "262144",
                    "--max-running",
                    "1",
                    "--kv",
                    "int8",
                    "--kv-pool",
                    "on",
                    "--spec",
                    "4",
                    "--expert-cache",
                    "auto",
                    "--vram-reserve-mib",
                    reserve,
                    "--ram-reserve-mib",
                    "2048",
                    "--vision",
                    "dynamic"
                ]
            );
        }
    }

    #[test]
    #[ignore = "Requires BASALT_BIN and BASALT_PACK. Uses Basalt mock inference on port 19449."]
    fn native_service_lifecycle() {
        let engine_bin = std::env::var("BASALT_BIN").unwrap();
        let model_path = std::env::var("BASALT_PACK").unwrap();
        nanochonker_preflight(&engine_bin, &model_path).unwrap();
        let st = Arc::new(AppState::new());
        for profile in [Profile::Desktop, Profile::Workstation, Profile::Performance] {
            *st.settings.lock().unwrap() = Settings {
                engine_bin: engine_bin.clone(),
                model_path: model_path.clone(),
                profile,
                api_key_enabled: true,
                api_key: "test-only".into(),
                ..Settings::default()
            };
            begin_start(st.clone()).unwrap();
            let deadline = Instant::now() + Duration::from_secs(18);
            while !matches!(st.phase().as_str(), "running" | "error") && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(250));
            }
            let health = health_json(&st);
            let ready = st.phase() == "running" && models_ok(&st) && metrics_json(&st).is_some();
            let running = st.running.lock().unwrap().as_ref().map(|s| s.profile);
            teardown(&st);
            for line in &st.log.lock().unwrap().lines {
                println!("{}", line.text);
            }
            assert!(ready, "{health:?}");
            assert_eq!(running, Some(profile));
            assert_eq!(st.phase(), "idle");
            check_port().unwrap();
        }
    }

    #[test]
    fn refuses_an_occupied_port() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        assert!(check_local_port(listener.local_addr().unwrap().port()).is_err());
    }

    #[test]
    fn optional_network_and_key() {
        let s = Settings {
            context_length: 131072,
            lan_exposure: true,
            api_key_enabled: true,
            api_key: "local-test".into(),
            ..Settings::default()
        };
        let args = build_serve_args(&s);
        for pair in [
            ["--host", "0.0.0.0"],
            ["--api-key", "local-test"],
            ["--max-context", "131072"],
        ] {
            assert!(args.windows(2).any(|w| w == pair));
        }
    }

    #[test]
    fn curl_download_args_use_resumable_fast_transfer() {
        let dest = r"C:\NanoChonkerStation\weights\Mistral-5-Nano-Preview-MXFP4.basalt";
        let args = build_curl_download_args(OFFICIAL_PACK_URL, dest);
        assert!(args.contains(&"-fL".to_string()));
        let c_pos = args.iter().position(|a| a == "-C").expect("-C flag");
        assert_eq!(args[c_pos + 1], "-");
        assert_eq!(args.last().unwrap(), OFFICIAL_PACK_URL);
    }

    #[test]
    fn api_key_validation_accepts_safe_keys_only() {
        let good = "sk-nanochonker-AbCdEf_0123456789-xyz.~+/=:@";
        assert!(is_valid_api_key(good));
        assert!(validate_api_key(true, good).is_ok());
        for bad in ["", "short", "-dash", "with space", "quote'x", "dollar$x"] {
            assert!(!is_valid_api_key(bad), "should reject {bad:?}");
        }
    }

    #[test]
    fn sibling_venv_python_derives_from_bin_path() {
        let py = sibling_venv_python(
            r"C:\NanoChonkerStation\engine\basalt-v0.11.0-windows-x64\bin\basalt.exe",
        )
        .expect("sibling python path");
        assert_eq!(
            py,
            PathBuf::from(
                r"C:\NanoChonkerStation\engine\basalt-v0.11.0-windows-x64\.venv\Scripts\python.exe"
            )
        );
    }
}
