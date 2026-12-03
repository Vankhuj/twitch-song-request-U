function __srDispatchToast(message, isError = false) {
  try {
    if (typeof window !== "undefined" && typeof window.showSrToast === "function") {
      window.showSrToast(message, isError);
    }
    if (typeof window !== "undefined") {
      window.dispatchEvent(new CustomEvent("sr-action-toast", { detail: { message, isError } }));
    }
  } catch (_) {}
}
const tauriGlobal = window.__TAURI__ || {};
const invokeFn =
  tauriGlobal.core?.invoke ||
  tauriGlobal.tauri?.invoke ||
  (async (...args) => {
    const mod = await import("@tauri-apps/api/core");
    return mod.invoke(...args);
  });

const listenFn =
  tauriGlobal.event?.listen ||
  (async (...args) => {
    const mod = await import("@tauri-apps/api/event");
    return mod.listen(...args);
  });

const currentWindow =
  tauriGlobal.window?.getCurrentWindow?.() ||
  (await import("@tauri-apps/api/window").catch(() => null))?.getCurrentWindow?.() ||
  null;

const twitchIndicator = document.getElementById("twitchIndicator");
const twitchIndicatorText = document.getElementById("twitchIndicatorText");
const notifBellBtn = document.getElementById("notifBellBtn");
const notifBadge = document.getElementById("notifBadge");
const notifDropdown = document.getElementById("notifDropdown");
const notifList = document.getElementById("notifList");
const clearNotifsBtn = document.getElementById("clearNotifsBtn");
const statusBanner = document.getElementById("statusBanner");
const togglePlaybackActive = document.getElementById("togglePlaybackActive");
const playbackToggleLabel = document.getElementById("playbackToggleLabel");

let notifications = [];
let unreadCount = 0;
let playbackEnabled = true;
let activeSongId = null;

function isUpdateErrorNotif(payload) {
  const title = String(payload?.title || "").toLowerCase();
  const msg = String(payload?.message || "").toLowerCase();
  return (
    title.includes("actualizacion") ||
    title.includes("actualizaci") ||
    msg.includes("actualizacion") ||
    msg.includes("actualizaci") ||
    msg.includes("release json")
  );
}

function updatePlaybackSwitchUI(enabled) {
  playbackEnabled = Boolean(enabled);
  if (togglePlaybackActive) togglePlaybackActive.checked = playbackEnabled;
  if (playbackToggleLabel) {
    playbackToggleLabel.textContent = playbackEnabled ? "Reproducción activa" : "En cola (pausado)";
  }
}

