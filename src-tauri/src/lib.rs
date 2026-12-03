const DEFAULT_TWITCH_CLIENT_ID: &str = "gc160qcrv03a9bjocr6v8ihkvo5v20";
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

pub struct DbState {
    pub db_path: Mutex<PathBuf>,
}

type OutgoingSender = std::sync::mpsc::Sender<String>;

pub struct ChatController {
    pub tx: Mutex<Option<OutgoingSender>>,
    pub known_users: Mutex<BTreeSet<String>>,
    pub generation: Mutex<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub playback_enabled: bool,
    pub twitch_channel: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub oauth_token: String,
    #[serde(default = "default_song_cost")]
    pub song_cost: i64,
    #[serde(default = "default_gift_sub_threshold")]
    pub gift_sub_threshold: i64,
    #[serde(default = "default_gift_sub_tokens")]
    pub gift_sub_tokens: i64,
}

fn default_song_cost() -> i64 {
    1
}
fn default_gift_sub_threshold() -> i64 { 1 }
fn default_gift_sub_tokens() -> i64 { 1 }

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            playback_enabled: true,
            twitch_channel: String::new(),
            client_id: String::new(),
            redirect_uri: "http://localhost:3000".to_string(),
            oauth_token: String::new(),
            song_cost: 1,
            gift_sub_threshold: 1,
            gift_sub_tokens: 1,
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
    let _ = conn.execute("ALTER TABLE users ADD COLUMN total_requests INTEGER NOT NULL DEFAULT 0", []);
    Ok(conn)
}

