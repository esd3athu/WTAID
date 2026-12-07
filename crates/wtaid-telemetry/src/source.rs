//! The source abstraction shared by live polling and recording replay.
//!
//! Keeping replay behind the same trait as the live HTTP poller is what makes
//! the rest of the stack testable without War Thunder running: the application
//! cannot tell the difference between a real flight and a recorded one.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::TelemetryError;
use crate::indicators::Indicators;
use crate::state::FlightState;

/// Wall clock milliseconds since the Unix epoch, or `0` if the system clock is
/// set before 1970 (which is not worth erroring over).
#[must_use]
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

/// Where telemetry came from. Stored in recordings so a replay is self-describing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    /// Live `GET /indicators` against the local game server.
    Http,
    /// A previously recorded JSONL stream.
    Replay,
}

impl SourceKind {
    /// Stable string form used in recordings.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Replay => "replay",
        }
    }
}

/// One unmodified response from the game.
///
/// The body is kept as text rather than as parsed JSON so that recordings are
/// byte-faithful: parser changes can be re-run over old recordings, and tests
/// assert against exactly what the game sent.
///
/// A frame may carry a second body from `/state`, fetched in the same poll.
/// It is optional because recordings made before the endpoint was supported,
/// and game builds that do not serve it, only have `/indicators`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawSnapshot {
    /// Monotonic counter within one source.
    pub seq: u64,
    /// When the response was received, in Unix milliseconds.
    pub fetched_at_ms: u64,
    /// Endpoint or file this body came from.
    pub endpoint: String,
    /// Response body, unparsed.
    pub body: String,
    /// Paired `/state` response body, unparsed.
    pub state: Option<String>,
}

impl RawSnapshot {
    /// Build a snapshot stamped with the current time.
    #[must_use]
    pub fn new(seq: u64, endpoint: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            seq,
            fetched_at_ms: now_ms(),
            endpoint: endpoint.into(),
            body: body.into(),
            state: None,
        }
    }

    /// Build a snapshot with an explicit timestamp, used by replay.
    #[must_use]
    pub fn at(
        seq: u64,
        fetched_at_ms: u64,
        endpoint: impl Into<String>,
        body: impl Into<String>,
    ) -> Self {
        Self {
            seq,
            fetched_at_ms,
            endpoint: endpoint.into(),
            body: body.into(),
            state: None,
        }
    }

    /// Attach the `/state` body fetched alongside this frame.
    #[must_use]
    pub fn with_state(mut self, state: impl Into<String>) -> Self {
        self.state = Some(state.into());
        self
    }

    /// Parse the body. Parsing is deliberately separate from acquisition so a
    /// recording can capture frames the current parser cannot understand yet.
    ///
    /// # Errors
    ///
    /// Propagates [`crate::TelemetryError::Json`] or
    /// [`crate::TelemetryError::NotAnObject`].
    pub fn indicators(&self) -> Result<Indicators, TelemetryError> {
        Indicators::parse(&self.body)
    }

    /// Parse the paired `/state` body, if this frame has one.
    ///
    /// # Errors
    ///
    /// Propagates the same errors as [`crate::FlightState::parse`].
    pub fn flight_state(&self) -> Option<Result<FlightState, TelemetryError>> {
        self.state.as_deref().map(crate::state::FlightState::parse)
    }

    /// `true` if the frame carries a `/state` body.
    #[must_use]
    pub fn has_state(&self) -> bool {
        self.state.is_some()
    }

    /// Size of the body in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.body.len()
    }

    /// `true` if the body is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.body.is_empty()
    }
}

/// Result of a single source poll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Poll {
    /// A new frame is available.
    Data(RawSnapshot),
    /// The source will not produce anything else (end of a recording).
    Exhausted,
}

/// A stream of telemetry frames.
///
/// `poll` blocks, so implementations are meant to be driven from their own
/// thread (see [`crate::poller::Poller`]).
pub trait TelemetrySource: Send {
    /// What produced these frames.
    fn kind(&self) -> SourceKind;

    /// Fetch the next frame.
    ///
    /// # Errors
    ///
    /// Returns an error the caller may log and retry, for example a refused
    /// connection because the game is closed.
    fn poll(&mut self) -> Result<Poll, TelemetryError>;
}

/// Let an erased source be passed where a concrete one is expected.
impl<T: TelemetrySource + ?Sized> TelemetrySource for Box<T> {
    fn kind(&self) -> SourceKind {
        (**self).kind()
    }

    fn poll(&mut self) -> Result<Poll, TelemetryError> {
        (**self).poll()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_round_trips_into_indicators() {
        let snapshot = RawSnapshot::new(1, "/indicators", r#"{"valid": true, "speed": 10}"#);
        let indicators = snapshot.indicators().unwrap();
        assert!(indicators.valid());
        assert_eq!(indicators.number("speed"), Some(10.0));
    }

    #[test]
    fn source_kinds_have_stable_names() {
        assert_eq!(SourceKind::Http.as_str(), "http");
        assert_eq!(SourceKind::Replay.as_str(), "replay");
    }

    #[test]
    fn a_snapshot_can_carry_the_flight_state() {
        let snapshot = RawSnapshot::new(1, "/indicators", r#"{"valid": true, "speed": 262.9}"#)
            .with_state(r#"{"valid": true, "IAS, km/h": 946, "Ny": 0.96}"#);

        assert!(snapshot.has_state());
        let state = snapshot.flight_state().unwrap().unwrap();
        assert_eq!(state.ias_kmh(), Some(946.0));
        assert_eq!(state.load_factor(), Some(0.96));

        assert!(!RawSnapshot::new(2, "/indicators", "{}").has_state());
    }
}
