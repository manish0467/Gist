//! IMAP: connecting, folder discovery, incremental sync, pushing local changes
//! and IDLE.

use crate::models::{Account, Message, LOGICAL_FOLDERS};
use crate::oauth::{Credential, XOAuth2};
use crate::storage::{FolderState, PendingOp, Storage};
use mail_parser::{Address, MessageParser};
use native_tls::{TlsConnector, TlsStream};
use std::collections::{HashMap, HashSet};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

pub type Session = imap::Session<TlsStream<TcpStream>>;

/// Messages fetched on the first sync of a folder.
const INITIAL_WINDOW: usize = 300;
/// Upper bound for one incremental pass (the rest arrives on the next pass).
const INCREMENTAL_LIMIT: usize = 1000;
const FETCH_CHUNK: usize = 40;
const IO_TIMEOUT: Duration = Duration::from_secs(90);

pub fn connect(account: &Account, cred: &Credential) -> Result<Session, String> {
    let host = account.imap_host.trim();
    let addr = (host, account.imap_port)
        .to_socket_addrs()
        .map_err(|e| format!("Cannot resolve {}: {}", host, e))?
        .next()
        .ok_or_else(|| format!("Cannot resolve {}", host))?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(20))
        .map_err(|e| format!("Cannot reach {}:{}: {}", host, account.imap_port, e))?;
    tcp.set_read_timeout(Some(IO_TIMEOUT)).ok();
    tcp.set_write_timeout(Some(IO_TIMEOUT)).ok();

    let tls = TlsConnector::new().map_err(|e| format!("TLS init error: {}", e))?;
    let client = if account.imap_port == 143 {
        let mut plain = imap::Client::new(tcp);
        plain.read_greeting().map_err(|e| format!("IMAP greeting error: {}", e))?;
        plain.secure(host, &tls).map_err(|e| format!("STARTTLS failed: {}", e))?
    } else {
        let stream = tls.connect(host, tcp).map_err(|e| format!("TLS handshake failed: {}", e))?;
        let mut c = imap::Client::new(stream);
        c.read_greeting().map_err(|e| format!("IMAP greeting error: {}", e))?;
        c
    };

    match cred {
        Credential::Password(pw) => client
            .login(&account.username, pw)
            .map_err(|(e, _)| format!("IMAP login failed for {}: {}", account.username, e)),
        Credential::Bearer(token) => client
            .authenticate("XOAUTH2", &XOAuth2 { user: account.username.clone(), token: token.clone() })
            .map_err(|(e, _)| format!("IMAP OAuth login failed for {}: {}", account.username, e)),
    }
}

pub struct Capabilities {
    pub idle: bool,
    pub mv: bool,
    pub uidplus: bool,
    pub gmail: bool,
}

pub fn capabilities(session: &mut Session) -> Capabilities {
    match session.capabilities() {
        Ok(c) => Capabilities {
            idle: c.has_str("IDLE"),
            mv: c.has_str("MOVE"),
            uidplus: c.has_str("UIDPLUS"),
            gmail: c.has_str("X-GM-EXT-1"),
        },
        Err(_) => Capabilities { idle: false, mv: false, uidplus: false, gmail: false },
    }
}

/// Maps logical folders to the server's mailbox names using SPECIAL-USE
/// attributes, falling back to well-known names.
pub fn discover_folders(session: &mut Session, gmail: bool) -> Result<HashMap<String, String>, String> {
    let names = session
        .list(Some(""), Some("*"))
        .map_err(|e| format!("Could not list folders: {}", e))?;
    let mut entries: Vec<(String, Vec<String>)> = Vec::new();
    for n in names.iter() {
        let attrs: Vec<String> = n
            .attributes()
            .iter()
            .map(|a| match a {
                imap::types::NameAttribute::NoSelect => "\\noselect".to_string(),
                imap::types::NameAttribute::Custom(c) => c.to_lowercase(),
                _ => String::new(),
            })
            .collect();
        if !attrs.iter().any(|a| a == "\\noselect") {
            entries.push((n.name().to_string(), attrs));
        }
    }
    Ok(map_folders(&entries, gmail))
}

