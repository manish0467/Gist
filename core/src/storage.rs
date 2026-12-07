use crate::models::{Account, Attachment, AuthKind, Message, ThreadRow};
use rusqlite::{params, Connection, OptionalExtension, Result};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

const SCHEMA_VERSION: i32 = 6;

/// Raw sources above this size are not kept; attachments of such messages are
/// fetched from the server when opened.
pub const MAX_STORED_RAW: usize = 25 * 1024 * 1024;

const MESSAGE_COLUMNS: &str = "id, account_id, remote_uid, message_id, in_reply_to, refs, sender_name, \
     sender_email, to_addrs, cc_addrs, subject, snippet, body, date, date_ts, folder, is_unread, \
     is_starred, is_important, summary, body_html, has_attachments, partial, thread_id, bulk, list_unsubscribe";

/// Same shape as MESSAGE_COLUMNS without the (large) bodies, for list views.
const LIST_COLUMNS: &str = "id, account_id, remote_uid, message_id, in_reply_to, refs, sender_name, \
     sender_email, to_addrs, cc_addrs, subject, snippet, '', date, date_ts, folder, is_unread, \
     is_starred, is_important, summary, '', has_attachments, partial, thread_id, bulk, list_unsubscribe";

/// A queued change that still has to be pushed to the IMAP server.
#[derive(Debug, Clone)]
pub struct PendingOp {
    pub id: i64,
    pub account_id: String,
    /// "flag_seen", "flag_flagged", "move", "expunge"
    pub op: String,
    /// Logical folder the message lived in when the op was queued.
    pub folder: String,
    pub uid: u32,
    /// Op argument: "1"/"0" for flags, destination logical folder for moves.
    pub arg: String,
}

/// What list_threads shows. `account` "" means every account; `category`
/// is "important", "other" or "" for both.
#[derive(Debug, Clone, Default)]
pub struct ThreadQuery {
    pub folder: String,
    pub query: String,
    pub limit: u32,
    pub account: String,
    pub category: String,
}

impl ThreadQuery {
    pub fn folder(folder: &str) -> Self {
        ThreadQuery { folder: folder.into(), limit: 500, ..Default::default() }
    }
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Counts {
    pub inbox_unread: i64,
    pub important_unread: i64,
    pub other_unread: i64,
    pub starred: i64,
    pub snoozed: i64,
}

#[derive(Debug, Clone, Default)]
pub struct FolderState {
    pub remote_name: String,
    pub uid_validity: u32,
    pub last_uid: u32,
}

pub struct Storage {
    conn: Mutex<Connection>,
    legacy_passwords: Mutex<Vec<(String, String)>>,
}

impl Storage {
    pub fn new(path: &str) -> Result<Self> {
        let conn = Connection::open(path)?;
        // The MCP server (gist-mcp) opens the same database next to the app.
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")?;
        let legacy = Self::migrate(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            legacy_passwords: Mutex::new(legacy),
        })
    }

    /// Passwords found in a v1 database. The engine moves them into the keyring
    /// on startup; they are already gone from SQLite at this point.
    pub fn take_legacy_passwords(&self) -> Vec<(String, String)> {
        std::mem::take(&mut *self.legacy_passwords.lock().unwrap())
    }

    fn migrate(conn: &Connection) -> Result<Vec<(String, String)>> {
        let version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let mut legacy = Vec::new();

        if version < 2 {
            let has_v1_accounts: bool = conn
                .query_row(
                    "SELECT 1 FROM pragma_table_info('accounts') WHERE name = 'password'",
                    [],
                    |_| Ok(true),
                )
                .optional()?
                .unwrap_or(false);

            if has_v1_accounts {
                let mut stmt = conn.prepare("SELECT id, password FROM accounts")?;
                let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
                for r in rows {
                    let (id, pw) = r?;
                    if !pw.is_empty() {
                        legacy.push((id, pw));
                    }
                }
                drop(stmt);
                conn.execute_batch("ALTER TABLE accounts RENAME TO accounts_v1;")?;
            }
            // The v1 message cache is incomplete (no dates, flags or headers):
            // drop it and let the next sync rebuild it.
            conn.execute_batch("DROP TABLE IF EXISTS messages;")?;
        } else if version == 2 {
            // v3 adds HTML bodies and attachments: rebuild the cache so every
            // message gets them.
            conn.execute_batch(
                "ALTER TABLE messages ADD COLUMN body_html TEXT NOT NULL DEFAULT '';
                 ALTER TABLE messages ADD COLUMN has_attachments INTEGER NOT NULL DEFAULT 0;
                 DELETE FROM messages;
                 DELETE FROM folders;",
            )?;
        }

        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS accounts (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                email TEXT NOT NULL,
                imap_host TEXT NOT NULL,
                imap_port INTEGER NOT NULL,
                smtp_host TEXT NOT NULL DEFAULT '',
                smtp_port INTEGER NOT NULL DEFAULT 465,
                username TEXT NOT NULL,
                auth TEXT NOT NULL DEFAULT 'password',
                color TEXT NOT NULL DEFAULT ''
            );

            CREATE TABLE IF NOT EXISTS messages (
                id TEXT PRIMARY KEY,
                account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                remote_uid INTEGER NOT NULL,
                message_id TEXT NOT NULL DEFAULT '',
                in_reply_to TEXT NOT NULL DEFAULT '',
                refs TEXT NOT NULL DEFAULT '',
                sender_name TEXT NOT NULL,
                sender_email TEXT NOT NULL,
                to_addrs TEXT NOT NULL DEFAULT '',
                cc_addrs TEXT NOT NULL DEFAULT '',
                subject TEXT NOT NULL,
                snippet TEXT NOT NULL,
                body TEXT NOT NULL,
                date TEXT NOT NULL,
                date_ts INTEGER NOT NULL DEFAULT 0,
                folder TEXT NOT NULL,
                is_unread INTEGER NOT NULL,
                is_starred INTEGER NOT NULL,
                is_important INTEGER NOT NULL DEFAULT 0,
                summary TEXT NOT NULL DEFAULT '',
                body_html TEXT NOT NULL DEFAULT '',
                has_attachments INTEGER NOT NULL DEFAULT 0,
                partial INTEGER NOT NULL DEFAULT 0,
                thread_id TEXT NOT NULL DEFAULT '',
                -- The subject without Re:/Fwd: (normalize_subject), to group
                -- replies that lack In-Reply-To and References.
                subject_key TEXT NOT NULL DEFAULT '',
                bulk INTEGER NOT NULL DEFAULT 0,
                list_unsubscribe TEXT NOT NULL DEFAULT '',
                -- Snoozed (kept on this computer only): hidden from the Inbox
                -- until this Unix time. woke_at sorts it to the top after.
                snoozed_until INTEGER NOT NULL DEFAULT 0,
                woke_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE UNIQUE INDEX IF NOT EXISTS idx_messages_remote
                ON messages(account_id, folder, remote_uid) WHERE remote_uid > 0;
            CREATE INDEX IF NOT EXISTS idx_messages_folder_date ON messages(folder, date_ts DESC);
            CREATE INDEX IF NOT EXISTS idx_messages_msgid ON messages(account_id, message_id);

            CREATE TABLE IF NOT EXISTS attachments (
                message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
                idx INTEGER NOT NULL,
                filename TEXT NOT NULL,
                mime TEXT NOT NULL,
                size INTEGER NOT NULL,
                content_id TEXT NOT NULL DEFAULT '',
                inline INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (message_id, idx)
            );

            CREATE TABLE IF NOT EXISTS raw_messages (
                message_id TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
                raw BLOB NOT NULL
            );

            CREATE TABLE IF NOT EXISTS folders (
                account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                logical TEXT NOT NULL,
                remote_name TEXT NOT NULL,
                uid_validity INTEGER NOT NULL DEFAULT 0,
                last_uid INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (account_id, logical)
            );

            CREATE TABLE IF NOT EXISTS pending_ops (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                op TEXT NOT NULL,
                folder TEXT NOT NULL,
                uid INTEGER NOT NULL,
                arg TEXT NOT NULL DEFAULT '',
                -- Not pushed before this Unix time: the undo window.
                ready_at INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            ",
        )?;

        let has_v1_backup: bool = conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'accounts_v1'",
                [],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false);
        if has_v1_backup {
            conn.execute_batch(
                "INSERT OR IGNORE INTO accounts (id, name, email, imap_host, imap_port, smtp_host, smtp_port, username, auth, color)
                 SELECT id, name, email, imap_host, imap_port, '', 465, username, 'password', '' FROM accounts_v1;
                 DROP TABLE accounts_v1;",
            )?;
        }

        // v4: messages synced headers-first can be stored partially. Existing
        // rows were fetched whole, so the default (0) is right for them.
        let has_partial: bool = conn
            .query_row("SELECT 1 FROM pragma_table_info('messages') WHERE name = 'partial'", [], |_| Ok(true))
            .optional()?
            .unwrap_or(false);
        if !has_partial {
            conn.execute_batch("ALTER TABLE messages ADD COLUMN partial INTEGER NOT NULL DEFAULT 0;")?;
        }

        // v5: conversations. Existing mail is grouped once, oldest first.
        let has_thread: bool = conn
            .query_row("SELECT 1 FROM pragma_table_info('messages') WHERE name = 'thread_id'", [], |_| Ok(true))
            .optional()?
            .unwrap_or(false);
        if !has_thread {
            conn.execute_batch(
                "ALTER TABLE messages ADD COLUMN thread_id TEXT NOT NULL DEFAULT '';
                 ALTER TABLE messages ADD COLUMN subject_key TEXT NOT NULL DEFAULT '';",
            )?;
            let subjects: Vec<(String, String)> = {
                let mut stmt = conn.prepare("SELECT id, subject FROM messages")?;
                let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
                rows.collect::<Result<_>>()?
            };
            conn.execute_batch("BEGIN")?;
            for (id, subject) in subjects {
                conn.execute("UPDATE messages SET subject_key = ?2 WHERE id = ?1", params![id, normalize_subject(&subject)])?;
            }
            conn.execute_batch("COMMIT")?;
        }
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_messages_thread ON messages(thread_id);
             CREATE INDEX IF NOT EXISTS idx_messages_reply ON messages(account_id, in_reply_to);
             CREATE INDEX IF NOT EXISTS idx_messages_subject ON messages(account_id, subject_key, date_ts);",
        )?;
        // v6: Important/Other, unsubscribe links, snooze, undo window. Added
        // before the v5 backfill below, which reads every list column.
        let has_bulk: bool = conn
            .query_row("SELECT 1 FROM pragma_table_info('messages') WHERE name = 'bulk'", [], |_| Ok(true))
            .optional()?
            .unwrap_or(false);
        if !has_bulk {
            conn.execute_batch(
                "ALTER TABLE messages ADD COLUMN bulk INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE messages ADD COLUMN list_unsubscribe TEXT NOT NULL DEFAULT '';
                 ALTER TABLE messages ADD COLUMN snoozed_until INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE messages ADD COLUMN woke_at INTEGER NOT NULL DEFAULT 0;",
            )?;
            Self::backfill_origin(conn)?;
        }
        let has_ready: bool = conn
            .query_row("SELECT 1 FROM pragma_table_info('pending_ops') WHERE name = 'ready_at'", [], |_| Ok(true))
            .optional()?
            .unwrap_or(false);
        if !has_ready {
            conn.execute_batch("ALTER TABLE pending_ops ADD COLUMN ready_at INTEGER NOT NULL DEFAULT 0;")?;
        }
        Self::backfill_threads(conn)?;

