$code = @'
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

pub struct DbState {
    pub db_path: Mutex<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub playback_enabled: bool,
    pub twitch_channel: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub oauth_token: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            playback_enabled: true,
            twitch_channel: String::new(),
            client_id: String::new(),
            redirect_uri: "http://localhost:3000".to_string(),
            oauth_token: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TwitchIndicatorState {
    pub connected: bool,
    pub channel: String,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OAuthBrowserPayload {
    client_id: Option<String>,
    redirect_uri: Option<String>,
    twitch_channel: Option<String>,
}

fn open_db(path: &PathBuf) -> Result<Connection, String> {
    let conn = Connection::open(path).map_err(|e| format!("Error abriendo SQLite: {}", e))?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS users (
            username TEXT PRIMARY KEY,
            balance INTEGER NOT NULL DEFAULT 0,
            total_requests INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS song_requests (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            username TEXT NOT NULL,
            song_query TEXT NOT NULL,
            source_type TEXT NOT NULL,
            balance_at_request INTEGER NOT NULL DEFAULT 0,
            status TEXT NOT NULL DEFAULT 'PENDING',
            created_at TEXT NOT NULL DEFAULT (datetime('now'))
        );
        CREATE TABLE IF NOT EXISTS top_songs (
            song_query TEXT PRIMARY KEY,
            times_requested INTEGER NOT NULL DEFAULT 1,
            last_requested_by TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS token_logs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            actor TEXT NOT NULL,
            target_user TEXT NOT NULL,
            delta INTEGER NOT NULL,
            balance_after INTEGER NOT NULL,
            reason TEXT NOT NULL,
            created_at TEXT NOT NULL DEFAULT (datetime('now'))
        );",
    )
    .map_err(|e| format!("Error inicializando tablas: {}", e))?;
    Ok(conn)
}

fn settings_file_path(db_path: &PathBuf) -> PathBuf {
    let mut p = db_path.parent().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    p.push("settings.json");
    p
}

fn read_settings_from_path(db_path: &PathBuf) -> AppSettings {
    let cfg_path = settings_file_path(db_path);
    if let Ok(raw) = fs::read_to_string(&cfg_path) {
        if let Ok(mut parsed) = serde_json::from_str::<AppSettings>(&raw) {
            if parsed.redirect_uri.trim().is_empty() {
                parsed.redirect_uri = "http://localhost:3000".to_string();
            }
            return parsed;
        }
    }
    AppSettings::default()
}

fn write_settings_to_path(db_path: &PathBuf, cfg: &AppSettings) -> Result<(), String> {
    let cfg_path = settings_file_path(db_path);
    if let Some(parent) = cfg_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let json = serde_json::to_string_pretty(cfg).map_err(|e| format!("Error serializando configuración: {}", e))?;
    fs::write(&cfg_path, json).map_err(|e| format!("Error guardando configuración: {}", e))?;
    Ok(())
}

fn focus_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

async fn check_updates_silently(_app: AppHandle, _token: Option<String>) {}

#[cfg(target_os = "windows")]
fn send_windows_media_play_pause() {}

fn url_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 3);
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

fn extract_bind_addr(redirect_uri: &str) -> Result<String, String> {
    let trimmed = redirect_uri.trim();
    let without_scheme = trimmed
        .strip_prefix("http://")
        .ok_or_else(|| "El Redirect URI debe comenzar con http:// para captura local.".to_string())?;
    let host_port = without_scheme.split('/').next().unwrap_or("").trim();
    if host_port.is_empty() {
        return Err("Host y puerto inválidos en Redirect URI.".to_string());
    }
    if host_port.contains(':') {
        Ok(host_port.to_string())
    } else {
        Ok(format!("{}:80", host_port))
    }
}

fn launch_url_in_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()
            .map_err(|e| format!("No se pudo abrir el navegador: {}", e))?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = url;
        Err("Apertura de navegador no implementada en este SO.".to_string())
    }
}