pub fn map_folders(entries: &[(String, Vec<String>)], gmail: bool) -> HashMap<String, String> {
    let by_attr = |attr: &str| entries.iter().find(|(_, a)| a.iter().any(|x| x == attr)).map(|(n, _)| n.clone());
    let by_name = |candidates: &[&str]| {
        candidates.iter().find_map(|c| {
            entries
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(c))
                .map(|(n, _)| n.clone())
        })
    };

    let mut map = HashMap::new();
    map.insert("inbox".to_string(), "INBOX".to_string());
    if let Some(s) = by_attr("\\sent").or_else(|| {
        by_name(&["Sent", "Sent Items", "Sent Messages", "Sent Mail", "[Gmail]/Sent Mail", "INBOX.Sent", "INBOX/Sent"])
    }) {
        map.insert("sent".into(), s);
    }
    if let Some(t) = by_attr("\\trash").or_else(|| {
        by_name(&["Trash", "Deleted Items", "Deleted Messages", "Bin", "[Gmail]/Trash", "[Gmail]/Bin", "INBOX.Trash", "INBOX/Trash"])
    }) {
        map.insert("trash".into(), t);
    }
    // Gmail archives by removing the Inbox label: the message stays in All Mail.
    let archive = if gmail { by_attr("\\all") } else { None }
        .or_else(|| by_attr("\\archive"))
        .or_else(|| by_name(&["Archive", "Archives", "INBOX.Archive", "INBOX/Archive"]));
    if let Some(a) = archive {
        map.insert("archive".into(), a);
    }
    map
}

/// The search used to list a folder's UIDs. On Gmail, All Mail stands in for
/// Archive and must exclude mail that is shown in other folders.
fn search_query(logical: &str, gmail: bool, remote: &str) -> &'static str {
    if gmail && logical == "archive" && !remote.eq_ignore_ascii_case("archive") {
        "X-GM-RAW \"-in:inbox -in:sent -in:trash -in:spam -in:draft\""
    } else {
        "ALL"
    }
}

pub struct FolderSyncResult {
    pub new_messages: Vec<Message>,
    /// False on the first sync of a folder: nothing should be announced then.
    pub incremental: bool,
}

