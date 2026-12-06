//! End-to-end check against a real IMAP/SMTP server: sending, saving to Sent,
//! and new mail arriving through IDLE without a manual sync.
//!
//! Ignored by default: it needs a server. With GreenMail (see bin/test-live):
//!
//!   GIST_LIVE_HOST=localhost GIST_LIVE_IMAP_PORT=3993 GIST_LIVE_SMTP_PORT=3465 GIST_SMTP_IMPLICIT_TLS=1 \
//!   GIST_LIVE_USER=alice GIST_LIVE_EMAIL=alice@localhost GIST_LIVE_PASSWORD=secret \
//!   GIST_SECRET_BACKEND=memory SSL_CERT_FILE=cert.pem \
//!   cargo test --test live_server -- --ignored --nocapture

use gist_core::engine::Engine;
use serde_json::{json, Value};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn env(key: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| panic!("{} is not set", key))
}

/// Waits for an event matching `pred`, returning it. Other events are
/// printed so a failure shows what happened instead.
fn wait_for(rx: &Receiver<Value>, what: &str, timeout: Duration, pred: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + timeout;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(ev) if pred(&ev) => return ev,
            Ok(ev) => {
                if std::env::var_os("GIST_LIVE_VERBOSE").is_some()
                    || matches!(ev["event"].as_str(), Some("sync_error" | "send_error" | "status"))
                {
                    eprintln!("  event: {}", ev);
                }
            }
            Err(_) => panic!("timed out after {:?} waiting for {}", timeout, what),
        }
    }
}

fn is(ev: &Value, name: &str) -> bool {
    ev["event"] == name
}

#[test]
#[ignore]
fn sends_saves_to_sent_and_receives_through_idle() {
    let dir = tempfile::tempdir().unwrap();
    let engine: Arc<Engine> = Engine::open(dir.path().join("gist.db").to_str().unwrap()).unwrap();
    let (tx, rx) = channel::<Value>();
    let tx = std::sync::Mutex::new(tx);
    engine.set_emitter(Some(Arc::new(move |v: Value| {
        let _ = tx.lock().unwrap().send(v);
    })));

    let email = env("GIST_LIVE_EMAIL");

    // Real providers have a Sent folder; a fresh test server does not.
    let server = gist_core::models::Account {
        id: "setup".into(), name: String::new(), email: email.clone(), username: env("GIST_LIVE_USER"),
        imap_host: env("GIST_LIVE_HOST"), imap_port: env("GIST_LIVE_IMAP_PORT").parse().unwrap(),
        smtp_host: String::new(), smtp_port: 0, auth: Default::default(), color: String::new(),
    };
    let mut session = gist_core::imap::connect(&server, &gist_core::oauth::Credential::Password(env("GIST_LIVE_PASSWORD")))
        .expect("test server reachable over TLS");
    let _ = session.create("Sent");
    let _ = session.logout();

    let account = engine
        .call(
            "save_account",
            &json!({
                "email": email, "name": "Alice", "username": env("GIST_LIVE_USER"),
                "password": env("GIST_LIVE_PASSWORD"),
                "imap_host": env("GIST_LIVE_HOST"), "imap_port": env("GIST_LIVE_IMAP_PORT").parse::<u16>().unwrap(),
                "smtp_host": env("GIST_LIVE_HOST"), "smtp_port": env("GIST_LIVE_SMTP_PORT").parse::<u16>().unwrap(),
            }),
        )
        .expect("account saves");
    let account_id = account["id"].as_str().unwrap().to_string();

    // Saving starts the first sync and the IDLE watch, in either order.
    let (mut synced, mut idling) = (false, false);
    while !(synced && idling) {
        let ev = wait_for(&rx, "first sync and IDLE", Duration::from_secs(60), |e| {
            is(e, "sync_finished") || is(e, "idle_connected")
        });
        synced |= is(&ev, "sync_finished");
        idling |= is(&ev, "idle_connected");
    }
    eprintln!("synced and idling");

    // 1. Send a message to ourselves.
    let subject = format!("Gist live test {}", std::process::id());
    engine
        .call(
            "send",
            &json!({"account_id": account_id, "request_id": "s1", "to": email, "subject": subject,
                    "body": "Sent by Gist's live server test."}),
        )
        .expect("send is accepted");
    wait_for(&rx, "send_finished", Duration::from_secs(60), |e| is(e, "send_finished") || is(e, "send_error"))
        .get("error")
        .map(|e| panic!("send failed: {}", e));
    eprintln!("sent");

    // 2. It arrives in the Inbox through IDLE: no sync was asked for.
    let started = Instant::now();
    let ev = wait_for(&rx, "new_mail from IDLE", Duration::from_secs(60), |e| is(e, "new_mail"));
    assert_eq!(ev["messages"][0]["subject"], subject.as_str());
    eprintln!("received through IDLE after {:?}", started.elapsed());

    // 3. The sent copy was saved to the server's Sent folder and synced back
    //    as one message, and both copies form one conversation.
    engine.call("sync", &json!({"account_id": account_id})).unwrap();
    wait_for(&rx, "sync after send", Duration::from_secs(60), |e| is(e, "sync_finished"));
    let sent = engine.call("list_threads", &json!({"folder": "sent"})).unwrap();
    let sent = sent.as_array().unwrap();
    assert_eq!(sent.len(), 1, "one sent message: {:?}", sent);
    assert!(sent[0]["remote_uid"].as_u64().unwrap() > 0, "the local copy took the server's UID");
    let inbox = engine.call("list_threads", &json!({"folder": "inbox"})).unwrap();
    let row = inbox.as_array().unwrap().iter().find(|r| r["subject"] == subject.as_str()).expect("in the inbox");
    assert_eq!(row["count"], 1, "the sent and received copy are the same message (same Message-ID)");

    // 4. A reply joins the conversation and arrives through IDLE too.
    let original = engine.call("get_thread", &json!({"thread_id": row["thread_id"]})).unwrap()[0].clone();
    engine
        .call(
            "send",
            &json!({"account_id": account_id, "request_id": "s2", "to": email, "subject": format!("Re: {}", subject),
                    "body": "And a reply.", "in_reply_to": original["message_id"], "references": original["message_id"]}),
        )
        .unwrap();
    wait_for(&rx, "reply sent", Duration::from_secs(60), |e| is(e, "send_finished"));
    wait_for(&rx, "reply through IDLE", Duration::from_secs(60), |e| is(e, "new_mail"));
    let inbox = engine.call("list_threads", &json!({"folder": "inbox"})).unwrap();
    let row = inbox.as_array().unwrap().iter().find(|r| r["thread_id"] == original["thread_id"]).expect("conversation");
    assert!(row["count"].as_u64().unwrap() >= 2, "the reply joined: {}", row);
    eprintln!("reply joined the conversation ({} messages)", row["count"]);

    // 5. Optional: with GIST_LIVE_RESTART, bin/test-live stops the server
    //    and starts it again; the IDLE watch must come back by itself.
    if std::env::var_os("GIST_LIVE_RESTART").is_some() {
        eprintln!("waiting for the server to go away and IDLE to reconnect…");
        let t = Instant::now();
        wait_for(&rx, "IDLE reconnect", Duration::from_secs(300), |e| is(e, "idle_connected"));
        eprintln!("IDLE reconnected after {:?}", t.elapsed());
    }

    engine.shutdown();
}
