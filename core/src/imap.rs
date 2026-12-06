//! IMAP: connecting, folder discovery, incremental sync, pushing local changes
//! and IDLE.

use crate::models::{Account, Message, LOGICAL_FOLDERS};
use crate::parse::{parse_message, parse_preview};
use crate::oauth::{Credential, XOAuth2};
use crate::storage::{FolderState, PendingOp, Storage};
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
/// Sync downloads at most this much of each message. Most mail fits and is
/// stored whole; larger messages (attachments, heavy HTML) get their headers
/// and a text preview, and the rest is downloaded when they are opened.
const PREVIEW_BYTES: usize = 32 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(90);
/// sync_folder's error when the server's reply to a partial fetch cannot be
/// read: sync again on a new connection with whole_only set.
pub const PARTIAL_FETCH_UNREADABLE: &str = "partial fetch reply unreadable";

pub fn connect(account: &Account, cred: &Credential) -> Result<Session, String> {
    let host = account.imap_host.trim();
    let addrs: Vec<_> = (host, account.imap_port)
        .to_socket_addrs()
        .map_err(|e| format!("Cannot resolve {}: {}", host, e))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("Cannot resolve {}", host));
    }
    // Try every address: on a network with broken IPv6 the first (IPv6)
    // one can fail while IPv4 works.
    let mut last_error = None;
    let mut tcp = None;
    for addr in &addrs {
        match TcpStream::connect_timeout(addr, Duration::from_secs(if addrs.len() > 1 { 10 } else { 20 })) {
            Ok(stream) => {
                tcp = Some(stream);
                break;
            }
            Err(e) => last_error = Some(e),
        }
    }
    let tcp = tcp.ok_or_else(|| {
        format!("Cannot reach {}:{}: {}", host, account.imap_port, last_error.map(|e| e.to_string()).unwrap_or_default())
    })?;
    tcp.set_read_timeout(Some(IO_TIMEOUT)).ok();
    tcp.set_write_timeout(Some(IO_TIMEOUT)).ok();
    watch_for_dead_peer(&tcp);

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