fn settings_file_path(db_path: &PathBuf) -> PathBuf {
    let mut p = db_path
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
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
            if parsed.song_cost < 0 {
                parsed.song_cost = 0;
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
    let json = serde_json::to_string_pretty(cfg)
        .map_err(|e| format!("Error serializando configuraciÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â³n: {}", e))?;
    fs::write(&cfg_path, json).map_err(|e| format!("Error guardando configuraciÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â³n: {}", e))?;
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
        return Err("Host y puerto invÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¡lidos en Redirect URI.".to_string());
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
    raw.trim()
        .trim_start_matches('#')
        .trim_start_matches('@')
        .to_lowercase()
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

fn send_chat_message(app: &AppHandle, text: &str) {
    if let Some(ctrl) = app.try_state::<ChatController>() {
        if let Ok(guard) = ctrl.tx.lock() {
            if let Some(ref sender) = *guard {
                let _ = sender.send(text.to_string());
            }
        }
    }
}

fn record_known_user(app: &AppHandle, username: &str) {
    let clean = normalize_channel(username);
    if clean.is_empty() {
        return;
    }
    if let Some(ctrl) = app.try_state::<ChatController>() {
        if let Ok(mut set) = ctrl.known_users.lock() {
            set.insert(clean);
        }
    }
}

fn apply_token_delta(
    db_path: &PathBuf,
    actor: &str,
    target_user: &str,
    delta: i64,
    reason: &str,
) -> Result<i64, String> {
    let user = normalize_channel(target_user);
    if user.is_empty() {
        return Err("Usuario vacÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â­o.".to_string());
    }
    let conn = open_db(db_path)?;
    conn.execute(
        "INSERT INTO users (username, balance, total_requests) VALUES (?1, ?2, 0)
         ON CONFLICT(username) DO UPDATE SET balance = MAX(0, balance + ?2)",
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
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![actor, user, delta, new_balance, reason],
    )
    .map_err(|e| format!("Error registrando log: {}", e))?;

    Ok(new_balance)
}

fn get_user_balance(db_path: &PathBuf, username: &str) -> Result<i64, String> {
    let user = normalize_channel(username);
    let conn = open_db(db_path)?;
    let balance: i64 = conn
        .query_row(
            "SELECT balance FROM users WHERE username = ?1",
            params![user],
            |r| r.get(0),
        )
        .unwrap_or(0);
    Ok(balance)
}

fn redeem_song_internal(
    db_path: &PathBuf,
    username: &str,
    song_query: &str,
    cost: i64,
) -> Result<i64, String> {
    let user = normalize_channel(username);
    let query = song_query.trim().to_string();
    if user.is_empty() || query.is_empty() {
        return Err("Debes escribir el nombre de la canciÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â³n. Ejemplo: !song Aurora - The Seed".to_string());
    }

    let conn = open_db(db_path)?;
    let balance: i64 = conn
        .query_row(
            "SELECT balance FROM users WHERE username = ?1",
            params![user],
            |r| r.get(0),
        )
        .unwrap_or(0);

    if cost > 0 && balance < cost {
        return Err(format!(
            "@{} no tienes tokens suficientes (tienes {}, necesitas {}).",
            user, balance, cost
        ));
    }

    let next_balance = if cost > 0 { balance - cost } else { balance };

    conn.execute(
        "INSERT INTO users (username, balance, total_requests) VALUES (?1, ?2, 1)
         ON CONFLICT(username) DO UPDATE SET balance = ?2, total_requests = total_requests + 1",
        params![user, next_balance],
    )
    .map_err(|e| format!("Error actualizando usuario: {}", e))?;

    conn.execute(
        "INSERT INTO song_requests (username, song_query, source_type, balance_at_request, status)
         VALUES (?1, ?2, 'CHAT', ?3, 'PENDING')",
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

    Ok(next_balance)
}

fn get_pending_queue_formatted(db_path: &PathBuf) -> Result<String, String> {
    let conn = open_db(db_path)?;
    let mut stmt = conn
        .prepare("SELECT song_query FROM song_requests WHERE status = 'PENDING' ORDER BY id ASC LIMIT 20")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?;

    let mut items = Vec::new();
    for (idx, row) in rows.flatten().enumerate() {
        items.push(format!("{} {}", idx + 1, row.trim()));
    }

    if items.is_empty() {
        Ok("Sin solicitudes".to_string())
    } else {
        Ok(items.join(" | "))
    }
}

fn parse_irc_privmsg(line: &str) -> Option<(String, bool, String)> {
    // Formato con tags: @badge-info=...;badges=broadcaster/1;... :usuario!usuario@usuario.tmi.twitch.tv PRIVMSG #canal :mensaje
    let mut rest = line.trim();
    let mut is_privileged = false;

    if rest.starts_with('@') {
        if let Some((tags, after_tags)) = rest.split_once(' ') {
            for tag in tags.trim_start_matches('@').split(';') {
                if let Some((k, v)) = tag.split_once('=') {
                    if k == "badges" && (v.contains("broadcaster/") || v.contains("moderator/")) {
                        is_privileged = true;
                    }
                    if k == "mod" && v == "1" {
                        is_privileged = true;
                    }
                }
            }
            rest = after_tags.trim();
        }
    }

    if !rest.starts_with(':') {
        return None;
    }
    let (prefix, after_prefix) = rest[1..].split_once(' ')?;
    let username = prefix.split('!').next()?.trim().to_lowercase();
    if username == "broadcaster" {
        is_privileged = true;
    }

    let (_, msg_part) = after_prefix.split_once("PRIVMSG ")?;
    let (_, message) = msg_part.split_once(" :")?;
    Some((username, is_privileged, message.trim().to_string()))
}

fn handle_chat_command(
    app: &AppHandle,
    db_path: &PathBuf,
    channel: &str,
    sender_user: &str,
    is_privileged: bool,
    message: &str,
) -> Option<String> {
    record_known_user(app, sender_user);
    let trimmed = message.trim();
    if !trimmed.starts_with('!') {
        return None;
    }

    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let cmd = parts.next().unwrap_or("").to_lowercase();
    let arg = parts.next().unwrap_or("").trim();

    match cmd.as_str() {
        "!song" => {
            let cfg = read_settings_from_path(db_path);
            match redeem_song_internal(db_path, sender_user, arg, cfg.song_cost) {
                Ok(new_bal) => {
                    let _ = app.emit("db-updated", ());
                    Some(format!(
                        "@{} canciÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â³n agregada a la cola: \"{}\" (tokens restantes: {}).",
                        sender_user, arg, new_bal
                    ))
                }
                Err(err_msg) => Some(err_msg),
            }
        }
        "!saldo" => {
            let bal = get_user_balance(db_path, sender_user).unwrap_or(0);
            Some(format!("@{} tienes {} tokens.", sender_user, bal))
        }
        "!c" => {
            match get_pending_queue_formatted(db_path) {
                Ok(list) => Some(list),
                Err(_) => Some("Sin solicitudes".to_string()),
            }
        }
        "!gt" => {
            if !is_privileged && sender_user != channel {
                return Some(format!(
                    "@{} solo el streamer o moderadores pueden usar !gt.",
                    sender_user
                ));
            }
            let mut gt_parts = arg.split_whitespace();
            let raw_target = gt_parts.next().unwrap_or("");
            let raw_amount = gt_parts.next().unwrap_or("1");
            let target = normalize_channel(raw_target);
            if target.is_empty() {
                return Some("Uso: !gt @usuario cantidad".to_string());
            }
            let delta: i64 = match raw_amount.parse() {
                Ok(n) if n != 0 => n,
                _ => return Some("Cantidad invÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¡lida. Ejemplo: !gt @usuario 1".to_string()),
            };

            record_known_user(app, &target);
            match apply_token_delta(db_path, sender_user, &target, delta, "chat_gt") {
                Ok(new_bal) => {
                    let _ = app.emit("db-updated", ());
                    Some(format!(
                        "Se han otorgado {} token(s) a @{}. Nuevo saldo: {}.",
                        delta, target, new_bal
                    ))
                }
                Err(e) => Some(format!("Error otorgando tokens: {}", e)),
            }
        }
        _ => None,
    }
}

fn start_twitch_chat_worker(app: AppHandle, db_path: PathBuf) {
    let cfg = read_settings_from_path(&db_path);
    let channel = normalize_channel(&cfg.twitch_channel);
    let raw_token = cfg.oauth_token.trim().to_string();

    if channel.is_empty() || raw_token.is_empty() {
        emit_twitch_state(&app, false, &channel, "");
        return;
    }

    let irc_pass = if raw_token.starts_with("oauth:") {
        raw_token.clone()
    } else {
        format!("oauth:{}", raw_token)
    };

    let gen_id = if let Some(ctrl) = app.try_state::<ChatController>() {
        let mut g = ctrl.generation.lock().unwrap();
        *g += 1;
        *g
    } else {
        return;
    };

    let (tx, rx) = std::sync::mpsc::channel::<String>();
    if let Some(ctrl) = app.try_state::<ChatController>() {
        if let Ok(mut guard) = ctrl.tx.lock() {
            *guard = Some(tx);
        }
    }

    thread::spawn(move || {
        let connect_result = (|| -> Result<(), String> {
            let tcp = TcpStream::connect("irc.chat.twitch.tv:6697")
                .map_err(|e| format!("Error conectando TCP a Twitch IRC: {}", e))?;
            let _ = tcp.set_read_timeout(Some(Duration::from_millis(250)));

            let connector = native_tls::TlsConnector::new()
                .map_err(|e| format!("Error iniciando TLS: {}", e))?;
            let mut tls_stream = connector
                .connect("irc.chat.twitch.tv", tcp)
                .map_err(|e| format!("Error handshake TLS con Twitch: {}", e))?;

            let init_cmds = format!(
                "CAP REQ :twitch.tv/tags twitch.tv/commands\r\nPASS {}\r\nNICK {}\r\nJOIN #{}\r\n",
                irc_pass, channel, channel
            );
            tls_stream
                .write_all(init_cmds.as_bytes())
                .map_err(|e| format!("Error autenticando en IRC: {}", e))?;
            let _ = tls_stream.flush();

            emit_twitch_state(&app, true, &channel, "");
            emit_notification(
                &app,
                "Twitch Chat",
                &format!("Conectado al chat de #{}", channel),
                "success",
            );

            let mut read_buf = String::new();
            let mut chunk = [0u8; 4096];

            loop {
                // Verificar si se iniciÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â³ una nueva conexiÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â³n
                if let Some(ctrl) = app.try_state::<ChatController>() {
                    if let Ok(g) = ctrl.generation.lock() {
                        if *g != gen_id {
                            break;
                        }
                    }
                }

                // Enviar mensajes salientes en cola
                while let Ok(msg_out) = rx.try_recv() {
                    let wire = format!("PRIVMSG #{} :{}\r\n", channel, msg_out);
                    let _ = tls_stream.write_all(wire.as_bytes());
                    let _ = tls_stream.flush();
                }

                // Leer mensajes entrantes
                match tls_stream.read(&mut chunk) {
                    Ok(0) => {
                        return Err("ConexiÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â³n cerrada por Twitch IRC.".to_string());
                    }
                    Ok(n) => {
                        read_buf.push_str(&String::from_utf8_lossy(&chunk[..n]));
                        while let Some(pos) = read_buf.find("\r\n") {
                            let line = read_buf[..pos].to_string();
                            read_buf.drain(..pos + 2);

                            if line.starts_with("PING") {
                                let pong = line.replacen("PING", "PONG", 1);
                                let _ = tls_stream.write_all(format!("{}\r\n", pong).as_bytes());
                                let _ = tls_stream.flush();
                                continue;
                            }

                            if line.contains("Login authentication failed") {
                                return Err("Token OAuth invÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¡lido o expirado en Twitch.".to_string());
                            }

                            if let Some((user, is_priv, text)) = parse_irc_privmsg(&line) {
                                if let Some(reply) = handle_chat_command(
                                    &app,
                                    &db_path,
                                    &channel,
                                    &user,
                                    is_priv,
                                    &text,
                                ) {
                                    let wire = format!("PRIVMSG #{} :{}\r\n", channel, reply);
                                    let _ = tls_stream.write_all(wire.as_bytes());
                                    let _ = tls_stream.flush();
                                }
                            }
                        }
                    }
                    Err(ref e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            || e.kind() == std::io::ErrorKind::TimedOut =>
                    {
                        thread::sleep(Duration::from_millis(50));
                    }
                    Err(e) => {
                        return Err(format!("Error leyendo de Twitch IRC: {}", e));
                    }
                }
            }
            Ok(())
        })();

        if let Err(err_msg) = connect_result {
            emit_twitch_state(&app, false, &channel, &err_msg);
            emit_notification(&app, "Twitch Chat", &err_msg, "error");
        }
    });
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
    if let Err(err) = write_settings_to_path(&path, &cfg) {
        emit_notification(&app, "Guardar configuraciÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â³n", &err, "error");
        return Err(err);
    }
    let _ = app.emit("settings-updated", &cfg);
    emit_notification(&app, "Guardar configuraciÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â³n", "Guardado con ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â©xito", "success");
    start_twitch_chat_worker(app, path);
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

    if let Some(ctrl) = app.try_state::<ChatController>() {
        if let Ok(mut g) = ctrl.generation.lock() {
            *g += 1;
        }
        if let Ok(mut tx) = ctrl.tx.lock() {
            *tx = None;
        }
    }

    let _ = app.emit("settings-updated", &cfg);
    emit_twitch_state(&app, false, "", "");
    emit_notification(&app, "Twitch", "SesiÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â³n de Twitch cerrada.", "info");
    Ok(())
}

#[tauri::command]
fn get_known_users(
    state: State<'_, DbState>,
    chat_ctrl: State<'_, ChatController>,
) -> Result<Vec<String>, String> {
    let mut all = BTreeSet::new();
    if let Ok(guard) = chat_ctrl.known_users.lock() {
        for u in guard.iter() {
            all.insert(u.clone());
        }
    }
    let path = state
        .db_path
        .lock()
        .map_err(|e| format!("Error bloqueando ruta DB: {}", e))?
        .clone();
    if let Ok(conn) = open_db(&path) {
        if let Ok(mut stmt) = conn.prepare("SELECT username FROM users ORDER BY username ASC") {
            if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                for u in rows.flatten() {
                    let clean = normalize_channel(&u);
                    if !clean.is_empty() {
                        all.insert(clean);
                    }
                }
            }
        }
    }
    Ok(all.into_iter().collect())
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
    let scopes = "chat:read+chat:edit+channel:read:subscriptions+bits:read+moderator:read:followers";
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
        "Se abriÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â³ el navegador para autorizar en Twitch.",
        "info",
    );

    let app_handle = app.clone();
    let db_path_clone = path.clone();
    let mut cfg_clone = cfg.clone();

    thread::spawn(move || {
        let collector_html = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>Vinculando Twitch...</title></head>
<body style="font-family:sans-serif;background:#12131a;color:#f3f4f6;display:flex;align-items:center;justify-content:center;height:100vh;margin:0;">
<div id="status">Procesando autorizaciÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â³n de Twitch...</div>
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
      document.getElementById("status").innerText = "Twitch vinculado correctamente. Puedes cerrar esta pestaÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â±a.";
    }).catch(() => {
      document.getElementById("status").innerText = "Token recibido, pero fallÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â³ el envÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â­o local.";
    });
  } else {
    document.getElementById("status").innerText = "No se recibiÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â³ token: " + (error || "revisa el Redirect URI en Twitch.");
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
                                    emit_notification(
                                        &app_handle,
                                        "Twitch OAuth",
                                        "Token OAuth recibido y guardado.",
                                        "success",
                                    );
                                    start_twitch_chat_worker(app_handle.clone(), db_path_clone.clone());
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
    let user = normalize_channel(&username);
    if user.is_empty() {
        return Err("Usuario vacÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â­o.".to_string());
    }
    let path = state
        .db_path
        .lock()
        .map_err(|e| format!("Error bloqueando ruta DB: {}", e))?
        .clone();

    record_known_user(&app, &user);
    let new_balance = apply_token_delta(&path, "system", &user, delta, &reason)?;

    let _ = app.emit("db-updated", ());
    send_chat_message(
        &app,
        &format!(
            "Se han otorgado {} token(s) a @{}. Nuevo saldo: {}.",
            delta, user, new_balance
        ),
    );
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
    let path = state
        .db_path
        .lock()
        .map_err(|e| format!("Error bloqueando ruta DB: {}", e))?
        .clone();
    record_known_user(&app, &username);
    let _ = redeem_song_internal(&path, &username, &song_query, cost)?;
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
    let user = normalize_channel(&username);
    let query = song_query.trim().to_string();
    if user.is_empty() || query.is_empty() {
        return Err("Usuario o canciÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â³n vacÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â­os.".to_string());
    }
    record_known_user(&app, &user);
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
    .map_err(|e| format!("Error finalizando canciÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â³n anterior: {}", e))?;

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
        .map_err(|e| format!("Error actualizando canciÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â³n: {}", e))?;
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
            app.manage(ChatController {
                tx: Mutex::new(None),
                known_users: Mutex::new(BTreeSet::new()),
                generation: Mutex::new(0),
            });

            let app_handle = app.handle().clone();
            let db_for_chat = db_file.clone();
            start_twitch_chat_worker(app_handle.clone(), db_for_chat);

            tauri::async_runtime::spawn(async move {
                check_updates_silently(app_handle, None).await;
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            open_media_target,
            windows_media_control,
            lookup_song_metadata,
            get_app_build_info,
            get_settings,
            save_settings,
            get_twitch_indicator_state,
            logout_twitch,
            get_known_users,
            open_twitch_oauth_browser,
            cmd_gtoken,
            cmd_redeem_song_with_token,
            add_channel_points_song,
            claim_next_song,
            pause_after_song_end,
            delete_test_record,
            get_dashboard_data, minimize_window, close_window
        ])
        .run(tauri::generate_context!())
        .expect("Error ejecutando la aplicaciÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â³n Tauri");
}

#[tauri::command]
fn minimize_window(window: tauri::Window) -> Result<(), String> {
    window.minimize().map_err(|e| e.to_string())
}

#[tauri::command]
fn close_window(window: tauri::Window) -> Result<(), String> {
    window.close().map_err(|e| e.to_string())
}











// === SR_MEDIA_ENGINE_START ===
fn url_encode_q(q: &str) -> String {
    q.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b' ' => "%20".to_string(),
            _ => format!("%{:02X}", b),
        })
        .collect()
}