pub fn normalize_channel(raw: &str) -> String {
    raw.trim().trim_start_matches('#').to_lowercase()
}

pub fn emit_notification(app: &AppHandle, title: &str, message: &str, level: &str) {
    let _ = app.emit(
        "app-notification",
        serde_json::json!({
            "title": title,
            "message": message,
            "level": level,
        }),
    );
}

pub fn emit_twitch_state(app: &AppHandle, connected: bool, channel: &str, error_message: &str) {
    let _ = app.emit(
        "twitch-state",
        TwitchIndicatorState {
            connected,
            channel: channel.to_string(),
            error_message: if error_message.is_empty() {
                None
            } else {
                Some(error_message.to_string())
            },
        },
    );
}

#[tauri::command]
fn get_app_build_info(_app: AppHandle) -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
fn get_settings(state: State<'_, DbState>) -> Result<AppSettings, String> {
    let path = state
        .db_path
        .lock()
        .map_err(|e| format!("Error bloqueando ruta DB: {}", e))?
        .clone();
    Ok(read_settings_from_path(&path))
}

#[tauri::command]
fn save_settings(
    app: AppHandle,
    state: State<'_, DbState>,
    cfg: AppSettings,
) -> Result<(), String> {
    let path = state
        .db_path
        .lock()
        .map_err(|e| format!("Error bloqueando ruta DB: {}", e))?
        .clone();
    write_settings_to_path(&path, &cfg)?;
    let _ = app.emit("settings-updated", &cfg);
    let channel = normalize_channel(&cfg.twitch_channel);
    let has_token = !cfg.oauth_token.trim().is_empty();
    emit_twitch_state(&app, has_token && !channel.is_empty(), &channel, "");
    Ok(())
}

#[tauri::command]
fn get_twitch_indicator_state(state: State<'_, DbState>) -> Result<TwitchIndicatorState, String> {
    let path = state
        .db_path
        .lock()
        .map_err(|e| format!("Error bloqueando ruta DB: {}", e))?
        .clone();
    let cfg = read_settings_from_path(&path);
    let channel = normalize_channel(&cfg.twitch_channel);
    let connected = !cfg.oauth_token.trim().is_empty() && !channel.is_empty();
    Ok(TwitchIndicatorState {
        connected,
        channel,
        error_message: None,
    })
}

#[tauri::command]
fn logout_twitch(app: AppHandle, state: State<'_, DbState>) -> Result<(), String> {
    let path = state
        .db_path
        .lock()
        .map_err(|e| format!("Error bloqueando ruta DB: {}", e))?
        .clone();
    let mut cfg = read_settings_from_path(&path);
    cfg.oauth_token.clear();
    write_settings_to_path(&path, &cfg)?;
    let _ = app.emit("settings-updated", &cfg);
    emit_twitch_state(&app, false, "", "");
    emit_notification(&app, "Twitch", "Sesión de Twitch cerrada.", "info");
    Ok(())
}

