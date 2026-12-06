use crate::models::{Account, Attachment, AuthKind, Message};
use rusqlite::{params, Connection, OptionalExtension, Result};
use std::collections::HashSet;
use std::sync::Mutex;

const SCHEMA_VERSION: i32 = 4;

/// Raw sources above this size are not kept; attachments of such messages are
/// fetched from the server when opened.
pub const MAX_STORED_RAW: usize = 25 * 1024 * 1024;

const MESSAGE_COLUMNS: &str = "id, account_id, remote_uid, message_id, in_reply_to, refs, sender_name, \
     sender_email, to_addrs, cc_addrs, subject, snippet, body, date, date_ts, folder, is_unread, \
     is_starred, is_important, summary, body_html, has_attachments, partial";

/// Same shape as MESSAGE_COLUMNS without the (large) bodies, for list views.
const LIST_COLUMNS: &str = "id, account_id, remote_uid, message_id, in_reply_to, refs, sender_name, \
     sender_email, to_addrs, cc_addrs, subject, snippet, '', date, date_ts, folder, is_unread, \
     is_starred, is_important, summary, '', has_attachments, partial";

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
                partial INTEGER NOT NULL DEFAULT 0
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
                arg TEXT NOT NULL DEFAULT ''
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
                "INSERT OR REPLACE INTO messages ({}) VALUES
                 (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)",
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

    pub fn counts(&self) -> Result<(i64, i64)> {
        let conn = self.conn.lock().unwrap();
        let unread = conn.query_row(
            "SELECT COUNT(*) FROM messages WHERE folder = 'inbox' AND is_unread = 1",
            [],
            |r| r.get(0),
        )?;
        let starred = conn.query_row(
            "SELECT COUNT(*) FROM messages WHERE is_starred = 1 AND folder != 'trash'",
            [],
            |r| r.get(0),
        )?;
        Ok((unread, starred))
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
        })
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
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO pending_ops (account_id, op, folder, uid, arg) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![account_id, op, folder, uid, arg],
        )?;
        Ok(())
    }

    pub fn pending_ops(&self, account_id: &str) -> Result<Vec<PendingOp>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, account_id, op, folder, uid, arg FROM pending_ops WHERE account_id = ?1 ORDER BY id",
        )?;
        let rows = stmt.query_map([account_id], |r| {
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

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(s.counts().unwrap(), (2, 1));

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
