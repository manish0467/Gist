//! The engine: owns storage, runs background work (sync, IDLE, sending, AI,
//! OAuth) and reports progress as JSON events through a single callback.

use crate::ai;
use crate::imap::{self as imapc, OpOutcome};
use crate::models::{Account, AuthKind, Message};
use crate::oauth;
use crate::parse;
use crate::render;
use crate::secrets;
use crate::smtp::{self, OutAttachment, Outgoing};
use crate::storage::{Storage, ThreadQuery};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

pub type Emit = Arc<dyn Fn(Value) + Send + Sync>;

const ACCOUNT_COLORS: [&str; 6] = ["#64D2FF", "#FFD60A", "#30D158", "#FF9F0A", "#BF5AF2", "#FF6482"];
const IDLE_REFRESH: Duration = Duration::from_secs(240);
const POLL_INTERVAL: Duration = Duration::from_secs(300);
/// How long archive, delete and move wait before reaching the server, so
/// Undo can take them back without a round trip.
pub const UNDO_WINDOW: i64 = 10;
/// Default seconds a sent message waits before it goes out (Undo send).
const UNDO_SEND_SECONDS: u64 = 5;

/// The last change Undo can take back.
enum Undo {
    /// Messages moved locally: id, folder and uid before the move, and the
    /// queued server op that carries the move out (none for local-only mail).
    Moved { items: Vec<(String, String, u32, Option<i64>)> },
    /// Snooze times before a snooze changed them.
    Snoozed { items: Vec<(String, i64)> },
}

#[derive(Default)]
struct Worker {
    sync_lock: Mutex<()>,
    resync: AtomicBool,
    idle_running: AtomicBool,
}

pub struct Engine {
    pub storage: Arc<Storage>,
    /// Holds the database and the cache of extracted attachments.
    data_dir: PathBuf,
    emit: Mutex<Option<Emit>>,
    workers: Mutex<HashMap<String, Arc<Worker>>>,
    /// Partial messages whose full source is being downloaded right now.
    loading: Mutex<HashSet<String>>,
    /// Accounts whose server cannot answer partial fetches readably.
    whole_fetch: Mutex<HashSet<String>>,
    last_undo: Mutex<Option<Undo>>,
    /// Sends waiting out their undo delay, and those the user took back.
    pending_sends: Mutex<HashSet<String>>,
    cancelled_sends: Mutex<HashSet<String>>,
    snooze_timer: AtomicBool,
    /// Off in gist-mcp: the app syncs, so two processes do not.
    background_sync: AtomicBool,
    shutdown: AtomicBool,
}

/// "ids" as a list, or "id" alone.
fn ids_of(p: &Value) -> Result<Vec<String>, String> {
    match p.get("ids") {
        Some(v) => Ok(v
            .as_array()
            .ok_or("ids must be a list")?
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect()),
        None => Ok(vec![s(p, "id")]).map(|v| v.into_iter().filter(|i| !i.is_empty()).collect()),
    }
}

fn s(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string()
}

impl Engine {
    pub fn open(db_path: &str) -> Result<Arc<Engine>, String> {
        let storage = Storage::new(db_path).map_err(|e| format!("Cannot open database: {}", e))?;
        for (id, pw) in storage.take_legacy_passwords() {
            // Moved out of the v1 database; if the keyring is unavailable the
            // user is asked for the password again on the next sync.
            let _ = secrets::set(&secrets::password_key(&id), &pw);
        }
        let data_dir = Path::new(db_path)
            .parent()
            .filter(|p| db_path != ":memory:" && !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| std::env::temp_dir().join(format!("gist-{}", std::process::id())));
        Ok(Arc::new(Engine {
            storage: Arc::new(storage),
            data_dir,
            emit: Mutex::new(None),
            workers: Mutex::new(HashMap::new()),
            loading: Mutex::new(HashSet::new()),
            whole_fetch: Mutex::new(HashSet::new()),
            last_undo: Mutex::new(None),
            pending_sends: Mutex::new(HashSet::new()),
            cancelled_sends: Mutex::new(HashSet::new()),
            snooze_timer: AtomicBool::new(false),
            background_sync: AtomicBool::new(true),
            shutdown: AtomicBool::new(false),
        }))
    }

    /// With background sync off, local changes are only queued; the caller
    /// decides when to sync (sync_blocking).
    pub fn set_background_sync(&self, on: bool) {
        self.background_sync.store(on, Ordering::SeqCst);
    }