#[tauri::command]
fn open_twitch_oauth_browser(
    app: AppHandle,
    state: State<'_, DbState>,
    payload: Option<OAuthBrowserPayload>,
) -> Result<(), String> {
    let path = state
        .db_path
        .lock()
        .map_err(|e| format!("Error bloqueando ruta DB: {}", e))?
        .clone();
    let mut cfg = read_settings_from_path(&path);

    if let Some(p) = payload {
        if let Some(cid) = p.client_id {
            if !cid.trim().is_empty() {
                cfg.client_id = cid.trim().to_string();
            }
        }
        if let Some(ruri) = p.redirect_uri {
            if !ruri.trim().is_empty() {
                cfg.redirect_uri = ruri.trim().to_string();
            }
        }
        if let Some(ch) = p.twitch_channel {
            if !ch.trim().is_empty() {
                cfg.twitch_channel = normalize_channel(&ch);
            }
        }
        let _ = write_settings_to_path(&path, &cfg);
    }

    let client_id = cfg.client_id.trim().to_string();
    if client_id.is_empty() {
        let msg = "Ingresa tu Client ID de Twitch antes de vincular.";
        emit_notification(&app, "Twitch OAuth", msg, "error");
        return Err(msg.to_string());
    }

    let redirect_uri = if cfg.redirect_uri.trim().is_empty() {
        "http://localhost:3000".to_string()
    } else {
        cfg.redirect_uri.trim().to_string()
    };

    let bind_addr = extract_bind_addr(&redirect_uri)?;
    let scopes = "chat:read+chat:edit+channel:read:subscriptions+bits:read";
    let auth_url = format!(
        "https://id.twitch.tv/oauth2/authorize?response_type=token&client_id={}&redirect_uri={}&scope={}",
        url_encode_component(&client_id),
        url_encode_component(&redirect_uri),
        scopes
    );

    let listener = TcpListener::bind(&bind_addr)
        .map_err(|e| format!("No se pudo escuchar en {}: {}", bind_addr, e))?;
    let _ = listener.set_nonblocking(true);

    launch_url_in_browser(&auth_url)?;
    emit_notification(
        &app,
        "Twitch OAuth",
        "Se abrió el navegador para autorizar en Twitch.",
        "info",
    );

    let app_handle = app.clone();
    let db_path_clone = path.clone();
    let mut cfg_clone = cfg.clone();

    thread::spawn(move || {
        let collector_html = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>Vinculando Twitch...</title></head>
<body style="font-family:sans-serif;background:#12131a;color:#f3f4f6;display:flex;align-items:center;justify-content:center;height:100vh;margin:0;">
<div id="status">Procesando autorización de Twitch...</div>
<script>
(function() {
  const hash = window.location.hash ? window.location.hash.substring(1) : "";
  const params = new URLSearchParams(hash);
  const token = params.get("access_token");
  const error = params.get("error_description") || params.get("error");
  if (token) {
    fetch("/callback", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ access_token: token })
    }).then(() => {
      document.getElementById("status").innerText = "Twitch vinculado correctamente. Puedes cerrar esta pestaña.";
    }).catch(() => {
      document.getElementById("status").innerText = "Token recibido, pero falló el envío local.";
    });
  } else {
    document.getElementById("status").innerText = "No se recibió token: " + (error || "revisa el Redirect URI en Twitch.");
  }
})();
</script></body></html>"#;

        let deadline = std::time::Instant::now() + Duration::from_secs(180);
        while std::time::Instant::now() < deadline {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut buf = [0u8; 8192];
                    if let Ok(n) = stream.read(&mut buf) {
                        if n == 0 {
                            continue;
                        }
                        let req = String::from_utf8_lossy(&buf[..n]);
                        if req.starts_with("POST /callback") {
                            let body = req.split("\r\n\r\n").nth(1).unwrap_or("");
                            if let Ok(val) = serde_json::from_str::<serde_json::Value>(body) {
                                if let Some(raw_tok) = val.get("access_token").and_then(|v| v.as_str()) {
                                    let formatted = if raw_tok.starts_with("oauth:") {
                                        raw_tok.to_string()
                                    } else {
                                        format!("oauth:{}", raw_tok)
                                    };
                                    cfg_clone.oauth_token = formatted;
                                    let _ = write_settings_to_path(&db_path_clone, &cfg_clone);
                                    let _ = app_handle.emit("settings-updated", &cfg_clone);
                                    let ch = normalize_channel(&cfg_clone.twitch_channel);
                                    emit_twitch_state(&app_handle, !ch.is_empty(), &ch, "");
                                    emit_notification(
                                        &app_handle,
                                        "Twitch OAuth",
                                        "Token OAuth recibido y guardado.",
                                        "success",
                                    );
                                }
                            }
                            let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK";
                            let _ = stream.write_all(resp.as_bytes());
                            let _ = stream.flush();
                            break;
                        } else {
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                collector_html.len(),
                                collector_html
                            );
                            let _ = stream.write_all(resp.as_bytes());
                            let _ = stream.flush();
                        }
                    }
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(100));
                }
                Err(_) => {
                    thread::sleep(Duration::from_millis(150));
                }
            }
        }
    });

    Ok(())
}