pub fn sync_folder(
    session: &mut Session,
    storage: &Storage,
    account: &Account,
    logical: &str,
    remote: &str,
    gmail: bool,
) -> Result<FolderSyncResult, String> {
    let mbox = session
        .select(remote)
        .map_err(|e| format!("Could not open {}: {}", remote, e))?;
    let validity = mbox.uid_validity.unwrap_or(0);

    let mut state = storage
        .folder_state(&account.id, logical)
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    if state.remote_name != remote || (state.uid_validity != 0 && state.uid_validity != validity) {
        storage.clear_folder(&account.id, logical).map_err(|e| e.to_string())?;
        state = FolderState::default();
    }
    let incremental = state.last_uid > 0;

    let server_uids: HashSet<u32> = session
        .uid_search(search_query(logical, gmail, remote))
        .map_err(|e| format!("Search failed in {}: {}", remote, e))?;
    storage
        .prune_missing(&account.id, logical, &server_uids)
        .map_err(|e| e.to_string())?;

    // Refresh flags of everything we already hold.
    if state.last_uid > 0 {
        if let Ok(fetches) = session.uid_fetch(format!("1:{}", state.last_uid), "(UID FLAGS)") {
            for f in fetches.iter() {
                if let Some(uid) = f.uid {
                    let (seen, flagged) = flag_bits(f.flags());
                    let _ = storage.update_flags(&account.id, logical, uid, !seen, flagged);
                }
            }
        }
    }

    let mut fresh: Vec<u32> = server_uids.iter().copied().filter(|u| *u > state.last_uid).collect();
    fresh.sort_unstable_by(|a, b| b.cmp(a));
    fresh.truncate(if incremental { INCREMENTAL_LIMIT } else { INITIAL_WINDOW });

    let parser = MessageParser::default();
    let mut new_messages = Vec::new();
    for chunk in fresh.chunks(FETCH_CHUNK) {
        let set = chunk.iter().map(|u| u.to_string()).collect::<Vec<_>>().join(",");
        // BODY.PEEK keeps the server from marking everything as read.
        let fetches = session
            .uid_fetch(&set, "(UID FLAGS INTERNALDATE BODY.PEEK[])")
            .map_err(|e| format!("Fetch failed in {}: {}", remote, e))?;
        for f in fetches.iter() {
            let (Some(uid), Some(raw)) = (f.uid, f.body()) else { continue };
            let (seen, flagged) = flag_bits(f.flags());
            let internal_ts = f.internal_date().map(|d| d.timestamp()).unwrap_or(0);
            let Some(mut msg) = parse_message(&parser, raw, account, logical, uid, validity, internal_ts) else {
                continue;
            };
            msg.is_unread = !seen;
            msg.is_starred = flagged;
            msg.is_important = msg.is_important
                || flagged
                || storage.is_known_correspondent(&account.id, &msg.sender_email).unwrap_or(false);
            if storage.upsert_synced(&msg).map_err(|e| e.to_string())? {
                new_messages.push(msg);
            }
        }
    }

    state.remote_name = remote.to_string();
    state.uid_validity = validity;
    state.last_uid = server_uids.iter().copied().max().unwrap_or(0).max(state.last_uid);
    storage
        .set_folder_state(&account.id, logical, &state)
        .map_err(|e| e.to_string())?;

    Ok(FolderSyncResult { new_messages, incremental })
}

fn flag_bits(flags: &[imap::types::Flag<'_>]) -> (bool, bool) {
    use imap::types::Flag;
    (flags.contains(&Flag::Seen), flags.contains(&Flag::Flagged))
}

fn format_addresses(addr: Option<&Address>) -> String {
    addr.map(|a| {
        a.iter()
            .filter_map(|x| {
                let email = x.address()?;
                Some(match x.name() {
                    Some(n) if !n.is_empty() => format!("{} <{}>", n, email),
                    _ => email.to_string(),
                })
            })
            .collect::<Vec<_>>()
            .join(", ")
    })
    .unwrap_or_default()
}

fn bracket(id: &str) -> String {
    let id = id.trim();
    if id.is_empty() || id.starts_with('<') {
        id.to_string()
    } else {
        format!("<{}>", id)
    }
}

pub fn make_snippet(body: &str) -> String {
    let collapsed = body
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('>'))
        .collect::<Vec<_>>()
        .join(" ");
    let collapsed = collapsed.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > 140 {
        format!("{}…", collapsed.chars().take(139).collect::<String>().trim_end())
    } else {
        collapsed
    }
}

