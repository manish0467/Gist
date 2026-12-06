//! Outgoing mail over SMTP (lettre).

use crate::models::Account;
use crate::oauth::Credential;
use lettre::message::header::ContentType;
use lettre::message::{Attachment as MimeAttachment, Mailbox, Mailboxes, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::{Message as MimeMessage, SmtpTransport, Transport};
use rand::Rng;
use serde::Deserialize;
use std::time::Duration;

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Outgoing {
    pub account_id: String,
    pub to: String,
    #[serde(default)]
    pub cc: String,
    #[serde(default)]
    pub bcc: String,
    pub subject: String,
    pub body: String,
    #[serde(default)]
    pub in_reply_to: String,
    #[serde(default)]
    pub references: String,
    /// Local files to attach.
    #[serde(default)]
    pub attachments: Vec<String>,
    /// Attachments of existing messages to include (forwarding).
    #[serde(default)]
    pub forward: Vec<ForwardRef>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ForwardRef {
    pub message_id: String,
    pub index: u32,
}

/// An attachment ready to be put into a message.
pub struct OutAttachment {
    pub filename: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// Most providers reject messages above 25–35 MB once encoded.
pub const MAX_ATTACHMENT_BYTES: u64 = 25 * 1024 * 1024;

fn parse_list(field: &str, label: &str) -> Result<Option<Mailboxes>, String> {
    let trimmed = field.trim().trim_end_matches(',').trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    // Accept ";" as a separator too, as people paste lists from other clients.
    trimmed
        .replace(';', ",")
        .parse::<Mailboxes>()
        .map(Some)
        .map_err(|e| format!("Invalid {} address list: {}", label, e))
}

pub fn new_message_id(email: &str) -> String {
    let domain = email.rsplit('@').next().filter(|d| !d.is_empty()).unwrap_or("localhost");
    let token: u128 = rand::thread_rng().gen();
    format!("<{:032x}.gist@{}>", token, domain)
}

/// Builds the RFC 5322 message. Returns it with its Message-ID.
pub fn build(account: &Account, out: &Outgoing, files: &[OutAttachment]) -> Result<(MimeMessage, String), String> {
    let from: Mailbox = if account.name.trim().is_empty() || account.name == account.email {
        account.email.parse()
    } else {
        format!("{} <{}>", account.name, account.email).parse()
    }
    .map_err(|e| format!("Invalid sender address {}: {}", account.email, e))?;

    let to = parse_list(&out.to, "To")?;
    let cc = parse_list(&out.cc, "Cc")?;
    let bcc = parse_list(&out.bcc, "Bcc")?;
    if to.is_none() && cc.is_none() && bcc.is_none() {
        return Err("Add at least one recipient.".into());
    }

    let message_id = new_message_id(&account.email);
    let mut builder = MimeMessage::builder()
        .from(from)
        .subject(out.subject.clone())
        .message_id(Some(message_id.clone()))
        .user_agent(format!("Gist/{}", env!("CARGO_PKG_VERSION")));
    for mb in to.into_iter().flatten() {
        builder = builder.to(mb);
    }
    for mb in cc.into_iter().flatten() {
        builder = builder.cc(mb);
    }
    for mb in bcc.into_iter().flatten() {
        builder = builder.bcc(mb);
    }
    if !out.in_reply_to.trim().is_empty() {
        builder = builder.in_reply_to(out.in_reply_to.trim().to_string());
    }
    if !out.references.trim().is_empty() {
        builder = builder.references(out.references.trim().to_string());
    }

    let msg = if files.is_empty() {
        builder.header(ContentType::TEXT_PLAIN).body(out.body.clone())
    } else {
        let mut mixed = MultiPart::mixed().singlepart(SinglePart::plain(out.body.clone()));
        for f in files {
            let ct = ContentType::parse(&f.mime).unwrap_or(ContentType::parse("application/octet-stream").unwrap());
            mixed = mixed.singlepart(MimeAttachment::new(f.filename.clone()).body(f.bytes.clone(), ct));
        }
        builder.multipart(mixed)
    }
    .map_err(|e| format!("Could not build message: {}", e))?;
    Ok((msg, message_id))
}

pub fn send(account: &Account, cred: &Credential, msg: &MimeMessage) -> Result<(), String> {
    if account.smtp_host.trim().is_empty() {
        return Err("No SMTP server configured for this account.".into());
    }
    let host = account.smtp_host.trim();
    // Port 465 is TLS from the start; others (587, 25) upgrade with STARTTLS.
    // GIST_SMTP_IMPLICIT_TLS is for bin/test-live: its test server offers TLS
    // only on port 3465, and containers cannot use 465 without root.
    let implicit_tls = account.smtp_port == 465 || std::env::var_os("GIST_SMTP_IMPLICIT_TLS").is_some();
    let builder = if implicit_tls {
        SmtpTransport::relay(host)
    } else {
        SmtpTransport::starttls_relay(host)
    }
    .map_err(|e| format!("SMTP setup error: {}", e))?;

    let (secret, mechanisms) = match cred {
        Credential::Password(p) => (p.clone(), vec![Mechanism::Plain, Mechanism::Login]),
        Credential::Bearer(t) => (t.clone(), vec![Mechanism::Xoauth2]),
    };

    let transport = builder
        .port(account.smtp_port)
        .credentials(Credentials::new(account.username.clone(), secret))
        .authentication(mechanisms)
        .timeout(Some(Duration::from_secs(60)))
        .build();

    transport
        .send(msg)
        .map(|_| ())
        .map_err(|e| format!("SMTP send failed: {}", e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::AuthKind;

    fn account() -> Account {
        Account {
            id: "a".into(),
            name: "Ada Lovelace".into(),
            email: "ada@example.com".into(),
            imap_host: "imap.example.com".into(),
            imap_port: 993,
            smtp_host: "smtp.example.com".into(),
            smtp_port: 587,
            username: "ada@example.com".into(),
            auth: AuthKind::Password,
            color: String::new(),
        }
    }

    #[test]
    fn builds_reply_with_threading_headers() {
        let out = Outgoing {
            to: "Bob <bob@example.com>; carol@example.com".into(),
            subject: "Re: Plans — ünïcode".into(),
            body: "Sounds good.\n".into(),
            in_reply_to: "<orig@example.com>".into(),
            references: "<root@example.com> <orig@example.com>".into(),
            ..Default::default()
        };
        let (msg, mid) = build(&account(), &out, &[]).unwrap();
        let raw = String::from_utf8(msg.formatted()).unwrap();
        assert!(raw.contains("In-Reply-To: <orig@example.com>"));
        assert!(raw.contains("References: <root@example.com> <orig@example.com>"));
        assert!(raw.contains(&format!("Message-ID: {}", mid)));
        assert!(raw.contains("carol@example.com"));
        assert!(raw.contains("From: \"Ada Lovelace\" <ada@example.com>") || raw.contains("From: Ada Lovelace <ada@example.com>"));
        assert!(mid.ends_with("@example.com>"));
    }

    #[test]
    fn rejects_missing_or_bad_recipients() {
        let mut out = Outgoing { subject: "x".into(), body: "y".into(), ..Default::default() };
        assert!(build(&account(), &out, &[]).is_err());
        out.to = "not an address".into();
        assert!(build(&account(), &out, &[]).is_err());
    }

    #[test]
    fn attachments_round_trip_through_parser() {
        let out = Outgoing { to: "bob@example.com".into(), subject: "Files".into(), body: "See attached.".into(), ..Default::default() };
        let files = [
            OutAttachment { filename: "notes.txt".into(), mime: "text/plain".into(), bytes: b"hello".to_vec() },
            OutAttachment { filename: "Résumé 2026.pdf".into(), mime: "application/pdf".into(), bytes: vec![0, 1, 2, 255] },
        ];
        let (msg, _) = build(&account(), &out, &files).unwrap();
        let raw = msg.formatted();
        let parsed = crate::parse::parse_message(&raw, &account(), "sent", 0, 0, 0).unwrap();
        assert_eq!(parsed.message.body.trim(), "See attached.");
        let names: Vec<_> = parsed.attachments.iter().map(|a| a.filename.as_str()).collect();
        assert_eq!(names, ["notes.txt", "Résumé 2026.pdf"]);
        assert_eq!(crate::parse::attachment_bytes(&raw, 1).unwrap(), vec![0, 1, 2, 255]);
    }
}
