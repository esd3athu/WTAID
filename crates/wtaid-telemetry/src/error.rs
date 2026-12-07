//! Errors produced by the telemetry layer.

/// Anything that can go wrong while acquiring, parsing or replaying telemetry.
#[derive(Debug, thiserror::Error)]
pub enum TelemetryError {
    /// The HTTP request to the local game server failed.
    ///
    /// The underlying error is stringified so that the public API does not
    /// depend on the HTTP client crate.
    #[error("HTTP request failed: {0}")]
    Http(String),

    /// Reading a recording file or writing to it failed.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// The payload is not valid JSON, even after sanitising non-standard
    /// literals such as `NaN`.
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),

    /// A JSON document parsed fine but is not the object we expected.
    #[error("expected a JSON object at the top level")]
    NotAnObject,

    /// A recording line is not a record we understand.
    #[error("malformed recording: {0}")]
    Format(String),
}
