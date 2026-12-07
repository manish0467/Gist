//! gist-mcp: Gist's mail for AI apps (Claude Desktop, Claude Code, Cursor, …)
//! through the Model Context Protocol, over stdio.
//!
//! The server opens the same database as the app and never syncs on its own
//! while the app runs: changes are queued, and the app is asked over D-Bus to
//! show them and push them to the server. What the AI app may do is set in
//! Gist's settings (mcp.*): reading is always allowed, organising mail can be
//! turned off, sending is off until turned on, and accounts can be left out.
//! Trash is never shown, and sign-in codes and security messages are hidden.

use crate::engine::Engine;
use crate::models::{Account, Message};
use crate::parse::is_security_notice;
use serde_json::{json, Value};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Protocol versions this server speaks, newest first.
pub const PROTOCOL_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const BODY_LIMIT: usize = 15_000;
const HIDDEN: &str = "[Hidden: Gist does not share sign-in codes and security messages with AI apps.]";

/// The running Gist app, as seen from gist-mcp.
pub trait AppLink: Send + Sync {
    /// Asks the app to show changes made here and push them to the server.
    /// False when the app is not running.
    fn refresh(&self) -> bool;
    /// Opens a draft in the app's composer for the user to check and send,
    /// starting the app if needed.
    fn draft(&self, draft: &Value) -> Result<(), String>;
}

/// What the AI app may do, from Gist's settings.
struct Policy {
    allow_changes: bool,
    allow_send: bool,
    /// Account ids it may see; empty means all.
    accounts: Vec<String>,
}

impl Policy {
    fn allows(&self, account_id: &str) -> bool {
        self.accounts.is_empty() || self.accounts.iter().any(|a| a == account_id)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Read,
    Change,
    Draft,
    Send,
}

pub struct Server {
    engine: Arc<Engine>,
    app: Box<dyn AppLink>,
    events: Mutex<Receiver<Value>>,
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string()
}

/// A subject as AI apps see it: in sign-in and security messages, anything
/// that looks like a code (four or more digits, or a word mixing letters and
/// digits) is masked, because codes are often in the subject itself.
pub fn shown_subject(subject: &str) -> String {
    if !is_security_notice(subject) {
        return subject.to_string();
    }
    subject
        .split_inclusive(|c: char| !c.is_alphanumeric() && c != '-')
        .map(|part| {
            let word: String = part.chars().take_while(|c| c.is_alphanumeric() || *c == '-').collect();
            let digits = word.chars().filter(char::is_ascii_digit).count();
            let letters = word.chars().filter(|c| c.is_alphabetic()).count();
            if digits >= 4 || (digits >= 2 && letters > 0 && word.len() >= 6) {
                "•".repeat(word.chars().count().min(8)) + &part[word.len()..]
            } else {
                part.to_string()
            }
        })
        .collect()
}

fn from_line(name: &str, email: &str) -> String {
    if name.is_empty() || name == email {
        email.to_string()
    } else {
        format!("{} <{}>", name, email)
    }
}

impl Server {
    pub fn new(engine: Arc<Engine>, app: Box<dyn AppLink>) -> Server {
        // The app syncs; this process only queues changes (see after_change).
        engine.set_background_sync(false);
        let (tx, rx) = channel::<Value>();
        let tx = Mutex::new(tx);
        engine.set_emitter(Some(Arc::new(move |v: Value| {
            let _ = tx.lock().unwrap().send(v);
        })));
        Server { engine, app, events: Mutex::new(rx) }
    }

    /// Answers one JSON-RPC message; None for notifications.
    pub fn handle(&self, msg: &Value) -> Option<Value> {
        let id = msg.get("id")?.clone();
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let result = match method {
            "initialize" => Ok(self.initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": self.tool_list()})),
            "tools/call" => Ok(self.call_tool(&params)),
            "resources/list" => Ok(json!({"resources": []})),
            "prompts/list" => Ok(json!({"prompts": []})),
            _ => Err((-32601, format!("Method not found: {}", method))),
        };
        Some(match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err((code, message)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}),
        })
    }

    fn initialize(&self, params: &Value) -> Value {
        let asked = text(params, "protocolVersion");
        let version = PROTOCOL_VERSIONS.iter().find(|v| **v == asked).unwrap_or(&PROTOCOL_VERSIONS[0]);
        json!({
            "protocolVersion": version,
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": "gist", "title": "Gist mail", "version": env!("CARGO_PKG_VERSION")},
            "instructions": "The user's email, from the Gist mail app on this computer. Conversations are \
                identified by thread_id; use list_conversations or search_mail first, then read_conversation. \
                Write replies with draft_reply: they open in Gist for the user to check and send. Trash is not \
                shown and sign-in or security messages are hidden."
        })
    }

