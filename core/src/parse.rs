//! Turning raw RFC 5322 messages into what Gist stores and shows.

use crate::models::{Account, Attachment, Message};
use mail_parser::{Address, MessageParser, MimeHeaders};

pub struct Parsed {
    pub message: Message,
    pub attachments: Vec<Attachment>,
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

/// Normalizes a Content-ID / `cid:` reference for matching.
pub fn normalize_cid(cid: &str) -> String {
    cid.trim().trim_start_matches('<').trim_end_matches('>').to_lowercase()
}

fn extension_for(mime: &str) -> &'static str {
    match mime {
        "image/png" => ".png",
        "image/jpeg" => ".jpg",
        "image/gif" => ".gif",
        "image/webp" => ".webp",
        "application/pdf" => ".pdf",
        "message/rfc822" => ".eml",
        "text/calendar" => ".ics",
        "text/plain" => ".txt",
        _ => "",
    }
}

/// Lists a parsed message's attachments.
pub fn attachments_of(parsed: &mail_parser::Message) -> Vec<Attachment> {
    let html = parsed.body_html(0).map(|h| h.to_lowercase()).unwrap_or_default();
    parsed
        .attachments()
        .enumerate()
        .map(|(i, part)| {
            let mime = part
                .content_type()
                .map(|ct| match ct.subtype() {
                    Some(sub) => format!("{}/{}", ct.ctype(), sub),
                    None => ct.ctype().to_string(),
                })
                .unwrap_or_else(|| "application/octet-stream".into())
                .to_lowercase();
            let content_id = part.content_id().map(normalize_cid).unwrap_or_default();
            let explicit_attachment = part.content_disposition().is_some_and(|d| d.is_attachment());
            // Inline = an image the HTML actually shows via cid:.
            let inline = !explicit_attachment
                && !content_id.is_empty()
                && mime.starts_with("image/")
                && html.contains(&format!("cid:{}", content_id));
            let filename = part
                .attachment_name()
                .map(str::to_string)
                .or_else(|| part.message().and_then(|m| m.subject()).map(|s| format!("{}.eml", s)))
                .unwrap_or_else(|| format!("attachment-{}{}", i + 1, extension_for(&mime)));
            Attachment {
                idx: i as u32,
                filename,
                mime,
                size: part.contents().len() as u64,
                content_id,
                inline,
            }
        })
        .collect()
}

/// Bytes of attachment `idx` in a raw message.
pub fn attachment_bytes(raw: &[u8], idx: u32) -> Option<Vec<u8>> {
    let parsed = MessageParser::default().parse(raw)?;
    let part = parsed.attachment(idx as usize)?;
    // Attached emails are returned with their own headers, ready to open as .eml.
    Some(match part.message() {
        Some(m) => m.raw_message().to_vec(),
        None => part.contents().to_vec(),
    })
}

/// The readable content of a raw message: what a partial message is missing.
pub struct Content {
    pub body: String,
    pub body_html: String,
    pub attachments: Vec<Attachment>,
}

fn content_of(parsed: &mail_parser::Message) -> Content {
    // For HTML-only mail mail-parser derives this text from the HTML.
    let body = parsed.body_text(0).map(|b| b.replace("\r\n", "\n")).unwrap_or_default();
    let body_html = if parsed.html_part(0).is_some_and(|p| p.is_text_html()) {
        parsed.body_html(0).map(|h| h.into_owned()).unwrap_or_default()
    } else {
        String::new()
    };
    Content { body, body_html, attachments: attachments_of(parsed) }
}

pub fn parse_content(raw: &[u8]) -> Option<Content> {
    MessageParser::default().parse(raw).map(|p| content_of(&p))
}

/// Parses the first bytes of a message that was too large to fetch whole.
/// Headers are complete; the text is kept as a preview. HTML and the
/// attachment list are left out because they are cut off.
pub fn parse_preview(
    prefix: &[u8],
    account: &Account,
    logical: &str,
    uid: u32,
    validity: u32,
    internal_ts: i64,
) -> Option<Parsed> {
    let mut p = parse_message(prefix, account, logical, uid, validity, internal_ts)?;
    let parsed = MessageParser::default().parse(prefix)?;
    let mixed = parsed
        .content_type()
        .is_some_and(|ct| ct.ctype().eq_ignore_ascii_case("multipart") && ct.subtype().is_some_and(|s| s.eq_ignore_ascii_case("mixed")));
    p.message.partial = true;
    p.message.body_html = String::new();
    p.message.has_attachments = mixed || p.message.has_attachments;
    p.attachments.clear();
    Some(p)
}

