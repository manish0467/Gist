//! gist-mcp: serves Gist's mail to AI apps over the Model Context Protocol
//! (JSON-RPC on stdin/stdout). Add it to Claude Code with
//!
//!     claude mcp add gist -- gist-mcp
//!
//! or to any MCP client as a stdio server running `gist-mcp`. It uses the
//! database of the Gist app ($GIST_DATA_DIR, else ~/.local/share/gist).

use gist_core::engine::Engine;
use gist_core::mcp::{DbusApp, Server};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::PathBuf;

fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("GIST_DATA_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share"));
    base.join("gist")
}

fn main() {
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!("gist-mcp: Gist's mail for AI apps, over MCP on stdio.\n\n  claude mcp add gist -- gist-mcp\n");
        return;
    }
    let dir = data_dir();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("gist-mcp: cannot use {}: {}", dir.display(), e);
        std::process::exit(1);
    }
    let engine = match Engine::open(&dir.join("gist.db").to_string_lossy()) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("gist-mcp: {}", e);
            std::process::exit(1);
        }
    };
    let server = Server::new(engine.clone(), Box::new(DbusApp));

    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) => {
                let answers: Vec<Value> = batch.iter().filter_map(|m| server.handle(m)).collect();
                (!answers.is_empty()).then(|| Value::Array(answers))
            }
            Ok(msg) => server.handle(&msg),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}})),
        };
        if let Some(reply) = reply {
            if writeln!(out, "{}", reply).and_then(|_| out.flush()).is_err() {
                break;
            }
        }
    }
    engine.shutdown();
}