    fn policy(&self) -> Policy {
        let get = |k: &str| self.engine.storage.get_setting(k).ok().flatten().unwrap_or_default();
        Policy {
            allow_changes: get("mcp.allow_changes") != "0",
            allow_send: get("mcp.allow_send") == "1",
            accounts: get("mcp.accounts")
                .split(',')
                .map(|a| a.trim().to_string())
                .filter(|a| !a.is_empty())
                .collect(),
        }
    }

    // ----------------------------------------------------------- tool list

    fn tools(&self) -> Vec<(Kind, Value)> {
        let ids = json!({"type": "array", "items": {"type": "string"}, "description": "thread_id values from list_conversations or search_mail"});
        let account = json!({"type": "string", "description": "Account id or email address; all accounts when left out"});
        vec![
            (Kind::Read, json!({
                "name": "list_accounts",
                "title": "List mail accounts",
                "description": "The email accounts in Gist, with unread counts.",
                "inputSchema": {"type": "object", "properties": {}},
            })),
            (Kind::Read, json!({
                "name": "list_conversations",
                "title": "List conversations",
                "description": "Conversations in a folder, newest first. The Inbox is split: \"important\" is mail \
                    from people, \"other\" is newsletters, notifications and other automated mail.",
                "inputSchema": {"type": "object", "properties": {
                    "folder": {"type": "string", "enum": ["inbox", "important", "other", "starred", "snoozed", "sent", "archive"],
                               "description": "Default inbox (both sides)"},
                    "account": account,
                    "unread_only": {"type": "boolean"},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 100, "description": "Default 20"}
                }},
            })),
            (Kind::Read, json!({
                "name": "search_mail",
                "title": "Search mail",
                "description": "Finds conversations whose subject, sender or text contains the words, in every folder but Trash.",
                "inputSchema": {"type": "object", "required": ["query"], "properties": {
                    "query": {"type": "string"},
                    "account": account,
                    "limit": {"type": "integer", "minimum": 1, "maximum": 100, "description": "Default 20"}
                }},
            })),
            (Kind::Read, json!({
                "name": "read_conversation",
                "title": "Read a conversation",
                "description": "Every message of a conversation, oldest first, with full text. Give thread_id, or a message_id.",
                "inputSchema": {"type": "object", "properties": {
                    "thread_id": {"type": "string"},
                    "message_id": {"type": "string"}
                }},
            })),
            (Kind::Change, json!({
                "name": "archive",
                "title": "Archive conversations",
                "description": "Moves conversations out of the Inbox into the Archive.",
                "inputSchema": {"type": "object", "required": ["thread_ids"], "properties": {"thread_ids": ids}},
            })),
            (Kind::Change, json!({
                "name": "move_to_inbox",
                "title": "Move back to the Inbox",
                "description": "Moves archived conversations back to the Inbox.",
                "inputSchema": {"type": "object", "required": ["thread_ids"], "properties": {"thread_ids": ids}},
            })),
            (Kind::Change, json!({
                "name": "trash",
                "title": "Move to Trash",
                "description": "Moves conversations to the Trash. Gist's own Trash keeps them until the user empties it.",
                "inputSchema": {"type": "object", "required": ["thread_ids"], "properties": {"thread_ids": ids}},
            })),
            (Kind::Change, json!({
                "name": "mark_read",
                "title": "Mark read or unread",
                "description": "Marks conversations read, or unread with read: false.",
                "inputSchema": {"type": "object", "required": ["thread_ids"], "properties": {
                    "thread_ids": ids, "read": {"type": "boolean", "description": "Default true"}
                }},
            })),
            (Kind::Change, json!({
                "name": "star",
                "title": "Star or unstar",
                "description": "Stars conversations, or removes their stars with starred: false.",
                "inputSchema": {"type": "object", "required": ["thread_ids"], "properties": {
                    "thread_ids": ids, "starred": {"type": "boolean", "description": "Default true"}
                }},
            })),
            (Kind::Change, json!({
                "name": "snooze",
                "title": "Snooze conversations",
                "description": "Hides Inbox conversations until a time, when they come back to the top, unread. \
                    A new reply brings a conversation back sooner.",
                "inputSchema": {"type": "object", "required": ["thread_ids", "until"], "properties": {
                    "thread_ids": ids,
                    "until": {"type": "string", "description": "ISO 8601 date and time, like 2026-12-08T09:00; local time unless an offset is given"}
                }},
            })),
            (Kind::Draft, json!({
                "name": "draft_reply",
                "title": "Draft a reply",
                "description": "Opens a reply in Gist's composer with this text, for the user to check and send. Nothing is sent.",
                "inputSchema": {"type": "object", "required": ["message_id", "body"], "properties": {
                    "message_id": {"type": "string", "description": "The message replied to (from read_conversation)"},
                    "body": {"type": "string", "description": "Plain text; Gist adds the quoted original"},
                    "reply_all": {"type": "boolean"}
                }},
            })),
            (Kind::Draft, json!({
                "name": "draft_email",
                "title": "Draft a new email",
                "description": "Opens a new message in Gist's composer, for the user to check and send. Nothing is sent.",
                "inputSchema": {"type": "object", "required": ["to", "subject", "body"], "properties": {
                    "to": {"type": "string"}, "cc": {"type": "string"},
                    "subject": {"type": "string"}, "body": {"type": "string"}, "account": account
                }},
            })),
            (Kind::Send, json!({
                "name": "send_email",
                "title": "Send an email",
                "description": "Sends a message at once. Prefer draft_reply or draft_email unless the user asked you to send.",
                "inputSchema": {"type": "object", "required": ["to", "subject", "body"], "properties": {
                    "to": {"type": "string"}, "cc": {"type": "string"},
                    "subject": {"type": "string"}, "body": {"type": "string"}, "account": account,
                    "reply_to_message_id": {"type": "string", "description": "Send as a reply to this message"}
                }},
            })),
        ]
    }

    fn tool_list(&self) -> Vec<Value> {
        let policy = self.policy();
        self.tools()
            .into_iter()
            .filter(|(kind, _)| match kind {
                Kind::Change => policy.allow_changes,
                Kind::Send => policy.allow_send,
                _ => true,
            })
            .map(|(kind, mut tool)| {
                tool["annotations"] = json!({
                    "readOnlyHint": kind == Kind::Read,
                    "destructiveHint": kind == Kind::Send || tool["name"] == "trash",
                    "idempotentHint": kind == Kind::Read || kind == Kind::Change,
                    "openWorldHint": kind == Kind::Send,
                });
                tool
            })
            .collect()
    }

    // ------------------------------------------------------------ tool calls

    fn call_tool(&self, params: &Value) -> Value {
        let name = text(params, "name");
        let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
        match self.run(&name, &args) {
            Ok(v) => json!({"content": [{"type": "text", "text": serde_json::to_string_pretty(&v).unwrap()}],
                            "structuredContent": v, "isError": false}),
            Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
        }
    }

    fn run(&self, name: &str, args: &Value) -> Result<Value, String> {
        let policy = self.policy();
        let kind = self
            .tools()
            .into_iter()
            .find(|(_, t)| t["name"] == name)
            .map(|(k, _)| k)
            .ok_or_else(|| format!("Unknown tool {}", name))?;
        if kind == Kind::Change && !policy.allow_changes {
            return Err("Changing mail is turned off in Gist's settings (Settings → General → AI apps).".into());
        }
        if kind == Kind::Send && !policy.allow_send {
            return Err("Sending is turned off in Gist's settings. Use draft_reply or draft_email instead.".into());
        }
        match name {
            "list_accounts" => self.list_accounts(&policy),
            "list_conversations" => self.list_conversations(&policy, args),
            "search_mail" => self.search(&policy, args),
            "read_conversation" => self.read_conversation(&policy, args),
            "archive" => self.act(&policy, args, |m| m.folder == "inbox", |e, ids| {
                e.call("move", &json!({"ids": ids, "folder": "archive", "undo": false})).map(|_| ())
            }),
            "move_to_inbox" => self.act(&policy, args, |m| m.folder == "archive", |e, ids| {
                e.call("move", &json!({"ids": ids, "folder": "inbox", "undo": false})).map(|_| ())
            }),
            "trash" => self.act(&policy, args, |m| m.folder == "inbox" || m.folder == "archive", |e, ids| {
                e.call("move", &json!({"ids": ids, "folder": "trash", "undo": false})).map(|_| ())
            }),
            "mark_read" => {
                let read = args.get("read").and_then(Value::as_bool).unwrap_or(true);
                if read {
                    self.act(&policy, args, |m| m.is_unread, |e, ids| {
                        e.call("set_read", &json!({"ids": ids, "read": true})).map(|_| ())
                    })
                } else {
                    // Like Gist's U: the newest message becomes unread.
                    self.act_newest(&policy, args, |e, id| e.call("set_read", &json!({"id": id, "read": false})).map(|_| ()))
                }
            }
            "star" => {
                if args.get("starred").and_then(Value::as_bool).unwrap_or(true) {
                    self.act_newest(&policy, args, |e, id| e.call("set_starred", &json!({"id": id, "starred": true})).map(|_| ()))
                } else {
                    self.act(&policy, args, |m| m.is_starred, |e, ids| {
                        e.call("set_starred", &json!({"ids": ids, "starred": false})).map(|_| ())
                    })
                }
            }
            "snooze" => {
                let until = parse_time(&text(args, "until"))?;
                if until <= chrono::Utc::now().timestamp() {
                    return Err("until must be in the future.".into());
                }
                self.act(&policy, args, |m| m.folder == "inbox", move |e, ids| {
                    e.call("snooze", &json!({"ids": ids, "until": until, "undo": false})).map(|_| ())
                })
            }
            "draft_reply" => self.draft_reply(&policy, args),
            "draft_email" => {
                let account = self.account(&policy, &text(args, "account"))?;
                self.app.draft(&json!({
                    "account_id": account.id, "to": text(args, "to"), "cc": text(args, "cc"),
                    "subject": text(args, "subject"), "body": args.get("body").and_then(Value::as_str).unwrap_or("")
                }))?;
                Ok(json!({"opened": true, "note": "The message is open in Gist's composer for the user to check and send."}))
            }
            "send_email" => self.send(&policy, args),
            _ => Err(format!("Unknown tool {}", name)),
        }
    }

    fn accounts(&self, policy: &Policy) -> Result<Vec<Account>, String> {
        Ok(self
            .engine
            .storage
            .get_accounts()
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|a| policy.allows(&a.id))
            .collect())
    }

    /// An allowed account by id or email; the first one when `given` is "".
    fn account(&self, policy: &Policy, given: &str) -> Result<Account, String> {
        let all = self.accounts(policy)?;
        if given.is_empty() {
            return all.into_iter().next().ok_or_else(|| "No email account is shared with AI apps.".to_string());
        }
        all.into_iter()
            .find(|a| a.id == given || a.email.eq_ignore_ascii_case(given))
            .ok_or_else(|| format!("No account {} (see list_accounts).", given))
    }

    fn list_accounts(&self, policy: &Policy) -> Result<Value, String> {
        let mut out = Vec::new();
        for a in self.accounts(policy)? {
            let c = self.engine.call("counts", &json!({"account_id": a.id}))?;
            out.push(json!({
                "id": a.id, "email": a.email, "name": a.name,
                "inbox_unread": c["inbox_unread"], "important_unread": c["important_unread"],
                "other_unread": c["other_unread"], "snoozed": c["snoozed"]
            }));
        }
        Ok(json!({"accounts": out}))
    }

    fn rows(&self, policy: &Policy, query: Value, limit: usize, keep: impl Fn(&Value) -> bool) -> Result<Value, String> {
        let names: std::collections::HashMap<String, String> =
            self.accounts(policy)?.into_iter().map(|a| (a.id, a.email)).collect();
        let list = self.engine.call("list_threads", &query)?;
        let rows: Vec<Value> = list
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|r| names.contains_key(r["account_id"].as_str().unwrap_or("")) && keep(r))
            .take(limit)
            .map(|r| {
                let secret = is_security_notice(r["subject"].as_str().unwrap_or(""));
                let snoozed = r["snoozed_until"].as_i64().unwrap_or(0);
                json!({
                    "thread_id": r["thread_id"],
                    "latest_message_id": r["id"],
                    "from": from_line(r["sender_name"].as_str().unwrap_or(""), r["sender_email"].as_str().unwrap_or("")),
                    "subject": shown_subject(r["subject"].as_str().unwrap_or("")),
                    "snippet": if secret { json!(HIDDEN) } else { r["snippet"].clone() },
                    "date": r["date"],
                    "messages": r["count"],
                    "unread": r["unread"],
                    "starred": r["starred"],
                    "important": r["important"],
                    "attachments": r["attachments"],
                    "folder": r["folder"],
                    "account": names.get(r["account_id"].as_str().unwrap_or("")),
                    "snoozed_until": if snoozed > 0 {
                        json!(chrono::DateTime::from_timestamp(snoozed, 0).map(|d| d.to_rfc3339()))
                    } else { Value::Null },
                })
            })
            .collect();
        Ok(json!({"count": rows.len(), "conversations": rows}))
    }

    fn limit(args: &Value) -> usize {
        args.get("limit").and_then(Value::as_u64).unwrap_or(20).clamp(1, 100) as usize
    }

    fn account_filter(&self, policy: &Policy, args: &Value) -> Result<String, String> {
        let given = text(args, "account");
        Ok(if given.is_empty() { String::new() } else { self.account(policy, &given)?.id })
    }

    fn list_conversations(&self, policy: &Policy, args: &Value) -> Result<Value, String> {
        let folder = Some(text(args, "folder")).filter(|f| !f.is_empty()).unwrap_or_else(|| "inbox".into());
        let (folder, category) = match folder.as_str() {
            "important" | "other" => ("inbox".to_string(), folder.clone()),
            "inbox" | "starred" | "snoozed" | "sent" | "archive" => (folder.clone(), String::new()),
            other => return Err(format!("Unknown folder {}", other)),
        };
        let unread_only = args.get("unread_only").and_then(Value::as_bool).unwrap_or(false);
        let query = json!({"folder": folder, "category": category, "limit": 1000,
                           "account_id": self.account_filter(policy, args)?});
        self.rows(policy, query, Self::limit(args), |r| !unread_only || r["unread"] == true)
    }

    fn search(&self, policy: &Policy, args: &Value) -> Result<Value, String> {
        let q = text(args, "query");
        if q.is_empty() {
            return Err("query is empty.".into());
        }
        let query = json!({"folder": "all", "query": q, "limit": 1000, "account_id": self.account_filter(policy, args)?});
        self.rows(policy, query, Self::limit(args), |r| r["folder"] != "trash")
    }

    /// The conversation's messages outside Trash, in allowed accounts.
    fn thread(&self, policy: &Policy, thread_id: &str) -> Result<Vec<Message>, String> {
        let msgs: Vec<Message> = self
            .engine
            .storage
            .get_thread(thread_id, false)
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|m| policy.allows(&m.account_id))
            .collect();
        if msgs.is_empty() {
            return Err(format!("No conversation {} (it may be in Trash).", thread_id));
        }
        Ok(msgs)
    }

    fn read_conversation(&self, policy: &Policy, args: &Value) -> Result<Value, String> {
        let mut thread_id = text(args, "thread_id");
        if thread_id.is_empty() {
            let id = text(args, "message_id");
            let m = self.engine.storage.get_message(&id).map_err(|e| e.to_string())?.ok_or("No such message.")?;
            thread_id = m.thread_id;
        }
        let msgs = self.thread(policy, &thread_id)?;
        let skipped = msgs.len().saturating_sub(20);
        let mut out = Vec::new();
        for m in msgs.into_iter().skip(skipped) {
            let secret = is_security_notice(&m.subject);
            let (m, note) = match self.engine.full_message(&m.id) {
                Ok(full) => (full, None),
                Err(e) => (m, Some(format!("Only the start of this message is stored; the rest could not be downloaded: {}", e))),
            };
            let mut body = if secret { HIDDEN.to_string() } else { m.body.clone() };
            if body.chars().count() > BODY_LIMIT {
                body = body.chars().take(BODY_LIMIT).collect::<String>() + "\n[… cut: the message is longer]";
            }
            let files: Vec<String> = self
                .engine
                .storage
                .attachments(&m.id)
                .map(|a| a.into_iter().filter(|a| !a.inline).map(|a| a.filename).collect())
                .unwrap_or_default();
            out.push(json!({
                "message_id": m.id,
                "from": from_line(&m.sender_name, &m.sender_email),
                "to": m.to_addrs, "cc": m.cc_addrs, "date": m.date, "subject": shown_subject(&m.subject),
                "folder": m.folder, "unread": m.is_unread, "starred": m.is_starred,
                "attachments": files, "body": body, "note": note,
            }));
        }
        Ok(json!({"thread_id": thread_id, "earlier_messages_left_out": skipped, "messages": out}))
    }

    fn thread_ids(args: &Value) -> Vec<String> {
        let mut ids: Vec<String> = args
            .get("thread_ids")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();
        let one = text(args, "thread_id");
        if !one.is_empty() {
            ids.push(one);
        }
        ids
    }

    /// Runs `f` on the messages of each conversation that `pick` selects.
    fn act(
        &self,
        policy: &Policy,
        args: &Value,
        pick: impl Fn(&Message) -> bool,
        f: impl Fn(&Arc<Engine>, &[String]) -> Result<(), String>,
    ) -> Result<Value, String> {
        let (mut done, mut unchanged, mut accounts) = (Vec::new(), Vec::new(), Vec::new());
        for tid in Self::thread_ids(args) {
            let msgs = self.thread(policy, &tid)?;
            let ids: Vec<String> = msgs.iter().filter(|m| pick(m)).map(|m| m.id.clone()).collect();
            if ids.is_empty() {
                unchanged.push(tid);
                continue;
            }
            f(&self.engine, &ids)?;
            for m in &msgs {
                if !accounts.contains(&m.account_id) {
                    accounts.push(m.account_id.clone());
                }
            }
            done.push(tid);
        }
        if done.is_empty() && unchanged.is_empty() {
            return Err("Give thread_ids.".into());
        }
        self.after_change(&accounts);
        Ok(json!({"changed": done, "already_so": unchanged}))
    }

    /// Runs `f` on the newest message of each conversation that you did not send.
    fn act_newest(
        &self,
        policy: &Policy,
        args: &Value,
        f: impl Fn(&Arc<Engine>, &str) -> Result<(), String>,
    ) -> Result<Value, String> {
        let (mut done, mut accounts) = (Vec::new(), Vec::new());
        for tid in Self::thread_ids(args) {
            let msgs = self.thread(policy, &tid)?;
            let newest = msgs.iter().rev().find(|m| m.folder != "sent").or(msgs.last()).unwrap();
            f(&self.engine, &newest.id)?;
            if !accounts.contains(&newest.account_id) {
                accounts.push(newest.account_id.clone());
            }
            done.push(tid);
        }
        if done.is_empty() {
            return Err("Give thread_ids.".into());
        }
        self.after_change(&accounts);
        Ok(json!({"changed": done}))
    }

    /// The app shows the change and pushes it; without the app, sync here.
    fn after_change(&self, accounts: &[String]) {
        if self.app.refresh() {
            return;
        }
        for id in accounts {
            let engine = Arc::clone(&self.engine);
            let id = id.clone();
            std::thread::spawn(move || engine.sync_blocking(&id));
        }
    }

    fn draft_reply(&self, policy: &Policy, args: &Value) -> Result<Value, String> {
        let id = text(args, "message_id");
        let m = self.engine.storage.get_message(&id).map_err(|e| e.to_string())?.ok_or("No such message.")?;
        if !policy.allows(&m.account_id) || m.folder == "trash" {
            return Err("No such message.".into());
        }
        self.app.draft(&json!({
            "reply_to": m.id, "thread_id": m.thread_id, "folder": m.folder,
            "reply_all": args.get("reply_all").and_then(Value::as_bool).unwrap_or(false),
            "body": args.get("body").and_then(Value::as_str).unwrap_or(""),
        }))?;
        Ok(json!({"opened": true, "note": "The reply is open in Gist's composer for the user to check and send."}))
    }

    fn send(&self, policy: &Policy, args: &Value) -> Result<Value, String> {
        let mut account = self.account(policy, &text(args, "account"))?;
        let (mut in_reply_to, mut references) = (String::new(), String::new());
        let reply = text(args, "reply_to_message_id");
        if !reply.is_empty() {
            let m = self.engine.storage.get_message(&reply).map_err(|e| e.to_string())?.ok_or("No such message.")?;
            if !policy.allows(&m.account_id) {
                return Err("No such message.".into());
            }
            account = self.account(policy, &m.account_id)?;
            in_reply_to = m.message_id.clone();
            references = format!("{} {}", m.references, m.message_id).trim().to_string();
        }
        let request_id = format!("mcp-{}", chrono::Utc::now().timestamp_millis());
        self.engine.call(
            "send",
            &json!({
                "account_id": account.id, "request_id": request_id, "to": text(args, "to"), "cc": text(args, "cc"),
                "subject": text(args, "subject"), "body": args.get("body").and_then(Value::as_str).unwrap_or(""),
                "in_reply_to": in_reply_to, "references": references, "undo_seconds": 0,
            }),
        )?;
        let rx = self.events.lock().unwrap();
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let ev = rx.recv_timeout(left).map_err(|_| "Sending took too long; check Gist's Sent folder.".to_string())?;
            if ev["request_id"] != request_id.as_str() {
                continue;
            }
            match ev["event"].as_str() {
                Some("send_finished") => {
                    self.app.refresh();
                    return Ok(json!({"sent": true, "from": account.email}));
                }
                Some("send_error") => return Err(format!("Not sent: {}", ev["error"].as_str().unwrap_or("unknown error"))),
                _ => {}
            }
        }
    }
}