fn extract_json_str(json: &str, key: &str) -> Option<String> {
    let pattern = format!("\"{}\":\"", key);
    let start = json.find(&pattern)? + pattern.len();
    let rest = &json[start..];
    let mut out = String::new();
    let mut escaped = false;
    for ch in rest.chars() {
        if escaped {
            match ch {
                'n' => out.push(' '),
                'r' | 't' => {}
                _ => out.push(ch),
            }
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return Some(out);
        } else {
            out.push(ch);
        }
    }
    None
}

fn fetch_clean_meta_and_id(query: &str) -> (String, String, String) {
    let encoded = url_encode_q(query.trim());
    let url = format!("https://itunes.apple.com/search?term={}&entity=song&limit=1", encoded);
    if let Ok(resp) = ureq::get(&url)
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64)")
        .timeout(std::time::Duration::from_secs(3))
        .call()
    {
        if let Ok(body) = resp.into_string() {
            let track = extract_json_str(&body, "trackName").unwrap_or_default();
            let artist = extract_json_str(&body, "artistName").unwrap_or_default();
            let track_url = extract_json_str(&body, "trackViewUrl").unwrap_or_default();
            return (track, artist, track_url);
        }
    }
    (String::new(), String::new(), String::new())
}

fn fetch_clean_meta(query: &str) -> (String, String) {
    let (t, a, _) = fetch_clean_meta_and_id(query);
    (t, a)
}

