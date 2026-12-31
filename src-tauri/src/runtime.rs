//! Standalone runtime helpers: bundled Basalt + portable Python discovery,
//! automatic CUDA 13 cuBLAS provisioning when missing, and hardware/resource
//! compatibility checks against the tested RTX 5090 setup.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;

#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const BASALT_DIR_NAME: &str = "basalt-v0.11.0-windows-x64";

/// Official NVIDIA CUDA 13.0.2 libcublas redistributable archive (Windows x64).
pub const CUBLAS_REDIST_URL: &str =
    "https://developer.download.nvidia.com/compute/cuda/redist/libcublas/windows-x86_64/libcublas-windows-x86_64-13.1.0.3-archive.zip";
pub const CUBLAS_REDIST_SHA256: &str =
    "4ac4847bbe4f7709b244956fcfc32197a2954ee70b155cb67eebd9ee26f7e339";
pub const CUBLAS_REDIST_SIZE: u64 = 403_672_823;

#[cfg(windows)]
mod win_sys {
    #[repr(C)]
    pub struct MemoryStatusEx {
        pub dw_length: u32,
        pub dw_memory_load: u32,
        pub ull_total_phys: u64,
        pub ull_avail_phys: u64,
        pub ull_total_page_file: u64,
        pub ull_avail_page_file: u64,
        pub ull_total_virtual: u64,
        pub ull_avail_virtual: u64,
        pub ull_avail_extended_virtual: u64,
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
        pub fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available_to_caller: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }
}

// ---------------------------------------------------------------- engine & python discovery

/// Returns the bundled `basalt.exe` next to the running Station executable, if present.
pub fn bundled_engine_bin() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    bundled_engine_bin_in(dir)
}

pub fn bundled_engine_bin_in(app_dir: &Path) -> Option<PathBuf> {
    let candidate = app_dir
        .join("engine")
        .join(BASALT_DIR_NAME)
        .join("bin")
        .join("basalt.exe");
    candidate.is_file().then_some(candidate)
}

pub fn legacy_default_engine_bin(install_dir: &Path) -> String {
    install_dir
        .join("engine")
        .join(BASALT_DIR_NAME)
        .join("bin")
        .join("basalt.exe")
        .to_string_lossy()
        .into_owned()
}

pub fn default_engine_bin(install_dir: &Path) -> String {
    bundled_engine_bin()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| legacy_default_engine_bin(install_dir))
}

/// Resolves the configured engine path: empty paths (or missing v0.1.0 default paths
/// when a bundled engine is available) upgrade cleanly to the bundled engine.
pub fn resolve_engine_bin(configured: &str, install_dir: &Path) -> String {
    let trimmed = configured.trim();
    if trimmed.is_empty() {
        return default_engine_bin(install_dir);
    }
    if !Path::new(trimmed).is_file() {
        let legacy = legacy_default_engine_bin(install_dir);
        if trimmed.eq_ignore_ascii_case(&legacy) {
            if let Some(bundled) = bundled_engine_bin() {
                return bundled.to_string_lossy().into_owned();
            }
        }
    }
    trimmed.to_string()
}

/// Derives the Python interpreter next to `<root>\bin\basalt.exe`.
/// Prefers the bundled standalone `<root>\python\python.exe`, then `<root>\.venv\Scripts\python.exe`.
pub fn sibling_python(engine_bin: &str) -> Option<PathBuf> {
    let root = Path::new(engine_bin).parent()?.parent()?;
    let bundled = root.join("python").join("python.exe");
    if bundled.is_file() {
        return Some(bundled);
    }
    let venv = root.join(".venv").join("Scripts").join("python.exe");
    if venv.is_file() {
        return Some(venv);
    }
    None
}

/// Expected fallback venv path for diagnostics when no Python runtime is found.
pub fn expected_venv_python(engine_bin: &str) -> Option<PathBuf> {
    let root = Path::new(engine_bin).parent()?.parent()?;
    Some(root.join(".venv").join("Scripts").join("python.exe"))
}