#[tauri::command]
fn cmd_gtoken(
    app: AppHandle,
    state: State<'_, DbState>,
    username: String,
    delta: i64,
    reason: String,
) -> Result<i64, String> {
    let user = username.trim().to_lowercase();
    if user.is_empty() {
        return Err("Usuario vacío.".to_string());
    }
    let path = state
        .db_path
        .lock()
        .map_err(|e| format!("Error bloqueando ruta DB: {}", e))?
        .clone();
    let conn = open_db(&path)?;
    conn.execute(
        "INSERT INTO users (username, balance, total_requests) VALUES (?1, ?2, 0)
         ON CONFLICT(username) DO UPDATE SET balance = balance + ?2",
        params![user, delta],
    )
    .map_err(|e| format!("Error actualizando tokens: {}", e))?;

    let new_balance: i64 = conn
        .query_row(
            "SELECT balance FROM users WHERE username = ?1",
            params![user],
            |r| r.get(0),
        )
        .map_err(|e| format!("Error consultando balance: {}", e))?;

    conn.execute(
        "INSERT INTO token_logs (actor, target_user, delta, balance_after, reason)
         VALUES ('system', ?1, ?2, ?3, ?4)",
        params![user, delta, new_balance, reason],
    )
    .map_err(|e| format!("Error registrando log: {}", e))?;

    let _ = app.emit("db-updated", ());
    Ok(new_balance)
}

#[tauri::command]
fn cmd_redeem_song_with_token(
    app: AppHandle,
    state: State<'_, DbState>,
    username: String,
    song_query: String,
    cost: i64,
) -> Result<(), String> {
    let user = username.trim().to_lowercase();
    let query = song_query.trim().to_string();
    if user.is_empty() || query.is_empty() {
        return Err("Usuario o canción vacíos.".to_string());
    }
    let path = state
        .db_path
        .lock()
        .map_err(|e| format!("Error bloqueando ruta DB: {}", e))?
        .clone();
    let conn = open_db(&path)?;
    let balance: i64 = conn
        .query_row(
            "SELECT balance FROM users WHERE username = ?1",
            params![user],
            |r| r.get(0),
        )
        .unwrap_or(0);

    if balance < cost {
        return Err("Tokens insuficientes.".to_string());
    }

    let next_balance = balance - cost;
    conn.execute(
        "UPDATE users SET balance = ?1, total_requests = total_requests + 1 WHERE username = ?2",
        params![next_balance, user],
    )
    .map_err(|e| format!("Error descontando tokens: {}", e))?;

    conn.execute(
        "INSERT INTO song_requests (username, song_query, source_type, balance_at_request, status)
         VALUES (?1, ?2, 'TOKEN', ?3, 'PENDING')",
        params![user, query, next_balance],
    )
    .map_err(|e| format!("Error insertando solicitud: {}", e))?;

    conn.execute(
        "INSERT INTO top_songs (song_query, times_requested, last_requested_by)
         VALUES (?1, 1, ?2)
         ON CONFLICT(song_query) DO UPDATE SET
            times_requested = times_requested + 1,
            last_requested_by = ?2",
        params![query, user],
    )
    .map_err(|e| format!("Error actualizando top_songs: {}", e))?;

    let _ = app.emit("db-updated", ());
    Ok(())
}

