//! Shared HTTP agent for every outbound request.
//!
//! ureq 3 has no default timeouts: a stalled connection, captive portal or
//! proxy that accepts and never answers would hang the caller forever. Every
//! request in the app goes through one of the agents here so a dead network
//! turns into an error after a bounded wait.

use std::sync::OnceLock;
use std::time::Duration;

/// Connect timeout for every request.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Default total timeout for API calls and uploads.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// Total timeout for large downloads (update assets).
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

fn build(global: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(global))
        .user_agent(format!("quickshort/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

/// Agent for API calls, share uploads, Drive and the report relay.
pub fn agent() -> &'static ureq::Agent {
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    A.get_or_init(|| build(REQUEST_TIMEOUT))
}

/// Agent for large downloads (app update assets).
pub fn download_agent() -> &'static ureq::Agent {
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    A.get_or_init(|| build(DOWNLOAD_TIMEOUT))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn a_server_that_never_answers_times_out() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        // Accept the connection and hold it open without sending anything.
        let hold = std::thread::spawn(move || {
            let _conn = listener.accept();
            std::thread::sleep(Duration::from_secs(10));
        });
        let agent = build(Duration::from_secs(1));
        let started = std::time::Instant::now();
        let res = agent.get(&format!("http://127.0.0.1:{port}/")).call();
        assert!(res.is_err(), "a silent server must be an error");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "request must time out quickly, took {:?}",
            started.elapsed()
        );
        drop(hold);
    }
}
