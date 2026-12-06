//! The engine: owns storage, runs background work (sync, IDLE, sending, AI,
//! OAuth) and reports progress as JSON events through a single callback.

use crate::ai;
use crate::imap::{self as imapc, OpOutcome};
use crate::models::{Account, AuthKind, Message};
use crate::oauth;
use crate::secrets;
use crate::smtp::{self, Outgoing};
use crate::storage::Storage;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

pub type Emit = Arc<dyn Fn(Value) + Send + Sync>;

const ACCOUNT_COLORS: [&str; 6] = ["#64D2FF", "#FFD60A", "#30D158", "#FF9F0A", "#BF5AF2", "#FF6482"];
const IDLE_REFRESH: Duration = Duration::from_secs(240);
const POLL_INTERVAL: Duration = Duration::from_secs(300);

#[derive(Default)]
struct Worker {
    sync_lock: Mutex<()>,
    resync: AtomicBool,
    idle_running: AtomicBool,
}

pub struct Engine {
    pub storage: Arc<Storage>,
    emit: Mutex<Option<Emit>>,
    workers: Mutex<HashMap<String, Arc<Worker>>>,
    shutdown: AtomicBool,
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
        Ok(Arc::new(Engine {
            storage: Arc::new(storage),
            emit: Mutex::new(None),
            workers: Mutex::new(HashMap::new()),
            shutdown: AtomicBool::new(false),
        }))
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
            "counts" => {
                let (unread, starred) = self.storage.counts().map_err(|e| e.to_string())?;
                Ok(json!({"inbox_unread": unread, "starred": starred}))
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
                smtp::build(&account, &out)?;
                let me = Arc::clone(self);
                let request_id = s(p, "request_id");
                thread::spawn(move || match me.send_now(&account, &out) {
                    Ok(()) => me.emit(json!({"event": "send_finished", "request_id": request_id})),
                    Err(e) => me.emit(json!({"event": "send_error", "request_id": request_id, "error": e})),
                });
                Ok(Value::Null)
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
            let res = imapc::sync_folder(&mut session, &self.storage, account, logical, &remote, caps.gmail)?;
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
                let outcome = match session.idle() {
                    Ok(handle) => handle.wait_with_timeout(IDLE_REFRESH),
                    Err(e) => Err(e),
                };
                match outcome {
                    Ok(imap::extensions::idle::WaitOutcome::MailboxChanged) => self.sync_blocking(account_id),
                    Ok(imap::extensions::idle::WaitOutcome::TimedOut) => {}
                    Err(_) => break, // reconnect
                }
            }
            self.sleep_while_alive(account_id, Duration::from_secs(5));
        }
    }

    // ------------------------------------------------------------------ send

    fn send_now(&self, account: &Account, out: &Outgoing) -> Result<(), String> {
        let (mime, message_id) = smtp::build(account, out)?;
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

        let now = chrono::Utc::now();
        let local = Message {
            id: format!("{}:local:{}", account.id, message_id.trim_matches(|c| c == '<' || c == '>')),
            account_id: account.id.clone(),
            remote_uid: 0,
            message_id,
            in_reply_to: out.in_reply_to.clone(),
            references: out.references.clone(),
            sender_name: account.name.clone(),
            sender_email: account.email.clone(),
            to_addrs: out.to.clone(),
            cc_addrs: out.cc.clone(),
            subject: out.subject.clone(),
            snippet: imapc::make_snippet(&out.body),
            body: out.body.clone(),
            date: now.to_rfc3339(),
            date_ts: now.timestamp(),
            folder: "sent".into(),
            is_unread: false,
            ..Default::default()
        };
        let _ = self.storage.insert_local(&local);
        Ok(())
    }

    // -------------------------------------------------------------------- AI

    fn run_ai(&self, p: &Value) {
        let request_id = s(p, "request_id");
        let task_name = s(p, "task");
        let message_id = s(p, "message_id");
        let result = (|| -> Result<String, String> {
            let msg = self.message(&message_id)?;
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
            let (system, user) = ai::build_prompt(task, &msg);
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
        e.storage.insert_local(&m).unwrap();

        e.call("set_read", &json!({"id": "m1", "read": true})).unwrap();
        e.call("set_starred", &json!({"id": "m1", "starred": true})).unwrap();
        e.call("move", &json!({"id": "m1", "folder": "archive"})).unwrap();

        let ops = e.storage.pending_ops("a").unwrap();
        let summary: Vec<(String, String)> = ops.iter().map(|o| (o.op.clone(), o.arg.clone())).collect();
        assert_eq!(summary, vec![
            ("flag_seen".into(), "1".into()),
            ("flag_flagged".into(), "1".into()),
            ("move".into(), "archive".into()),
        ]);
        let stored = e.storage.get_message("m1").unwrap().unwrap();
        assert!(!stored.is_unread && stored.is_starred);
        assert_eq!(stored.folder, "archive");

        // Deleting from Trash removes it for good.
        e.call("delete", &json!({"id": "m1"})).unwrap();
        e.storage.move_local("m1", "trash").unwrap();
        e.call("delete", &json!({"id": "m1"})).unwrap();
        assert!(e.storage.get_message("m1").unwrap().is_none());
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