function setTwitchIndicator(state) {
  if (!twitchIndicator || !twitchIndicatorText) return;
  const connected = Boolean(state?.connected);
  const channel = (state?.channel || "").trim().replace(/^#/, "").toLowerCase();
  const errMsg = (state?.error_message || "").trim();

  twitchIndicator.classList.toggle("connected", connected);
  twitchIndicator.classList.toggle("disconnected", !connected);

  if (connected && channel) {
    twitchIndicatorText.textContent = `#${channel}`;
    twitchIndicator.title = `Conectado a Twitch (#${channel})`;
  } else {
    twitchIndicatorText.textContent = "Sin vincular";
    twitchIndicator.title = errMsg || "Sin sesión v de Twitch";
  }
}

function renderNotifications() {
  if (!notifBadge || !notifList) return;

  if (unreadCount > 0) {
    notifBadge.textContent = unreadCount > 99 ? "99+" : String(unreadCount);
    notifBadge.classList.remove("hidden");
  } else {
    notifBadge.classList.add("hidden");
  }

  if (notifications.length === 0) {
    notifList.innerHTML = `<div class="notif-empty">Sin alertas ni errores pendientes.</div>`;
    return;
  }

  notifList.innerHTML = notifications
    .map(
      (n) => `
      <div class="notif-item ${n.level || "info"}">
        <div class="notif-item-top">
          <span>${n.title || "Aviso"}</span>
          <span class="notif-time">${n.timestamp || ""}</span>
        </div>
        <div>${n.message || ""}</div>
      </div>`
    )
    .join("");
}

function addNotification(payload) {
  if (!payload || isUpdateErrorNotif(payload)) return;
  notifications.unshift(payload);
  if (notifications.length > 50) notifications.pop();
  if (notifDropdown && notifDropdown.classList.contains("hidden")) {
    unreadCount += 1;
  }
  renderNotifications();
}

function cleanTwitchChannelInput(val) {
  return (val || "")
    .trim()
    .replace(/^https?:\/\/(www\.)?twitch\.tv\//i, "")
    .split("/")[0]
    .replace(/^#/, "")
    .toLowerCase();
}

notifBellBtn?.addEventListener("click", (e) => {
  e.stopPropagation();
  if (!notifDropdown) return;
  const willOpen = notifDropdown.classList.contains("hidden");
  notifDropdown.classList.toggle("hidden", !willOpen);
  if (willOpen) {
    unreadCount = 0;
    renderNotifications();
  }
});

document.addEventListener("click", (e) => {
  if (!notifDropdown || notifDropdown.classList.contains("hidden")) return;
  if (!notifDropdown.contains(e.target) && !notifBellBtn?.contains(e.target)) {
    notifDropdown.classList.add("hidden");
  }
});

clearNotifsBtn?.addEventListener("click", () => {
  notifications = [];
  unreadCount = 0;
  renderNotifications();
});

document.getElementById("btnMinimize")?.addEventListener("click", () => currentWindow?.minimize?.());
document.getElementById("btnMaximize")?.addEventListener("click", () => currentWindow?.toggleMaximize?.());
document.getElementById("btnClose")?.addEventListener("click", () => currentWindow?.close?.());

document.querySelectorAll(".tab-btn").forEach((btn) => {
  btn.addEventListener("click", () => {
    const targetTab = btn.dataset.tab;
    document.querySelectorAll(".tab-btn").forEach((b) => b.classList.remove("active"));
    document.querySelectorAll(".tab-panel").forEach((p) => p.classList.remove("active"));
    btn.classList.add("active");
    document.getElementById(`tab-${targetTab}`)?.classList.add("active");
  });
});

togglePlaybackActive?.addEventListener("change", async () => {
  const enabled = Boolean(togglePlaybackActive.checked);
  updatePlaybackSwitchUI(enabled);
  try {
    const cfg = await invokeFn("get_settings");
    cfg.playback_enabled = enabled;
    await invokeFn("save_settings", { cfg });
    if (statusBanner) {
      statusBanner.textContent = enabled
        ? "Reproducción activada: las solicitudes nuevas esperan su turno sin interrumpir."
        : "Reproducción pausada: las solicitudes quedan en cola hasta activar y pulsar Siguiente Canción";
    }
  } catch (err) {
    if (statusBanner) statusBanner.textContent = String(err);
  }
});

async function setPlayerMode(mode) {
  try {
    const cfg = await invokeFn("get_settings");
    cfg.player_mode = mode;
    await invokeFn("save_settings", { cfg });
    document.getElementById("btnModeYoutube")?.classList.toggle("active", mode === "youtube");
    document.getElementById("btnModeSpotify")?.classList.toggle("active", mode === "spotify");
  } catch (err) {
    if (statusBanner) statusBanner.textContent = String(err);
  }
}

document.getElementById("btnModeYoutube")?.addEventListener("click", () => setPlayerMode("youtube"));
document.getElementById("btnModeSpotify")?.addEventListener("click", () => setPlayerMode("spotify"));

// Avanza solo cuando el usuario presiona "Siguiente Canción" y si la Reproducción est activa
document.getElementById("btnClaimNext")?.addEventListener("click", async () => {
  if (!playbackEnabled) {
    if (statusBanner) {
      statusBanner.textContent = "Activa el switch de Reproducción antes de lanzar la siguiente Canción";
    }
    return;
  }

  try {
    const next = await invokeFn("claim_next_song");
    if (statusBanner) {
      statusBanner.textContent = next
        ? `Reproduciendo ahora: ${next[0]} (@${next[1]})`
        : "No hay Canción pendientes en cola.";
    }
    await refreshDashboard();
  } catch (err) {
    if (statusBanner) statusBanner.textContent = String(err);
  }
});

document.getElementById("btnPauseEnd")?.addEventListener("click", async () => {
  try {
    await invokeFn("pause_after_song_end");
    if (statusBanner) statusBanner.textContent = "Pausa enviada al terminar la Canción";
  } catch (err) {
    if (statusBanner) statusBanner.textContent = String(err);
  }
});

// Nunca corta la Canción en curso: siempre encola al final y respeta playbackEnabled
document.getElementById("btnAddManual")?.addEventListener("click", async () => {
  const username = document.getElementById("manualUser")?.value.trim() || "";
  const songQuery = document.getElementById("manualSong")?.value.trim() || "";
  const source = document.getElementById("manualSource")?.value || "TOKEN";
  if (!username || !songQuery) return;

  try {
    let msg = "";
    if (source === "PUNTOS") {
      await invokeFn("add_channel_points_song", { username, songQuery });
      msg = `Canción por puntos a a la cola para @${username}.`;
    } else {
      msg = await invokeFn("cmd_redeem_song_with_token", { username, songQuery });
    }

    // Si hay una Canción sonando o el switch est apagado, se queda en cola esperando "Siguiente Canción"
    if (activeSongId !== null && playbackEnabled) {
      msg = `${msg} Sonar cuando avances a Siguiente Canción
    } else if (!playbackEnabled) {
      msg = `${msg} Guardada en cola (Reproducción desactivada).`;
    }

    if (statusBanner) statusBanner.textContent = msg;
    const songInput = document.getElementById("manualSong");
    if (songInput) songInput.value = "";
    await refreshDashboard();
  } catch (err) {
    if (statusBanner) statusBanner.textContent = String(err);
  }
});

document.getElementById("btnGiveToken")?.addEventListener("click", async () => {
  const modName = document.getElementById("modActor")?.value.trim() || "Streamer";
  const amount = Number(document.getElementById("gtokenAmount")?.value || 1);
  const targetUser = document.getElementById("gtokenTarget")?.value.trim() || "";
  if (!targetUser) return;
  try {
    const msg = await invokeFn("cmd_gtoken", { modName, amount, targetUser });
    if (statusBanner) statusBanner.textContent = msg;
    await refreshDashboard();
  } catch (err) {
    if (statusBanner) statusBanner.textContent = String(err);
  }
});

async function loadSettingsForm() {
  const cfg = await invokeFn("get_settings");
  const setVal = (id, v) => {
    const el = document.getElementById(id);
    if (el) el.value = v;
  };
  const setChk = (id, v) => {
    const el = document.getElementById(id);
    if (el) el.checked = Boolean(v);
  };

  setVal("cfgChannel", cfg.twitch_channel || "");
  setVal("cfgClientId", cfg.twitch_client_id || cfg.client_id || "");
  setVal("cfgRedirectUri", cfg.redirect_uri || "http://localhost:3000");
  setVal("cfgTwitchToken", cfg.twitch_token || "");
  setChk("cfgSubEnabled", cfg.sub_enabled);
  setVal("cfgSubTokens", cfg.sub_tokens ?? 1);
  setChk("cfgGiftEnabled", cfg.gift_sub_enabled);
  setVal("cfgGiftTokens", cfg.gift_sub_tokens ?? 1);
  setChk("cfgBitsEnabled", cfg.bits_enabled);
  setVal("cfgBitsAmount", cfg.bits_amount ?? 500);
  setVal("cfgBitsTokens", cfg.bits_tokens ?? 1);
  setChk("cfgBitsProp", cfg.bits_proportional);
  setVal("cfgBrowserChoice", cfg.browser_choice || "default");

  document.getElementById("btnModeYoutube")?.classList.toggle("active", cfg.player_mode !== "spotify");
  document.getElementById("btnModeSpotify")?.classList.toggle("active", cfg.player_mode === "spotify");
  updatePlaybackSwitchUI(cfg.playback_enabled !== false);
}

async function loadBuildVersion() {
  const buildEl = document.getElementById("appBuildLabel");
  if (!buildEl) return;
  try {
    const info = await invokeFn("get_app_build_info");
    if (info) {
      buildEl.textContent = info;
      return;
    }
  } catch (_) {}

  try {
    const ver = tauriGlobal.app?.getVersion ? await tauriGlobal.app.getVersion() : null;
    buildEl.textContent = `Build: ${ver || "0.1.0"}`;
  } catch (_) {
    buildEl.textContent = "Build: 0.1.0";
  }
}

document.getElementById("btnSaveSettings")?.addEventListener("click", async () => {
  try {
    const current = await invokeFn("get_settings");
    const cleanChannel = cleanTwitchChannelInput(document.getElementById("cfgChannel")?.value || "");
    const chInput = document.getElementById("cfgChannel");
    if (chInput) chInput.value = cleanChannel;

    const cfg = {
      ...current,
      twitch_channel: cleanChannel,
      twitch_client_id: document.getElementById("cfgClientId")?.value.trim() || "",
      redirect_uri: document.getElementById("cfgRedirectUri")?.value.trim() || "http://localhost:3000",
      twitch_token: document.getElementById("cfgTwitchToken")?.value.trim() || "",
      sub_enabled: Boolean(document.getElementById("cfgSubEnabled")?.checked),
      sub_tokens: Number(document.getElementById("cfgSubTokens")?.value || 0),
      gift_sub_enabled: Boolean(document.getElementById("cfgGiftEnabled")?.checked),
      gift_sub_tokens: Number(document.getElementById("cfgGiftTokens")?.value || 0),
      bits_enabled: Boolean(document.getElementById("cfgBitsEnabled")?.checked),
      bits_amount: Number(document.getElementById("cfgBitsAmount")?.value || 500),
      bits_tokens: Number(document.getElementById("cfgBitsTokens")?.value || 1),
      bits_proportional: Boolean(document.getElementById("cfgBitsProp")?.checked),
      browser_choice: document.getElementById("cfgBrowserChoice")?.value || "default",
      playback_enabled: playbackEnabled,
    };
    await invokeFn("save_settings", { cfg });
    if (statusBanner) statusBanner.textContent = "configuración guardada.";
  } catch (err) {
    if (statusBanner) statusBanner.textContent = String(err);
  }
});

document.getElementById("btnTwitchOauth")?.addEventListener("click", async () => {
  const clientId = document.getElementById("cfgClientId")?.value.trim() || "";
  const redirectUri = document.getElementById("cfgRedirectUri")?.value.trim() || "http://localhost:3000";
  try {
    const result = await invokeFn("open_twitch_oauth_browser", {
      clientId,
      redirectUri,
      forceReauth: true,
    });
    if (result && typeof result === "object") {
      if (result.channel) {
        const chEl = document.getElementById("cfgChannel");
        if (chEl) chEl.value = cleanTwitchChannelInput(result.channel);
      }
      if (result.token) {
        const tkEl = document.getElementById("cfgTwitchToken");
        if (tkEl) tkEl.value = result.token;
      }
    }
    await loadSettingsForm();
  } catch (err) {
    if (statusBanner) statusBanner.textContent = String(err);
  }
});

document.getElementById("btnTwitchLogout")?.addEventListener("click", async () => {
  try {
    await invokeFn("logout_twitch");
    const tokEl = document.getElementById("cfgTwitchToken");
    if (tokEl) tokEl.value = "";
    if (statusBanner) statusBanner.textContent = "sesión de Twitch cerrada.";
  } catch (err) {
    if (statusBanner) statusBanner.textContent = String(err);
  }
});

async function refreshDashboard() {
  const [requests, topSongs, topUsers, logs] = await invokeFn("get_dashboard_data");
  const playingRow = requests.find((r) => String(r.status).toUpperCase() === "PLAYING");
  activeSongId = playingRow ? playingRow.id : null;

  const queueBody = document.getElementById("queueTableBody");
  if (queueBody) {
    queueBody.innerHTML = requests
      .map(
        (r) => `
        <tr>
          <td>${r.id}</td>
          <td>@${r.username}</td>
          <td>${r.song_query}</td>
          <td>${r.source_type}</td>
          <td>${r.balance_at_request}</td>
          <td>${r.status}</td>
          <td>${r.created_at}</td>
          <td><button class="mini-btn" data-del-req="${r.id}" type="button">Borrar</button></td>
        </tr>`
      )
      .join("");

    queueBody.querySelectorAll("[data-del-req]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        await invokeFn("delete_test_record", { table: "song_requests", id: Number(btn.dataset.delReq) });
        await refreshDashboard();
      });
    });
  }

  const usersBody = document.getElementById("topUsersBody");
  if (usersBody) {
    usersBody.innerHTML = topUsers
      .map((u) => `<tr><td>@${u.username}</td><td>${u.balance}</td><td>${u.total_requests}</td></tr>`)
      .join("");
  }

  const songsBody = document.getElementById("topSongsBody");
  if (songsBody) {
    songsBody.innerHTML = topSongs
      .map((s) => `<tr><td>${s.song_query}</td><td>${s.times_requested}</td><td>@${s.last_requested_by || ""}</td></tr>`)
      .join("");
  }

  const logsBody = document.getElementById("logsTableBody");
  if (logsBody) {
    logsBody.innerHTML = logs
      .map(
        (l) => `
        <tr>
          <td>${l.actor}</td>
          <td>@${l.target_user}</td>
          <td>${l.delta > 0 ? `+${l.delta}` : l.delta}</td>
          <td>${l.balance_after}</td>
          <td>${l.reason}</td>
          <td>${l.created_at}</td>
        </tr>`
      )
      .join("");
  }
}

async function initApp() {
  renderNotifications();
  await loadBuildVersion();
  try {
    await listenFn("twitch-indicator", (e) => setTwitchIndicator(e.payload));
    await listenFn("twitch-status", (e) => {
      if (typeof e.payload === "string" && e.payload.trim() && statusBanner) {
        statusBanner.textContent = e.payload;
      }
    });
    await listenFn("app-notification", (e) => addNotification(e.payload));
    await listenFn("db-updated", () => refreshDashboard());

    setTwitchIndicator(await invokeFn("get_twitch_indicator_state"));
    await loadSettingsForm();
    await refreshDashboard();
  } catch (err) {
    if (statusBanner) statusBanner.textContent = `Aviso de inicio: ${String(err)}`;
  }
}

initApp();