// ---------------------------------------------------------------- CUDA 13 cuBLAS auto-fetch

pub fn cublas_cache_dir(install_dir: &Path) -> PathBuf {
    install_dir.join("cublas")
}

pub fn has_cublas_pair(dir: &Path) -> bool {
    dir.join("cublas64_13.dll").is_file() && dir.join("cublasLt64_13.dll").is_file()
}

pub fn find_cublas_dir(engine_bin: &str, install_dir: &Path) -> Option<PathBuf> {
    if let Some(bin_dir) = Path::new(engine_bin).parent() {
        if has_cublas_pair(bin_dir) {
            return Some(bin_dir.to_path_buf());
        }
    }
    let cached = cublas_cache_dir(install_dir);
    if has_cublas_pair(&cached) {
        return Some(cached);
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if has_cublas_pair(&dir) {
                return Some(dir);
            }
        }
    }
    if let Ok(cuda_path) = std::env::var("CUDA_PATH") {
        let base = PathBuf::from(cuda_path);
        for rel in ["bin\\x64", "bin"] {
            let d = base.join(rel);
            if has_cublas_pair(&d) {
                return Some(d);
            }
        }
    }
    let cuda_root = Path::new(r"C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA");
    if let Ok(entries) = std::fs::read_dir(cuda_root) {
        let mut versions: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with("v13."))
                    .unwrap_or(false)
            })
            .collect();
        versions.sort();
        versions.reverse();
        for ver in versions {
            for rel in ["bin\\x64", "bin"] {
                let d = ver.join(rel);
                if has_cublas_pair(&d) {
                    return Some(d);
                }
            }
        }
    }
    None
}

pub fn prepend_path_env(dir: &Path) -> OsString {
    let mut paths = vec![dir.to_path_buf()];
    if let Some(existing) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&existing));
    }
    std::env::join_paths(paths).unwrap_or_else(|_| dir.as_os_str().to_os_string())
}

