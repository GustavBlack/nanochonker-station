// NanoChonker Station — settings window.
const { invoke } = window.__TAURI__.core;
const el = (id) => document.getElementById(id);

const MIN_CTX = 1024;
const MAX_CTX = 262144;
const API_KEY_RE = /^[A-Za-z0-9_~+\/=:.@][A-Za-z0-9_~+\/=:.@-]{7,255}$/;

let saved = {
  context_length: MAX_CTX,
  profile: "Desktop",
  lan_exposure: false,
  api_key_enabled: false,
  api_key: "",
  engine_bin: "",
  model_path: "",
};

function generateApiKey() {
  const bytes = new Uint8Array(32);
  crypto.getRandomValues(bytes);
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  const token = btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  return `sk-nanochonker-${token}`;
}

function clampInt(v, lo, hi, fallback) {
  const n = Number(v);
  if (!Number.isFinite(n)) return fallback;
  return Math.min(hi, Math.max(lo, Math.round(n)));
}

function activePreset(attr, value) {
  document.querySelectorAll(`.preset-btn[${attr}]`).forEach((btn) => {
    btn.classList.toggle("is-active", Number(btn.getAttribute(attr)) === value);
  });
}

function compactPath(p) {
  if (!p) return "—";
  return p
    .replace(/^[A-Za-z]:\\Users\\[^\\]+\\AppData\\Roaming/i, "%APPDATA%")
    .replace(/^[A-Za-z]:\\Users\\[^\\]+\\AppData\\Local/i, "%LOCALAPPDATA%");
}

function settingsDifferFromRunning(s, st) {
  if (!st.running_active) return false;
  if (s.context_length !== st.running_context_length) return true;
  if (s.profile !== st.running_profile) return true;
  if (!!s.lan_exposure !== !!st.running_lan_exposure) return true;
  if (!!s.api_key_enabled !== !!st.running_api_key_enabled) return true;
  if (s.api_key_enabled && (s.api_key || "") !== (st.running_api_key || "")) return true;
  if ((s.engine_bin || "") !== (st.running_engine_bin || "")) return true;
  if ((s.model_path || "") !== (st.running_model_path || "")) return true;
  return false;
}

function updateApiKeyUi() {
  const on = el("api-key-enabled").value === "1";
  el("api-key-row").hidden = !on;
  const key = (el("api-key").value || "").trim();
  const dd = el("m-api-key");
  if (!on) {
    dd.textContent = "Off";
    dd.title = "No API key required (default).";
  } else {
    dd.textContent = key ? "On" : "On — key missing";
    dd.title = "Enter or generate an API key.";
  }
}

function updateLanWarning() {
  el("lan-warning").hidden = el("lan").value !== "1" || el("api-key-enabled").value === "1";
}

function updateHint() {
  const ctx = clampInt(el("ctx").value, MIN_CTX, MAX_CTX, saved.context_length);
  activePreset("data-ctx", ctx);
}

async function refreshMachinePanel() {
  const p = await invoke("preflight", {
    engineBin: el("engine-bin").value.trim() || null,
    modelPath: el("model-path").value.trim() || null,
  });
  const lanPart = p.lan_exposure
    ? (p.lan_ip ? `LAN http://${p.lan_ip}:${p.port}/v1` : "LAN on, no IP")
    : "LAN off";
  el("m-endpoint").textContent = `local http://127.0.0.1:${p.port}/v1 · ${lanPart}`;
  el("m-stats").textContent = `http://127.0.0.1:${p.port}/`;
  el("m-bin").textContent = (p.engine_bin_exists ? "" : "Missing · ") + compactPath(p.engine_bin);
  el("m-bin").title = p.engine_bin;
  el("m-weights").textContent = (p.model_exists ? "" : "Missing · ") + compactPath(p.model_path);
  el("m-weights").title = p.model_path;
  el("m-ready").textContent = p.status_text;
  el("m-ready").title = p.status_text;
  el("m-log").textContent = compactPath(p.log_file);
  el("m-log").title = p.log_file;
  el("m-engine-ctx").textContent = p.engine_max_context != null ? String(p.engine_max_context) : "—";
  el("m-vram-parts").textContent = "—";
  const compatBar = el("compat-bar");
  if (compatBar && p.compat && !p.compat.ok && p.compat.summary) {
    el("compat-text").textContent = p.compat.summary;
    el("compat-text").title = p.compat.summary;
    compatBar.hidden = false;
  } else if (compatBar) {
    compatBar.hidden = true;
  }
  return p;
}

async function load() {
  const s = await invoke("settings_get");
  saved = s;
  el("ctx").value = s.context_length;
  document.querySelector('input[name="profile"][value="' + s.profile + '"]').checked = true;
  el("lan").value = s.lan_exposure ? "1" : "0";
  el("api-key-enabled").value = s.api_key_enabled ? "1" : "0";
  el("api-key").value = s.api_key || "";
  el("engine-bin").value = s.engine_bin || "";
  el("model-path").value = s.model_path || "";
  updateApiKeyUi();
  updateLanWarning();
  updateHint();
  const p = await refreshMachinePanel();

  const st = await invoke("state", { afterSeq: 0 });
  const live = st.phase === "running";
  const changed = settingsDifferFromRunning(s, st);
  el("restart").hidden = !(live && changed);
  if (live && !changed) el("note").textContent = "Saved. The running server uses these values.";
  else if (live && changed) el("note").textContent = "Saved. Restart to apply.";
  else el("note").textContent = "Applies on the next start.";
  if (p.firewall_ok && !p.lan_exposure) {
    el("note").textContent += " A NanoChonker Station 8080 firewall rule exists while LAN is off.";
  }

  const stats = await invoke("stats");
  if (stats.vram_parts) {
    const g = (v) => (v / 1024 ** 3).toFixed(1);
    el("m-vram-parts").textContent = `experts ${g(stats.vram_parts.experts || 0)} · kv ${g(stats.vram_parts.kv || 0)} · other ${g(stats.vram_parts.other || 0)} GiB`;
  }
}