    pub fn set_emitter(&self, emit: Option<Emit>) {
        *self.emit.lock().unwrap() = emit;
    }

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.set_emitter(None);
    }

    fn emit(&self, v: Value) {
        let cb = self.emit.lock().unwrap().clone();
        if let Some(cb) = cb {
            cb(v);
        }
    }

    fn worker(&self, account_id: &str) -> Arc<Worker> {
        self.workers.lock().unwrap().entry(account_id.to_string()).or_default().clone()
    }

    fn account(&self, id: &str) -> Result<Account, String> {
        self.storage
            .get_account(id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("Unknown account {}", id))
    }

    // ------------------------------------------------------------- dispatch

    pub fn call(self: &Arc<Self>, method: &str, p: &Value) -> Result<Value, String> {
        match method {
            "start" => {
                self.start_snooze_timer();
                for acc in self.storage.get_accounts().map_err(|e| e.to_string())? {
                    self.spawn_sync(&acc.id);
                    self.start_idle(&acc.id);
                }
                Ok(Value::Null)
            }
            "list_accounts" => {
                let accs = self.storage.get_accounts().map_err(|e| e.to_string())?;
                Ok(serde_json::to_value(accs).unwrap())
            }
            "save_account" => self.save_account(p),
            "remove_account" => {
                let id = s(p, "id");
                self.storage.delete_account(&id).map_err(|e| e.to_string())?;
                let _ = secrets::delete(&secrets::password_key(&id));
                let _ = secrets::delete(&secrets::oauth_key(&id));
                Ok(Value::Null)
            }
            "list_messages" => {
                let folder = Some(s(p, "folder")).filter(|f| !f.is_empty()).unwrap_or_else(|| "inbox".into());
                let limit = p.get("limit").and_then(Value::as_u64).unwrap_or(500) as u32;
                let list = self
                    .storage
                    .get_messages(&folder, &s(p, "query"), limit)
                    .map_err(|e| e.to_string())?;
                Ok(serde_json::to_value(list).unwrap())
            }
            "list_threads" => {
                let q = ThreadQuery {
                    folder: Some(s(p, "folder")).filter(|f| !f.is_empty()).unwrap_or_else(|| "inbox".into()),
                    query: s(p, "query"),
                    limit: p.get("limit").and_then(Value::as_u64).unwrap_or(500) as u32,
                    account: s(p, "account_id"),
                    category: s(p, "category"),
                };
                let rows = self.storage.list_threads(&q).map_err(|e| e.to_string())?;
                Ok(serde_json::to_value(rows).unwrap())
            }
            "get_thread" => {
                let trash = p.get("trash").and_then(Value::as_bool).unwrap_or(false);
                let list = self.storage.get_thread(&s(p, "thread_id"), trash).map_err(|e| e.to_string())?;
                Ok(serde_json::to_value(list).unwrap())
            }
            "get_message" => {
                let id = s(p, "id");
                let detail = self.message_detail(&id, p.get("allow_remote").and_then(Value::as_bool).unwrap_or(false))?;
                // Shown at once with its preview; the rest arrives as "message_loaded".
                if detail["partial"].as_bool() == Some(true) {
                    self.load_full_in_background(&id);
                }
                Ok(detail)
            }
            "trust_sender_images" => {
                let email = s(p, "email").to_lowercase();
                if !email.contains('@') {
                    return Err("Invalid sender".into());
                }
                let mut list = self.trusted_senders();
                if !list.contains(&email) {
                    list.push(email);
                }
                self.storage.set_setting("images.trusted_senders", &list.join("\n")).map_err(|e| e.to_string())?;
                Ok(Value::Null)
            }
            "attachment" => {
                let me = Arc::clone(self);
                let p = p.clone();
                thread::spawn(move || {
                    let request_id = s(&p, "request_id");
                    let action = s(&p, "action");
                    match me.export_attachment(&p) {
                        Ok(path) => me.emit(json!({"event": "attachment_ready", "request_id": request_id,
                                                    "action": action, "path": path.to_string_lossy()})),
                        Err(e) => me.emit(json!({"event": "attachment_error", "request_id": request_id, "error": e})),
                    }
                });
                Ok(Value::Null)
            }
            "counts" => {
                let counts = self.storage.counts(&s(p, "account_id")).map_err(|e| e.to_string())?;
                Ok(serde_json::to_value(counts).unwrap())
            }
            // Archive, delete (to Trash) and move wait UNDO_WINDOW seconds
            // before reaching the server; "undo" takes the last one back.
            "move" | "delete" if !(method == "delete" && self.in_trash(p)) => {
                let dest = if method == "delete" { "trash".to_string() } else { s(p, "folder") };
                if !matches!(dest.as_str(), "inbox" | "archive" | "trash") {
                    return Err(format!("Cannot move to {}", dest));
                }
                // "undo": false (gist-mcp) pushes at once and leaves Undo alone.
                let undoable = p.get("undo").and_then(Value::as_bool).unwrap_or(true);
                let ready_at = if undoable { chrono::Utc::now().timestamp() + UNDO_WINDOW } else { 0 };
                let (mut items, mut accounts) = (Vec::new(), Vec::new());
                for id in ids_of(p)? {
                    let msg = self.message(&id)?;
                    if msg.folder == dest {
                        continue;
                    }
                    self.storage.move_local(&id, &dest).map_err(|e| e.to_string())?;
                    let mut op = None;
                    if msg.remote_uid > 0 {
                        op = Some(
                            self.storage
                                .enqueue_op_at(&msg.account_id, "move", &msg.folder, msg.remote_uid, &dest, ready_at)
                                .map_err(|e| e.to_string())?,
                        );
                        if !accounts.contains(&msg.account_id) {
                            accounts.push(msg.account_id.clone());
                        }
                    }
                    items.push((id, msg.folder, msg.remote_uid, op));
                }
                let moved = items.len();
                if !undoable {
                    for id in &accounts {
                        self.spawn_sync(id);
                    }
                    return Ok(json!({"moved": moved}));
                }
                *self.last_undo.lock().unwrap() = Some(Undo::Moved { items });
                self.sync_after_window(accounts);
                Ok(json!({"moved": moved, "undo_seconds": UNDO_WINDOW}))
            }
            "undo" => self.undo(),
            "snooze" => {
                // until: Unix time; 0 brings the conversation back now.
                let until = p.get("until").and_then(Value::as_i64).ok_or("Missing until")?;
                let ids = ids_of(p)?;
                let undoable = p.get("undo").and_then(Value::as_bool).unwrap_or(true);
                let before = ids
                    .iter()
                    .map(|id| Ok((id.clone(), self.storage.snoozed_until(id).map_err(|e| e.to_string())?)))
                    .collect::<Result<Vec<_>, String>>()?;
                self.storage.set_snooze(&ids, until).map_err(|e| e.to_string())?;
                if undoable {
                    *self.last_undo.lock().unwrap() = Some(Undo::Snoozed { items: before });
                }
                Ok(Value::Null)
            }
            "cancel_send" => {
                let request_id = s(p, "request_id");
                if !self.pending_sends.lock().unwrap().contains(&request_id) {
                    return Err("The message has already been sent.".into());
                }
                self.cancelled_sends.lock().unwrap().insert(request_id);
                Ok(Value::Null)
            }
            // These act on "id", or on every message of "ids" (a conversation).
            "set_read" | "set_starred" | "move" | "delete" if p.get("ids").is_some() => {
                for id in ids_of(p)? {
                    let mut one = p.clone();
                    one.as_object_mut().unwrap().remove("ids");
                    one["id"] = json!(id);
                    self.call(method, &one)?;
                }
                Ok(Value::Null)
            }
            "set_read" => self.set_flag(p, "is_unread", "flag_seen", |b| !b, "read"),
            "set_starred" => self.set_flag(p, "is_starred", "flag_flagged", |b| b, "starred"),
            "move" => self.move_message(&s(p, "id"), &s(p, "folder")),
            "delete" => {
                let id = s(p, "id");
                let msg = self.message(&id)?;
                if msg.folder == "trash" {
                    self.storage.delete_message(&id).map_err(|e| e.to_string())?;
                    if msg.remote_uid > 0 {
                        self.storage
                            .enqueue_op(&msg.account_id, "expunge", "trash", msg.remote_uid, "")
                            .map_err(|e| e.to_string())?;
                    }
                    self.spawn_sync(&msg.account_id);
                    Ok(Value::Null)
                } else {
                    self.move_message(&id, "trash")
                }
            }
            "sync" => {
                let id = s(p, "account_id");
                let ids: Vec<String> = if id.is_empty() {
                    self.storage.get_accounts().map_err(|e| e.to_string())?.into_iter().map(|a| a.id).collect()
                } else {
                    vec![id]
                };
                for id in &ids {
                    self.spawn_sync(id);
                }
                Ok(json!({"accounts": ids.len()}))
            }
            "send" => {
                let out: Outgoing = serde_json::from_value(p.clone()).map_err(|e| format!("Bad send request: {}", e))?;
                let account = self.account(&out.account_id)?;
                // Validate synchronously so the composer can show mistakes immediately.
                smtp::build(&account, &out, &[])?;
                self.check_attachments(&out)?;
                let me = Arc::clone(self);
                let request_id = s(p, "request_id");
                // Held back for a few seconds so "cancel_send" can still stop it.
                let delay = p
                    .get("undo_seconds")
                    .and_then(Value::as_u64)
                    .unwrap_or_else(|| self.undo_send_seconds())
                    .min(30);
                if delay > 0 {
                    self.pending_sends.lock().unwrap().insert(request_id.clone());
                }
                thread::spawn(move || {
                    if delay > 0 {
                        let deadline = std::time::Instant::now() + Duration::from_secs(delay);
                        while std::time::Instant::now() < deadline
                            && !me.cancelled_sends.lock().unwrap().contains(&request_id)
                            && !me.shutdown.load(Ordering::SeqCst)
                        {
                            thread::sleep(Duration::from_millis(100));
                        }
                        // Leaving pending_sends and checking for a cancel happen
                        // together, so cancel_send either wins or is refused.
                        let mut pending = me.pending_sends.lock().unwrap();
                        pending.remove(&request_id);
                        if me.cancelled_sends.lock().unwrap().remove(&request_id) {
                            drop(pending);
                            me.emit(json!({"event": "send_cancelled", "request_id": request_id}));
                            return;
                        }
                    }
                    match me.send_now(&account, &out) {
                        Ok(()) => me.emit(json!({"event": "send_finished", "request_id": request_id})),
                        Err(e) => me.emit(json!({"event": "send_error", "request_id": request_id, "error": e})),
                    }
                });
                Ok(json!({"undo_seconds": delay}))
            }
            "ai" => {
                let me = Arc::clone(self);
                let p = p.clone();
                thread::spawn(move || me.run_ai(&p));
                Ok(Value::Null)
            }
            "get_settings" => {
                let cfg = ai::load_config(&self.storage);
                let get = |k: &str| self.storage.get_setting(k).ok().flatten().unwrap_or_default();
                let mut models = serde_json::Map::new();
                let mut urls = serde_json::Map::new();
                let mut keys = serde_json::Map::new();
                for prov in ai::PROVIDERS {
                    models.insert(prov.into(), json!(Some(get(&format!("ai.{}.model", prov))).filter(|m| !m.is_empty()).unwrap_or_else(|| ai::default_model(prov).into())));
                    urls.insert(prov.into(), json!(Some(get(&format!("ai.{}.base_url", prov))).filter(|m| !m.is_empty()).unwrap_or_else(|| ai::default_base_url(prov).into())));
                    keys.insert(prov.into(), json!(secrets::get(&secrets::ai_key(prov)).ok().flatten().is_some_and(|k| !k.is_empty())));
                }
                Ok(json!({
                    "ai_provider": cfg.provider,
                    "ai_models": models,
                    "ai_base_urls": urls,
                    "ai_has_key": keys,
                    "notify_mode": Some(get("notify.mode")).filter(|m| !m.is_empty()).unwrap_or_else(|| "all".into()),
                    "signature_name": get("signature.name"),
                    "inbox_split": get("inbox.split") != "0",
                    "mcp_allow_changes": get("mcp.allow_changes") != "0",
                    "mcp_allow_send": get("mcp.allow_send") == "1",
                    "mcp_accounts": get("mcp.accounts"),
                    "undo_send_seconds": self.undo_send_seconds(),
                    "google_client_id": get("oauth.google.client_id"),
                    "google_client_secret_set": !get("oauth.google.client_secret").is_empty(),
                    "microsoft_client_id": get("oauth.microsoft.client_id"),
                }))
            }
            "set_settings" => {
                let obj = p.as_object().ok_or("Settings must be an object")?;
                for (k, v) in obj {
                    let v = v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
                    if let Some(prov) = k.strip_prefix("ai_key.") {
                        if !ai::PROVIDERS.contains(&prov) {
                            return Err(format!("Unknown provider {}", prov));
                        }
                        if v.trim().is_empty() {
                            secrets::delete(&secrets::ai_key(prov))?;
                        } else {
                            secrets::set(&secrets::ai_key(prov), v.trim())?;
                        }
                    } else if is_allowed_setting(k) {
                        self.storage.set_setting(k, v.trim()).map_err(|e| e.to_string())?;
                    } else {
                        return Err(format!("Unknown setting {}", k));
                    }
                }
                Ok(Value::Null)
            }
            "oauth_begin" => self.oauth_begin(p),
            other => Err(format!("Unknown method {}", other)),
        }
    }

    /// True when the message ("id", or the first of "ids") is in Trash:
    /// deleting it there is permanent and cannot be undone.
    fn in_trash(&self, p: &Value) -> bool {
        ids_of(p)
            .ok()
            .and_then(|ids| ids.into_iter().next())
            .and_then(|id| self.message(&id).ok())
            .is_some_and(|m| m.folder == "trash")
    }

    fn undo(self: &Arc<Self>) -> Result<Value, String> {
        let Some(last) = self.last_undo.lock().unwrap().take() else {
            return Err("Nothing to undo.".into());
        };
        match last {
            Undo::Moved { items } => {
                let mut late = 0;
                for (id, folder, uid, op) in &items {
                    let held = match op {
                        Some(op) => self.storage.cancel_ops(&[*op]).map_err(|e| e.to_string())?,
                        None => true,
                    };
                    if held {
                        self.storage.restore_location(id, folder, *uid).map_err(|e| e.to_string())?;
                    } else {
                        late += 1;
                    }
                }
                if late > 0 {
                    return Err("Too late to undo: the change already reached the server.".into());
                }
                Ok(json!({"undone": "move", "count": items.len()}))
            }
            Undo::Snoozed { items } => {
                for (id, until) in &items {
                    self.storage.set_snooze(std::slice::from_ref(id), *until).map_err(|e| e.to_string())?;
                }
                Ok(json!({"undone": "snooze", "count": items.len()}))
            }
        }
    }

    /// Pushes delayed changes once their undo window has passed.
    fn sync_after_window(self: &Arc<Self>, accounts: Vec<String>) {
        if accounts.is_empty() {
            return;
        }
        let me = Arc::clone(self);
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(UNDO_WINDOW as u64 + 1));
            if me.shutdown.load(Ordering::SeqCst) {
                return;
            }
            for id in accounts {
                me.spawn_sync(&id);
            }
        });
    }

    fn undo_send_seconds(&self) -> u64 {
        self.storage
            .get_setting("send.undo_seconds")
            .ok()
            .flatten()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(UNDO_SEND_SECONDS)
    }

    /// Brings snoozed conversations back when they are due: newest message
    /// marked unread, announced like new mail.
    fn start_snooze_timer(self: &Arc<Self>) {
        if self.snooze_timer.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = Arc::clone(self);
        thread::spawn(move || {
            while !me.shutdown.load(Ordering::SeqCst) {
                me.wake_snoozed();
                for _ in 0..30 {
                    if me.shutdown.load(Ordering::SeqCst) {
                        return;
                    }
                    thread::sleep(Duration::from_secs(1));
                }
            }
        });
    }

    pub fn wake_snoozed(self: &Arc<Self>) {
        let Ok(due) = self.storage.wake_due(chrono::Utc::now().timestamp()) else { return };
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        for m in due.into_iter().filter(|m| m.folder == "inbox") {
            if !seen.insert(m.thread_id.clone()) {
                continue; // one per conversation: due is newest first
            }
            let _ = self.set_flag(&json!({"id": m.id, "read": false}), "is_unread", "flag_seen", |b| !b, "read");
            items.push(json!({"id": m.id, "sender": m.sender_name, "sender_email": m.sender_email,
                              "subject": m.subject, "snippet": m.snippet, "important": true,
                              "account_id": m.account_id}));
        }
        if !items.is_empty() {
            self.emit(json!({"event": "snooze_woke", "messages": items}));
        }
    }

    fn message(&self, id: &str) -> Result<Message, String> {
        self.storage
            .get_message(id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "Message not found".to_string())
    }

    // -------------------------------------------------------------- accounts

    fn account_from(&self, p: &Value) -> Result<Account, String> {
        let mut acc: Account = serde_json::from_value(p.clone()).map_err(|e| format!("Invalid account: {}", e))?;
        acc.email = acc.email.trim().to_string();
        acc.imap_host = acc.imap_host.trim().to_string();
        acc.smtp_host = acc.smtp_host.trim().to_string();
        if acc.id.trim().is_empty() {
            acc.id = format!("acc_{}", chrono::Utc::now().timestamp_millis());
        }
        if acc.username.trim().is_empty() {
            acc.username = acc.email.clone();
        }
        if acc.name.trim().is_empty() {
            acc.name = acc.email.clone();
        }
        if !acc.email.contains('@') {
            return Err("Enter a valid email address.".into());
        }
        if acc.imap_host.is_empty() {
            return Err("Enter the IMAP server.".into());
        }
        if acc.color.is_empty() {
            let n = self.storage.get_accounts().map(|a| a.len()).unwrap_or(0);
            acc.color = ACCOUNT_COLORS[n % ACCOUNT_COLORS.len()].to_string();
        }
        Ok(acc)
    }

    fn save_account(self: &Arc<Self>, p: &Value) -> Result<Value, String> {
        let acc = self.account_from(p)?;
        let password = s(p, "password");
        if acc.auth == AuthKind::Password {
            let exists = secrets::get(&secrets::password_key(&acc.id))?.is_some();
            if password.is_empty() && !exists {
                return Err("Enter the password (or an app password).".into());
            }
            if !password.is_empty() {
                secrets::set(&secrets::password_key(&acc.id), &password)?;
            }
        }
        self.storage.save_account(&acc).map_err(|e| e.to_string())?;
        self.spawn_sync(&acc.id);
        self.start_idle(&acc.id);
        Ok(serde_json::to_value(&acc).unwrap())
    }

    fn oauth_begin(self: &Arc<Self>, p: &Value) -> Result<Value, String> {
        let acc = self.account_from(p)?;
        if acc.auth == AuthKind::Password {
            return Err("Account does not use OAuth".into());
        }
        let provider = oauth::provider(&self.storage, acc.auth)?;
        let pending = oauth::begin(&provider, &acc.email)?;
        let url = pending.url.clone();
        let me = Arc::clone(self);
        thread::spawn(move || {
            let result = pending
                .finish(&provider, Duration::from_secs(300))
                .and_then(|tokens| oauth::store_tokens(&acc.id, &tokens))
                .and_then(|_| me.storage.save_account(&acc).map_err(|e| e.to_string()));
            match result {
                Ok(()) => {
                    me.emit(json!({"event": "oauth_finished", "account_id": acc.id, "email": acc.email}));
                    me.spawn_sync(&acc.id);
                    me.start_idle(&acc.id);
                }
                Err(e) => me.emit(json!({"event": "oauth_error", "error": e})),
            }
        });
        Ok(json!({"url": url}))
    }

    // --------------------------------------------------------- local changes

    fn set_flag(
        self: &Arc<Self>,
        p: &Value,
        column: &str,
        op: &str,
        to_flag: fn(bool) -> bool,
        key: &str,
    ) -> Result<Value, String> {
        let id = s(p, "id");
        let value = p.get(key).and_then(Value::as_bool).ok_or(format!("Missing {}", key))?;
        let msg = self.message(&id)?;
        let column_value = if column == "is_unread" { !value } else { value };
        self.storage.set_flag(&id, column, column_value).map_err(|e| e.to_string())?;
        if msg.remote_uid > 0 {
            let flag_on = to_flag(column_value);
            self.storage
                .enqueue_op(&msg.account_id, op, &msg.folder, msg.remote_uid, if flag_on { "1" } else { "0" })
                .map_err(|e| e.to_string())?;
            self.spawn_sync(&msg.account_id);
        }
        Ok(Value::Null)
    }

    fn move_message(self: &Arc<Self>, id: &str, dest: &str) -> Result<Value, String> {
        if !matches!(dest, "inbox" | "archive" | "trash") {
            return Err(format!("Cannot move to {}", dest));
        }
        let msg = self.message(id)?;
        if msg.folder == dest {
            return Ok(Value::Null);
        }
        self.storage.move_local(id, dest).map_err(|e| e.to_string())?;
        if msg.remote_uid > 0 {
            self.storage
                .enqueue_op(&msg.account_id, "move", &msg.folder, msg.remote_uid, dest)
                .map_err(|e| e.to_string())?;
            self.spawn_sync(&msg.account_id);
        }
        Ok(Value::Null)
    }

    // ------------------------------------------------------------------ sync

    pub fn spawn_sync(self: &Arc<Self>, account_id: &str) {
        if !self.background_sync.load(Ordering::SeqCst) {
            return;
        }
        let me = Arc::clone(self);
        let id = account_id.to_string();
        thread::spawn(move || me.sync_blocking(&id));
    }

    /// Runs a sync, coalescing requests that arrive while one is running.
    pub fn sync_blocking(&self, account_id: &str) {
        let worker = self.worker(account_id);
        let Ok(_guard) = worker.sync_lock.try_lock() else {
            worker.resync.store(true, Ordering::SeqCst);
            return;
        };
        loop {
            worker.resync.store(false, Ordering::SeqCst);
            if self.shutdown.load(Ordering::SeqCst) {
                return;
            }
            let Ok(account) = self.account(account_id) else { return };
            self.emit(json!({"event": "sync_started", "account_id": account.id}));
            match self.sync_once(&account) {
                Ok((count, fresh)) => {
                    self.emit(json!({"event": "sync_finished", "account_id": account.id, "email": account.email, "new": count}));
                    if !fresh.is_empty() {
                        let items: Vec<Value> = fresh
                            .iter()
                            .map(|m| {
                                json!({"id": m.id, "sender": m.sender_name, "sender_email": m.sender_email,
                                       "subject": m.subject, "snippet": m.snippet, "important": m.is_important})
                            })
                            .collect();
                        self.emit(json!({"event": "new_mail", "account_id": account.id, "account": account.name, "messages": items}));
                    }
                }
                Err(e) => self.emit(json!({"event": "sync_error", "account_id": account.id, "email": account.email, "error": e})),
            }
            if !worker.resync.load(Ordering::SeqCst) {
                return;
            }
        }
    }

    /// Returns (messages added, new inbox mail worth announcing).
    fn sync_once(&self, account: &Account) -> Result<(usize, Vec<Message>), String> {
        match self.sync_pass(account) {
            Err(e) if e == imapc::PARTIAL_FETCH_UNREADABLE => {
                // Remembered until Gist restarts; the next pass fetches whole
                // messages from this account's server.
                self.whole_fetch.lock().unwrap().insert(account.id.clone());
                self.sync_pass(account)
            }
            other => other,
        }
    }

    fn sync_pass(&self, account: &Account) -> Result<(usize, Vec<Message>), String> {
        let whole_only = self.whole_fetch.lock().unwrap().contains(&account.id);
        let cred = oauth::credential(&self.storage, account)?;
        let mut session = imapc::connect(account, &cred)?;
        let caps = imapc::capabilities(&mut session);
        let mut folders = imapc::discover_folders(&mut session, caps.gmail)?;

        let mut op_error = None;
        for op in self.storage.pending_ops(&account.id).map_err(|e| e.to_string())? {
            match imapc::apply_op(&mut session, &caps, &mut folders, &op) {
                Ok(OpOutcome::Done) | Ok(OpOutcome::Rejected(_)) => {
                    let _ = self.storage.remove_op(op.id);
                }
                Err(e) => {
                    op_error = Some(e);
                    break;
                }
            }
        }
        if let Some(e) = op_error {
            let _ = session.logout();
            return Err(format!("Could not push changes: {}", e));
        }

        let mut added = 0;
        let mut announce = Vec::new();
        for logical in imapc::all_logical() {
            let Some(remote) = folders.get(*logical).cloned() else { continue };
            let mut progress = |done: usize, total: usize| {
                self.emit(json!({"event": "sync_progress", "account_id": account.id, "folder": logical,
                                 "done": done, "total": total}));
            };
            let res = match imapc::sync_folder(
                &mut session, &self.storage, account, logical, &remote, caps.gmail, whole_only, &mut progress,
            ) {
                Ok(r) => r,
                Err(e) => {
                    let _ = session.logout();
                    return Err(e);
                }
            };
            added += res.new_messages.len();
            if *logical == "inbox" && res.incremental {
                announce.extend(res.new_messages.into_iter().filter(|m| m.is_unread));
            }
        }
        let _ = session.logout();
        Ok((added, announce))
    }

    // ------------------------------------------------------------------ IDLE

    /// Keeps one connection per account waiting in IDLE on the inbox and syncs
    /// when the server reports a change. Falls back to polling.
    pub fn start_idle(self: &Arc<Self>, account_id: &str) {
        let worker = self.worker(account_id);
        if worker.idle_running.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = Arc::clone(self);
        let id = account_id.to_string();
        thread::spawn(move || {
            me.idle_loop(&id);
            worker.idle_running.store(false, Ordering::SeqCst);
        });
    }

    fn alive(&self, account_id: &str) -> bool {
        !self.shutdown.load(Ordering::SeqCst) && self.account(account_id).is_ok()
    }

    fn sleep_while_alive(&self, account_id: &str, d: Duration) {
        let step = Duration::from_secs(2);
        let mut waited = Duration::ZERO;
        while waited < d && self.alive(account_id) {
            thread::sleep(step);
            waited += step;
        }
    }

    fn idle_loop(&self, account_id: &str) {
        let mut backoff = Duration::from_secs(15);
        while self.alive(account_id) {
            let Ok(account) = self.account(account_id) else { return };
            let session = oauth::credential(&self.storage, &account).and_then(|c| imapc::connect(&account, &c));
            let mut session = match session {
                Ok(s) => s,
                Err(_) => {
                    // The sync path reports errors to the user; just retry later.
                    self.sleep_while_alive(account_id, backoff);
                    backoff = (backoff * 2).min(POLL_INTERVAL);
                    continue;
                }
            };
            let caps = imapc::capabilities(&mut session);
            if !caps.idle || session.select("INBOX").is_err() {
                let _ = session.logout();
                self.sleep_while_alive(account_id, POLL_INTERVAL);
                self.sync_blocking(account_id);
                continue;
            }
            backoff = Duration::from_secs(15);
            self.emit(json!({"event": "idle_connected", "account_id": account_id}));

            loop {
                if !self.alive(account_id) {
                    let _ = session.logout();
                    return;
                }
                // The imap crate panics (unreachable!) when the server answers
                // IDLE with NO or BAD. Treat that like a dropped connection
                // instead of losing this account's new-mail watch for good.
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    session.idle().and_then(|handle| handle.wait_with_timeout(IDLE_REFRESH))
                }));
                match outcome {
                    Ok(Ok(imap::extensions::idle::WaitOutcome::MailboxChanged)) => self.sync_blocking(account_id),
                    Ok(Ok(imap::extensions::idle::WaitOutcome::TimedOut)) => {}
                    Ok(Err(_)) => break, // reconnect
                    Err(_) => {
                        // The session is in an unknown state: drop it and
                        // check for mail as servers without IDLE get it,
                        // then try IDLE again on a new connection.
                        self.sleep_while_alive(account_id, POLL_INTERVAL);
                        self.sync_blocking(account_id);
                        break;
                    }
                }
            }
            self.sleep_while_alive(account_id, Duration::from_secs(5));
        }
    }

    // ------------------------------------------------------------------ send

    fn send_now(&self, account: &Account, out: &Outgoing) -> Result<(), String> {
        let files = self.load_attachments(out)?;
        let (mime, message_id) = smtp::build(account, out, &files)?;
        let cred = oauth::credential(&self.storage, account)?;
        smtp::send(account, &cred, &mime)?;

        // Gmail and Microsoft 365 file sent mail themselves.
        let host = account.smtp_host.to_lowercase();
        let server_saves = account.auth != AuthKind::Password
            || host.contains("gmail.com")
            || host.contains("office365.com")
            || host.contains("outlook.com");
        let raw = mime.formatted();
        if !server_saves {
            let saved = imapc::connect(account, &cred).and_then(|mut session| {
                let caps = imapc::capabilities(&mut session);
                let folders = imapc::discover_folders(&mut session, caps.gmail)?;
                let r = match folders.get("sent") {
                    Some(sent) => imapc::append_sent(&mut session, sent, &raw),
                    None => Err("No Sent folder on server".into()),
                };
                let _ = session.logout();
                r
            });
            if let Err(e) = saved {
                // The mail went out; only the server copy is missing.
                self.emit(json!({"event": "status", "message": format!("Sent, but not saved to the server's Sent folder: {}", e)}));
            }
        }

        // Keep a local copy (with its attachments) until the Sent folder syncs.
        if let Some(parsed) = parse::parse_message(&raw, account, "sent", 0, 0, chrono::Utc::now().timestamp()) {
            let mut local = parsed.message;
            local.id = format!("{}:local:{}", account.id, message_id.trim_matches(|c| c == '<' || c == '>'));
            local.is_unread = false;
            let _ = self.storage.insert_local(&local, &parsed.attachments, Some(&raw));
        }
        Ok(())
    }

    // ----------------------------------------------------- reading/attachments

    fn trusted_senders(&self) -> Vec<String> {
        self.storage
            .get_setting("images.trusted_senders")
            .ok()
            .flatten()
            .unwrap_or_default()
            .lines()
            .map(|l| l.trim().to_lowercase())
            .filter(|l| !l.is_empty())
            .collect()
    }

    fn cache_dir(&self, message_id: &str) -> PathBuf {
        use sha2::{Digest, Sha256};
        let hash = Sha256::digest(message_id.as_bytes());
        let hex: String = hash.iter().take(10).map(|b| format!("{:02x}", b)).collect();
        self.data_dir.join("cache").join(hex)
    }

    /// The raw source of a message, from the local store or the server.
    fn ensure_raw(&self, msg: &Message) -> Result<Vec<u8>, String> {
        if let Some(raw) = self.storage.raw(&msg.id).map_err(|e| e.to_string())? {
            return Ok(raw);
        }
        if msg.remote_uid == 0 {
            return Err("This message has not been synced from the server yet. Try again after the next sync.".into());
        }
        let account = self.account(&msg.account_id)?;
        let cred = oauth::credential(&self.storage, &account)?;
        let mut session = imapc::connect(&account, &cred)?;
        let caps = imapc::capabilities(&mut session);
        let folders = imapc::discover_folders(&mut session, caps.gmail)?;
        let remote = folders.get(&msg.folder).cloned().ok_or("Folder not found on server")?;
        let raw = imapc::fetch_raw(&mut session, &remote, msg.remote_uid);
        let _ = session.logout();
        let raw = raw?;
        let _ = self.storage.set_raw(&msg.id, &raw);
        Ok(raw)
    }

    /// The message with its full content, downloading the rest first if it was
    /// synced as a preview. Blocks on the network for partial messages.
    /// A stored message with its full text, downloaded first if needed.
    pub fn full_message(&self, id: &str) -> Result<Message, String> {
        self.ensure_full(self.message(id)?)
    }

    fn ensure_full(&self, msg: Message) -> Result<Message, String> {
        if !msg.partial {
            return Ok(msg);
        }
        let raw = self.ensure_raw(&msg)?;
        let content = parse::parse_content(&raw).ok_or("This message could not be read.")?;
        self.storage.complete_message(&msg.id, &content).map_err(|e| e.to_string())?;
        self.message(&msg.id)
    }

    fn load_full_in_background(self: &Arc<Self>, id: &str) {
        if !self.loading.lock().unwrap().insert(id.to_string()) {
            return; // already on its way
        }
        let me = Arc::clone(self);
        let id = id.to_string();
        thread::spawn(move || {
            let result = me.message(&id).and_then(|m| me.ensure_full(m));
            me.loading.lock().unwrap().remove(&id);
            match result {
                Ok(_) => me.emit(json!({"event": "message_loaded", "id": id})),
                Err(e) => me.emit(json!({"event": "message_load_error", "id": id, "error": e})),
            }
        });
    }

    /// Writes inline images to the cache and maps their Content-IDs to file URLs.
    /// Works only from the local store: opening a message never blocks on the network.
    fn inline_images(&self, msg: &Message) -> HashMap<String, String> {
        let mut map = HashMap::new();
        if !msg.body_html.to_ascii_lowercase().contains("cid:") {
            return map;
        }
        let Ok(Some(raw)) = self.storage.raw(&msg.id) else { return map };
        let Ok(atts) = self.storage.attachments(&msg.id) else { return map };
        let dir = self.cache_dir(&msg.id);
        for a in atts.iter().filter(|a| !a.content_id.is_empty() && a.mime.starts_with("image/")) {
            let path = dir.join(format!("inline-{}", a.idx));
            if !path.exists() {
                let Some(bytes) = parse::attachment_bytes(&raw, a.idx) else { continue };
                if std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, bytes)).is_err() {
                    continue;
                }
            }
            if let Ok(url) = url::Url::from_file_path(&path) {
                map.insert(a.content_id.clone(), url.to_string());
            }
        }
        map
    }

    fn message_detail(&self, id: &str, allow_remote: bool) -> Result<Value, String> {
        let msg = self.message(id)?;
        let trusted = self.trusted_senders().contains(&msg.sender_email.to_lowercase());
        let allow = allow_remote || trusted;
        let (html, has_remote, trackers) = if msg.body_html.trim().is_empty() {
            (String::new(), false, Vec::new())
        } else {
            let r = render::sanitize(&msg.body_html, allow, self.inline_images(&msg));
            (r.html, r.has_remote, r.trackers)
        };
        let attachments: Vec<Value> = self
            .storage
            .attachments(id)
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|a| !a.inline)
            .map(|a| json!({"index": a.idx, "filename": a.filename, "mime": a.mime, "size": a.size}))
            .collect();
        Ok(json!({
            "id": msg.id,
            "body": msg.body,
            "html": html,
            "has_remote": has_remote,
            "trackers": trackers,
            "list_unsubscribe": msg.list_unsubscribe,
            "remote_allowed": allow,
            "sender_trusted": trusted,
            "attachments": attachments,
            "partial": msg.partial,
        }))
    }

    /// Writes an attachment to `path` ("save") or to the cache ("open").
    fn export_attachment(&self, p: &Value) -> Result<PathBuf, String> {
        let msg = self.message(&s(p, "message_id"))?;
        let index = p.get("index").and_then(Value::as_u64).ok_or("Missing attachment index")? as u32;
        let meta = self
            .storage
            .attachments(&msg.id)
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|a| a.idx == index)
            .ok_or("Attachment not found")?;
        let raw = self.ensure_raw(&msg)?;
        let bytes = parse::attachment_bytes(&raw, index).ok_or("Could not decode the attachment")?;
        let target = match s(p, "action").as_str() {
            "save" => {
                let path = PathBuf::from(s(p, "path"));
                if path.as_os_str().is_empty() {
                    return Err("No destination chosen".into());
                }
                path
            }
            _ => {
                let dir = self.cache_dir(&msg.id).join(format!("open-{}", index));
                std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create cache: {}", e))?;
                dir.join(render::safe_filename(&meta.filename))
            }
        };
        std::fs::write(&target, bytes).map_err(|e| format!("Could not write {}: {}", target.display(), e))?;
        Ok(target)
    }

    /// Cheap checks before a send is accepted: files exist and fit.
    fn check_attachments(&self, out: &Outgoing) -> Result<(), String> {
        let mut total = 0u64;
        for path in &out.attachments {
            let meta = std::fs::metadata(path).map_err(|_| format!("Attachment not found: {}", path))?;
            if !meta.is_file() {
                return Err(format!("Not a file: {}", path));
            }
            total += meta.len();
        }
        for f in &out.forward {
            let att = self
                .storage
                .attachments(&f.message_id)
                .map_err(|e| e.to_string())?
                .into_iter()
                .find(|a| a.idx == f.index)
                .ok_or("A forwarded attachment is no longer available")?;
            total += att.size;
        }
        if total > smtp::MAX_ATTACHMENT_BYTES {
            return Err(format!(
                "Attachments total {:.1} MB; most mail servers reject more than 25 MB.",
                total as f64 / 1_048_576.0
            ));
        }
        Ok(())
    }

    fn load_attachments(&self, out: &Outgoing) -> Result<Vec<OutAttachment>, String> {
        let mut files = Vec::new();
        for path in &out.attachments {
            let bytes = std::fs::read(path).map_err(|e| format!("Could not read {}: {}", path, e))?;
            let filename = Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "attachment".into());
            let mime = mime_guess::from_path(path).first_or_octet_stream().essence_str().to_string();
            files.push(OutAttachment { filename, mime, bytes });
        }
        for f in &out.forward {
            let msg = self.message(&f.message_id)?;
            let meta = self
                .storage
                .attachments(&msg.id)
                .map_err(|e| e.to_string())?
                .into_iter()
                .find(|a| a.idx == f.index)
                .ok_or("A forwarded attachment is no longer available")?;
            let raw = self.ensure_raw(&msg)?;
            let bytes = parse::attachment_bytes(&raw, f.index).ok_or("Could not decode a forwarded attachment")?;
            files.push(OutAttachment { filename: meta.filename, mime: meta.mime, bytes });
        }
        Ok(files)
    }

    // -------------------------------------------------------------------- AI

    /// Up to five messages that came before `msg` in its conversation, newest
    /// first. Ones that cannot be downloaded in full keep their preview.
    fn earlier_in_thread(&self, msg: &Message) -> Vec<Message> {
        let Ok(thread) = self.storage.get_thread(&msg.thread_id, msg.folder == "trash") else {
            return Vec::new();
        };
        thread
            .into_iter()
            .filter(|m| m.id != msg.id && m.message_id != msg.message_id && m.date_ts <= msg.date_ts)
            .rev()
            .take(5)
            .map(|m| {
                let id = m.id.clone();
                self.message(&id).and_then(|full| self.ensure_full(full)).unwrap_or(m)
            })
            .collect()
    }

    fn run_ai(&self, p: &Value) {
        let request_id = s(p, "request_id");
        let task_name = s(p, "task");
        let message_id = s(p, "message_id");
        let result = (|| -> Result<String, String> {
            // The AI reads the whole email, not the preview kept by sync, and
            // the earlier messages of its conversation.
            let msg = self.ensure_full(self.message(&message_id)?)?;
            let earlier = self.earlier_in_thread(&msg);
            let cfg = ai::load_config(&self.storage);
            let signature = Some(self.storage.get_setting("signature.name").ok().flatten().unwrap_or_default())
                .filter(|n| !n.trim().is_empty())
                .or_else(|| self.account(&msg.account_id).ok().map(|a| a.name))
                .unwrap_or_default();
            let tone = s(p, "tone");
            let question = s(p, "question");
            let task = match task_name.as_str() {
                "summarize" => ai::Task::Summarize,
                "reply" => ai::Task::Reply { tone: &tone, signature: &signature },
                "ask" => ai::Task::Ask { question: &question },
                other => return Err(format!("Unknown AI task {}", other)),
            };
            let (system, user) = ai::build_prompt(task, &msg, &earlier);
            let rid = request_id.clone();
            let text = ai::run(&cfg, &system, &user, &mut |delta| {
                self.emit(json!({"event": "ai_chunk", "request_id": rid, "text": delta}));
            })?;
            if task_name == "summarize" {
                let _ = self.storage.set_summary(&message_id, &text);
            }
            Ok(text)
        })();
        match result {
            Ok(text) => self.emit(json!({"event": "ai_finished", "request_id": request_id, "task": task_name,
                                          "message_id": message_id, "text": text})),
            Err(e) => self.emit(json!({"event": "ai_error", "request_id": request_id, "task": task_name, "error": e})),
        }
    }
}