/// Ensures CUDA 13 cuBLAS DLLs (`cublas64_13.dll`, `cublasLt64_13.dll`) are available.
/// Returns the directory containing them (or downloads & extracts them from NVIDIA's
/// official redist archive into `<install_dir>\cublas` if missing from the system).
pub fn ensure_cublas<FLog, FHash>(
    install_dir: &Path,
    engine_bin: &str,
    download_child: &Mutex<Option<Child>>,
    cancel: &AtomicBool,
    verify_sha256: FHash,
    mut log: FLog,
) -> Result<PathBuf, String>
where
    FLog: FnMut(String),
    FHash: Fn(&str, &str) -> Result<String, String>,
{
    if let Some(dir) = find_cublas_dir(engine_bin, install_dir) {
        return Ok(dir);
    }

    let cache_dir = cublas_cache_dir(install_dir);
    std::fs::create_dir_all(&cache_dir)
        .map_err(|e| format!("could not create cuBLAS cache directory {}: {e}", cache_dir.display()))?;

    let part_path = cache_dir.join("libcublas-13.zip.part");
    let part_str = part_path.to_string_lossy().into_owned();
    log("CUDA 13 cuBLAS not found on this PC. Downloading NVIDIA libcublas runtime (~385 MiB)...".into());

    if std::fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0) != CUBLAS_REDIST_SIZE {
        let mut cmd = Command::new("curl.exe");
        cmd.args([
            "-fL",
            "-C",
            "-",
            "--retry",
            "3",
            "--retry-delay",
            "2",
            "--connect-timeout",
            "15",
            "-sS",
            "-o",
            &part_str,
            CUBLAS_REDIST_URL,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        {
            let mut slot = download_child.lock().unwrap();
            if cancel.load(Ordering::SeqCst) {
                return Err("Cancelled.".into());
            }
            let child = cmd
                .spawn()
                .map_err(|e| format!("could not launch curl.exe for cuBLAS: {e}"))?;
            *slot = Some(child);
        }

        let mut last_bytes = std::fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
        let mut last_tick = Instant::now();
        let mut last_log = Instant::now() - Duration::from_secs(10);

        loop {
            thread::sleep(Duration::from_millis(750));
            let status_opt = {
                let mut g = download_child.lock().unwrap();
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
                        Err(e) => return Err(format!("cuBLAS download wait error: {e}")),
                    },
                    None => return Err("Download cancelled.".into()),
                }
            };
            if let Some((status, err_text)) = status_opt {
                if !status.success() {
                    let detail = err_text.trim();
                    return Err(if detail.is_empty() {
                        format!("cuBLAS download failed ({status}). Click Start to retry.")
                    } else {
                        format!("cuBLAS download failed: {detail}")
                    });
                }
                break;
            }
            let cur_bytes = std::fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
            let now = Instant::now();
            if now.duration_since(last_log) >= Duration::from_secs(2) {
                let dt = now.duration_since(last_tick).as_secs_f64().max(0.1);
                let mb_s = cur_bytes.saturating_sub(last_bytes) as f64 / (1024.0 * 1024.0) / dt;
                let mib = cur_bytes as f64 / (1024.0 * 1024.0);
                let total_mib = CUBLAS_REDIST_SIZE as f64 / (1024.0 * 1024.0);
                let pct = (cur_bytes as f64 / CUBLAS_REDIST_SIZE as f64 * 100.0).min(100.0);
                log(format!(
                    "Downloading CUDA 13 cuBLAS: {mib:.0} / {total_mib:.0} MiB ({pct:.1}% · {mb_s:.1} MB/s)"
                ));
                last_bytes = cur_bytes;
                last_tick = now;
                last_log = now;
            }
        }
    }

    if cancel.load(Ordering::SeqCst) {
        return Err("Cancelled.".into());
    }

    let len = std::fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
    if len != CUBLAS_REDIST_SIZE {
        return Err(format!(
            "cuBLAS archive size mismatch ({len} bytes, expected {CUBLAS_REDIST_SIZE}). Click Start to resume."
        ));
    }

    log("Verifying CUDA 13 cuBLAS SHA-256...".into());
    verify_sha256(&part_str, CUBLAS_REDIST_SHA256)
        .map_err(|e| format!("{e}. Remove {} to retry.", part_path.display()))?;

    log("Extracting cublas64_13.dll and cublasLt64_13.dll...".into());
    let zip_esc = part_str.replace('\'', "''");
    let dst_esc = cache_dir.to_string_lossy().replace('\'', "''");
    let ps = format!(
        "Add-Type -AssemblyName System.IO.Compression.FileSystem; \
         $z = [System.IO.Compression.ZipFile]::OpenRead('{zip_esc}'); \
         try {{ \
           foreach ($e in $z.Entries) {{ \
             if ($e.Name -ieq 'cublas64_13.dll' -or $e.Name -ieq 'cublasLt64_13.dll') {{ \
               $tmp = Join-Path '{dst_esc}' ($e.Name + '.tmp'); \
               $dst = Join-Path '{dst_esc}' $e.Name; \
               [System.IO.Compression.ZipFileExtensions]::ExtractToFile($e, $tmp, $true); \
               Move-Item -LiteralPath $tmp -Destination $dst -Force; \
             }} \
           }} \
         }} finally {{ $z.Dispose() }}"
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("could not extract cuBLAS DLLs: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cuBLAS extraction failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }

    let _ = std::fs::remove_file(&part_path);
    if !has_cublas_pair(&cache_dir) {
        return Err("cuBLAS archive did not contain cublas64_13.dll and cublasLt64_13.dll.".into());
    }
    log("CUDA 13 cuBLAS runtime ready.".into());
    Ok(cache_dir)
}

// ---------------------------------------------------------------- hardware compatibility check

#[derive(Clone, Copy)]
pub struct CompatSpec {
    pub docs_url: &'static str,
    pub min_vram_mib: u64,
    pub min_ram_gib: u64,
    pub min_disk_gib: u64,
}

#[derive(Clone, Debug, Default)]
pub struct HardwareProbe {
    pub gpu_name: Option<String>,
    pub vram_mib: Option<u64>,
    pub compute_cap_major: Option<u32>,
    pub total_ram_gib: Option<u64>,
    pub free_disk_gib: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CompatReport {
    pub ok: bool,
    pub summary: Option<String>,
    pub reasons: Vec<String>,
    pub docs_url: String,
}

#[cfg(windows)]
fn total_system_ram_gib() -> Option<u64> {
    let mut status = win_sys::MemoryStatusEx {
        dw_length: std::mem::size_of::<win_sys::MemoryStatusEx>() as u32,
        dw_memory_load: 0,
        ull_total_phys: 0,
        ull_avail_phys: 0,
        ull_total_page_file: 0,
        ull_avail_page_file: 0,
        ull_total_virtual: 0,
        ull_avail_virtual: 0,
        ull_avail_extended_virtual: 0,
    };
    let ok = unsafe { win_sys::GlobalMemoryStatusEx(&mut status) };
    if ok != 0 && status.ull_total_phys > 0 {
        Some(status.ull_total_phys / (1024 * 1024 * 1024))
    } else {
        None
    }
}

#[cfg(not(windows))]
fn total_system_ram_gib() -> Option<u64> {
    None
}

#[cfg(windows)]
fn free_disk_gib_for(path: &str) -> Option<u64> {
    let mut p = Path::new(path);
    while !p.exists() {
        p = match p.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => break,
        };
    }
    let query = if p.as_os_str().is_empty() {
        Path::new("C:\\")
    } else {
        p
    };
    let wide: Vec<u16> = query
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut avail: u64 = 0;
    let mut total: u64 = 0;
    let mut free: u64 = 0;
    let ok = unsafe {
        win_sys::GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free)
    };
    if ok != 0 {
        Some(avail / (1024 * 1024 * 1024))
    } else {
        None
    }
}

