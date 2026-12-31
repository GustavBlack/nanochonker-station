// NanoChonker Station — main window.
const { invoke } = window.__TAURI__.core;
const el = (id) => document.getElementById(id);

const PHASE_LABEL = {
  idle: "Idle",
  checking: "Checking",
  downloading: "Downloading",
  starting: "Starting",
  warming: "Loading",
  running: "Serving",
  stopping: "Stopping",
  error: "Error",
};

let lastSeq = 0;
let phase = "idle";
let lanReachable = false;
let lanExposure = false;
let lanText = "127.0.0.1:8080";
let apiKeyOn = false;
let compatDismissed = false;
let series = [];

function setDot(kind) {
  el("dot").className = "status-dot" + (kind ? " " + kind : "");
}

function setPhase(p) {
  phase = p;
  el("phase").textContent = PHASE_LABEL[p] || p;
  const working = ["checking", "downloading", "starting", "warming", "stopping"].includes(p);
  setDot(p === "running" ? "is-ok" : p === "error" ? "is-error" : working ? "is-work" : "");

  const action = el("action");
  action.disabled = false;
  if (p === "idle" || p === "error") {
    action.textContent = "Start server";
    action.dataset.op = "start";
    action.className = "tm-btn tm-btn--primary tm-btn--lg";
  } else if (p === "running") {
    action.textContent = "Serving";
    action.dataset.op = "";
    action.disabled = true;
    action.className = "tm-btn tm-btn--lg";
  } else {
    action.textContent = PHASE_LABEL[p] || p;
    action.dataset.op = "";
    action.disabled = true;
    action.className = "tm-btn tm-btn--lg";
  }
  const canStop = ["downloading", "starting", "warming", "running"].includes(p);
  el("stop").disabled = !canStop;
}

function pushLogs(lines) {
  if (!lines || !lines.length) return;
  el("log-a").textContent = el("log-b").textContent;
  el("log-b").textContent = lines[lines.length - 1].text;
}

function drawSpark() {
  const c = el("spark");
  const dpr = window.devicePixelRatio || 1;
  const w = c.clientWidth || 240;
  const h = 30;
  if (c.width !== Math.round(w * dpr)) {
    c.width = Math.round(w * dpr);
    c.height = Math.round(h * dpr);
  }
  const ctx = c.getContext("2d");
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, h);
  const style = getComputedStyle(document.documentElement);
  const baseline = style.getPropertyValue("--tm-accent-wash").trim() || "#262626";
  const accent = style.getPropertyValue("--tm-focus").trim() || "#b5a68c";

  ctx.strokeStyle = baseline;
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(0, h - 0.5);
  ctx.lineTo(w, h - 0.5);
  ctx.stroke();

  if (series.length < 2) return;
  const max = Math.max(1, ...series);
  const step = w / Math.max(1, series.length - 1);
  ctx.beginPath();
  series.forEach((v, i) => {
    const x = i * step;
    const y = h - 2 - (v / max) * (h - 6);
    if (i === 0) ctx.moveTo(x, y);
    else ctx.lineTo(x, y);
  });
  ctx.strokeStyle = accent;
  ctx.lineWidth = 1.4;
  ctx.lineJoin = "round";
  ctx.stroke();
  ctx.lineTo(w, h - 1);
  ctx.lineTo(0, h - 1);
  ctx.closePath();
  ctx.fillStyle = "rgba(181,166,140,0.10)";
  ctx.fill();
}

async function pollState() {
  try {
    const s = await invoke("state", { afterSeq: lastSeq });
    if (s.phase !== phase) setPhase(s.phase);
    lastSeq = s.log_seq;
    pushLogs(s.logs);
    if (s.last_error) el("log-b").textContent = s.last_error;
    const compatBar = el("compat-bar");
    if (compatBar && s.compat && !s.compat.ok && s.compat.summary && !compatDismissed) {
      el("compat-text").textContent = s.compat.summary;
      el("compat-text").title = s.compat.summary;
      compatBar.hidden = false;
    } else if (compatBar) {
      compatBar.hidden = true;
    }
    lanReachable = s.lan_reachable;
    el("profile").textContent = s.running_profile || s.settings.profile;
    el("profile").title = s.running_profile && s.running_profile !== s.settings.profile
      ? "After restart · " + s.settings.profile : "VRAM profile";
    lanExposure = s.running_active ? s.running_lan_exposure : s.lan_exposure;
    apiKeyOn = ["starting", "warming", "running"].includes(s.phase)
      ? !!s.running_api_key_enabled
      : !!s.settings.api_key_enabled;
    if (lanExposure) {
      lanText = s.lan_ip ? `${s.lan_ip}:${s.port}` : "LAN: —";
    } else {
      lanText = `127.0.0.1:${s.port}`;
    }
    el("lan-text").textContent = lanText;
    el("lan").classList.toggle("is-warn", lanExposure && !lanReachable);
    const keyNote = apiKeyOn ? " · API key required (copy it from Settings)" : "";
    if (lanExposure) {
      el("lan").title = lanReachable
        ? `LAN address (http://${lanText}/v1) — click to copy${keyNote}`
        : (s.lan_issue || "LAN not reachable — click to add the firewall rule");
    } else {
      el("lan").title = `Local address (http://${lanText}/v1) — click to copy${keyNote}`;
    }
  } catch (e) {
    console.error(e);
  }
}

