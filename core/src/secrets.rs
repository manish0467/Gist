//! Secret storage: account passwords, OAuth refresh tokens and AI API keys
//! live in the freedesktop Secret Service (GNOME Keyring, KWallet, KeePassXC),
//! never in SQLite.
//!
//! Set `GIST_SECRET_BACKEND=memory` to keep secrets in process memory instead
//! (used by the test suites and headless CI).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const SERVICE: &str = "gist";

fn memory_store() -> Option<&'static Mutex<HashMap<String, String>>> {
    static STORE: OnceLock<Option<Mutex<HashMap<String, String>>>> = OnceLock::new();
    STORE
        .get_or_init(|| {
            (std::env::var("GIST_SECRET_BACKEND").as_deref() == Ok("memory"))
                .then(|| Mutex::new(HashMap::new()))
        })
        .as_ref()
}

fn entry(key: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, key).map_err(|e| format!("Keyring unavailable: {}", e))
}

pub fn set(key: &str, value: &str) -> Result<(), String> {
    if let Some(store) = memory_store() {
        store.lock().unwrap().insert(key.to_string(), value.to_string());
        return Ok(());
    }
    entry(key)?
        .set_password(value)
        .map_err(|e| format!("Could not save secret to keyring: {}", e))
}

pub fn get(key: &str) -> Result<Option<String>, String> {
    if let Some(store) = memory_store() {
        return Ok(store.lock().unwrap().get(key).cloned());
    }
    match entry(key)?.get_password() {
        Ok(v) => Ok(Some(v)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!("Could not read secret from keyring: {}", e)),
    }
}

pub fn delete(key: &str) -> Result<(), String> {
    if let Some(store) = memory_store() {
        store.lock().unwrap().remove(key);
        return Ok(());
    }
    match entry(key)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("Could not delete secret from keyring: {}", e)),
    }
}

pub fn password_key(account_id: &str) -> String {
    format!("account:{}:password", account_id)
}

pub fn oauth_key(account_id: &str) -> String {
    format!("account:{}:oauth", account_id)
}

pub fn ai_key(provider: &str) -> String {
    format!("ai:{}:api_key", provider)
}
