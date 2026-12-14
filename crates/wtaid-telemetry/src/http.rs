//! Live telemetry from the game's local HTTP server.
//!
//! Two endpoints matter:
//!
//! * `/indicators` — instruments, high precision, but airspeed is *indicated*
//!   and altitude is in *feet*;
//! * `/state` — flight model, rounded, but it has true airspeed, load factor,
//!   flap and gear position.
//!
//! [`HttpSource`] can poll both in one `poll`, so a single frame is a
//! consistent pair.

use std::time::Duration;

use crate::error::TelemetryError;
use crate::source::{Poll, RawSnapshot, SourceKind, TelemetrySource};

/// The game serves its local API on this address whenever it is running.
pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:8111";

/// Path of the instrument endpoint.
pub const INDICATORS_PATH: &str = "/indicators";

/// Path of the flight-model endpoint.
pub const STATE_PATH: &str = "/state";

/// Default request timeout.
///
/// The server is on loopback and answers in single-digit milliseconds, so a
/// short timeout is not a compromise: it keeps the poll loop responsive when the
/// game freezes during loading.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_millis(400);

/// Polls the local game server, optionally pairing `/indicators` with `/state`.
#[derive(Debug)]
pub struct HttpSource {
    url: String,
    state_url: Option<String>,
    agent: ureq::Agent,
    seq: u64,
}

impl HttpSource {
    /// Point the source at `/indicators` only.
    ///
    /// Used by tests and by `wtaid probe --indicators`, and as a fallback for
    /// builds that do not serve `/state`.
    #[must_use]
    pub fn new(base_url: &str, timeout: Duration) -> Self {
        let base = base_url.trim_end_matches('/');
        Self {
            url: format!("{base}{INDICATORS_PATH}"),
            state_url: None,
            agent: build_agent(timeout),
            seq: 0,
        }
    }

    /// Point the source at both `/indicators` and `/state`.
    ///
    /// A failed `/state` request does not fail the frame: the body is optional
    /// and a recording made without it is still usable.
    #[must_use]
    pub fn with_state(base_url: &str, timeout: Duration) -> Self {
        let base = base_url.trim_end_matches('/');
        Self {
            url: format!("{base}{INDICATORS_PATH}"),
            state_url: Some(format!("{base}{STATE_PATH}")),
            agent: build_agent(timeout),
            seq: 0,
        }
    }

    /// Point the source at both endpoints of the default local server.
    #[must_use]
    pub fn local() -> Self {
        Self::with_state(DEFAULT_BASE_URL, DEFAULT_TIMEOUT)
    }

    /// Full URL of the indicators endpoint.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Full URL of the state endpoint, if one is polled.
    #[must_use]
    pub fn state_url(&self) -> Option<&str> {
        self.state_url.as_deref()
    }

    /// Perform one request against an explicit URL.
    ///
    /// # Errors
    ///
    /// Returns [`TelemetryError::Http`] if the request fails (most commonly
    /// because the game is not running) or the response body cannot be read.
    pub fn fetch_url(&self, url: &str) -> Result<String, TelemetryError> {
        let mut response = self
            .agent
            .get(url)
            .call()
            .map_err(|error| TelemetryError::Http(error.to_string()))?;

        response
            .body_mut()
            .read_to_string()
            .map_err(|error| TelemetryError::Http(error.to_string()))
    }

    /// Perform one request and return the `/indicators` body.
    ///
    /// # Errors
    ///
    /// See [`HttpSource::fetch_url`].
    pub fn fetch(&self) -> Result<String, TelemetryError> {
        self.fetch_url(&self.url)
    }
}

fn build_agent(timeout: Duration) -> ureq::Agent {
    // Per-phase limits, not `timeout_global`: ureq 3.5/3.6 keeps about 200
    // bytes per request alive when the global timeout is set, which grew the
    // overlay by half a megabyte a minute while polling a live game. Each
    // phase gets the same budget, so a hung local server still cannot block
    // the poll loop for longer than a few hundred milliseconds.
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(timeout))
        .timeout_send_request(Some(timeout))
        .timeout_recv_response(Some(timeout))
        .timeout_recv_body(Some(timeout))
        .user_agent(concat!("wtaid/", env!("CARGO_PKG_VERSION")))
        .build();
    ureq::Agent::new_with_config(config)
}

impl TelemetrySource for HttpSource {
    fn kind(&self) -> SourceKind {
        SourceKind::Http
    }

    fn poll(&mut self) -> Result<Poll, TelemetryError> {
        let body = self.fetch()?;
        let state = self
            .state_url
            .as_deref()
            .and_then(|url| self.fetch_url(url).ok());
        self.seq += 1;

        let mut snapshot = RawSnapshot::new(self.seq, self.url.clone(), body);
        if let Some(state) = state {
            snapshot = snapshot.with_state(state);
        }
        Ok(Poll::Data(snapshot))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_indicators_url_from_base() {
        let source = HttpSource::new("http://127.0.0.1:9999/", DEFAULT_TIMEOUT);
        assert_eq!(source.url(), "http://127.0.0.1:9999/indicators");
        assert_eq!(source.state_url(), None);
    }

    #[test]
    fn builds_both_urls_when_state_is_requested() {
        let source = HttpSource::with_state("http://127.0.0.1:9999", DEFAULT_TIMEOUT);
        assert_eq!(source.url(), "http://127.0.0.1:9999/indicators");
        assert_eq!(source.state_url(), Some("http://127.0.0.1:9999/state"));
    }

    #[test]
    fn default_source_targets_the_game() {
        let source = HttpSource::local();
        assert_eq!(source.url(), "http://127.0.0.1:8111/indicators");
        assert_eq!(source.state_url(), Some("http://127.0.0.1:8111/state"));
        assert_eq!(source.kind(), SourceKind::Http);
    }
}
