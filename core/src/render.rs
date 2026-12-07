//! Making email HTML safe to show in Qt's rich text view.
//!
//! Everything goes through an allowlist sanitizer (ammonia): no scripts,
//! styles sheets, forms, frames or event handlers. Links are limited to
//! http(s) and mailto. Remote images are dropped unless the user allows them,
//! because they are mostly tracking pixels; inline `cid:` images are served
//! from local files.

use crate::parse::normalize_cid;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub struct Rendered {
    pub html: String,
    /// True when remote content was blocked.
    pub has_remote: bool,
    /// Who was tracking opens: services such as "Mailchimp", or the host of
    /// an unknown tracking pixel. Always blocked, even with images allowed.
    pub trackers: Vec<String>,
}

/// Open-tracking services, by the host (or host and path) their pixels load from.
const TRACKERS: [(&str, &str); 30] = [
    ("list-manage.com/track", "Mailchimp"),
    ("mailchimp.com/track", "Mailchimp"),
    ("sendgrid.net/wf/open", "SendGrid"),
    ("sendgrid.net/trk", "SendGrid"),
    ("hubspotemail.net", "HubSpot"),
    ("hubspotlinks.com", "HubSpot"),
    ("track.hubspot.com", "HubSpot"),
    ("mandrillapp.com/track", "Mandrill"),
    ("awstrack.me", "Amazon SES"),
    ("mailtrack.io", "Mailtrack"),
    ("r.superhuman.com", "Superhuman"),
    ("t.yesware.com", "Yesware"),
    ("mailfoogae.appspot.com", "Streak"),
    ("rs6.net", "Constant Contact"),
    ("exct.net", "Salesforce"),
    ("exacttarget.com", "Salesforce"),
    ("klaviyomail.com", "Klaviyo"),
    ("trk.klaviyo.com", "Klaviyo"),
    ("track.customer.io", "Customer.io"),
    ("customeriomail.com", "Customer.io"),
    ("via.intercom.io", "Intercom"),
    ("pstmrk.it", "Postmark"),
    ("google-analytics.com", "Google Analytics"),
    ("api.mixpanel.com/track", "Mixpanel"),
    ("linkedin.com/emimp", "LinkedIn"),
    ("facebook.com/email_open_log_pic", "Facebook"),
    ("twitter.com/scribe", "X"),
    ("mailgun.org/o/", "Mailgun"),
    ("bnc.lt", "Branch"),
    ("sparkpostmail.com/q/", "SparkPost"),
];

/// Remote images that exist to report that the mail was opened: those from
/// tracking services, and invisible ones (1×1, 0×0, display:none). Maps each
/// image URL to who is tracking.
fn find_trackers(html: &str) -> HashMap<String, String> {
    let mut found = HashMap::new();
    let lower = html.to_ascii_lowercase();
    let mut at = 0;
    while let Some(start) = lower[at..].find("<img").map(|i| i + at) {
        let end = lower[start..].find('>').map(|i| i + start + 1).unwrap_or(lower.len());
        let tag = &html[start..end];
        let ltag = &lower[start..end];
        at = end;
        // The sanitizer sees attribute values decoded.
        let Some(src) = attr(tag, ltag, "src").map(|v| v.replace("&amp;", "&")) else { continue };
        let lsrc = src.to_ascii_lowercase();
        if !(lsrc.starts_with("http://") || lsrc.starts_with("https://")) {
            continue;
        }
        let host = lsrc.split("//").nth(1).unwrap_or("").split(['/', '?', '#']).next().unwrap_or("");
        let style = attr(tag, ltag, "style").unwrap_or_default().to_ascii_lowercase().replace(' ', "");
        let tiny = |name: &str| attr(tag, ltag, name).is_some_and(|v| v.trim().trim_end_matches("px").parse::<u32>().is_ok_and(|n| n <= 2));
        let invisible = (tiny("width") && tiny("height"))
            || style.contains("display:none")
            || style.contains("visibility:hidden")
            || (style.contains("width:1px") && style.contains("height:1px"))
            || (style.contains("width:0") && style.contains("height:0"));
        let after_scheme = lsrc.split("//").nth(1).unwrap_or("");
        if let Some((_, name)) = TRACKERS.iter().find(|(pat, _)| {
            let pat_host = pat.split('/').next().unwrap_or(pat);
            (host == pat_host || host.ends_with(&format!(".{}", pat_host)))
                && after_scheme[host.len()..].starts_with(pat.strip_prefix(pat_host).unwrap_or(""))
        }) {
            found.insert(src, name.to_string());
        } else if invisible {
            found.insert(src, host.trim_start_matches("www.").to_string());
        }
    }
    found
}