#[cfg(not(windows))]
fn free_disk_gib_for(_path: &str) -> Option<u64> {
    None
}

pub fn probe_hardware(model_path: &str) -> HardwareProbe {
    let mut probe = HardwareProbe {
        total_ram_gib: total_system_ram_gib(),
        free_disk_gib: free_disk_gib_for(model_path),
        ..Default::default()
    };
    let Ok(out) = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,memory.total,compute_cap",
            "--format=csv,noheader,nounits",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return probe;
    };
    if !out.status.success() {
        return probe;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    // Pick the first GPU (GPU 0, which the station targets).
    if let Some(line) = stdout.lines().next() {
        let cols: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
        if cols.len() >= 3 {
            if !cols[0].is_empty() {
                probe.gpu_name = Some(cols[0].to_string());
            }
            probe.vram_mib = cols[1].parse::<f64>().ok().map(|v| v.round() as u64);
            probe.compute_cap_major = cols[2]
                .split('.')
                .next()
                .and_then(|maj| maj.parse::<u32>().ok());
        }
    }
    probe
}

pub fn evaluate_compat(spec: CompatSpec, probe: &HardwareProbe, model_exists: bool) -> CompatReport {
    let mut reasons = Vec::new();
    let mut non_blackwell = false;
    let mut missing_gpu = false;

    match (&probe.gpu_name, probe.compute_cap_major, probe.vram_mib) {
        (None, _, _) => {
            missing_gpu = true;
            reasons.push("No NVIDIA GPU detected".into());
        }
        (Some(name), Some(major), _) if major < 12 => {
            non_blackwell = true;
            reasons.push(format!("{name} (needs RTX 50-series / Blackwell)"));
        }
        (_, _, Some(vram_mib)) if vram_mib < spec.min_vram_mib => {
            let gb = (vram_mib as f64 / 1024.0).round() as u64;
            reasons.push(format!("{gb} GB VRAM"));
        }
        _ => {}
    }

    if let Some(ram_gib) = probe.total_ram_gib {
        if ram_gib < spec.min_ram_gib {
            reasons.push(format!("{ram_gib} GB RAM"));
        }
    }

    if !model_exists {
        if let Some(free_gib) = probe.free_disk_gib {
            if free_gib < spec.min_disk_gib {
                reasons.push(format!("{free_gib} GB free disk"));
            }
        }
    }

    let summary = if reasons.is_empty() {
        None
    } else if missing_gpu {
        Some("No NVIDIA GPU detected — this station requires an RTX 50-series GPU.".into())
    } else if non_blackwell {
        Some(format!(
            "Unsupported GPU ({}) — Basalt requires an NVIDIA RTX 50-series GPU.",
            probe.gpu_name.as_deref().unwrap_or("non-Blackwell")
        ))
    } else {
        Some(format!(
            "Your PC differs from the tested RTX 5090 setup ({}) — performance or stability may be affected.",
            reasons.join(", ")
        ))
    };

    CompatReport {
        ok: reasons.is_empty(),
        summary,
        reasons,
        docs_url: spec.docs_url.to_string(),
    }
}