pub fn parse_message(
    raw: &[u8],
    account: &Account,
    logical: &str,
    uid: u32,
    validity: u32,
    internal_ts: i64,
) -> Option<Parsed> {
    let parsed = MessageParser::default().parse(raw)?;
    let from = parsed.from().and_then(|f| f.first());
    let sender_email = from.and_then(|a| a.address()).unwrap_or("").to_string();
    let sender_name = from
        .and_then(|a| a.name())
        .filter(|n| !n.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| sender_email.split('@').next().unwrap_or("Unknown").to_string());
    let subject = parsed.subject().unwrap_or("(No subject)").to_string();
    let Content { body, body_html, attachments } = content_of(&parsed);
    let date_ts = parsed.date().map(|d| d.to_timestamp()).filter(|t| *t > 0).unwrap_or(internal_ts);
    let date = chrono::DateTime::from_timestamp(date_ts, 0).map(|d| d.to_rfc3339()).unwrap_or_default();

    let priority = parsed.header_raw("X-Priority").unwrap_or("").trim().to_string();
    let importance = parsed.header_raw("Importance").unwrap_or("").trim().to_lowercase();
    let is_important = priority.starts_with('1')
        || priority.starts_with('2')
        || importance == "high"
        || is_security_notice(&subject);
    let list_unsubscribe = parsed.header_raw("List-Unsubscribe").unwrap_or("").trim().to_string();
    let bulk = is_bulk(
        &list_unsubscribe,
        parsed.header_raw("List-Id").unwrap_or(""),
        parsed.header_raw("Precedence").unwrap_or(""),
        parsed.header_raw("Auto-Submitted").unwrap_or(""),
        &sender_email,
    );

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

    Some(Parsed {
        message: Message {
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
            body_html,
            has_attachments: attachments.iter().any(|a| !a.inline),
            date,
            date_ts,
            folder: logical.to_string(),
            is_unread: true,
            is_starred: false,
            is_important,
            summary: String::new(),
            partial: false,
            thread_id: String::new(),
            bulk,
            list_unsubscribe,
        },
        attachments,
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::models::AuthKind;

    pub fn account() -> Account {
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

    /// multipart/mixed( multipart/related( alternative(text, html), inline png ), pdf attachment )
    pub const RICH: &str = "From: Shop <news@shop.example>\r\n\
To: me@example.com\r\n\
Subject: Your receipt\r\n\
Date: Tue, 1 Dec 2026 10:00:00 +0000\r\n\
Message-ID: <rich@shop.example>\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"MIX\"\r\n\
\r\n\
--MIX\r\n\
Content-Type: multipart/related; boundary=\"REL\"\r\n\
\r\n\
--REL\r\n\
Content-Type: multipart/alternative; boundary=\"ALT\"\r\n\
\r\n\
--ALT\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Thanks for your order.\r\n\
--ALT\r\n\
Content-Type: text/html; charset=utf-8\r\n\
\r\n\
<html><head><style>body{color:red}</style><script>alert(1)</script></head>\
<body><p onclick=\"x()\">Thanks for <b>your order</b>.</p><img src=\"cid:logo@shop\" alt=\"logo\">\
<img src=\"https://track.example/pixel.gif\"><a href=\"https://shop.example/o/1\">View order</a>\
<a href=\"javascript:alert(1)\">bad</a></body></html>\r\n\
--ALT--\r\n\
--REL\r\n\
Content-Type: image/png\r\n\
Content-ID: <logo@shop>\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
iVBORw0KGgo=\r\n\
--REL--\r\n\
--MIX\r\n\
Content-Type: application/pdf; name=\"receipt.pdf\"\r\n\
Content-Disposition: attachment; filename=\"receipt.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
JVBERi0xLjQK\r\n\
--MIX--\r\n";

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
        let p = parse_message(raw.as_bytes(), &account(), "inbox", 9, 77, 0).unwrap();
        let m = p.message;
        assert_eq!(m.sender_name, "Jürgen");
        assert_eq!(m.message_id, "<abc@example.de>");
        assert_eq!(m.in_reply_to, "<parent@example.com>");
        assert_eq!(m.references, "<root@example.com> <parent@example.com>");
        assert!(m.to_addrs.contains("Me <me@example.com>"));
        assert!(m.is_important);
        assert_eq!(m.id, "a:inbox:77:9");
        assert!(!m.snippet.contains("quoted"));
        assert!(m.snippet.chars().count() <= 140);
        assert!(m.body_html.is_empty(), "plain mail has no HTML");
        assert!(p.attachments.is_empty() && !m.has_attachments);
    }

    #[test]
    fn preview_of_a_cut_off_message_keeps_headers_and_text() {
        let full = RICH.as_bytes();
        let cut = &full[..full.windows(22).position(|w| w == b"Thanks for your order.").unwrap() + 40];
        let p = parse_preview(cut, &account(), "inbox", 7, 1, 0).unwrap();
        let m = &p.message;
        assert!(m.partial);
        assert_eq!(m.subject, "Your receipt");
        assert_eq!(m.sender_email, "news@shop.example");
        assert!(m.snippet.contains("Thanks for your order"), "{}", m.snippet);
        assert!(m.body_html.is_empty(), "cut-off HTML is not kept");
        assert!(p.attachments.is_empty(), "the attachment list is unknown until the rest arrives");
        assert!(m.has_attachments, "multipart/mixed is a good sign of attachments");

        // The full source fills in what the preview left out.
        let c = parse_content(full).unwrap();
        assert!(c.body_html.contains("your order"));
        assert!(c.attachments.iter().any(|a| a.filename == "receipt.pdf"));
    }

    #[test]
    fn finds_html_inline_images_and_attachments() {
        let p = parse_message(RICH.as_bytes(), &account(), "inbox", 1, 1, 0).unwrap();
        assert!(p.message.body_html.contains("your order"));
        assert_eq!(p.message.body.trim(), "Thanks for your order.");
        assert!(p.message.has_attachments);
        assert_eq!(p.attachments.len(), 2);
        let logo = &p.attachments[0];
        assert!(logo.inline && logo.content_id == "logo@shop" && logo.mime == "image/png");
        let pdf = &p.attachments[1];
        assert_eq!((pdf.filename.as_str(), pdf.mime.as_str(), pdf.inline), ("receipt.pdf", "application/pdf", false));
        assert_eq!(attachment_bytes(RICH.as_bytes(), 1).unwrap(), b"%PDF-1.4\n");
        assert!(attachment_bytes(RICH.as_bytes(), 7).is_none());
    }
}

/// Mail sent by a list, a newsletter or a machine rather than written by a
/// person, judged from its headers and sender address.
pub fn is_bulk(list_unsubscribe: &str, list_id: &str, precedence: &str, auto_submitted: &str, sender: &str) -> bool {
    let precedence = precedence.trim().to_ascii_lowercase();
    let auto = auto_submitted.trim().to_ascii_lowercase();
    !list_unsubscribe.trim().is_empty()
        || !list_id.trim().is_empty()
        || matches!(precedence.as_str(), "bulk" | "list" | "junk")
        || (!auto.is_empty() && auto != "no")
        || is_automated_sender(sender)
}

/// is_bulk and the List-Unsubscribe header from a stored raw message, for
/// mail synced before they were recorded. Reads the headers only.
pub fn bulk_from_raw(raw: &[u8], sender: &str) -> Option<(bool, String)> {
    let parsed = MessageParser::default().parse_headers(raw)?;
    let unsubscribe = parsed.header_raw("List-Unsubscribe").unwrap_or("").trim().to_string();
    let bulk = is_bulk(
        &unsubscribe,
        parsed.header_raw("List-Id").unwrap_or(""),
        parsed.header_raw("Precedence").unwrap_or(""),
        parsed.header_raw("Auto-Submitted").unwrap_or(""),
        sender,
    );
    Some((bulk, unsubscribe))
}

/// noreply@, notifications@, newsletter@ and the like.
pub fn is_automated_sender(email: &str) -> bool {
    let local = email.split('@').next().unwrap_or("").to_ascii_lowercase();
    let squashed: String = local.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    const MACHINES: [&str; 12] = [
        "noreply", "donotreply", "notification", "notifications", "newsletter", "newsletters", "mailerdaemon",
        "bounce", "bounces", "marketing", "digest", "updates",
    ];
    MACHINES.iter().any(|m| squashed == *m || squashed.starts_with("noreply") || squashed.starts_with("donotreply"))
}

/// Sign-in alerts, codes and password resets: from machines, but they matter.
pub fn is_security_notice(subject: &str) -> bool {
    let s = subject.to_lowercase();
    const SIGNS: [&str; 16] = [
        "security alert", "security code", "sign-in", "sign in", "signin", "login code", "log-in code",
        "verification code", "verify your", "password reset", "reset your password", "one-time",
        "two-factor", "2-step", "new login", "suspicious",
    ];
    SIGNS.iter().any(|w| s.contains(w))
}

#[cfg(test)]
mod origin_tests {
    use super::*;

    #[test]
    fn people_lists_and_machines_are_told_apart() {
        assert!(!is_bulk("", "", "", "", "mira@northwind.example"));
        assert!(is_bulk("<https://x.example/u>", "", "", "", "news@x.example"));
        assert!(is_bulk("", "<dev.lists.example>", "", "", "someone@x.example"));
        assert!(is_bulk("", "", "Bulk", "", "someone@x.example"));
        assert!(is_bulk("", "", "", "auto-generated", "ci@x.example"));
        assert!(!is_bulk("", "", "", "no", "ci@x.example"));
        assert!(is_bulk("", "", "", "", "no-reply@accounts.example"));
        assert!(is_bulk("", "", "", "", "noreply.billing@x.example"));
        assert!(!is_bulk("", "", "", "", "info@smallbakery.example"), "a real person might read info@");
        assert!(is_security_notice("Security alert for your account"));
        assert!(is_security_notice("Your verification code is 381920"));
        assert!(!is_security_notice("Fieldnotes 48: tiling, tea and terminals"));
    }
}
