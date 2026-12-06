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
}

/// `cid_files` maps normalized Content-IDs to local `file://` URLs.
pub fn sanitize(html: &str, allow_remote: bool, cid_files: HashMap<String, String>) -> Rendered {
    let blocked = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&blocked);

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
                        if allow_remote {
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
    Rendered { html, has_remote: blocked.load(Ordering::Relaxed) }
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
        assert!(allowed.html.contains("https://track.example/pixel.gif"));
        assert!(!allowed.has_remote);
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
