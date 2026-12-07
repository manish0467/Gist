use serde::{Deserialize, Serialize};

/// Authentication method used for both IMAP and SMTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AuthKind {
    #[default]
    Password,
    OauthGoogle,
    OauthMicrosoft,
}

impl AuthKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            AuthKind::Password => "password",
            AuthKind::OauthGoogle => "oauth_google",
            AuthKind::OauthMicrosoft => "oauth_microsoft",
        }
    }

    pub fn parse(s: &str) -> AuthKind {
        match s {
            "oauth_google" => AuthKind::OauthGoogle,
            "oauth_microsoft" => AuthKind::OauthMicrosoft,
            _ => AuthKind::Password,
        }
    }
}

/// An email account. Secrets (passwords, refresh tokens) are never stored here;
/// they live in the Secret Service keyring (see `secrets.rs`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub email: String,
    pub imap_host: String,
    #[serde(default = "default_imap_port")]
    pub imap_port: u16,
    #[serde(default)]
    pub smtp_host: String,
    #[serde(default = "default_smtp_port")]
    pub smtp_port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub auth: AuthKind,
    #[serde(default)]
    pub color: String,
}

fn default_imap_port() -> u16 {
    993
}

fn default_smtp_port() -> u16 {
    465
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Message {
    pub id: String,
    pub account_id: String,
    pub remote_uid: u32,
    pub message_id: String,
    pub in_reply_to: String,
    pub references: String,
    pub sender_name: String,
    pub sender_email: String,
    pub to_addrs: String,
    pub cc_addrs: String,
    pub subject: String,
    pub snippet: String,
    pub body: String,
    /// Original (unsanitized) HTML part, empty for plain-text mail.
    pub body_html: String,
    pub has_attachments: bool,
    pub date: String,
    pub date_ts: i64,
    pub folder: String,
    pub is_unread: bool,
    pub is_starred: bool,
    pub is_important: bool,
    pub summary: String,
    /// Only the headers and the start of the message are stored (it was large
    /// when synced); the rest is downloaded when the message is opened.
    #[serde(default)]
    pub partial: bool,
    /// The conversation this message belongs to (see Storage::assign_thread).
    #[serde(default)]
    pub thread_id: String,
    /// Sent by a mailing list, newsletter or machine rather than a person
    /// (List-Id, List-Unsubscribe, Precedence, Auto-Submitted, noreply@).
    /// Such mail goes to "Other" unless it is important for another reason.
    #[serde(default)]
    pub bulk: bool,
    /// The List-Unsubscribe header, as sent.
    #[serde(default)]
    pub list_unsubscribe: String,
}

/// One row of the conversation list: the newest message of the conversation
/// in the folder being viewed, and what is true of the conversation as a whole.
#[derive(Debug, Clone, Serialize)]
pub struct ThreadRow {
    #[serde(flatten)]
    pub latest: Message,
    /// Messages in the conversation, replies you sent included.
    pub count: u32,
    /// Some message of the conversation in this folder is unread.
    pub unread: bool,
    pub starred: bool,
    pub attachments: bool,
    /// The conversation's messages in this folder, newest first. Archive and
    /// delete act on these.
    pub ids: Vec<String>,
    /// From a person, or important for another reason: the "Important" side
    /// of the Inbox rather than "Other".
    pub important: bool,
    /// When a snoozed conversation comes back (Unix time), else 0.
    pub snoozed_until: i64,
}

/// Metadata of one MIME attachment. `idx` is its position in mail-parser's
/// attachment list for the message's raw source.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Attachment {
    pub idx: u32,
    pub filename: String,
    pub mime: String,
    pub size: u64,
    pub content_id: String,
    /// Inline parts (images referenced from the HTML) are not listed as files.
    pub inline: bool,
}

/// Logical folders shown in the UI, mapped per-account to real IMAP mailboxes.
pub const LOGICAL_FOLDERS: [&str; 4] = ["inbox", "sent", "archive", "trash"];