        conn.execute_batch("CREATE INDEX IF NOT EXISTS idx_messages_snoozed ON messages(snoozed_until) WHERE snoozed_until > 0;")?;

        conn.execute_batch(&format!("PRAGMA user_version = {};", SCHEMA_VERSION))?;
        Ok(legacy)
    }

    // ---------------------------------------------------------------- accounts

    pub fn save_account(&self, acc: &Account) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO accounts (id, name, email, imap_host, imap_port, smtp_host, smtp_port, username, auth, color)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET name = ?2, email = ?3, imap_host = ?4, imap_port = ?5,
                smtp_host = ?6, smtp_port = ?7, username = ?8, auth = ?9, color = ?10",
            params![
                acc.id,
                acc.name,
                acc.email,
                acc.imap_host,
                acc.imap_port,
                acc.smtp_host,
                acc.smtp_port,
                acc.username,
                acc.auth.as_str(),
                acc.color
            ],
        )?;
        Ok(())
    }

    pub fn delete_account(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM accounts WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn get_accounts(&self) -> Result<Vec<Account>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, email, imap_host, imap_port, smtp_host, smtp_port, username, auth, color
             FROM accounts ORDER BY rowid",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(Account {
                id: row.get(0)?,
                name: row.get(1)?,
                email: row.get(2)?,
                imap_host: row.get(3)?,
                imap_port: row.get(4)?,
                smtp_host: row.get(5)?,
                smtp_port: row.get(6)?,
                username: row.get(7)?,
                auth: AuthKind::parse(&row.get::<_, String>(8)?),
                color: row.get(9)?,
            })
        })?;
        rows.collect()
    }

    pub fn get_account(&self, id: &str) -> Result<Option<Account>> {
        Ok(self.get_accounts()?.into_iter().find(|a| a.id == id))
    }

    // ---------------------------------------------------------------- messages

    /// Inserts or updates a message fetched from the server. Returns true when
    /// the message was not known locally before.
    pub fn upsert_synced(&self, msg: &Message, attachments: &[Attachment], raw: Option<&[u8]>) -> Result<bool> {
        let conn = self.conn.lock().unwrap();

        let existing: Option<String> = conn
            .query_row(
                "SELECT id FROM messages WHERE account_id = ?1 AND folder = ?2 AND remote_uid = ?3",
                params![msg.account_id, msg.folder, msg.remote_uid],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = existing {
            conn.execute(
                "UPDATE messages SET is_unread = ?2, is_starred = ?3 WHERE id = ?1",
                params![id, msg.is_unread, msg.is_starred],
            )?;
            return Ok(false);
        }

        // A message we moved or sent locally that now shows up with its real UID.
        if !msg.message_id.is_empty() {
            let placeholder: Option<String> = conn
                .query_row(
                    "SELECT id FROM messages WHERE account_id = ?1 AND folder = ?2 AND remote_uid = 0
                     AND message_id = ?3 LIMIT 1",
                    params![msg.account_id, msg.folder, msg.message_id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(id) = placeholder {
                conn.execute(
                    "UPDATE messages SET remote_uid = ?2 WHERE id = ?1",
                    params![id, msg.remote_uid],
                )?;
                return Ok(false);
            }
        }

        Self::insert(&conn, msg, attachments, raw)?;
        if msg.folder == "inbox" {
            // A new message brings a snoozed conversation back at once.
            conn.execute(
                "UPDATE messages SET snoozed_until = 0 WHERE snoozed_until > 0
                   AND thread_id = (SELECT thread_id FROM messages WHERE id = ?1)",
                [&msg.id],
            )?;
        }
        Ok(true)
    }

    /// Inserts a message that only exists locally so far (e.g. just sent).
    pub fn insert_local(&self, msg: &Message, attachments: &[Attachment], raw: Option<&[u8]>) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        Self::insert(&conn, msg, attachments, raw)
    }

    fn insert(conn: &Connection, msg: &Message, attachments: &[Attachment], raw: Option<&[u8]>) -> Result<()> {
        conn.execute(
            &format!(
                "INSERT OR REPLACE INTO messages ({}, subject_key) VALUES
                 (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24,
                  ?25, ?26, ?27)",
                MESSAGE_COLUMNS
            ),
            params![
                msg.id,
                msg.account_id,
                msg.remote_uid,
                msg.message_id,
                msg.in_reply_to,
                msg.references,
                msg.sender_name,
                msg.sender_email,
                msg.to_addrs,
                msg.cc_addrs,
                msg.subject,
                msg.snippet,
                msg.body,
                msg.date,
                msg.date_ts,
                msg.folder,
                msg.is_unread,
                msg.is_starred,
                msg.is_important,
                msg.summary,
                msg.body_html,
                msg.has_attachments,
                msg.partial,
                Self::assign_thread(conn, msg)?,
                msg.bulk,
                msg.list_unsubscribe,
                normalize_subject(&msg.subject),
            ],
        )?;
        conn.execute("DELETE FROM attachments WHERE message_id = ?1", [&msg.id])?;
        for a in attachments {
            conn.execute(
                "INSERT INTO attachments (message_id, idx, filename, mime, size, content_id, inline)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![msg.id, a.idx, a.filename, a.mime, a.size as i64, a.content_id, a.inline],
            )?;
        }
        if let Some(raw) = raw.filter(|r| r.len() <= MAX_STORED_RAW) {
            conn.execute(
                "INSERT OR REPLACE INTO raw_messages (message_id, raw) VALUES (?1, ?2)",
                params![msg.id, raw],
            )?;
        }
        Ok(())
    }

    pub fn attachments(&self, message_id: &str) -> Result<Vec<Attachment>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT idx, filename, mime, size, content_id, inline FROM attachments WHERE message_id = ?1 ORDER BY idx",
        )?;
        let rows = stmt.query_map([message_id], |r| {
            Ok(Attachment {
                idx: r.get(0)?,
                filename: r.get(1)?,
                mime: r.get(2)?,
                size: r.get::<_, i64>(3)? as u64,
                content_id: r.get(4)?,
                inline: r.get(5)?,
            })
        })?;
        rows.collect()
    }

    /// Fills in a partial message once its full source has been downloaded.
    /// Flags, folder and summary are left as they are.
    pub fn complete_message(&self, id: &str, content: &crate::parse::Content) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE messages SET body = ?2, body_html = ?3, has_attachments = ?4, partial = 0 WHERE id = ?1",
            params![id, content.body, content.body_html, content.attachments.iter().any(|a| !a.inline)],
        )?;
        conn.execute("DELETE FROM attachments WHERE message_id = ?1", [id])?;
        for a in &content.attachments {
            conn.execute(
                "INSERT INTO attachments (message_id, idx, filename, mime, size, content_id, inline)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![id, a.idx, a.filename, a.mime, a.size as i64, a.content_id, a.inline],
            )?;
        }
        Ok(())
    }

    pub fn raw(&self, message_id: &str) -> Result<Option<Vec<u8>>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row("SELECT raw FROM raw_messages WHERE message_id = ?1", [message_id], |r| r.get(0))
            .optional()
    }

    pub fn set_raw(&self, message_id: &str, raw: &[u8]) -> Result<()> {
        if raw.len() > MAX_STORED_RAW {
            return Ok(());
        }
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO raw_messages (message_id, raw) VALUES (?1, ?2)",
            params![message_id, raw],
        )?;
        Ok(())
    }

    /// `folder` is a logical folder, or "starred" / "all". `query` filters on
    /// subject, sender and body.
    pub fn get_messages(&self, folder: &str, query: &str, limit: u32) -> Result<Vec<Message>> {
        let conn = self.conn.lock().unwrap();
        let mut sql = format!("SELECT {} FROM messages WHERE 1 = 1", LIST_COLUMNS);
        match folder {
            "all" => {}
            // Starred mail in Trash is not something anyone wants to see in Starred.
            "starred" => sql.push_str(" AND is_starred = 1 AND folder != 'trash'"),
            _ => sql.push_str(" AND folder = ?1"),
        }
        let pattern = format!("%{}%", query.replace('%', "\\%").replace('_', "\\_"));
        if !query.is_empty() {
            sql.push_str(
                " AND (subject LIKE ?2 ESCAPE '\\' OR sender_name LIKE ?2 ESCAPE '\\'
                   OR sender_email LIKE ?2 ESCAPE '\\' OR body LIKE ?2 ESCAPE '\\')",
            );
        } else {
            sql.push_str(" AND ?2 = ?2");
        }
        sql.push_str(" ORDER BY date_ts DESC, rowid DESC LIMIT ?3");
        if folder == "all" || folder == "starred" {
            sql = sql.replace("WHERE 1 = 1", "WHERE ?1 = ?1");
        }

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![folder, pattern, limit], Self::row_to_message)?;
        rows.collect()
    }

    pub fn get_message(&self, id: &str) -> Result<Option<Message>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            &format!("SELECT {} FROM messages WHERE id = ?1", MESSAGE_COLUMNS),
            [id],
            Self::row_to_message,
        )
        .optional()
    }

    pub fn set_flag(&self, id: &str, column: &str, value: bool) -> Result<()> {
        let column = match column {
            "is_unread" => "is_unread",
            "is_starred" => "is_starred",
            _ => return Ok(()),
        };
        let conn = self.conn.lock().unwrap();
        conn.execute(
            &format!("UPDATE messages SET {} = ?2 WHERE id = ?1", column),
            params![id, value],
        )?;
        Ok(())
    }

    /// Applies server flags to a cached message, unless a local flag change for
    /// it is still waiting to be pushed.
    pub fn update_flags(&self, account_id: &str, folder: &str, uid: u32, unread: bool, starred: bool) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE messages SET is_unread = ?4, is_starred = ?5
             WHERE account_id = ?1 AND folder = ?2 AND remote_uid = ?3
               AND NOT EXISTS (SELECT 1 FROM pending_ops p WHERE p.account_id = ?1 AND p.folder = ?2 AND p.uid = ?3)",
            params![account_id, folder, uid, unread, starred],
        )?;
        Ok(())
    }

    pub fn set_summary(&self, id: &str, summary: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("UPDATE messages SET summary = ?2 WHERE id = ?1", params![id, summary])?;
        Ok(())
    }

    /// Moves a message locally. Its UID in the destination is unknown until the
    /// next sync, so it becomes a placeholder (remote_uid = 0).
    pub fn move_local(&self, id: &str, dest: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE messages SET folder = ?2, remote_uid = 0 WHERE id = ?1",
            params![id, dest],
        )?;
        Ok(())
    }

    pub fn delete_message(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM messages WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Removes cached messages whose UIDs no longer exist on the server.
    pub fn prune_missing(&self, account_id: &str, folder: &str, server_uids: &HashSet<u32>) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, remote_uid FROM messages WHERE account_id = ?1 AND folder = ?2 AND remote_uid > 0",
        )?;
        let gone: Vec<String> = stmt
            .query_map(params![account_id, folder], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?)))?
            .filter_map(|r| r.ok())
            .filter(|(_, uid)| !server_uids.contains(uid))
            .map(|(id, _)| id)
            .collect();
        drop(stmt);
        for id in &gone {
            conn.execute("DELETE FROM messages WHERE id = ?1", [id])?;
        }
        Ok(gone.len())
    }

    /// Drops the whole local cache of a folder (used when UIDVALIDITY changes).
    pub fn clear_folder(&self, account_id: &str, folder: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM messages WHERE account_id = ?1 AND folder = ?2",
            params![account_id, folder],
        )?;
        Ok(())
    }

    /// Unread conversations in the Inbox (split into Important and Other)
    /// and starred messages, for one account or all ("").
    pub fn counts(&self, account: &str) -> Result<Counts> {
        let conn = self.conn.lock().unwrap();
        let now = chrono::Utc::now().timestamp();
        // Conversations, as the Inbox lists them: snoozed ones are not shown.
        let (important, other): (i64, i64) = conn.query_row(
            "SELECT COALESCE(SUM(imp), 0), COALESCE(SUM(1 - imp), 0) FROM (
                 SELECT thread_id, MAX(is_important OR NOT bulk) AS imp FROM messages
                 WHERE folder = 'inbox' AND (?1 = '' OR account_id = ?1)
                 GROUP BY thread_id
                 HAVING MAX(is_unread) = 1 AND MIN(snoozed_until > ?2) = 0)",
            params![account, now],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let starred = conn.query_row(
            "SELECT COUNT(*) FROM messages WHERE is_starred = 1 AND folder != 'trash' AND (?1 = '' OR account_id = ?1)",
            [account],
            |r| r.get(0),
        )?;
        let snoozed = conn.query_row(
            "SELECT COUNT(DISTINCT thread_id) FROM messages WHERE folder = 'inbox' AND snoozed_until > ?2
               AND (?1 = '' OR account_id = ?1)",
            params![account, now],
            |r| r.get(0),
        )?;
        Ok(Counts { inbox_unread: important + other, important_unread: important, other_unread: other, starred, snoozed })
    }

    /// True when the account has sent mail to this address before.
    pub fn is_known_correspondent(&self, account_id: &str, email: &str) -> Result<bool> {
        if email.is_empty() {
            return Ok(false);
        }
        let conn = self.conn.lock().unwrap();
        let pattern = format!("%{}%", email.to_lowercase());
        let found: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM messages WHERE account_id = ?1 AND folder = 'sent'
                 AND (lower(to_addrs) LIKE ?2 OR lower(cc_addrs) LIKE ?2) LIMIT 1",
                params![account_id, pattern],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    fn row_to_message(row: &rusqlite::Row) -> rusqlite::Result<Message> {
        Ok(Message {
            id: row.get(0)?,
            account_id: row.get(1)?,
            remote_uid: row.get(2)?,
            message_id: row.get(3)?,
            in_reply_to: row.get(4)?,
            references: row.get(5)?,
            sender_name: row.get(6)?,
            sender_email: row.get(7)?,
            to_addrs: row.get(8)?,
            cc_addrs: row.get(9)?,
            subject: row.get(10)?,
            snippet: row.get(11)?,
            body: row.get(12)?,
            date: row.get(13)?,
            date_ts: row.get(14)?,
            folder: row.get(15)?,
            is_unread: row.get(16)?,
            is_starred: row.get(17)?,
            is_important: row.get(18)?,
            summary: row.get(19)?,
            body_html: row.get(20)?,
            has_attachments: row.get(21)?,
            partial: row.get(22)?,
            thread_id: row.get(23)?,
            bulk: row.get(24)?,
            list_unsubscribe: row.get(25)?,
        })
    }

    // ---------------------------------------------------------- conversations

    /// The conversation a new message joins: that of a message it replies to
    /// or references, of another copy of it (Sent, a move), or of a reply to
    /// it that was synced first. Conversations it links are merged. A reply
    /// without those headers ("Re: …") joins a message with the same subject
    /// from the 60 days around it, sent by or to the same person. Otherwise
    /// the message starts its own conversation, named after its id.
    fn assign_thread(conn: &Connection, msg: &Message) -> Result<String> {
        let mut found: Vec<String> = Vec::new();

        let mut ids = message_ids(&msg.references);
        ids.extend(message_ids(&msg.in_reply_to));
        ids.extend(message_ids(&msg.message_id));
        ids.sort();
        ids.dedup();
        let mut by_id = conn.prepare_cached(
            "SELECT thread_id FROM messages WHERE account_id = ?1 AND message_id = ?2 AND id != ?3 AND thread_id != ''",
        )?;
        for mid in &ids {
            for t in by_id.query_map(params![msg.account_id, mid, msg.id], |r| r.get::<_, String>(0))? {
                found.push(t?);
            }
        }
        if !msg.message_id.is_empty() {
            let mut replies = conn.prepare_cached(
                "SELECT thread_id FROM messages WHERE account_id = ?1 AND in_reply_to = ?2 AND id != ?3 AND thread_id != ''",
            )?;
            for t in replies.query_map(params![msg.account_id, msg.message_id, msg.id], |r| r.get::<_, String>(0))? {
                found.push(t?);
            }
        }

        if found.is_empty() && is_reply_subject(&msg.subject) {
            let base = normalize_subject(&msg.subject);
            if base.chars().count() >= 3 {
                const WINDOW: i64 = 60 * 24 * 3600;
                let mut same = conn.prepare_cached(
                    "SELECT thread_id, sender_email, to_addrs, cc_addrs FROM messages
                     WHERE account_id = ?1 AND subject_key = ?5 AND date_ts BETWEEN ?3 AND ?4
                       AND id != ?2 AND thread_id != '' ORDER BY date_ts DESC LIMIT 50",
                )?;
                let me = msg.sender_email.to_lowercase();
                let mine = format!("{} {}", msg.to_addrs, msg.cc_addrs).to_lowercase();
                let rows = same.query_map(
                    params![msg.account_id, msg.id, msg.date_ts - WINDOW, msg.date_ts + WINDOW, base],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?)),
                )?;
                for row in rows {
                    let (thread, sender, to, cc) = row?;
                    let theirs = format!("{} {}", to, cc).to_lowercase();
                    let sender = sender.to_lowercase();
                    let related = (!me.is_empty() && (sender == me || theirs.contains(&me)))
                        || (!sender.is_empty() && mine.contains(&sender));
                    if related {
                        found.push(thread);
                        break;
                    }
                }
            }
        }

        found.sort();
        found.dedup();
        match found.split_first() {
            None => Ok(msg.id.clone()),
            Some((keep, rest)) => {
                for other in rest {
                    conn.execute("UPDATE messages SET thread_id = ?1 WHERE thread_id = ?2", params![keep, other])?;
                }
                Ok(keep.clone())
            }
        }
    }

    /// Fills in bulk and list_unsubscribe for mail stored before v6: from the
    /// stored source where there is one, else from the sender address.
    fn backfill_origin(conn: &Connection) -> Result<()> {
        let rows: Vec<(String, String, Option<Vec<u8>>)> = {
            let mut stmt = conn.prepare(
                "SELECT m.id, m.sender_email, r.raw FROM messages m LEFT JOIN raw_messages r ON r.message_id = m.id",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect::<Result<_>>()?
        };
        conn.execute_batch("BEGIN")?;
        for (id, sender, raw) in rows {
            let (bulk, unsubscribe) = raw
                .and_then(|raw| crate::parse::bulk_from_raw(&raw, &sender))
                .unwrap_or_else(|| (crate::parse::is_automated_sender(&sender), String::new()));
            conn.execute(
                "UPDATE messages SET bulk = ?2, list_unsubscribe = ?3 WHERE id = ?1",
                params![id, bulk, unsubscribe],
            )?;
        }
        conn.execute_batch("COMMIT")
    }

    /// Groups messages stored before v5, oldest first so replies find the
    /// messages they answer.
    fn backfill_threads(conn: &Connection) -> Result<()> {
        let pending: Vec<Message> = {
            let mut stmt = conn.prepare(&format!(
                "SELECT {} FROM messages WHERE thread_id = '' ORDER BY date_ts ASC, rowid ASC",
                LIST_COLUMNS
            ))?;
            let rows = stmt.query_map([], Self::row_to_message)?;
            rows.collect::<Result<_>>()?
        };
        if pending.is_empty() {
            return Ok(());
        }
        conn.execute_batch("BEGIN")?;
        for msg in &pending {
            let thread = Self::assign_thread(conn, msg)?;
            conn.execute("UPDATE messages SET thread_id = ?2 WHERE id = ?1", params![msg.id, thread])?;
        }
        conn.execute_batch("COMMIT")
    }

    /// The conversation list of a folder ("starred" and "all" work as in
    /// get_messages; "snoozed" lists snoozed Inbox conversations).
    /// `query` keeps conversations with a matching message.
    pub fn list_threads(&self, q: &ThreadQuery) -> Result<Vec<ThreadRow>> {
        let conn = self.conn.lock().unwrap();
        let now = chrono::Utc::now().timestamp();
        let (folder, query, limit) = (q.folder.as_str(), q.query.as_str(), q.limit);
        let base = match folder {
            "all" => "?1 = ?1",
            "starred" => "?1 = ?1 AND is_starred = 1 AND folder != 'trash'",
            "snoozed" => "?1 = ?1 AND folder = 'inbox'",
            _ => "folder = ?1",
        };
        let view = format!("{} AND (?3 = '' OR account_id = ?3)", base);
        let lookup = if folder == "snoozed" { "inbox" } else { folder };

        let in_view: Vec<(Message, i64, i64)> = {
            // A conversation that woke from snooze sorts by when it woke.
            let mut stmt = conn.prepare(&format!(
                "SELECT {}, snoozed_until, woke_at FROM messages WHERE {} ORDER BY MAX(date_ts, woke_at) DESC, rowid DESC",
                LIST_COLUMNS, view
            ))?;
            let rows = stmt.query_map(params![lookup, "", q.account], |r| {
                Ok((Self::row_to_message(r)?, r.get::<_, i64>(26)?, r.get::<_, i64>(27)?))
            })?;
            rows.collect::<Result<_>>()?
        };

        let matching: Option<HashSet<String>> = if query.is_empty() {
            None
        } else {
            let mut stmt = conn.prepare(&format!(
                "SELECT DISTINCT thread_id FROM messages WHERE {} AND (subject LIKE ?2 ESCAPE '\\'
                   OR sender_name LIKE ?2 ESCAPE '\\' OR sender_email LIKE ?2 ESCAPE '\\' OR body LIKE ?2 ESCAPE '\\')",
                view
            ))?;
            let pattern = format!("%{}%", like_escape(query));
            let rows = stmt.query_map(params![lookup, pattern, q.account], |r| r.get::<_, String>(0))?;
            Some(rows.collect::<Result<_>>()?)
        };

        let mut whole = conn.prepare_cached(
            // A message kept in two folders (sent to yourself: Inbox and
            // Sent) counts once, as get_thread shows it once.
            "SELECT COUNT(DISTINCT CASE WHEN message_id != '' THEN message_id ELSE id END),
                    MAX(is_starred), MAX(has_attachments) FROM messages
             WHERE thread_id = ?1 AND (folder = 'trash') = ?2",
        )?;
        let mut out: Vec<ThreadRow> = Vec::new();
        // Per conversation: is every message in view snoozed (still due)?
        let mut all_snoozed: Vec<bool> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        for (msg, snoozed_until, _woke) in in_view {
            if matching.as_ref().is_some_and(|m| !m.contains(&msg.thread_id)) {
                continue;
            }
            let snoozed = snoozed_until > now;
            let important = msg.is_important || !msg.bulk;
            if let Some(&i) = index.get(&msg.thread_id) {
                let row = &mut out[i];
                row.unread |= msg.is_unread;
                row.important |= important;
                row.snoozed_until = row.snoozed_until.max(if snoozed { snoozed_until } else { 0 });
                all_snoozed[i] &= snoozed;
                row.ids.push(msg.id);
                continue;
            }
            // Size, stars and files of the whole conversation, outside Trash
            // (or only in Trash when that is the folder shown).
            let (count, starred, attachments) = whole
                .query_row(params![msg.thread_id, folder == "trash"], |r| {
                    Ok((r.get::<_, u32>(0)?, r.get::<_, Option<bool>>(1)?, r.get::<_, Option<bool>>(2)?))
                })
                .map(|(n, s, a)| (n, s.unwrap_or(false), a.unwrap_or(false)))?;
            index.insert(msg.thread_id.clone(), out.len());
            all_snoozed.push(snoozed);
            out.push(ThreadRow {
                count,
                unread: msg.is_unread,
                starred: starred || msg.is_starred,
                attachments: attachments || msg.has_attachments,
                ids: vec![msg.id.clone()],
                important,
                snoozed_until: if snoozed { snoozed_until } else { 0 },
                latest: msg,
            });
        }

        // Snoozed conversations live in "snoozed" until they are due, or
        // until a new message arrives in them (that one is not snoozed).
        let mut rows: Vec<ThreadRow> = out
            .into_iter()
            .zip(all_snoozed)
            .filter(|(_, snoozed)| match folder {
                "inbox" | "starred" => !snoozed,
                "snoozed" => *snoozed,
                _ => true,
            })
            .map(|(row, _)| row)
            .filter(|row| match q.category.as_str() {
                "important" => row.important,
                "other" => !row.important,
                _ => true,
            })
            .collect();
        if folder == "snoozed" {
            rows.sort_by_key(|r| r.snoozed_until);
        }
        rows.truncate(limit as usize);
        for row in &mut rows {
            row.count = row.count.max(row.ids.len() as u32);
        }
        Ok(rows)
    }

    /// A conversation's messages, oldest first, without bodies. Trash is left
    /// out unless `trash` is set, then it is all that is shown. A message kept
    /// in two folders appears once.
    pub fn get_thread(&self, thread_id: &str, trash: bool) -> Result<Vec<Message>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {} FROM messages WHERE thread_id = ?1 AND (folder = 'trash') = ?2
             ORDER BY date_ts ASC, rowid ASC",
            LIST_COLUMNS
        ))?;
        let rows = stmt.query_map(params![thread_id, trash], Self::row_to_message)?;
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for m in rows {
            let m = m?;
            if m.message_id.is_empty() || seen.insert(m.message_id.clone()) {
                out.push(m);
            }
        }
        Ok(out)
    }

    // ----------------------------------------------------------------- folders

    pub fn folder_state(&self, account_id: &str, logical: &str) -> Result<Option<FolderState>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT remote_name, uid_validity, last_uid FROM folders WHERE account_id = ?1 AND logical = ?2",
            params![account_id, logical],
            |r| {
                Ok(FolderState {
                    remote_name: r.get(0)?,
                    uid_validity: r.get(1)?,
                    last_uid: r.get(2)?,
                })
            },
        )
        .optional()
    }

    pub fn set_folder_state(&self, account_id: &str, logical: &str, st: &FolderState) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO folders (account_id, logical, remote_name, uid_validity, last_uid)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(account_id, logical) DO UPDATE SET remote_name = ?3, uid_validity = ?4, last_uid = ?5",
            params![account_id, logical, st.remote_name, st.uid_validity, st.last_uid],
        )?;
        Ok(())
    }

    // ------------------------------------------------------------- pending ops

    pub fn enqueue_op(&self, account_id: &str, op: &str, folder: &str, uid: u32, arg: &str) -> Result<()> {
        self.enqueue_op_at(account_id, op, folder, uid, arg, 0).map(|_| ())
    }

    /// Queues an op that is not pushed before `ready_at` (Unix time), so it
    /// can still be taken back. Returns its id.
    pub fn enqueue_op_at(&self, account_id: &str, op: &str, folder: &str, uid: u32, arg: &str, ready_at: i64) -> Result<i64> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO pending_ops (account_id, op, folder, uid, arg, ready_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![account_id, op, folder, uid, arg, ready_at],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Takes queued ops back. Returns false when any was already pushed.
    pub fn cancel_ops(&self, ids: &[i64]) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let mut all = true;
        for id in ids {
            all &= conn.execute("DELETE FROM pending_ops WHERE id = ?1", [id])? == 1;
        }
        Ok(all)
    }

    /// Puts a message back where it was before a local move (undo).
    pub fn restore_location(&self, id: &str, folder: &str, uid: u32) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE messages SET folder = ?2, remote_uid = ?3 WHERE id = ?1",
            params![id, folder, uid],
        )?;
        Ok(())
    }

    /// Hides messages from the Inbox until `until` (Unix time); 0 unsnoozes.
    pub fn set_snooze(&self, ids: &[String], until: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        for id in ids {
            conn.execute("UPDATE messages SET snoozed_until = ?2, woke_at = 0 WHERE id = ?1", params![id, until])?;
        }
        Ok(())
    }

    pub fn snoozed_until(&self, id: &str) -> Result<i64> {
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .query_row("SELECT snoozed_until FROM messages WHERE id = ?1", [id], |r| r.get(0))
            .optional()?
            .unwrap_or(0))
    }

    /// Wakes messages whose snooze is due: they sort to the top as of now.
    /// Returns them, newest first, for marking unread and announcing.
    pub fn wake_due(&self, now: i64) -> Result<Vec<Message>> {
        let conn = self.conn.lock().unwrap();
        let due: Vec<Message> = {
            let mut stmt = conn.prepare(&format!(
                "SELECT {} FROM messages WHERE snoozed_until > 0 AND snoozed_until <= ?1 ORDER BY date_ts DESC",
                LIST_COLUMNS
            ))?;
            let rows = stmt.query_map([now], Self::row_to_message)?;
            rows.collect::<Result<_>>()?
        };
        for m in &due {
            conn.execute("UPDATE messages SET snoozed_until = 0, woke_at = ?2 WHERE id = ?1", params![m.id, now])?;
        }
        Ok(due)
    }

    /// The earliest time a queued op becomes ready, if any is waiting.
    pub fn next_op_ready_at(&self) -> Result<Option<i64>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row("SELECT MIN(ready_at) FROM pending_ops WHERE ready_at > 0", [], |r| r.get(0))
    }

    pub fn pending_ops(&self, account_id: &str) -> Result<Vec<PendingOp>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, account_id, op, folder, uid, arg FROM pending_ops
             WHERE account_id = ?1 AND ready_at <= ?2 ORDER BY id",
        )?;
        let rows = stmt.query_map(params![account_id, chrono::Utc::now().timestamp()], |r| {
            Ok(PendingOp {
                id: r.get(0)?,
                account_id: r.get(1)?,
                op: r.get(2)?,
                folder: r.get(3)?,
                uid: r.get(4)?,
                arg: r.get(5)?,
            })
        })?;
        rows.collect()
    }

    pub fn remove_op(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM pending_ops WHERE id = ?1", [id])?;
        Ok(())
    }

    // ---------------------------------------------------------------- settings

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
            .optional()
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = ?2",
            params![key, value],
        )?;
        Ok(())
    }
}