/// ISO 8601, with or without an offset (local time then), or a date alone (08:00).
pub fn parse_time(s: &str) -> Result<i64, String> {
    use chrono::{Local, NaiveDate, NaiveDateTime, TimeZone};
    let s = s.trim();
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
        return Ok(t.timestamp());
    }
    let local = |n: NaiveDateTime| {
        Local.from_local_datetime(&n).earliest().map(|t| t.timestamp()).ok_or_else(|| format!("No such local time: {}", s))
    };
    for f in ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"] {
        if let Ok(n) = NaiveDateTime::parse_from_str(s, f) {
            return local(n);
        }
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return local(d.and_hms_opt(8, 0, 0).unwrap());
    }
    Err(format!("Cannot read the time {:?}: use ISO 8601, like 2026-12-08T09:00.", s))
}

// ------------------------------------------------------------------ D-Bus

/// The running app, reached on the session bus (see src/main.cpp).
pub struct DbusApp;

const SERVICE: &str = "io.github.manish0467.GistMail";

impl DbusApp {
    fn call(method: &str, arg: Option<&str>) -> Result<(), dbus::Error> {
        let conn = dbus::blocking::Connection::new_session()?;
        let proxy = conn.with_proxy(SERVICE, "/", Duration::from_secs(5));
        match arg {
            Some(a) => proxy.method_call::<(), _, _, _>(SERVICE, method, (a,)),
            None => proxy.method_call::<(), _, _, _>(SERVICE, method, ()),
        }
    }
}