fn extract_track_ids(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for needle in ["spotify:track:", "/track/", "track%2F", "track%3A"] {
        let mut offset = 0;
        while let Some(pos) = text[offset..].find(needle) {
            let abs = offset + pos + needle.len();
            if abs + 22 <= text.len() {
                let candidate = &text[abs..abs + 22];
                if candidate.chars().all(|c| c.is_ascii_alphanumeric()) {
                    out.push((abs, candidate.to_string()));
                }
            }
            offset = abs;
        }
    }
    out
}
fn resolve_spotify_track_uri(query: &str, artist_hint: &str) -> Option<String> {
    let clean_q = query.replace('+', " ").trim().to_string();
    let full_q = if artist_hint.trim().is_empty() {
        clean_q.clone()
    } else {
        format!("{} {}", clean_q, artist_hint.trim())
    };

    let (meta_title, meta_artist, itunes_url) = fetch_clean_meta_and_id(&full_q);

    // 1. Resolución directa y 100% confiable vía Odesli (api.song.link) usando el trackViewUrl oficial de Apple Music/iTunes
    if !itunes_url.is_empty() {
        let odesli = format!("https://api.song.link/v1-alpha.1/links?url={}", url_encode_q(&itunes_url));
        if let Ok(resp) = ureq::get(&odesli)
            .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64)")
            .timeout(std::time::Duration::from_secs(4))
            .call()
        {
            if let Ok(body) = resp.into_string() {
                let candidates = extract_track_ids(&body);
                if let Some((_, id)) = candidates.first() {
                    return Some(format!("spotify:track:{}", id));
                }
            }
        }
    }

    // 2. Fallback secundario si Odesli no tuviera el enlace indexado
    let effective_title = if !meta_title.is_empty() { meta_title } else { clean_q };
    let effective_artist = if !artist_hint.trim().is_empty() {
        artist_hint.trim().to_string()
    } else {
        meta_artist
    };
    let strict_query = if effective_artist.is_empty() {
        effective_title
    } else {
        format!("{} {}", effective_title, effective_artist)
    };
    let encoded = url_encode_q(&strict_query);
    let url = format!("https://open.spotify.com/search/{}/tracks", encoded);
    if let Ok(resp) = ureq::get(&url)
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64)")
        .timeout(std::time::Duration::from_secs(4))
        .call()
    {
        if let Ok(body) = resp.into_string() {
            let candidates = extract_track_ids(&body);
            if let Some((_, id)) = candidates.first() {
                return Some(format!("spotify:track:{}", id));
            }
        }
    }

    None
}