async function pollStats() {
  try {
    const st = await invoke("stats");
    el("tok").textContent = (st.tok_s || 0).toFixed(1);
    el("best").textContent = st.best_decode_tok_s != null ? `best ${st.best_decode_tok_s.toFixed(1)}` : "best —";
    const reqs = `${st.slots_active ?? 0}/${st.slots_total || 1}`;
    el("reqs").textContent = st.queue_depth ? `${reqs} +${st.queue_depth}` : reqs;
    el("vram").textContent = st.vram_total
      ? `${(st.vram_used / 1024 ** 3).toFixed(1)}/${(st.vram_total / 1024 ** 3).toFixed(1)}`
      : "—";
    el("vram").title = "GiB";
    el("uptime").textContent = st.uptime ? fmtUptime(st.uptime) : "—";
    el("gpu").textContent = st.gpu_util != null
      ? `${st.gpu_util}% · ${st.gpu_temp ?? "—"}°C`
      : "—";
    el("gpu").title = st.gpu_power != null ? `${Math.round(st.gpu_power)} W` : "";
    el("prefill").textContent = fmtRate(st.best_prefill_tok_s ?? st.prefill_tok_s_mean);
    series = Array.isArray(st.history_tok_s) ? st.history_tok_s : [];
    drawSpark();
  } catch (e) {
    el("tok").textContent = "0.0";
    el("best").textContent = "best —";
    el("reqs").textContent = "—";
    el("vram").textContent = "—";
    el("uptime").textContent = "—";
    el("gpu").textContent = "—";
    el("prefill").textContent = "—";
    series = [];
    drawSpark();
  }
}

function fmtUptime(s) {
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const ss = s % 60;
  return h ? `${h}h ${m}m` : m ? `${m}m ${ss}s` : `${ss}s`;
}

function fmtRate(v) {
  if (v == null) return "—";
  return v >= 1000 ? `${(v / 1000).toFixed(1)}k/s` : `${Math.round(v)}/s`;
}

async function onAction() {
  const op = el("action").dataset.op;
  if (!op) return;
  el("action").disabled = true;
  try {
    if (op === "start") await invoke("start_server");
  } catch (e) {
    el("log-b").textContent = String(e);
  }
  setTimeout(pollState, 400);
}

async function onStop() {
  el("stop").disabled = true;
  try {
    await invoke("stop_server");
  } catch (e) {
    el("log-b").textContent = String(e);
  }
  setTimeout(pollState, 400);
}

async function copyText(text) {
  try {
    await invoke("copy_text", { text });
    return true;
  } catch {}
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {}
  return false;
}

async function onLan() {
  if (!lanExposure) {
    const ok = await copyText(`http://${lanText}/v1`);
    el("log-a").textContent = el("log-b").textContent;
    el("log-b").textContent = ok ? `Copied http://${lanText}/v1` : `Address: http://${lanText}/v1`;
    return;
  }
  if (!lanReachable) {
    if (lanText.startsWith("LAN:")) {
      el("log-a").textContent = el("log-b").textContent;
      el("log-b").textContent = "No LAN address found.";
      return;
    }
    el("log-a").textContent = el("log-b").textContent;
    el("log-b").textContent = "Adding Windows Firewall rule for TCP 8080 — approve the UAC prompt…";
    try {
      const msg = await invoke("lan_set", { enabled: true });
      el("log-a").textContent = el("log-b").textContent;
      el("log-b").textContent = msg;
    } catch (e) {
      el("log-a").textContent = el("log-b").textContent;
      el("log-b").textContent = String(e);
    }
    setTimeout(pollState, 800);
    return;
  }
  const ok = await copyText(`http://${lanText}/v1`);
  el("log-a").textContent = el("log-b").textContent;
  el("log-b").textContent = ok ? `Copied http://${lanText}/v1` : `Address: http://${lanText}/v1`;
}

async function onOverlay(open) {
  const o = el("overlay");
  o.hidden = !open;
  if (open) {
    const s = await invoke("state", { afterSeq: 0 });
    el("log-full").textContent = s.logs.map((l) => l.text).join("\n") || "(no log yet)";
    el("log-full").scrollTop = el("log-full").scrollHeight;
  }
}

el("action").addEventListener("click", onAction);
el("stop").addEventListener("click", onStop);
el("lan").addEventListener("click", onLan);
el("gear").addEventListener("click", () => invoke("open_settings"));
el("win-min").addEventListener("click", () => invoke("minimize_main"));
el("win-close").addEventListener("click", () => invoke("close_app"));
el("log").addEventListener("click", () => onOverlay(true));
el("overlay-close").addEventListener("click", () => onOverlay(false));
el("compat-docs").addEventListener("click", () => invoke("open_docs"));
el("compat-dismiss").addEventListener("click", () => {
  compatDismissed = true;
  el("compat-bar").hidden = true;
});
document.addEventListener("keydown", (e) => { if (e.key === "Escape") onOverlay(false); });

setPhase("idle");
pollState();
pollStats();
setInterval(pollState, 900);
setInterval(pollStats, 1100);