/// The value of an attribute in one tag (`ltag` is `tag` in lower case).
fn attr(tag: &str, ltag: &str, name: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = ltag[from..].find(name).map(|i| i + from) {
        from = i + name.len();
        let before_ok = ltag[..i].ends_with(|c: char| c.is_ascii_whitespace());
        let rest = ltag[from..].trim_start();
        if !before_ok || !rest.starts_with('=') {
            continue;
        }
        let vstart = tag.len() - rest.len() + 1;
        let v = tag[vstart..].trim_start();
        return Some(match v.chars().next() {
            Some(q @ ('"' | '\'')) => v[1..].split(q).next().unwrap_or("").to_string(),
            _ => v.split(|c: char| c.is_ascii_whitespace() || c == '>').next().unwrap_or("").to_string(),
        });
    }
    None
}

/// `cid_files` maps normalized Content-IDs to local `file://` URLs.
pub fn sanitize(html: &str, allow_remote: bool, cid_files: HashMap<String, String>) -> Rendered {
    let blocked = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&blocked);
    let trackers = find_trackers(html);
    let tracker_urls: HashSet<String> = trackers.keys().map(|u| u.trim().to_ascii_lowercase()).collect();

    let mut b = ammonia::Builder::default();
    b.add_tags(["font", "center"])
        .add_generic_attributes([
            "style", "align", "valign", "bgcolor", "width", "height", "dir", "border", "cellpadding", "cellspacing",
        ])
        .add_tag_attributes("font", ["color", "face", "size"])
        .url_schemes(HashSet::from(["http", "https", "mailto", "cid", "data"]))
        .url_relative(ammonia::UrlRelative::Deny)
        .link_rel(Some("noopener noreferrer"))
        .strip_comments(true)
        .attribute_filter(move |element, attribute, value| {
            let lower = value.trim().to_ascii_lowercase();
            match (element, attribute) {
                ("img", "src") => {
                    if let Some(cid) = lower.strip_prefix("cid:") {
                        cid_files.get(&normalize_cid(cid)).cloned().map(Cow::Owned)
                    } else if lower.starts_with("data:image/") {
                        Some(Cow::Borrowed(value))
                    } else if lower.starts_with("http://") || lower.starts_with("https://") {
                        if tracker_urls.contains(&lower) {
                            None
                        } else if allow_remote {
                            Some(Cow::Borrowed(value))
                        } else {
                            flag.store(true, Ordering::Relaxed);
                            None
                        }
                    } else {
                        None
                    }
                }
                (_, "href") => (lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:"))
                    .then_some(Cow::Borrowed(value)),
                // CSS can load images too (background: url(...)); never allow it.
                (_, "style") => {
                    if lower.contains("url(") || lower.contains("expression(") || lower.contains("@import") {
                        if lower.contains("http") {
                            flag.store(true, Ordering::Relaxed);
                        }
                        None
                    } else {
                        Some(Cow::Borrowed(value))
                    }
                }
                _ => Some(Cow::Borrowed(value)),
            }
        });

    let html = drop_sourceless_images(&b.clean(html).to_string());
    let mut names: Vec<String> = trackers.into_values().collect();
    names.sort();
    names.dedup();
    Rendered { html, has_remote: blocked.load(Ordering::Relaxed), trackers: names }
}

/// Removes `<img>` tags whose source was blocked: Qt would draw a large
/// broken-image placeholder in their place.
fn drop_sourceless_images(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<img") {
        out.push_str(&rest[..start]);
        let tag = &rest[start..];
        // Find the closing '>' outside quoted attribute values.
        let mut quote = None;
        let mut end = tag.len();
        for (i, c) in tag.char_indices().skip(4) {
            match (quote, c) {
                (None, '"') | (None, '\'') => quote = Some(c),
                (Some(q), c) if c == q => quote = None,
                (None, '>') => {
                    end = i + 1;
                    break;
                }
                _ => {}
            }
        }
        let element = &tag[..end];
        if element.contains(" src=") {
            out.push_str(element);
        }
        rest = &tag[end..];
    }
    out.push_str(rest);
    out
}