pub fn parse_message(
    parser: &MessageParser,
    raw: &[u8],
    account: &Account,
    logical: &str,
    uid: u32,
    validity: u32,
    internal_ts: i64,
) -> Option<Message> {
    let parsed = parser.parse(raw)?;
    let from = parsed.from().and_then(|f| f.first());
    let sender_email = from.and_then(|a| a.address()).unwrap_or("").to_string();
    let sender_name = from
        .and_then(|a| a.name())
        .filter(|n| !n.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| sender_email.split('@').next().unwrap_or("Unknown").to_string());
    let subject = parsed.subject().unwrap_or("(No subject)").to_string();
    let body = parsed
        .body_text(0)
        .map(|b| b.replace("\r\n", "\n"))
        .unwrap_or_default();
    let date_ts = parsed.date().map(|d| d.to_timestamp()).filter(|t| *t > 0).unwrap_or(internal_ts);
    let date = chrono::DateTime::from_timestamp(date_ts, 0).map(|d| d.to_rfc3339()).unwrap_or_default();

    let priority = parsed.header_raw("X-Priority").unwrap_or("").trim().to_string();
    let importance = parsed.header_raw("Importance").unwrap_or("").trim().to_lowercase();
    let is_important = priority.starts_with('1') || priority.starts_with('2') || importance == "high";

    let refs = parsed
        .references()
        .as_text_list()
        .map(|l| l.iter().map(|r| bracket(r)).collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    let in_reply_to = parsed
        .in_reply_to()
        .as_text_list()
        .and_then(|l| l.first().map(|r| bracket(r)))
        .unwrap_or_default();

    Some(Message {
        id: format!("{}:{}:{}:{}", account.id, logical, validity, uid),
        account_id: account.id.clone(),
        remote_uid: uid,
        message_id: parsed.message_id().map(bracket).unwrap_or_default(),
        in_reply_to,
        references: refs,
        sender_name,
        sender_email,
        to_addrs: format_addresses(parsed.to()),
        cc_addrs: format_addresses(parsed.cc()),
        snippet: make_snippet(&body),
        subject,
        body,
        date,
        date_ts,
        folder: logical.to_string(),
        is_unread: true,
        is_starred: false,
        is_important,
        summary: String::new(),
    })
}

pub enum OpOutcome {
    Done,
    /// The server rejected the op (message gone, etc.): drop it.
    Rejected(String),
}

/// Pushes one queued local change to the server. Connection-level failures are
/// returned as Err so the op stays queued.
pub fn apply_op(
    session: &mut Session,
    caps: &Capabilities,
    folders: &mut HashMap<String, String>,
    op: &PendingOp,
) -> Result<OpOutcome, String> {
    let Some(src) = folders.get(&op.folder).cloned() else {
        return Ok(OpOutcome::Rejected(format!("No server folder for {}", op.folder)));
    };
    if op.uid == 0 {
        return Ok(OpOutcome::Rejected("Message has no server UID yet".into()));
    }
    let uid = op.uid.to_string();
    let classify = |e: imap::Error| -> Result<OpOutcome, String> {
        match e {
            imap::Error::No(m) | imap::Error::Bad(m) => Ok(OpOutcome::Rejected(m)),
            other => Err(other.to_string()),
        }
    };

    if let Err(e) = session.select(&src) {
        return classify(e);
    }

    let result = match op.op.as_str() {
        "flag_seen" | "flag_flagged" => {
            let flag = if op.op == "flag_seen" { "\\Seen" } else { "\\Flagged" };
            let sign = if op.arg == "1" { "+" } else { "-" };
            session.uid_store(&uid, format!("{}FLAGS.SILENT ({})", sign, flag)).map(|_| ())
        }
        "move" => {
            let dest = match folders.get(&op.arg).cloned() {
                Some(d) => d,
                None if op.arg == "archive" => {
                    // No archive folder on the server yet: create a standard one.
                    let _ = session.create("Archive");
                    folders.insert("archive".into(), "Archive".into());
                    "Archive".to_string()
                }
                None => return Ok(OpOutcome::Rejected(format!("No server folder for {}", op.arg))),
            };
            if caps.mv {
                session.uid_mv(&uid, &dest)
            } else {
                session
                    .uid_copy(&uid, &dest)
                    .and_then(|_| session.uid_store(&uid, "+FLAGS.SILENT (\\Deleted)").map(|_| ()))
                    .and_then(|_| {
                        if caps.uidplus {
                            session.uid_expunge(&uid).map(|_| ())
                        } else {
                            session.expunge().map(|_| ())
                        }
                    })
            }
        }
        "expunge" => session
            .uid_store(&uid, "+FLAGS.SILENT (\\Deleted)")
            .map(|_| ())
            .and_then(|_| {
                if caps.uidplus {
                    session.uid_expunge(&uid).map(|_| ())
                } else {
                    session.expunge().map(|_| ())
                }
            }),
        other => return Ok(OpOutcome::Rejected(format!("Unknown op {}", other))),
    };
    match result {
        Ok(()) => Ok(OpOutcome::Done),
        Err(e) => classify(e),
    }
}

/// Saves a sent message to the Sent folder (servers other than Gmail do not
/// do this themselves).
pub fn append_sent(session: &mut Session, remote_sent: &str, raw: &[u8]) -> Result<(), String> {
    session
        .append_with_flags(remote_sent, raw, &[imap::types::Flag::Seen])
        .map_err(|e| format!("Could not save to {}: {}", remote_sent, e))
}

pub fn all_logical() -> &'static [&'static str] {
    &LOGICAL_FOLDERS
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::AuthKind;

    fn account() -> Account {
        Account {
            id: "a".into(),
            name: "Me".into(),
            email: "me@example.com".into(),
            imap_host: "imap.example.com".into(),
            imap_port: 993,
            smtp_host: String::new(),
            smtp_port: 465,
            username: "me".into(),
            auth: AuthKind::Password,
            color: String::new(),
        }
    }

    #[test]
    fn maps_special_use_and_names() {
        let e = |n: &str, a: &[&str]| (n.to_string(), a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let gmail = vec![
            e("INBOX", &[]),
            e("[Gmail]/All Mail", &["\\all"]),
            e("[Gmail]/Sent Mail", &["\\sent"]),
            e("[Gmail]/Trash", &["\\trash"]),
        ];
        let m = map_folders(&gmail, true);
        assert_eq!(m["archive"], "[Gmail]/All Mail");
        assert_eq!(m["sent"], "[Gmail]/Sent Mail");

        let dovecot = vec![e("INBOX", &[]), e("Sent Items", &[]), e("Deleted Items", &[])];
        let m = map_folders(&dovecot, false);
        assert_eq!(m["sent"], "Sent Items");
        assert_eq!(m["trash"], "Deleted Items");
        assert!(!m.contains_key("archive"));
    }

    #[test]
    fn parses_headers_threading_and_unicode() {
        let raw = "From: =?UTF-8?Q?J=C3=BCrgen?= <jurgen@example.de>\r\n\
To: Me <me@example.com>, other@example.com\r\n\
Subject: Grüße\r\n\
Date: Tue, 1 Dec 2026 10:00:00 +0000\r\n\
Message-ID: <abc@example.de>\r\n\
In-Reply-To: <parent@example.com>\r\n\
References: <root@example.com> <parent@example.com>\r\n\
X-Priority: 1\r\n\
Content-Type: text/plain; charset=utf-8\r\n\r\n\
> quoted line\r\n\
Hallo! ünïcödé text that goes on. Ünïcödé repeated many times to exceed the snippet limit without splitting a multi-byte character in half ✓✓✓✓✓✓✓✓✓✓✓✓✓✓✓✓✓✓✓✓✓✓\r\n";
        let m = parse_message(&MessageParser::default(), raw.as_bytes(), &account(), "inbox", 9, 77, 0).unwrap();
        assert_eq!(m.sender_name, "Jürgen");
        assert_eq!(m.message_id, "<abc@example.de>");
        assert_eq!(m.in_reply_to, "<parent@example.com>");
        assert_eq!(m.references, "<root@example.com> <parent@example.com>");
        assert!(m.to_addrs.contains("Me <me@example.com>"));
        assert!(m.is_important);
        assert_eq!(m.date_ts, 1796119200);
        assert_eq!(m.id, "a:inbox:77:9");
        assert!(!m.snippet.contains("quoted"));
        assert!(m.snippet.chars().count() <= 140);
    }
}