fn is_allowed_setting(key: &str) -> bool {
    matches!(
        key,
        "ai.provider"
            | "notify.mode"
            | "signature.name"
            | "send.undo_seconds"
            | "inbox.split"
            | "mcp.allow_changes"
            | "mcp.allow_send"
            | "mcp.accounts"
            | "oauth.google.client_id"
            | "oauth.google.client_secret"
            | "oauth.microsoft.client_id"
    ) || ai::PROVIDERS.iter().any(|p| key == format!("ai.{}.model", p) || key == format!("ai.{}.base_url", p))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> Arc<Engine> {
        std::env::set_var("GIST_SECRET_BACKEND", "memory");
        Engine::open(":memory:").unwrap()
    }

    #[test]
    fn account_validation_and_secret_storage() {
        let e = engine();
        let bad = e.call("save_account", &json!({"email": "nope", "imap_host": "x", "imap_port": 993, "username": "", "name": ""}));
        assert!(bad.unwrap_err().contains("email"));

        let no_pw = e.call("save_account", &json!({"email": "a@b.c", "imap_host": "127.0.0.1", "imap_port": 1, "username": "", "name": ""}));
        assert!(no_pw.unwrap_err().contains("password"));

        let acc = e
            .call("save_account", &json!({"id": "t1", "email": "a@b.c", "imap_host": "127.0.0.1", "imap_port": 1,
                                         "username": "", "name": "", "password": "pw"}))
            .unwrap();
        assert_eq!(acc["username"], "a@b.c");
        assert_eq!(secrets::get(&secrets::password_key("t1")).unwrap().as_deref(), Some("pw"));
        // Editing without a new password keeps the stored one.
        e.call("save_account", &json!({"id": "t1", "email": "a@b.c", "imap_host": "127.0.0.1", "imap_port": 1, "username": "", "name": "Work"}))
            .unwrap();
        assert_eq!(e.call("list_accounts", &Value::Null).unwrap()[0]["name"], "Work");

        e.call("remove_account", &json!({"id": "t1"})).unwrap();
        assert!(secrets::get(&secrets::password_key("t1")).unwrap().is_none());
    }

    #[test]
    fn local_actions_queue_server_ops() {
        let e = engine();
        e.storage
            .save_account(&Account {
                id: "a".into(), name: "A".into(), email: "a@x.io".into(), imap_host: "127.0.0.1".into(),
                imap_port: 1, smtp_host: String::new(), smtp_port: 465, username: "a".into(),
                auth: AuthKind::Password, color: String::new(),
            })
            .unwrap();
        let m = Message { id: "m1".into(), account_id: "a".into(), remote_uid: 5, folder: "inbox".into(),
                          is_unread: true, message_id: "<m1@x>".into(), ..Default::default() };
        e.storage.insert_local(&m, &[], None).unwrap();

        e.call("set_read", &json!({"id": "m1", "read": true})).unwrap();
        e.call("set_starred", &json!({"id": "m1", "starred": true})).unwrap();
        e.call("move", &json!({"id": "m1", "folder": "archive"})).unwrap();

        let ops = e.storage.pending_ops("a").unwrap();
        let summary: Vec<(String, String)> = ops.iter().map(|o| (o.op.clone(), o.arg.clone())).collect();
        // The move waits out its undo window before it is pushed.
        assert_eq!(summary, vec![("flag_seen".into(), "1".into()), ("flag_flagged".into(), "1".into())]);
        let held = e.storage.next_op_ready_at().unwrap().expect("move is queued");
        assert!(held > chrono::Utc::now().timestamp());
        let stored = e.storage.get_message("m1").unwrap().unwrap();
        assert!(!stored.is_unread && stored.is_starred);
        assert_eq!(stored.folder, "archive");

        // Deleting from Trash removes it for good.
        e.call("delete", &json!({"id": "m1"})).unwrap();
        e.storage.move_local("m1", "trash").unwrap();
        e.call("delete", &json!({"id": "m1"})).unwrap();
        assert!(e.storage.get_message("m1").unwrap().is_none());
    }

    fn account(e: &Arc<Engine>, id: &str) {
        e.storage
            .save_account(&Account {
                id: id.into(), name: id.into(), email: format!("{}@x.io", id), imap_host: "127.0.0.1".into(),
                imap_port: 1, smtp_host: "127.0.0.1".into(), smtp_port: 1, username: id.into(),
                auth: AuthKind::Password, color: String::new(),
            })
            .unwrap();
    }

    fn mail(id: &str, account: &str, uid: u32, ts: i64, bulk: bool) -> Message {
        Message {
            id: id.into(), account_id: account.into(), remote_uid: uid, folder: "inbox".into(), is_unread: true,
            message_id: format!("<{}@x>", id), subject: format!("Subject {}", id), sender_email: format!("{}@people.example", id),
            date_ts: ts, bulk, ..Default::default()
        }
    }

    fn subjects(v: &Value) -> Vec<String> {
        v.as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn inbox_splits_people_from_lists_and_by_account() {
        let e = engine();
        account(&e, "a");
        account(&e, "b");
        e.storage.insert_local(&mail("person", "a", 1, 300, false), &[], None).unwrap();
        e.storage.insert_local(&mail("news", "a", 2, 200, true), &[], None).unwrap();
        let mut alert = mail("alert", "b", 3, 100, true);
        alert.is_important = true; // a security notice from a machine
        e.storage.insert_local(&alert, &[], None).unwrap();

        let list = |p: Value| subjects(&e.call("list_threads", &p).unwrap());
        assert_eq!(list(json!({"folder": "inbox"})), ["person", "news", "alert"]);
        assert_eq!(list(json!({"folder": "inbox", "category": "important"})), ["person", "alert"]);
        assert_eq!(list(json!({"folder": "inbox", "category": "other"})), ["news"]);
        assert_eq!(list(json!({"folder": "inbox", "account_id": "b"})), ["alert"]);
        assert_eq!(list(json!({"folder": "inbox", "account_id": "a", "category": "other"})), ["news"]);

        let c = e.call("counts", &json!({})).unwrap();
        assert_eq!((c["inbox_unread"].as_i64(), c["important_unread"].as_i64(), c["other_unread"].as_i64()), (Some(3), Some(2), Some(1)));
        assert_eq!(e.call("counts", &json!({"account_id": "a"})).unwrap()["inbox_unread"], 2);
    }

    #[test]
    fn snooze_hides_until_due_or_a_reply_arrives() {
        let e = engine();
        account(&e, "a");
        e.storage.insert_local(&mail("m1", "a", 0, 100, false), &[], None).unwrap();
        e.storage.insert_local(&mail("m2", "a", 0, 50, false), &[], None).unwrap();
        let later = chrono::Utc::now().timestamp() + 3600;
        e.call("snooze", &json!({"ids": ["m1"], "until": later})).unwrap();

        let inbox = || subjects(&e.call("list_threads", &json!({"folder": "inbox"})).unwrap());
        assert_eq!(inbox(), ["m2"]);
        let snoozed = e.call("list_threads", &json!({"folder": "snoozed"})).unwrap();
        assert_eq!(subjects(&snoozed), ["m1"]);
        assert_eq!(snoozed[0]["snoozed_until"], later);
        assert_eq!(e.call("counts", &json!({})).unwrap()["snoozed"], 1);
        assert_eq!(e.call("counts", &json!({})).unwrap()["inbox_unread"], 1, "snoozed mail is not counted");

        // Undo puts it back.
        e.call("undo", &json!({})).unwrap();
        assert_eq!(inbox(), ["m1", "m2"]);

        // Due: it wakes at the top, unread, and is announced.
        e.call("snooze", &json!({"ids": ["m2"], "until": later})).unwrap();
        e.storage.set_flag("m2", "is_unread", false).unwrap();
        e.storage.set_snooze(&["m2".to_string()], chrono::Utc::now().timestamp() - 1).unwrap();
        e.wake_snoozed();
        assert_eq!(inbox(), ["m2", "m1"], "woken mail sorts by when it woke");
        assert!(e.storage.get_message("m2").unwrap().unwrap().is_unread);

        // A new message in a snoozed conversation brings it back at once.
        e.call("snooze", &json!({"ids": ["m1"], "until": later})).unwrap();
        let mut reply = mail("r1", "a", 9, chrono::Utc::now().timestamp() + 5, false);
        reply.in_reply_to = "<m1@x>".into();
        assert!(e.storage.upsert_synced(&reply, &[], None).unwrap());
        assert_eq!(inbox(), ["r1", "m2"]);
        assert_eq!(e.call("counts", &json!({})).unwrap()["snoozed"], 0);
    }

    #[test]
    fn archive_waits_for_undo_then_reaches_the_server() {
        let e = engine();
        account(&e, "a");
        e.storage.insert_local(&mail("m1", "a", 7, 100, false), &[], None).unwrap();
        e.storage.insert_local(&mail("m2", "a", 8, 90, false), &[], None).unwrap();

        let r = e.call("move", &json!({"ids": ["m1", "m2"], "folder": "archive"})).unwrap();
        assert_eq!(r["moved"], 2);
        assert!(e.storage.pending_ops("a").unwrap().is_empty(), "held for the undo window");
        assert_eq!(e.storage.get_message("m1").unwrap().unwrap().folder, "archive");

        e.call("undo", &json!({})).unwrap();
        let m1 = e.storage.get_message("m1").unwrap().unwrap();
        assert_eq!((m1.folder.as_str(), m1.remote_uid), ("inbox", 7), "back where it was, server UID kept");
        assert!(e.storage.next_op_ready_at().unwrap().is_none(), "nothing left to push");
        assert!(e.call("undo", &json!({})).is_err(), "only the last change undoes");

        // Not undone: pushed once the window has passed.
        e.call("delete", &json!({"id": "m2"})).unwrap();
        let ready_at = e.storage.next_op_ready_at().unwrap().unwrap();
        assert!(ready_at > chrono::Utc::now().timestamp());
        e.storage.enqueue_op("a", "flag_seen", "inbox", 1, "1").unwrap();
        assert_eq!(e.storage.pending_ops("a").unwrap().len(), 1, "ready ops are pushed, held ones wait");
    }

    #[test]
    fn a_send_can_be_taken_back_while_it_waits() {
        let e = engine();
        account(&e, "a");
        let (tx, rx) = std::sync::mpsc::channel::<Value>();
        let tx = Mutex::new(tx);
        e.set_emitter(Some(Arc::new(move |v: Value| {
            let _ = tx.lock().unwrap().send(v);
        })));
        let r = e
            .call("send", &json!({"account_id": "a", "request_id": "r1", "to": "b@x.io", "subject": "Hi",
                                  "body": "Hello", "undo_seconds": 2}))
            .unwrap();
        assert_eq!(r["undo_seconds"], 2);
        e.call("cancel_send", &json!({"request_id": "r1"})).unwrap();
        let ev = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(ev["event"], "send_cancelled");
        assert!(e.call("cancel_send", &json!({"request_id": "r1"})).is_err(), "nothing waiting any more");
    }

    #[test]
    fn conversation_actions_cover_every_message() {
        let e = engine();
        e.storage
            .save_account(&Account {
                id: "a".into(), name: "A".into(), email: "a@x.io".into(), imap_host: "127.0.0.1".into(),
                imap_port: 1, smtp_host: String::new(), smtp_port: 465, username: "a".into(),
                auth: AuthKind::Password, color: String::new(),
            })
            .unwrap();
        for (id, uid, parent) in [("m1", 5, ""), ("m2", 6, "<m1@x>")] {
            let m = Message { id: id.into(), account_id: "a".into(), remote_uid: uid, folder: "inbox".into(),
                              is_unread: true, message_id: format!("<{}@x>", id), in_reply_to: parent.into(),
                              subject: "Plan".into(), ..Default::default() };
            e.storage.insert_local(&m, &[], None).unwrap();
        }
        let rows = e.call("list_threads", &json!({"folder": "inbox"})).unwrap();
        assert_eq!(rows.as_array().unwrap().len(), 1);
        assert_eq!(rows[0]["count"], 2);
        assert_eq!(e.call("counts", &json!({})).unwrap()["inbox_unread"], 1, "one unread conversation");

        e.call("set_read", &json!({"ids": rows[0]["ids"], "read": true})).unwrap();
        e.call("move", &json!({"ids": rows[0]["ids"], "folder": "archive"})).unwrap();
        for id in ["m1", "m2"] {
            let m = e.storage.get_message(id).unwrap().unwrap();
            assert!(!m.is_unread && m.folder == "archive", "{} was left behind", id);
        }
        let thread = e.call("get_thread", &json!({"thread_id": rows[0]["thread_id"]})).unwrap();
        assert_eq!(thread.as_array().unwrap().len(), 2);
    }

    #[test]
    fn opening_a_partial_message_loads_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("GIST_SECRET_BACKEND", "memory");
        let e = Engine::open(dir.path().join("gist.db").to_str().unwrap()).unwrap();
        let events = Arc::new(Mutex::new(Vec::<Value>::new()));
        let sink = Arc::clone(&events);
        e.set_emitter(Some(Arc::new(move |v| sink.lock().unwrap().push(v))));
        let acc = crate::parse::tests::account();
        e.storage.save_account(&acc).unwrap();

        let full = crate::parse::tests::RICH.as_bytes();
        let p = parse::parse_preview(&full[..600], &acc, "inbox", 1, 1, 0).unwrap();
        e.storage.upsert_synced(&p.message, &p.attachments, None).unwrap();
        // Stands in for the server: ensure_raw finds the full source locally.
        e.storage.set_raw(&p.message.id, full).unwrap();

        let d = e.call("get_message", &json!({"id": p.message.id})).unwrap();
        assert_eq!(d["partial"], true);
        assert_eq!(d["html"], "");

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while e.storage.get_message(&p.message.id).unwrap().unwrap().partial {
            assert!(std::time::Instant::now() < deadline, "full message never arrived");
            thread::sleep(Duration::from_millis(20));
        }
        thread::sleep(Duration::from_millis(50));
        assert!(events.lock().unwrap().iter().any(|v| v["event"] == "message_loaded" && v["id"] == p.message.id.as_str()));

        let d = e.call("get_message", &json!({"id": p.message.id})).unwrap();
        assert_eq!(d["partial"], false);
        assert!(d["html"].as_str().unwrap().contains("your order"));
        assert_eq!(d["attachments"][0]["filename"], "receipt.pdf");
    }

    #[test]
    fn detail_renders_html_and_exports_attachments() {
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("GIST_SECRET_BACKEND", "memory");
        let e = Engine::open(dir.path().join("gist.db").to_str().unwrap()).unwrap();
        let acc = crate::parse::tests::account();
        e.storage.save_account(&acc).unwrap();
        let raw = crate::parse::tests::RICH.as_bytes();
        let p = parse::parse_message(raw, &acc, "inbox", 1, 1, 0).unwrap();
        e.storage.upsert_synced(&p.message, &p.attachments, Some(raw)).unwrap();
        let id = p.message.id.clone();

        let d = e.call("get_message", &json!({"id": id})).unwrap();
        let html = d["html"].as_str().unwrap();
        assert!(html.contains("your order") && !html.contains("<script"));
        assert!(html.contains("file://"), "inline logo served from cache: {}", html);
        assert_eq!(d["has_remote"], true);
        assert_eq!(d["attachments"].as_array().unwrap().len(), 1, "inline image is not listed");
        assert_eq!(d["attachments"][0]["filename"], "receipt.pdf");

        e.call("trust_sender_images", &json!({"email": "NEWS@shop.example"})).unwrap();
        let d = e.call("get_message", &json!({"id": id})).unwrap();
        assert_eq!(d["remote_allowed"], true);
        assert!(d["html"].as_str().unwrap().contains("track.example"));

        let out = dir.path().join("saved.pdf");
        let path = e
            .export_attachment(&json!({"message_id": id, "index": 1, "action": "save", "path": out.to_str().unwrap()}))
            .unwrap();
        assert_eq!(std::fs::read(path).unwrap(), b"%PDF-1.4\n");
        let opened = e.export_attachment(&json!({"message_id": id, "index": 1, "action": "open"})).unwrap();
        assert!(opened.starts_with(dir.path().join("cache")) && opened.ends_with("receipt.pdf"));

        // Forwarding pulls the attachment out of the stored source.
        let fwd = Outgoing { forward: vec![smtp::ForwardRef { message_id: id.clone(), index: 1 }], ..Default::default() };
        e.check_attachments(&fwd).unwrap();
        let files = e.load_attachments(&fwd).unwrap();
        assert_eq!((files[0].filename.as_str(), files[0].bytes.as_slice()), ("receipt.pdf", &b"%PDF-1.4\n"[..]));

        let missing = Outgoing { attachments: vec!["/nonexistent/x.bin".into()], ..Default::default() };
        assert!(e.check_attachments(&missing).unwrap_err().contains("not found"));
    }

    #[test]
    fn settings_roundtrip_and_reject_unknown() {
        let e = engine();
        e.call("set_settings", &json!({"ai.provider": "anthropic", "ai_key.anthropic": "sk-test", "notify.mode": "important"}))
            .unwrap();
        let st = e.call("get_settings", &Value::Null).unwrap();
        assert_eq!(st["ai_provider"], "anthropic");
        assert_eq!(st["ai_has_key"]["anthropic"], true);
        assert_eq!(st["ai_models"]["anthropic"], "claude-opus-5-5");
        assert_eq!(st["notify_mode"], "important");
        assert!(e.call("set_settings", &json!({"evil": "1"})).is_err());
    }
}