pub fn check_system_compat(spec: CompatSpec, model_path: &str) -> CompatReport {
    let model_exists = Path::new(model_path).is_file();
    let probe = probe_hardware(model_path);
    evaluate_compat(spec, &probe, model_exists)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_SPEC: CompatSpec = CompatSpec {
        docs_url: "https://example.com/#requirements",
        min_vram_mib: 30_000,
        min_ram_gib: 56,
        min_disk_gib: 24,
    };

    #[test]
    fn compat_ok_on_tested_5090_machine() {
        let probe = HardwareProbe {
            gpu_name: Some("NVIDIA GeForce RTX 5090".into()),
            vram_mib: Some(32_607),
            compute_cap_major: Some(12),
            total_ram_gib: Some(95),
            free_disk_gib: Some(250),
        };
        let r = evaluate_compat(TEST_SPEC, &probe, false);
        assert!(r.ok);
        assert!(r.summary.is_none());
    }

    #[test]
    fn compat_warns_on_non_blackwell_gpu() {
        let probe = HardwareProbe {
            gpu_name: Some("NVIDIA GeForce RTX 4090".into()),
            vram_mib: Some(24_564),
            compute_cap_major: Some(8),
            total_ram_gib: Some(64),
            free_disk_gib: Some(200),
        };
        let r = evaluate_compat(TEST_SPEC, &probe, true);
        assert!(!r.ok);
        assert!(r.summary.as_deref().unwrap().contains("RTX 4090"));
    }

    #[test]
    fn compat_warns_on_low_vram_ram_and_disk() {
        let probe = HardwareProbe {
            gpu_name: Some("NVIDIA GeForce RTX 5080".into()),
            vram_mib: Some(16_303),
            compute_cap_major: Some(12),
            total_ram_gib: Some(32),
            free_disk_gib: Some(10),
        };
        let r = evaluate_compat(TEST_SPEC, &probe, false);
        assert!(!r.ok);
        let msg = r.summary.unwrap();
        assert!(msg.contains("16 GB VRAM"));
        assert!(msg.contains("32 GB RAM"));
        assert!(msg.contains("10 GB free disk"));

        // Once the model is already downloaded, low disk space is not flagged.
        let r_present = evaluate_compat(TEST_SPEC, &probe, true);
        assert!(!r_present.summary.unwrap().contains("free disk"));
    }

    #[test]
    fn compat_warns_when_no_nvidia_gpu_detected() {
        let probe = HardwareProbe {
            gpu_name: None,
            vram_mib: None,
            compute_cap_major: None,
            total_ram_gib: Some(64),
            free_disk_gib: Some(200),
        };
        let r = evaluate_compat(TEST_SPEC, &probe, true);
        assert!(!r.ok);
        assert!(r.summary.as_deref().unwrap().contains("No NVIDIA GPU"));
    }

    #[test]
    fn prepend_path_keeps_existing_entries() {
        let dir = Path::new(r"C:\Example\cublas");
        let joined = prepend_path_env(dir);
        let first = std::env::split_paths(&joined).next().unwrap();
        assert_eq!(first, dir);
    }
}
