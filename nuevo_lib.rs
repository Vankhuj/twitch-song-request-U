use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};

pub struct DbState {
    pub db_path: Mutex<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub playback_enabled: bool,
    pub twitch_channel: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            playback_enabled: true,
            twitch_channel: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TwitchIndicatorState {
    pub connected: bool,
    pub channel: String,
    pub error_message: Option<String>,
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

fn read_settings_from_path(_path: &PathBuf) -> AppSettings {
    AppSettings::default()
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
pub fn get_app_build_info(_app: AppHandle) -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
pub fn get_settings(state: State<'_, DbState>) -> Result<AppSettings, String> {
    let path = state
        .db_path
        .lock()
        .map_err(|e| format!("Error bloqueando ruta DB: {}", e))?
        .clone();
    Ok(read_settings_from_path(&path))
}

#[tauri::command]
pub fn save_settings(
    app: AppHandle,
    _state: State<'_, DbState>,
    _cfg: AppSettings,
) -> Result<(), String> {
    let _ = app.emit("settings-updated", ());
    Ok(())
}

#[tauri::command]
pub fn get_twitch_indicator_state(_state: State<'_, DbState>) -> Result<TwitchIndicatorState, String> {
    Ok(TwitchIndicatorState {
        connected: false,
        channel: String::new(),
        error_message: None,
    })
}

#[tauri::command]
pub fn logout_twitch(app: AppHandle, _state: State<'_, DbState>) -> Result<(), String> {
    emit_twitch_state(&app, false, "", "");
    Ok(())
}

#[tauri::command]
pub fn open_twitch_oauth_browser(_app: AppHandle) -> Result<(), String> {
    Ok(())
}

#[tauri::command]
pub fn cmd_gtoken(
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
pub fn cmd_redeem_song_with_token(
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
pub fn add_channel_points_song(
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
pub fn claim_next_song(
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
pub fn pause_after_song_end(_state: State<'_, DbState>) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    send_windows_media_play_pause();
    Ok(())
}

#[tauri::command]
pub fn delete_test_record(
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
pub fn get_dashboard_data(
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
        ])
        .run(tauri::generate_context!())
        .expect("Error ejecutando la aplicación Tauri");
}