/// The imap crate clears the socket's read timeout after every IDLE wait, so
/// a connection that died silently (suspend, a network change) would block
/// the next read until the kernel gives up, which takes about 15 minutes.
/// Keepalive probes and a user timeout make it fail within two minutes
/// instead, and the IDLE loop reconnects.
fn watch_for_dead_peer(tcp: &TcpStream) {
    let sock = socket2::SockRef::from(tcp);
    let probes = socket2::TcpKeepalive::new()
        .with_time(Duration::from_secs(60))
        .with_interval(Duration::from_secs(15))
        .with_retries(4);
    let _ = sock.set_tcp_keepalive(&probes);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let _ = sock.set_tcp_user_timeout(Some(IO_TIMEOUT));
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
    // Fetch whole messages instead of the first PREVIEW_BYTES of each.
    whole_only: bool,
    // Called after each fetched chunk with (messages fetched, messages to fetch),
    // so the UI can show mail while a long first sync is still running.
    progress: &mut dyn FnMut(usize, usize),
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
    // Synced before, even if the folder was empty then (last_uid 0): mail
    // arriving now is new and is announced. Only a first sync is not.
    let incremental = !state.remote_name.is_empty();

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

    let mut new_messages = Vec::new();
    let mut fetched = 0;
    // BODY.PEEK keeps the server from marking everything as read.
    let partial_query = format!("(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[]<0.{}>)", PREVIEW_BYTES);
    let whole_query = "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[])";
    for chunk in fresh.chunks(FETCH_CHUNK) {
        let set = chunk.iter().map(|u| u.to_string()).collect::<Vec<_>>().join(",");
        let fetches = match session.uid_fetch(&set, if whole_only { whole_query } else { partial_query.as_str() }) {
            Ok(f) => f,
            // Some servers answer partial fetches in a form that cannot be
            // parsed (GreenMail writes "BODY[]<0>{n}" without the space). The
            // rest of the reply is still unread, so this session is unusable:
            // the caller reconnects and fetches whole messages.
            Err(imap::error::Error::Parse(_)) if !whole_only => return Err(PARTIAL_FETCH_UNREADABLE.into()),
            Err(e) => return Err(format!("Fetch failed in {}: {}", remote, e)),
        };
        for f in fetches.iter() {
            let (Some(uid), Some(raw)) = (f.uid, f.body()) else { continue };
            let (seen, flagged) = flag_bits(f.flags());
            let internal_ts = f.internal_date().map(|d| d.timestamp()).unwrap_or(0);
            // Without a size from the server, assume what arrived is everything.
            let whole = whole_only || f.size.map_or(true, |size| raw.len() >= size as usize);
            let parsed = if whole {
                parse_message(raw, account, logical, uid, validity, internal_ts)
            } else {
                parse_preview(raw, account, logical, uid, validity, internal_ts)
            };
            let Some(parsed) = parsed else { continue };
            let mut msg = parsed.message;
            msg.is_unread = !seen;
            msg.is_starred = flagged;
            msg.is_important = msg.is_important
                || flagged
                || storage.is_known_correspondent(&account.id, &msg.sender_email).unwrap_or(false);
            if storage
                .upsert_synced(&msg, &parsed.attachments, whole.then_some(raw))
                .map_err(|e| e.to_string())?
            {
                new_messages.push(msg);
            }
        }
        fetched += chunk.len();
        progress(fetched, fresh.len());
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

/// Downloads one message's raw source (used when it was too large to keep).
pub fn fetch_raw(session: &mut Session, remote: &str, uid: u32) -> Result<Vec<u8>, String> {
    session.select(remote).map_err(|e| format!("Could not open {}: {}", remote, e))?;
    let fetches = session
        .uid_fetch(uid.to_string(), "(UID BODY.PEEK[])")
        .map_err(|e| format!("Download failed: {}", e))?;
    fetches
        .iter()
        .find(|f| f.uid == Some(uid))
        .and_then(|f| f.body())
        .map(<[u8]>::to_vec)
        .ok_or_else(|| "The message is no longer on the server.".to_string())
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

}

#[cfg(test)]
mod dead_peer_tests {
    use super::*;

    #[test]
    fn imap_sockets_notice_a_silent_peer() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let tcp = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        watch_for_dead_peer(&tcp);
        let sock = socket2::SockRef::from(&tcp);
        assert!(sock.keepalive().unwrap());
        assert_eq!(sock.tcp_keepalive_time().unwrap(), Duration::from_secs(60));
        assert_eq!(sock.tcp_keepalive_interval().unwrap(), Duration::from_secs(15));
        assert_eq!(sock.tcp_keepalive_retries().unwrap(), 4);
        #[cfg(target_os = "linux")]
        assert_eq!(sock.tcp_user_timeout().unwrap(), Some(IO_TIMEOUT));
    }
}

#[cfg(test)]
mod partial_fetch_tests {
    use imap_proto::types::{AttributeValue, Response};

    #[test]
    fn partial_fetch_replies_parse_as_body_and_size() {
        // What a server sends for UID FETCH ... RFC822.SIZE BODY.PEEK[]<0.32768>.
        let reply = b"* 3 FETCH (UID 42 RFC822.SIZE 90210 BODY[]<0> {11}\r\nFrom: a@b\r\n)\r\n";
        let (_, resp) = imap_proto::parse_response(reply).unwrap();
        let Response::Fetch(_, attrs) = resp else { panic!("not a FETCH reply") };
        assert!(attrs.iter().any(|a| matches!(a, AttributeValue::Rfc822Size(90210))));
        // imap::types::Fetch::body() accepts exactly this shape: no section, any offset.
        assert!(attrs.iter().any(|a| matches!(a,
            AttributeValue::BodySection { section: None, index: Some(0), data: Some(d) } if *d == b"From: a@b\r\n")));
    }
}