#[tauri::command]
fn add_channel_points_song(
    app: AppHandle,
    state: State<'_, DbState>,
    username: String,
    song_query: String,
) -> Result<(), String> {
    let user = username.trim().to_lowercase();
    let query = song_query.trim().to_string();
    if user.is_empty() || query.is_empty() {
        return Err("Usuario o canción vacíos.".to_string());
    }
    let path = state
        .db_path
        .lock()
        .map_err(|e| format!("Error bloqueando ruta DB: {}", e))?
        .clone();
    let conn = open_db(&path)?;
    conn.execute(
        "INSERT INTO users (username, balance, total_requests) VALUES (?1, 0, 1)
         ON CONFLICT(username) DO UPDATE SET total_requests = total_requests + 1",
        params![user],
    )
    .map_err(|e| format!("Error actualizando usuario: {}", e))?;

    conn.execute(
        "INSERT INTO song_requests (username, song_query, source_type, balance_at_request, status)
         VALUES (?1, ?2, 'CHANNEL_POINTS', 0, 'PENDING')",
        params![user, query],
    )
    .map_err(|e| format!("Error insertando solicitud: {}", e))?;

    conn.execute(
        "INSERT INTO top_songs (song_query, times_requested, last_requested_by)
         VALUES (?1, 1, ?2)
         ON CONFLICT(song_query) DO UPDATE SET
            times_requested = times_requested + 1,
            last_requested_by = ?2",
        params![query, user],
    )
    .map_err(|e| format!("Error actualizando top_songs: {}", e))?;

    let _ = app.emit("db-updated", ());
    Ok(())
}