#[tauri::command]
fn lookup_song_metadata(query: String) -> Result<String, String> {
    let (track, artist) = fetch_clean_meta(&query);
    if !artist.is_empty() || !track.is_empty() {
        return Ok(format!(
            r#"{{"title":"{}","artist":"{}"}}"#,
            track.replace('"', "\\\""),
            artist.replace('"', "\\\"")
        ));
    }
    Ok(r#"{"title":"","artist":""}"#.to_string())
}

#[tauri::command]
fn open_media_target(target: String, browser: String, autoplay: Option<bool>, artist: Option<String>) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, SetForegroundWindow, SHOW_WINDOW_CMD, SW_SHOWNOACTIVATE,
        };

        fn to_wide(s: &str) -> Vec<u16> {
            OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
        }

        let should_play = autoplay.unwrap_or(false);
        let artist_hint = artist.unwrap_or_default();

        let (final_target, resolved_exact_track) = if target.starts_with("spotify:search:") && should_play {
            let raw_q = target.trim_start_matches("spotify:search:");
            let decoded_q = raw_q.replace("%20", " ").replace('+', " ");
            match resolve_spotify_track_uri(&decoded_q, &artist_hint) {
                Some(uri) => (uri, true),
                None => (target.clone(), false),
            }
        } else {
            (target.clone(), target.starts_with("spotify:track:"))
        };

        let op = to_wide("open");
        let exe_name = match browser.as_str() {
            "brave" if !final_target.starts_with("spotify:") => Some("brave.exe"),
            "chrome" if !final_target.starts_with("spotify:") => Some("chrome.exe"),
            "edge" if !final_target.starts_with("spotify:") => Some("msedge.exe"),
            "firefox" if !final_target.starts_with("spotify:") => Some("firefox.exe"),
            "opera" if !final_target.starts_with("spotify:") => Some("opera.exe"),
            "vivaldi" if !final_target.starts_with("spotify:") => Some("vivaldi.exe"),
            _ => None,
        };

        let prev_hwnd = unsafe { GetForegroundWindow() };
        let show_cmd: SHOW_WINDOW_CMD = SW_SHOWNOACTIVATE;

        // Pausar la pista anterior solo si ya tenemos el spotify:track: exacto listo para reemplazarla
        if should_play && resolved_exact_track {
            if let Ok(op_mgr) = windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager::RequestAsync() {
                if let Ok(mgr) = op_mgr.get() {
                    if let Ok(session) = mgr.GetCurrentSession() {
                        let _ = session.TryPauseAsync().and_then(|a| a.get());
                    }
                }
            }
        }

        unsafe {
            let mut launched = false;
            if let Some(bin) = exe_name {
                let file_w = to_wide(bin);
                let params_w = to_wide(&final_target);
                let res = ShellExecuteW(
                    None,
                    PCWSTR(op.as_ptr()),
                    PCWSTR(file_w.as_ptr()),
                    PCWSTR(params_w.as_ptr()),
                    PCWSTR::null(),
                    show_cmd,
                );
                if (res.0 as isize) > 32 {
                    launched = true;
                }
            }

            if !launched {
                let target_w = to_wide(&final_target);
                ShellExecuteW(
                    None,
                    PCWSTR(op.as_ptr()),
                    PCWSTR(target_w.as_ptr()),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    show_cmd,
                );
            }

            if !prev_hwnd.is_invalid() {
                let _ = SetForegroundWindow(prev_hwnd);
            }
        }

        if should_play && final_target.starts_with("spotify:") {
            let prev_raw = prev_hwnd.0 as isize;
            std::thread::spawn(move || {
                for delay in [250u64, 700u64, 1200u64] {
                    std::thread::sleep(std::time::Duration::from_millis(delay));
                    unsafe {
                        let hwnd = windows::Win32::Foundation::HWND(prev_raw as *mut core::ffi::c_void);
                        if !hwnd.is_invalid() {
                            let _ = SetForegroundWindow(hwnd);
                        }
                    }
                }
                if resolved_exact_track {
                    for _ in 0..3 {
                        if let Ok(op) = windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager::RequestAsync() {
                            if let Ok(mgr) = op.get() {
                                if let Ok(session) = mgr.GetCurrentSession() {
                                    if let Ok(pb) = session.GetPlaybackInfo() {
                                        if let Ok(status) = pb.PlaybackStatus() {
                                            if status != windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing {
                                                let _ = session.TryPlayAsync().and_then(|a| a.get());
                                            } else {
                                                break;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_millis(500));
                    }
                }
            });
        }

        return Ok(final_target);
    }
    #[cfg(not(target_os = "windows"))]
    Ok(target)
}

fn get_top_youtube_window_title() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        use std::sync::Mutex;
        use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, IsWindowVisible};

        static TOP_YT_TITLE: Mutex<Option<String>> = Mutex::new(None);
        if let Ok(mut guard) = TOP_YT_TITLE.lock() {
            *guard = None;
        }

        unsafe extern "system" fn enum_cb(hwnd: HWND, _: LPARAM) -> BOOL {
            if !IsWindowVisible(hwnd).as_bool() {
                return BOOL(1);
            }
            let mut buf = [0u16; 512];
            let len = GetWindowTextW(hwnd, &mut buf);
            if len > 0 {
                let raw = String::from_utf16_lossy(&buf[..len as usize]);
                let lower = raw.to_lowercase();
                if lower.contains("youtube")
                    && !lower.contains("tiktok")
                    && !lower.contains("twitch")
                    && !lower.contains("song request")
                    && !lower.contains("shorts")
                {
                    let clean = raw
                        .replace(" - YouTube - Google Chrome", "")
                        .replace(" - YouTube - Brave", "")
                        .replace(" - YouTube - Microsoft​ Edge", "")
                        .replace(" - YouTube - Microsoft Edge", "")
                        .replace(" - YouTube - Mozilla Firefox", "")
                        .replace(" - YouTube - Opera", "")
                        .replace(" - YouTube - Vivaldi", "")
                        .replace(" - YouTube", "")
                        .trim()
                        .to_string();

                    let clean_lower = clean.to_lowercase();
                    if !clean.is_empty() && clean_lower != "youtube" && clean_lower != "home" {
                        if let Ok(mut guard) = TOP_YT_TITLE.lock() {
                            *guard = Some(clean);
                        }
                        return BOOL(0);
                    }
                }
            }
            BOOL(1)
        }

        unsafe {
            let _ = EnumWindows(Some(enum_cb), LPARAM(0));
        }
        return TOP_YT_TITLE.lock().ok().and_then(|g| g.clone());
    }
    #[cfg(not(target_os = "windows"))]
    None
}
#[tauri::command]
fn windows_media_control(action: String, platform: Option<String>, expected_title: Option<String>) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        use windows::Media::Control::{
            GlobalSystemMediaTransportControlsSession,
            GlobalSystemMediaTransportControlsSessionManager,
            GlobalSystemMediaTransportControlsSessionPlaybackStatus,
        };

        let empty_json = r#"{"playing":false,"paused":false,"title":"","artist":"","pos":0,"end":0}"#.to_string();
        let target_platform = platform.unwrap_or_default().trim().to_lowercase();
        if target_platform != "spotify" && target_platform != "youtube" {
            return Ok(empty_json);
        }

        let exp_title = expected_title.unwrap_or_default().trim().to_lowercase();

        let mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
            .map_err(|e| e.to_string())?
            .get()
            .map_err(|e| e.to_string())?;

        let top_yt_win = if target_platform == "youtube" {
            get_top_youtube_window_title()
        } else {
            None
        };
        let top_yt_norm = top_yt_win.as_ref().map(|s| s.to_lowercase()).unwrap_or_default();

        let mut chosen_session: Option<GlobalSystemMediaTransportControlsSession> = None;
        let mut best_score: i32 = -1;

        if let Ok(sessions) = mgr.GetSessions() {
            for i in 0..sessions.Size().unwrap_or(0) {
                if let Ok(s) = sessions.GetAt(i) {
                    let app_id = s
                        .SourceAppUserModelId()
                        .map(|h| h.to_string().to_lowercase())
                        .unwrap_or_default();

                    if target_platform == "spotify" {
                        if app_id.contains("spotify") {
                            chosen_session = Some(s);
                            break;
                        }
                    } else if target_platform == "youtube" {
                        if app_id.contains("spotify") {
                            continue;
                        }
                        let is_browser = app_id.contains("chrome")
                            || app_id.contains("msedge")
                            || app_id.contains("brave")
                            || app_id.contains("firefox")
                            || app_id.contains("opera")
                            || app_id.contains("vivaldi");
                        if !is_browser {
                            continue;
                        }

                        let mut blocked = false;
                        let mut confirmed_yt = false;
                        let mut raw_title = String::new();

                        if let Ok(op) = s.TryGetMediaPropertiesAsync() {
                            if let Ok(mp) = op.get() {
                                let album = mp.AlbumTitle().map(|h| h.to_string()).unwrap_or_default();
                                let subtitle = mp.Subtitle().map(|h| h.to_string()).unwrap_or_default();
                                let title_str = mp.Title().map(|h| h.to_string()).unwrap_or_default();

                                let album_l = album.to_lowercase();
                                let sub_l = subtitle.to_lowercase();
                                let title_l = title_str.to_lowercase();
                                let clean_t = title_l.trim();

                                if clean_t.is_empty()
                                    || clean_t == "youtube"
                                    || clean_t == "home - youtube"
                                    || album_l.contains("tiktok")
                                    || sub_l.contains("tiktok")
                                    || title_l.contains("tiktok")
                                    || album_l.contains("twitch")
                                    || sub_l.contains("twitch")
                                    || title_l.contains("twitch")
                                    || album_l.contains("shorts")
                                    || sub_l.contains("shorts")
                                    || title_l.contains("#shorts")
                                    || title_l.contains("youtube shorts")
                                {
                                    blocked = true;
                                }

                                if album_l.contains("youtube") || sub_l.contains("youtube") || title_l.contains("youtube") {
                                    confirmed_yt = true;
                                }
                                raw_title = title_str;
                            }
                        }

                        if blocked {
                            continue;
                        }

                        let end_sec = s
                            .GetTimelineProperties()
                            .ok()
                            .and_then(|tl| tl.EndTime().ok())
                            .map(|t| t.Duration as f64 / 10_000_000.0)
                            .unwrap_or(0.0);

                        let title_lower = raw_title.to_lowercase();
                        let matches_top_window = !top_yt_norm.is_empty()
                            && (top_yt_norm.contains(&title_lower) || title_lower.contains(&top_yt_norm));

                        // Omitir Shorts por duración <= 62s si no coincide con ventana normal de YouTube
                        if end_sec > 0.0 && end_sec <= 62.0 && !matches_top_window {
                            continue;
                        }

                        let is_playing = s
                            .GetPlaybackInfo()
                            .ok()
                            .and_then(|pb| pb.PlaybackStatus().ok())
                            .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
                            .unwrap_or(false);

                        if !exp_title.is_empty() {
                            // Modo 1: Hay canción solicitada -> exigir coincidencia con la canción pedida
                            let matches_requested = title_lower.contains(&exp_title)
                                || exp_title.contains(&title_lower)
                                || exp_title
                                    .split_whitespace()
                                    .filter(|w| w.len() > 2)
                                    .all(|w| title_lower.contains(w));

                            if !matches_requested {
                                continue;
                            }

                            let mut score = 10;
                            if is_playing {
                                score += 200;
                            }
                            if score > best_score {
                                best_score = score;
                                chosen_session = Some(s);
                            }
                        } else {
                            // Modo 2: Sin canción solicitada -> traer la pestaña de YouTube que esté soltando audio (Playing)
                            if !is_playing {
                                continue;
                            }

                            let mut score = 200 - (i as i32);
                            if confirmed_yt {
                                score += 30;
                            }
                            if matches_top_window {
                                score += 50;
                            }
                            if score > best_score {
                                best_score = score;
                                chosen_session = Some(s);
                            }
                        }
                    }
                }
            }
        }

        let session = match chosen_session {
            Some(s) => s,
            None => return Ok(empty_json),
        };

        if action == "pause" {
            if let Ok(op) = session.TryPauseAsync() {
                let _ = op.get();
            }
            return Ok("paused".to_string());
        }

        let pb = session.GetPlaybackInfo().map_err(|e| e.to_string())?;
        let status = pb.PlaybackStatus().map_err(|e| e.to_string())?;
        let playing = status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        let paused = status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused;

        if !playing && !paused {
            return Ok(empty_json);
        }

        let (pos, end) = match session.GetTimelineProperties() {
            Ok(tl) => {
                let mut p = tl.Position().map(|t| t.Duration as f64 / 10_000_000.0).unwrap_or(0.0);
                let e = tl.EndTime().map(|t| t.Duration as f64 / 10_000_000.0).unwrap_or(0.0);
                if playing {
                    if let Ok(updated) = tl.LastUpdatedTime() {
                        if let Ok(now_sys) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
                            let unix_100ns = (now_sys.as_nanos() / 100) as i64 + 116_444_736_000_000_000;
                            let elapsed = (unix_100ns - updated.UniversalTime) as f64 / 10_000_000.0;
                            if elapsed > 0.0 && elapsed < 3600.0 {
                                p += elapsed;
                            }
                        }
                    }
                }
                if e > 0.0 && p > e {
                    p = e;
                }
                ((p * 10.0).round() / 10.0, (e * 10.0).round() / 10.0)
            }
            Err(_) => (0.0, 0.0),
        };

        let (title, artist) = session
            .TryGetMediaPropertiesAsync()
            .ok()
            .and_then(|op| op.get().ok())
            .map(|mp| {
                let t = mp.Title().ok().map(|h| h.to_string().replace('"', "\\\"")).unwrap_or_default();
                let a = mp.Artist().ok().map(|h| h.to_string().replace('"', "\\\"")).unwrap_or_default();
                (t, a)
            })
            .unwrap_or_default();

        let trimmed_title = title.trim().to_lowercase();
        if trimmed_title.is_empty()
            || trimmed_title == "youtube"
            || trimmed_title == "home - youtube"
            || trimmed_title.contains("#shorts")
            || trimmed_title.contains("youtube shorts")
        {
            return Ok(empty_json);
        }

        return Ok(format!(
            r#"{{"playing":{},"paused":{},"title":"{}","artist":"{}","pos":{},"end":{}}}"#,
            playing, paused, title, artist, pos, end
        ));
    }
    #[cfg(not(target_os = "windows"))]
    Ok(r#"{"playing":false,"paused":false,"title":"","artist":"","pos":0,"end":0}"#.to_string())
}
// === SR_MEDIA_ENGINE_END ===