/// Makes a name safe to use as a file name in a directory we control.
pub fn safe_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c == '/' || c == '\\' || c.is_control() { '_' } else { c })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.').trim();
    let mut out: String = trimmed.chars().take(120).collect();
    if out.is_empty() {
        out = "attachment".into();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cids() -> HashMap<String, String> {
        HashMap::from([("logo@shop".to_string(), "file:///cache/logo.png".to_string())])
    }

    #[test]
    fn strips_active_content_and_blocks_trackers() {
        let html = crate::parse::parse_message(
            crate::parse::tests::RICH.as_bytes(),
            &crate::parse::tests::account(),
            "inbox",
            1,
            1,
            0,
        )
        .unwrap()
        .message
        .body_html;
        let r = sanitize(&html, false, cids());
        assert!(!r.html.contains("<script") && !r.html.contains("alert"));
        assert!(!r.html.contains("onclick"));
        assert!(!r.html.contains("color:red"), "style sheets are dropped");
        assert!(!r.html.contains("javascript:"));
        assert!(!r.html.contains("track.example"));
        assert_eq!(r.html.matches("<img").count(), 1, "blocked images are removed, not left empty");
        assert!(r.html.contains(r#"src="file:///cache/logo.png""#));
        assert!(r.html.contains(r#"href="https://shop.example/o/1""#));
        assert!(r.has_remote);

        let allowed = sanitize(&html, true, cids());
        assert!(allowed.html.contains("https://track.example/pixel.gif"), "an ordinary image loads when allowed");
        assert!(!allowed.has_remote);
        assert!(allowed.trackers.is_empty());
    }

    #[test]
    fn tracking_pixels_stay_blocked_with_images_allowed() {
        let html = r#"<p>Hi</p>
            <img src="https://news.list-manage.com/track/open.php?u=1&amp;id=2" width="1" height="1">
            <img src="https://u1.ct.sendgrid.net/wf/open?upn=abc" alt="">
            <img src='https://shop.example/o.gif' style="display: none">
            <img SRC="https://pix.example/1x1.png" WIDTH="1px" HEIGHT="1">
            <img src="https://cdn.shop.example/banner.png" width="600" height="200">
            <img src="https://list-manage.com.evil.example/track/x.png">"#;
        let r = sanitize(html, true, HashMap::new());
        assert_eq!(r.trackers, vec!["Mailchimp", "SendGrid", "pix.example", "shop.example"]);
        assert!(!r.html.contains("list-manage.com/track"));
        assert!(!r.html.contains("sendgrid"));
        assert!(!r.html.contains("o.gif") && !r.html.contains("1x1.png"));
        assert!(r.html.contains("banner.png"), "real pictures still load");
        assert!(r.html.contains("evil.example"), "only the tracker's own domain counts");

        let blocked = sanitize(html, false, HashMap::new());
        assert_eq!(blocked.trackers.len(), 4);
        assert!(blocked.has_remote, "the banner is waiting for Load images");
        assert!(sanitize("<p>Plain</p>", false, HashMap::new()).trackers.is_empty());
    }

    #[test]
    fn css_urls_and_local_files_are_blocked() {
        let r = sanitize(
            r#"<div style="background:url(http://t.example/x.gif)">a</div><img src="file:///etc/passwd"><a href="file:///etc">x</a>"#,
            true,
            HashMap::new(),
        );
        assert!(!r.html.contains("t.example"));
        assert!(!r.html.contains("/etc"));
        assert!(r.has_remote);
        let keep = sanitize(r##"<table><tr><td style="color:#333;padding:4px" bgcolor="#fff">x</td></tr></table>"##, false, HashMap::new());
        assert!(keep.html.contains("padding:4px"));
    }

    #[test]
    fn removes_only_images_without_source() {
        let r = sanitize(
            r#"<p>a<img alt="x > y" src="https://t.example/p.gif" width="560">b<img src="data:image/png;base64,AA" alt="ok">c</p>"#,
            false,
            HashMap::new(),
        );
        assert_eq!(r.html, r#"<p>ab<img src="data:image/png;base64,AA" alt="ok">c</p>"#);
    }

    #[test]
    fn filenames_cannot_escape() {
        assert_eq!(safe_filename("../../.bashrc"), "_.._.bashrc");
        assert_eq!(safe_filename("..."), "attachment");
        assert_eq!(safe_filename("report 2026.pdf"), "report 2026.pdf");
        assert!(!safe_filename("a/b\\c\n").contains(['/', '\\', '\n']));
    }
}