async function save() {
  const ctx = clampInt(el("ctx").value, MIN_CTX, MAX_CTX, saved.context_length);
  const profile = document.querySelector('input[name="profile"]:checked').value;
  const lan = el("lan").value === "1";
  const apiKeyEnabled = el("api-key-enabled").value === "1";
  const apiKey = (el("api-key").value || "").trim();
  const engineBin = (el("engine-bin").value || "").trim();
  const modelPath = (el("model-path").value || "").trim();

  el("ctx").value = ctx;
  el("api-key").value = apiKey;

  if (apiKeyEnabled && !API_KEY_RE.test(apiKey)) {
    el("note").textContent =
      "API key must be 8–256 characters: letters, digits, or . _ ~ + / = : @ - (not starting with -).";
    return;
  }

  let lanMsg = "";
  if (lan !== saved.lan_exposure) {
    try {
      lanMsg = await invoke("lan_set", { enabled: lan });
    } catch (e) {
      el("lan").value = saved.lan_exposure ? "1" : "0";
      updateLanWarning();
      el("note").textContent = String(e);
      return;
    }
  }

  let s;
  try {
    s = await invoke("settings_set", {
      contextLength: ctx,
      profile,
      lanExposure: lan,
      apiKeyEnabled,
      apiKey,
      engineBin,
      modelPath,
    });
  } catch (e) {
    el("note").textContent = String(e);
    return;
  }
  saved = s;
  el("ctx").value = s.context_length;
  document.querySelector('input[name="profile"][value="' + s.profile + '"]').checked = true;
  el("lan").value = s.lan_exposure ? "1" : "0";
  el("api-key-enabled").value = s.api_key_enabled ? "1" : "0";
  el("api-key").value = s.api_key || "";
  el("engine-bin").value = s.engine_bin || "";
  el("model-path").value = s.model_path || "";
  updateApiKeyUi();
  updateLanWarning();
  updateHint();
  await refreshMachinePanel();

  const st = await invoke("state", { afterSeq: 0 });
  const live = st.phase === "running";
  const changed = settingsDifferFromRunning(s, st);
  el("restart").hidden = !(live && changed);
  if (live && !changed) el("note").textContent = "Saved. The running server uses these values.";
  else if (live && changed) el("note").textContent = "Saved. Restart to apply.";
  else el("note").textContent = "Applies on the next start.";
  if (lanMsg) el("note").textContent = `${lanMsg} ${el("note").textContent}`;
}

document.querySelectorAll(".preset-btn[data-ctx]").forEach((btn) => {
  btn.addEventListener("click", () => {
    el("ctx").value = btn.dataset.ctx;
    updateHint();
  });
});

el("custom-ctx").addEventListener("click", () => {
  el("ctx").focus();
  el("ctx").select();
  document.querySelectorAll(".preset-btn[data-ctx]").forEach((btn) => btn.classList.remove("is-active"));
});

el("ctx").addEventListener("input", updateHint);
document.querySelectorAll('input[name="profile"]').forEach((radio) => {
  radio.addEventListener("change", () => {
    el("restart").hidden = true;
    el("note").textContent = "Save this profile for the next server start.";
  });
});
el("lan").addEventListener("change", updateLanWarning);
el("engine-bin").addEventListener("change", () => refreshMachinePanel().catch(() => {}));
el("model-path").addEventListener("change", () => refreshMachinePanel().catch(() => {}));
el("api-key-enabled").addEventListener("change", () => {
  if (el("api-key-enabled").value === "1" && !el("api-key").value.trim()) {
    el("api-key").value = generateApiKey();
  }
  updateApiKeyUi();
  updateLanWarning();
});
el("api-key").addEventListener("input", updateApiKeyUi);
el("api-key-generate").addEventListener("click", () => {
  el("api-key").value = generateApiKey();
  updateApiKeyUi();
  el("api-key").focus();
  el("api-key").select();
});
el("api-key-copy").addEventListener("click", async () => {
  const key = (el("api-key").value || "").trim();
  if (!key) {
    el("note").textContent = "No API key to copy.";
    return;
  }
  try {
    await invoke("copy_text", { text: key });
    el("note").textContent = "Copied API key to clipboard.";
  } catch (e) {
    el("note").textContent = `Copy failed: ${e}`;
  }
});
el("save").addEventListener("click", save);
el("restart").addEventListener("click", async () => {
  el("restart").hidden = true;
  el("note").textContent = "Restarting the server…";
  try {
    await invoke("restart_server");
  } catch (e) {
    el("note").textContent = String(e);
    el("restart").hidden = false;
  }
});
el("stats-page").addEventListener("click", () => invoke("open_stats"));
el("compat-docs").addEventListener("click", () => invoke("open_docs"));
el("win-close").addEventListener("click", () => invoke("hide_settings"));
el("close").addEventListener("click", () => invoke("hide_settings"));
document.addEventListener("keydown", (e) => { if (e.key === "Escape") invoke("hide_settings"); });

function refreshSettings() {
  load().catch((e) => { el("note").textContent = String(e); });
}
window.__TAURI__.event.listen("settings-opened", refreshSettings);
refreshSettings();