/// The <message-ids> in a Message-ID, In-Reply-To or References header.
fn message_ids(header: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = header;
    while let Some(start) = rest.find('<') {
        match rest[start..].find('>') {
            Some(len) if len > 1 => {
                out.push(rest[start..start + len + 1].to_string());
                rest = &rest[start + len + 1..];
            }
            _ => break,
        }
    }
    out
}

const REPLY_PREFIXES: [&str; 7] = ["re:", "fwd:", "fw:", "aw:", "sv:", "vs:", "antw:"];

fn is_reply_subject(subject: &str) -> bool {
    let s = subject.trim_start().to_lowercase();
    REPLY_PREFIXES.iter().any(|p| s.starts_with(p))
}

/// The subject without "Re:", "Fwd:" and the like, lowercase, single-spaced.
fn normalize_subject(subject: &str) -> String {
    let mut s = subject.trim().to_lowercase();
    loop {
        let before = s.len();
        for p in REPLY_PREFIXES {
            if let Some(rest) = s.strip_prefix(p) {
                s = rest.trim_start().to_string();
            }
        }
        if s.len() == before {
            break;
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tq(folder: &str, query: &str, limit: u32) -> ThreadQuery {
        ThreadQuery { folder: folder.into(), query: query.into(), limit, ..Default::default() }
    }

    fn account(id: &str) -> Account {
        Account {
            id: id.into(),
            name: "Test".into(),
            email: "me@example.com".into(),
            imap_host: "imap.example.com".into(),
            imap_port: 993,
            smtp_host: "smtp.example.com".into(),
            smtp_port: 465,
            username: "me@example.com".into(),
            auth: AuthKind::Password,
            color: String::new(),
        }
    }

    fn msg(acc: &str, folder: &str, uid: u32, mid: &str, ts: i64) -> Message {
        Message {
            id: format!("{}:{}:{}", acc, folder, uid),
            account_id: acc.into(),
            remote_uid: uid,
            message_id: mid.into(),
            subject: format!("Subject {}", uid),
            sender_name: "Alice".into(),
            sender_email: "alice@example.com".into(),
            folder: folder.into(),
            date_ts: ts,
            is_unread: true,
            ..Default::default()
        }
    }

    #[test]
    fn upsert_orders_and_dedupes() {
        let s = Storage::new(":memory:").unwrap();
        s.save_account(&account("a")).unwrap();
        assert!(s.upsert_synced(&msg("a", "inbox", 1, "<1@x>", 100), &[], None).unwrap());
        assert!(s.upsert_synced(&msg("a", "inbox", 2, "<2@x>", 300), &[], None).unwrap());
        assert!(!s.upsert_synced(&msg("a", "inbox", 1, "<1@x>", 100), &[], None).unwrap());

        let list = s.get_messages("inbox", "", 100).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].remote_uid, 2, "newest first");
    }

    #[test]
    fn moved_placeholder_gets_real_uid() {
        let s = Storage::new(":memory:").unwrap();
        s.save_account(&account("a")).unwrap();
        s.upsert_synced(&msg("a", "inbox", 7, "<7@x>", 100), &[], None).unwrap();
        s.move_local("a:inbox:7", "archive").unwrap();
        s.move_local("a:inbox:7", "archive").unwrap();

        // The archive sync later sees the same message under a new UID.
        let fresh = s.upsert_synced(&msg("a", "archive", 42, "<7@x>", 100), &[], None).unwrap();
        assert!(!fresh);
        let archived = s.get_messages("archive", "", 10).unwrap();
        assert_eq!(archived.len(), 1);
        assert_eq!(archived[0].remote_uid, 42);
        assert_eq!(archived[0].id, "a:inbox:7");
    }

    #[test]
    fn search_counts_and_prune() {
        let s = Storage::new(":memory:").unwrap();
        s.save_account(&account("a")).unwrap();
        s.upsert_synced(&msg("a", "inbox", 1, "<1@x>", 1), &[], None).unwrap();
        s.upsert_synced(&msg("a", "inbox", 2, "<2@x>", 2), &[], None).unwrap();
        s.set_flag("a:inbox:2", "is_starred", true).unwrap();

        assert_eq!(s.get_messages("inbox", "Subject 2", 10).unwrap().len(), 1);
        assert_eq!(s.get_messages("inbox", "100%", 10).unwrap().len(), 0);
        assert_eq!(s.get_messages("starred", "", 10).unwrap().len(), 1);
        let c = s.counts("").unwrap();
        assert_eq!((c.inbox_unread, c.starred), (2, 1));

        let keep: HashSet<u32> = [2].into_iter().collect();
        assert_eq!(s.prune_missing("a", "inbox", &keep).unwrap(), 1);
        assert_eq!(s.get_messages("inbox", "", 10).unwrap().len(), 1);
    }

    #[test]
    fn partial_message_is_completed_in_place() {
        let s = Storage::new(":memory:").unwrap();
        s.save_account(&account("a")).unwrap();
        let mut m = msg("a", "inbox", 1, "<p@x>", 10);
        m.partial = true;
        m.body = "Start of a long mess".into();
        m.is_starred = true;
        s.upsert_synced(&m, &[], None).unwrap();
        assert!(s.get_message(&m.id).unwrap().unwrap().partial);

        let content = crate::parse::parse_content(crate::parse::tests::RICH.as_bytes()).unwrap();
        s.complete_message(&m.id, &content).unwrap();
        let done = s.get_message(&m.id).unwrap().unwrap();
        assert!(!done.partial);
        assert!(done.body.contains("Thanks for your order"));
        assert!(done.has_attachments);
        assert!(done.is_starred, "flags are kept");
        assert_eq!(s.attachments(&m.id).unwrap().len(), content.attachments.len());
    }

    #[test]
    fn migrates_v3_database_to_partial_messages() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v3.db");
        {
            let s = Storage::new(path.to_str().unwrap()).unwrap();
            s.save_account(&account("a")).unwrap();
            s.upsert_synced(&msg("a", "inbox", 1, "<old@x>", 10), &[], None).unwrap();
            let c = s.conn.lock().unwrap();
            c.execute_batch("ALTER TABLE messages DROP COLUMN partial; PRAGMA user_version = 3;").unwrap();
        }
        let s = Storage::new(path.to_str().unwrap()).unwrap();
        let old = s.get_message("a:inbox:1").unwrap().unwrap();
        assert!(!old.partial, "mail synced before v4 was fetched whole");
        assert_eq!(s.get_messages("inbox", "", 10).unwrap().len(), 1);
    }

    fn reply(acc: &str, folder: &str, uid: u32, mid: &str, parent: &str, ts: i64) -> Message {
        Message { in_reply_to: parent.into(), references: parent.into(), subject: "Re: Plan".into(), ..msg(acc, folder, uid, mid, ts) }
    }

    #[test]
    fn replies_join_the_conversation_they_answer() {
        let s = Storage::new(":memory:").unwrap();
        s.save_account(&account("a")).unwrap();
        s.upsert_synced(&Message { subject: "Plan".into(), ..msg("a", "inbox", 1, "<root@x>", 100) }, &[], None).unwrap();
        s.upsert_synced(&msg("a", "inbox", 2, "<other@x>", 150), &[], None).unwrap();
        // Your reply, in Sent, and their answer to it.
        s.upsert_synced(&reply("a", "sent", 1, "<me@x>", "<root@x>", 200), &[], None).unwrap();
        s.upsert_synced(&reply("a", "inbox", 3, "<back@x>", "<me@x>", 300), &[], None).unwrap();

        let rows = s.list_threads(&tq("inbox", "", 50)).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].latest.remote_uid, 3, "newest message of the conversation leads the row");
        assert_eq!(rows[0].count, 3, "the sent reply counts");
        assert_eq!(rows[0].ids, vec!["a:inbox:3".to_string(), "a:inbox:1".to_string()], "only inbox ids are acted on");
        assert!(rows[0].unread);

        let thread = s.get_thread(&rows[0].latest.thread_id, false).unwrap();
        let order: Vec<_> = thread.iter().map(|m| m.message_id.as_str()).collect();
        assert_eq!(order, vec!["<root@x>", "<me@x>", "<back@x>"]);

        // A copy of your reply that also landed in the Inbox counts once.
        s.upsert_synced(&reply("a", "inbox", 4, "<me@x>", "<root@x>", 200), &[], None).unwrap();
        assert_eq!(s.list_threads(&tq("inbox", "", 50)).unwrap()[0].count, 3);

        // The Sent folder shows the same conversation once.
        let sent = s.list_threads(&tq("sent", "", 50)).unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].count, 3);
    }

    #[test]
    fn a_message_synced_after_its_reply_merges_both() {
        let s = Storage::new(":memory:").unwrap();
        s.save_account(&account("a")).unwrap();
        s.upsert_synced(&reply("a", "inbox", 5, "<r2@x>", "<r1@x>", 300), &[], None).unwrap();
        s.upsert_synced(&reply("a", "inbox", 4, "<r1@x>", "<zz-root@x>", 200), &[], None).unwrap();
        s.upsert_synced(&Message { subject: "Plan".into(), ..msg("a", "archive", 9, "<zz-root@x>", 100) }, &[], None).unwrap();
        let rows = s.list_threads(&tq("all", "", 50)).unwrap();
        assert_eq!(rows.len(), 1, "{:?}", rows.iter().map(|r| &r.latest.thread_id).collect::<Vec<_>>());
        assert_eq!(rows[0].count, 3);
    }

    #[test]
    fn headerless_replies_group_by_subject_and_person() {
        let s = Storage::new(":memory:").unwrap();
        s.save_account(&account("a")).unwrap();
        let day = 24 * 3600;
        s.upsert_synced(&Message { subject: "Dinner on Saturday?".into(), ..msg("a", "inbox", 1, "<d1@x>", 10 * day) }, &[], None).unwrap();
        // Same person, "Re:", no In-Reply-To: joins.
        s.upsert_synced(&Message { subject: "RE: re: Dinner  on Saturday?".into(), ..msg("a", "inbox", 2, "<d2@x>", 11 * day) }, &[], None).unwrap();
        // Same subject from someone else: separate.
        s.upsert_synced(&Message { subject: "Re: Dinner on Saturday?".into(), sender_email: "eve@example.com".into(),
                                   ..msg("a", "inbox", 3, "<d3@x>", 12 * day) }, &[], None).unwrap();
        // No "Re:": a new conversation even with the same subject.
        s.upsert_synced(&Message { subject: "Dinner on Saturday?".into(), ..msg("a", "inbox", 4, "<d4@x>", 13 * day) }, &[], None).unwrap();
        let counts: Vec<u32> = s.list_threads(&tq("inbox", "", 50)).unwrap().iter().map(|r| r.count).collect();
        assert_eq!(counts, vec![1, 1, 2]);
    }

    #[test]
    fn search_and_trash_keep_conversations_apart() {
        let s = Storage::new(":memory:").unwrap();
        s.save_account(&account("a")).unwrap();
        s.upsert_synced(&Message { subject: "Plan".into(), ..msg("a", "inbox", 1, "<root@x>", 100) }, &[], None).unwrap();
        s.upsert_synced(&Message { body: "budget numbers".into(), ..reply("a", "inbox", 2, "<b@x>", "<root@x>", 200) }, &[], None).unwrap();
        let found = s.list_threads(&tq("inbox", "budget", 50)).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].ids.len(), 2, "the whole conversation comes along");
        assert!(s.list_threads(&tq("inbox", "nothing like this", 50)).unwrap().is_empty());

        s.move_local("a:inbox:2", "trash").unwrap();
        assert_eq!(s.list_threads(&tq("inbox", "", 50)).unwrap()[0].count, 1, "trashed replies are not counted");
        let thread_id = s.get_message("a:inbox:1").unwrap().unwrap().thread_id;
        assert_eq!(s.get_thread(&thread_id, true).unwrap().len(), 1);
    }

    #[test]
    fn migrates_v4_database_into_conversations() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v4.db");
        {
            let s = Storage::new(path.to_str().unwrap()).unwrap();
            s.save_account(&account("a")).unwrap();
            s.upsert_synced(&reply("a", "inbox", 2, "<r@x>", "<root@x>", 200), &[], None).unwrap();
            s.upsert_synced(&msg("a", "inbox", 1, "<root@x>", 100), &[], None).unwrap();
            let c = s.conn.lock().unwrap();
            c.execute_batch(
                "DROP INDEX idx_messages_thread; DROP INDEX idx_messages_subject;
                 ALTER TABLE messages DROP COLUMN thread_id; ALTER TABLE messages DROP COLUMN subject_key;
                 PRAGMA user_version = 4;",
            )
            .unwrap();
        }
        let s = Storage::new(path.to_str().unwrap()).unwrap();
        let rows = s.list_threads(&tq("inbox", "", 50)).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].count, 2);
    }

    #[test]
    fn subjects_and_ids_are_read_loosely() {
        assert_eq!(normalize_subject("  Re: FWD:  Lunch   plans "), "lunch plans");
        assert!(is_reply_subject("Aw: Hallo") && !is_reply_subject("Return policy"));
        assert_eq!(message_ids("<a@x> <b@y>,<c@z>"), vec!["<a@x>", "<b@y>", "<c@z>"]);
        assert!(message_ids("no ids here <>").is_empty());
    }

    #[test]
    fn migrates_v1_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.db");
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(
                "CREATE TABLE accounts (id TEXT PRIMARY KEY, name TEXT NOT NULL, email TEXT NOT NULL,
                   imap_host TEXT NOT NULL, imap_port INTEGER NOT NULL, username TEXT NOT NULL, password TEXT NOT NULL);
                 INSERT INTO accounts VALUES ('acc1', 'Work', 'me@w.io', 'imap.w.io', 993, 'me', 'hunter2');
                 CREATE TABLE messages (id TEXT PRIMARY KEY);",
            )
            .unwrap();
        }
        let s = Storage::new(path.to_str().unwrap()).unwrap();
        assert_eq!(s.take_legacy_passwords(), vec![("acc1".to_string(), "hunter2".to_string())]);
        let accs = s.get_accounts().unwrap();
        assert_eq!(accs.len(), 1);
        assert_eq!(accs[0].imap_host, "imap.w.io");

        // Password column is gone for good.
        let c = s.conn.lock().unwrap();
        let has_pw: Option<i64> = c
            .query_row("SELECT 1 FROM pragma_table_info('accounts') WHERE name='password'", [], |r| r.get(0))
            .optional()
            .unwrap();
        assert!(has_pw.is_none());
    }

    #[test]
    fn attachments_and_raw_follow_the_message() {
        let s = Storage::new(":memory:").unwrap();
        s.save_account(&account("a")).unwrap();
        let att = Attachment { idx: 0, filename: "a.pdf".into(), mime: "application/pdf".into(), size: 3, ..Default::default() };
        s.upsert_synced(&msg("a", "inbox", 1, "<1@x>", 1), &[att.clone()], Some(b"raw")).unwrap();
        assert_eq!(s.attachments("a:inbox:1").unwrap(), vec![att]);
        assert_eq!(s.raw("a:inbox:1").unwrap().as_deref(), Some(&b"raw"[..]));
        // Moving keeps them (same row); deleting removes them.
        s.move_local("a:inbox:1", "archive").unwrap();
        assert_eq!(s.attachments("a:inbox:1").unwrap().len(), 1);
        s.delete_message("a:inbox:1").unwrap();
        assert!(s.attachments("a:inbox:1").unwrap().is_empty());
        assert!(s.raw("a:inbox:1").unwrap().is_none());
    }

    #[test]
    fn list_omits_bodies_but_get_has_them() {
        let s = Storage::new(":memory:").unwrap();
        s.save_account(&account("a")).unwrap();
        let mut m = msg("a", "inbox", 1, "<1@x>", 1);
        m.body = "full body".into();
        m.body_html = "<p>hi</p>".into();
        s.upsert_synced(&m, &[], None).unwrap();
        let listed = &s.get_messages("inbox", "full body", 10).unwrap()[0];
        assert!(listed.body.is_empty() && listed.body_html.is_empty());
        let full = s.get_message(&m.id).unwrap().unwrap();
        assert_eq!((full.body.as_str(), full.body_html.as_str()), ("full body", "<p>hi</p>"));
    }

    #[test]
    fn migrates_v2_by_rebuilding_cache() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v2.db");
        {
            let s = Storage::new(path.to_str().unwrap()).unwrap();
            s.save_account(&account("a")).unwrap();
            s.upsert_synced(&msg("a", "inbox", 1, "<1@x>", 1), &[], None).unwrap();
            let c = s.conn.lock().unwrap();
            c.execute_batch(
                "DROP TABLE attachments; DROP TABLE raw_messages;
                 DROP TABLE messages;
                 CREATE TABLE messages (
                   id TEXT PRIMARY KEY, account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                   remote_uid INTEGER NOT NULL, message_id TEXT NOT NULL DEFAULT '', in_reply_to TEXT NOT NULL DEFAULT '',
                   refs TEXT NOT NULL DEFAULT '', sender_name TEXT NOT NULL, sender_email TEXT NOT NULL,
                   to_addrs TEXT NOT NULL DEFAULT '', cc_addrs TEXT NOT NULL DEFAULT '', subject TEXT NOT NULL,
                   snippet TEXT NOT NULL, body TEXT NOT NULL, date TEXT NOT NULL, date_ts INTEGER NOT NULL DEFAULT 0,
                   folder TEXT NOT NULL, is_unread INTEGER NOT NULL, is_starred INTEGER NOT NULL,
                   is_important INTEGER NOT NULL DEFAULT 0, summary TEXT NOT NULL DEFAULT '');
                 INSERT INTO messages (id, account_id, remote_uid, sender_name, sender_email, subject, snippet, body,
                   date, folder, is_unread, is_starred) VALUES ('old', 'a', 1, 'x', 'x', 's', 's', 'b', 'd', 'inbox', 1, 0);
                 PRAGMA user_version = 2;",
            )
            .unwrap();
        }
        let s = Storage::new(path.to_str().unwrap()).unwrap();
        assert_eq!(s.get_accounts().unwrap().len(), 1);
        assert!(s.get_messages("inbox", "", 10).unwrap().is_empty());
        s.upsert_synced(&msg("a", "inbox", 1, "<1@x>", 1), &[], None).unwrap();
    }

    #[test]
    fn known_correspondent() {
        let s = Storage::new(":memory:").unwrap();
        s.save_account(&account("a")).unwrap();
        let mut sent = msg("a", "sent", 1, "<s@x>", 1);
        sent.to_addrs = "Bob <Bob@Example.com>".into();
        s.upsert_synced(&sent, &[], None).unwrap();
        assert!(s.is_known_correspondent("a", "bob@example.com").unwrap());
        assert!(!s.is_known_correspondent("a", "eve@example.com").unwrap());
    }
}