#[tauri::command]
fn claim_next_song(
    app: AppHandle,
    state: State<'_, DbState>,
) -> Result<Option<(String, String)>, String> {
    let path = state
        .db_path
        .lock()
        .map_err(|e| format!("Error bloqueando ruta DB: {}", e))?
        .clone();
    let cfg = read_settings_from_path(&path);
    if !cfg.playback_enabled {
        return Ok(None);
    }

    let conn = open_db(&path)?;
    conn.execute(
        "UPDATE song_requests SET status = 'PLAYED' WHERE status = 'PLAYING'",
        [],
    )
    .map_err(|e| format!("Error finalizando canción anterior: {}", e))?;

    let next: Option<(i64, String, String)> = conn
        .query_row(
            "SELECT id, song_query, username FROM song_requests WHERE status = 'PENDING' ORDER BY id ASC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();

    if let Some((id, song, user)) = next {
        conn.execute(
            "UPDATE song_requests SET status = 'PLAYING' WHERE id = ?1",
            params![id],
        )
        .map_err(|e| format!("Error actualizando canción: {}", e))?;
        let _ = app.emit("db-updated", ());
        return Ok(Some((song, user)));
    }

    let _ = app.emit("db-updated", ());
    Ok(None)
}

#[tauri::command]
fn pause_after_song_end(_state: State<'_, DbState>) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    send_windows_media_play_pause();
    Ok(())
}

#[tauri::command]
fn delete_test_record(
    app: AppHandle,
    state: State<'_, DbState>,
    table: String,
    id: i64,
) -> Result<(), String> {
    let safe_table = match table.as_str() {
        "song_requests" => "song_requests",
        "token_logs" => "token_logs",
        _ => return Err("Tabla no permitida.".to_string()),
    };
    let path = state
        .db_path
        .lock()
        .map_err(|e| format!("Error bloqueando ruta DB: {}", e))?
        .clone();
    let conn = open_db(&path)?;
    conn.execute(
        &format!("DELETE FROM {} WHERE id = ?1", safe_table),
        params![id],
    )
    .map_err(|e| format!("Error borrando registro: {}", e))?;
    let _ = app.emit("db-updated", ());
    Ok(())
}

#[tauri::command]
fn get_dashboard_data(
    state: State<'_, DbState>,
) -> Result<
    (
        Vec<serde_json::Value>,
        Vec<serde_json::Value>,
        Vec<serde_json::Value>,
        Vec<serde_json::Value>,
    ),
    String,
> {
    let path = state
        .db_path
        .lock()
        .map_err(|e| format!("Error bloqueando ruta DB: {}", e))?
        .clone();
    let conn = open_db(&path)?;

    let mut requests = Vec::new();
    {
        let mut stmt = conn
            .prepare("SELECT id, username, song_query, source_type, balance_at_request, status, created_at FROM song_requests ORDER BY id DESC LIMIT 100")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, i64>(0)?,
                    "username": r.get::<_, String>(1)?,
                    "song_query": r.get::<_, String>(2)?,
                    "source_type": r.get::<_, String>(3)?,
                    "balance_at_request": r.get::<_, i64>(4)?,
                    "status": r.get::<_, String>(5)?,
                    "created_at": r.get::<_, String>(6)?,
                }))
            })
            .map_err(|e| e.to_string())?;
        for row in rows.flatten() {
            requests.push(row);
        }
    }

    let mut top_songs = Vec::new();
    {
        let mut stmt = conn
            .prepare("SELECT song_query, times_requested, last_requested_by FROM top_songs ORDER BY times_requested DESC LIMIT 25")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(serde_json::json!({
                    "song_query": r.get::<_, String>(0)?,
                    "times_requested": r.get::<_, i64>(1)?,
                    "last_requested_by": r.get::<_, String>(2)?,
                }))
            })
            .map_err(|e| e.to_string())?;
        for row in rows.flatten() {
            top_songs.push(row);
        }
    }

    let mut top_users = Vec::new();
    {
        let mut stmt = conn
            .prepare("SELECT username, balance, total_requests FROM users ORDER BY balance DESC, total_requests DESC LIMIT 25")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(serde_json::json!({
                    "username": r.get::<_, String>(0)?,
                    "balance": r.get::<_, i64>(1)?,
                    "total_requests": r.get::<_, i64>(2)?,
                }))
            })
            .map_err(|e| e.to_string())?;
        for row in rows.flatten() {
            top_users.push(row);
        }
    }

    let mut logs = Vec::new();
    {
        let mut stmt = conn
            .prepare("SELECT actor, target_user, delta, balance_after, reason, created_at FROM token_logs ORDER BY id DESC LIMIT 100")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(serde_json::json!({
                    "actor": r.get::<_, String>(0)?,
                    "target_user": r.get::<_, String>(1)?,
                    "delta": r.get::<_, i64>(2)?,
                    "balance_after": r.get::<_, i64>(3)?,
                    "reason": r.get::<_, String>(4)?,
                    "created_at": r.get::<_, String>(5)?,
                }))
            })
            .map_err(|e| e.to_string())?;
        for row in rows.flatten() {
            logs.push(row);
        }
    }

    Ok((requests, top_songs, top_users, logs))
}

#[tauri::command]
fn ping_test() -> String {
    "pong".to_string()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            focus_main_window(app);
        }))
        .setup(|app| {
            let mut db_file = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| PathBuf::from("."));
            let _ = std::fs::create_dir_all(&db_file);
            db_file.push("songrequest.db");
            let _ = open_db(&db_file);
            app.manage(DbState {
                db_path: Mutex::new(db_file.clone()),
            });

            let app_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                check_updates_silently(app_handle, None).await;
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_build_info,
            get_settings,
            save_settings,
            get_twitch_indicator_state,
            logout_twitch,
            open_twitch_oauth_browser,
            cmd_gtoken,
            cmd_redeem_song_with_token,
            add_channel_points_song,
            claim_next_song,
            pause_after_song_end,
            delete_test_record,
            get_dashboard_data,
            ping_test,
        ])
        .run(tauri::generate_context!())
        .expect("Error ejecutando la aplicación Tauri");
}
'@

[System.IO.File]::WriteAllText((Resolve-Path "src-tauri\src\lib.rs"), $code, (New-Object System.Text.UTF8Encoding($false)))
cargo check --manifest-path "src-tauri\Cargo.toml" --message-format=short