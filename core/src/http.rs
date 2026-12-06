//! The one place HTTP agents are built.
//!
//! ureq is compiled without its default rustls backend, and its `native-tls`
//! feature only makes native-tls available: each agent must be given a
//! connector, or every https:// request fails with "no TLS backend is configured".

use std::sync::Arc;
use std::time::Duration;

pub fn agent(connect: Duration, read: Duration) -> Result<ureq::Agent, String> {
    let tls = native_tls::TlsConnector::new().map_err(|e| format!("Could not set up TLS: {}", e))?;
    Ok(ureq::AgentBuilder::new()
        .tls_connector(Arc::new(tls))
        .timeout_connect(connect)
        .timeout_read(read)
        .build())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn https_requests_reach_the_tls_handshake() {
        // A local listener that accepts and hangs up, so nothing leaves the machine.
        // Without a connector, ureq fails after connecting with "Unknown Scheme";
        // with one, it gets as far as the (failed) handshake.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(1) {
                drop(stream);
            }
        });
        let a = agent(Duration::from_secs(2), Duration::from_secs(2)).unwrap();
        let err = a.get(&format!("https://127.0.0.1:{}/", port)).call().unwrap_err().to_string();
        assert!(!err.contains("TLS backend") && !err.contains("Unknown Scheme"), "{}", err);
    }
}