impl AppLink for DbusApp {
    fn refresh(&self) -> bool {
        Self::call("Refresh", None).is_ok()
    }

    fn draft(&self, draft: &Value) -> Result<(), String> {
        let payload = draft.to_string();
        if Self::call("Draft", Some(&payload)).is_ok() {
            return Ok(());
        }
        // Not running: start Gist and wait for it to come up.
        std::process::Command::new("gist-mail")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("Could not start Gist: {}", e))?;
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(400));
            if Self::call("Draft", Some(&payload)).is_ok() {
                return Ok(());
            }
        }
        Err("Gist did not open. Start it and try again.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::AuthKind;

    #[derive(Default)]
    struct FakeApp {
        refreshed: Mutex<u32>,
        drafts: Mutex<Vec<Value>>,
    }
    impl AppLink for Arc<FakeApp> {
        fn refresh(&self) -> bool {
            *self.refreshed.lock().unwrap() += 1;
            true
        }
        fn draft(&self, d: &Value) -> Result<(), String> {
            self.drafts.lock().unwrap().push(d.clone());
            Ok(())
        }
    }

    fn server() -> (Server, Arc<FakeApp>) {
        std::env::set_var("GIST_SECRET_BACKEND", "memory");
        let e = Engine::open(":memory:").unwrap();
        for id in ["a", "b"] {
            e.storage
                .save_account(&Account {
                    id: id.into(), name: id.to_uppercase(), email: format!("{}@x.io", id), imap_host: "127.0.0.1".into(),
                    imap_port: 1, smtp_host: "127.0.0.1".into(), smtp_port: 1, username: id.into(),
                    auth: AuthKind::Password, color: String::new(),
                })
                .unwrap();
        }
        let mail = |id: &str, acc: &str, subject: &str, ts: i64, folder: &str, bulk: bool| Message {
            id: id.into(), account_id: acc.into(), remote_uid: ts as u32, folder: folder.into(), is_unread: true,
            message_id: format!("<{}@x>", id), subject: subject.into(), sender_name: "Mira".into(),
            sender_email: "mira@people.example".into(), body: format!("Body of {}", id), date_ts: ts, bulk,
            ..Default::default()
        };
        e.storage.insert_local(&mail("m1", "a", "Launch plan", 100, "inbox", false), &[], None).unwrap();
        e.storage.insert_local(&mail("m2", "a", "Weekly digest", 90, "inbox", true), &[], None).unwrap();
        e.storage.insert_local(&mail("m3", "a", "Your verification code is 381920", 80, "inbox", true), &[], None).unwrap();
        e.storage.insert_local(&mail("m4", "b", "Old thing", 70, "trash", false), &[], None).unwrap();
        e.storage.insert_local(&mail("m5", "b", "Invoice", 60, "archive", false), &[], None).unwrap();
        let app = Arc::new(FakeApp::default());
        (Server::new(e, Box::new(Arc::clone(&app))), app)
    }

    fn call(s: &Server, name: &str, args: Value) -> Value {
        let r = s.handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                                  "params": {"name": name, "arguments": args}})).unwrap();
        r["result"].clone()
    }

    fn ok(s: &Server, name: &str, args: Value) -> Value {
        let r = call(s, name, args);
        assert_eq!(r["isError"], false, "{}: {}", name, r);
        r["structuredContent"].clone()
    }

    fn thread_of(s: &Server, id: &str) -> String {
        s.engine.storage.get_message(id).unwrap().unwrap().thread_id
    }

    #[test]
    fn speaks_the_protocol() {
        let (s, _) = server();
        let init = s
            .handle(&json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
                            "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t"}}}))
            .unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(init["result"]["serverInfo"]["name"], "gist");
        let future = s.handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2099-01-01"}}));
        assert_eq!(future.unwrap()["result"]["protocolVersion"], PROTOCOL_VERSIONS[0]);
        assert!(s.handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
        assert_eq!(s.handle(&json!({"jsonrpc": "2.0", "id": 2, "method": "nope"})).unwrap()["error"]["code"], -32601);
        assert_eq!(s.handle(&json!({"jsonrpc": "2.0", "id": "p", "method": "ping"})).unwrap()["result"], json!({}));

        let tools = s.handle(&json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"})).unwrap();
        let names: Vec<&str> = tools["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"read_conversation") && names.contains(&"archive") && names.contains(&"draft_reply"));
        assert!(!names.contains(&"send_email"), "sending is off until turned on");
        let read = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "search_mail").unwrap();
        assert_eq!(read["annotations"]["readOnlyHint"], true);
    }

    #[test]
    fn reads_mail_but_not_trash_or_codes() {
        let (s, _) = server();
        let accounts = ok(&s, "list_accounts", json!({}));
        assert_eq!(accounts["accounts"][0]["inbox_unread"], 3);

        let inbox = ok(&s, "list_conversations", json!({}));
        assert_eq!(inbox["count"], 3);
        let important = ok(&s, "list_conversations", json!({"folder": "important"}));
        assert_eq!(important["conversations"][0]["subject"], "Launch plan");
        assert_eq!(important["count"], 1);
        let other = ok(&s, "list_conversations", json!({"folder": "other"}));
        let code = other["conversations"].as_array().unwrap().iter().find(|c| c["subject"].as_str().unwrap().contains("code")).unwrap();
        assert_eq!(code["snippet"], HIDDEN);
        assert_eq!(code["subject"], "Your verification code is ••••••", "the code in the subject is masked too");
        let found = ok(&s, "search_mail", json!({"query": "381920"}));
        assert!(!found.to_string().contains("381920"), "not even when searched for: {}", found);

        let found = ok(&s, "search_mail", json!({"query": "thing"}));
        assert_eq!(found["count"], 0, "Trash is not searched");
        let found = ok(&s, "search_mail", json!({"query": "invoice", "account": "b@x.io"}));
        assert_eq!(found["count"], 1);

        let conv = ok(&s, "read_conversation", json!({"message_id": "m1"}));
        assert_eq!(conv["messages"][0]["body"], "Body of m1");
        assert_eq!(conv["messages"][0]["from"], "Mira <mira@people.example>");
        let secret = ok(&s, "read_conversation", json!({"thread_id": thread_of(&s, "m3")}));
        assert_eq!(secret["messages"][0]["body"], HIDDEN);
        assert!(!secret.to_string().contains("381920"));
        assert_eq!(call(&s, "read_conversation", json!({"thread_id": thread_of(&s, "m4")}))["isError"], true);
        assert_eq!(call(&s, "list_conversations", json!({"folder": "trash"}))["isError"], true);
    }

    #[test]
    fn changes_follow_the_settings() {
        let (s, app) = server();
        let t1 = thread_of(&s, "m1");
        let r = ok(&s, "archive", json!({"thread_ids": [t1]}));
        assert_eq!(r["changed"][0], t1.as_str());
        assert_eq!(s.engine.storage.get_message("m1").unwrap().unwrap().folder, "archive");
        assert_eq!(s.engine.storage.pending_ops("a").unwrap().len(), 1, "pushed without an undo wait");
        assert!(*app.refreshed.lock().unwrap() >= 1, "the app is told");

        ok(&s, "move_to_inbox", json!({"thread_ids": [t1]}));
        ok(&s, "star", json!({"thread_ids": [t1]}));
        assert!(s.engine.storage.get_message("m1").unwrap().unwrap().is_starred);
        ok(&s, "mark_read", json!({"thread_ids": [t1]}));
        assert!(!s.engine.storage.get_message("m1").unwrap().unwrap().is_unread);
        let r = ok(&s, "snooze", json!({"thread_ids": [t1], "until": "2099-01-01T09:00"}));
        assert_eq!(r["changed"][0], t1.as_str());
        assert_eq!(ok(&s, "list_conversations", json!({"folder": "snoozed"}))["count"], 1);
        assert_eq!(call(&s, "snooze", json!({"thread_ids": [t1], "until": "2001-01-01"}))["isError"], true);

        // Turned off: listed no more, and refused if called anyway.
        s.engine.storage.set_setting("mcp.allow_changes", "0").unwrap();
        let tools = s.handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).unwrap();
        assert!(!tools["result"]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "archive"));
        assert_eq!(call(&s, "archive", json!({"thread_ids": [t1]}))["isError"], true);

        // Sending stays off unless turned on.
        assert_eq!(call(&s, "send_email", json!({"to": "x@y.z", "subject": "s", "body": "b"}))["isError"], true);
    }

    #[test]
    fn drafts_open_in_the_app_and_accounts_can_be_left_out() {
        let (s, app) = server();
        ok(&s, "draft_reply", json!({"message_id": "m1", "body": "Sounds good.", "reply_all": true}));
        let d = app.drafts.lock().unwrap()[0].clone();
        assert_eq!((d["reply_to"].as_str(), d["body"].as_str(), d["reply_all"].as_bool()), (Some("m1"), Some("Sounds good."), Some(true)));
        assert_eq!(d["folder"], "inbox");
        ok(&s, "draft_email", json!({"to": "jo@x.io", "subject": "Hi", "body": "Hello"}));
        assert_eq!(app.drafts.lock().unwrap()[1]["account_id"], "a");

        s.engine.storage.set_setting("mcp.accounts", "b").unwrap();
        assert_eq!(ok(&s, "list_accounts", json!({}))["accounts"].as_array().unwrap().len(), 1);
        assert_eq!(ok(&s, "list_conversations", json!({}))["count"], 0);
        assert_eq!(call(&s, "read_conversation", json!({"message_id": "m1"}))["isError"], true);
        assert_eq!(call(&s, "draft_reply", json!({"message_id": "m1", "body": "x"}))["isError"], true);
    }

    #[test]
    fn masks_codes_in_security_subjects() {
        assert_eq!(shown_subject("Your verification code is 381920"), "Your verification code is ••••••");
        assert_eq!(shown_subject("G-482913 is your Google verification code"), "•••••••• is your Google verification code");
        assert_eq!(shown_subject("Sign-in code: AB12CD"), "Sign-in code: ••••••");
        assert_eq!(shown_subject("Security alert for mira@x.io"), "Security alert for mira@x.io");
        assert_eq!(shown_subject("Invoice 2026-1142 for November"), "Invoice 2026-1142 for November", "only security mail");
    }

    #[test]
    fn reads_times() {
        assert_eq!(parse_time("2026-12-08T09:00:00Z").unwrap(), 1796720400);
        assert_eq!(parse_time("2026-12-08T10:00:00+01:00").unwrap(), 1796720400);
        assert!(parse_time("2026-12-08T09:00").is_ok());
        assert!(parse_time("2026-12-08").is_ok());
        assert!(parse_time("next tuesday").is_err());
    }
}
