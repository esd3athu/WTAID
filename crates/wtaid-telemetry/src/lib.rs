//! Telemetry layer for wtaid.
//!
//! War Thunder exposes a read-only HTTP API on `http://127.0.0.1:8111` while the
//! game is running. Two endpoints are used:
//!
//! * `/indicators` returns the live aircraft state as a flat JSON object. That
//!   schema is undocumented and changes between game versions, so this crate is
//!   deliberately tolerant:
//!   * keys are normalised (`"Oil Temp, C"` and `"oil_temp, C"` both map to
//!     `oil_temp` with unit `c`),
//!   * unit suffixes are split off the key into a separate field,
//!   * unknown fields are preserved instead of dropped,
//!   * `NaN` / `Infinity` literals are sanitised to `null` before parsing,
//!   * nothing is `unwrap`ed on the hot path, a schema change degrades to
//!     "field missing" instead of a panic.
//! * `/state` returns the flight model: true airspeed, indicated airspeed, load
//!   factor, flaps and per-engine values. It is parsed by
//!   [`state::FlightState`] with the same tolerant rules.
//!
//! Watch the units: in `/indicators`, `speed` is *indicated* (equivalent)
//! airspeed in m/s and the `altitude_*` fields are in *feet*. `/state` reports
//! the same airspeeds normalised to the standard atmosphere, so they differ near
//! the ground when the air is not at ISA temperature; do not mix the two
//! definitions within one indicator. The typed accessors on [`Indicators`]
//! (`ias_mps`, `altitude_m`, `mach`, ...) encode the verified conversions so
//! callers do not have to remember them.
//!
//! All I/O goes through [`TelemetrySource`], implemented both by the live HTTP
//! source and by a recording replay source. That keeps the rest of the
//! application testable without the game running.
//!
//! ```
//! use wtaid_telemetry::{FlightState, Indicators};
//!
//! let payload = r#"{"valid": true, "type": "a6m2", "oil_temp, C": 82.0}"#;
//! let indicators = Indicators::parse(payload).unwrap();
//!
//! assert!(indicators.valid());
//! assert_eq!(indicators.aircraft_type(), Some("a6m2"));
//! assert_eq!(indicators.number("oil_temp"), Some(82.0));
//!
//! let state = FlightState::parse(r#"{"valid": true, "IAS, km/h": 946, "Ny": 0.96}"#).unwrap();
//! assert_eq!(state.ias_kmh(), Some(946.0));
//! assert_eq!(state.load_factor(), Some(0.96));
//! ```

pub mod dynamics;
pub mod error;
pub mod filter;
pub mod fuel;
pub mod http;
pub mod hud;
pub mod indicators;
pub mod poller;
pub mod record;
pub mod replay;
pub mod source;
pub mod state;

pub use dynamics::{Dynamics, DynamicsMonitor};
pub use error::TelemetryError;
pub use filter::{Ema, Median3, TimeEma};
pub use fuel::{FuelMonitor, FuelStatus};
pub use http::HttpSource;
pub use hud::{EngineReadout, Readout};
pub use indicators::{Field, Indicators};
pub use poller::{Event, PollConfig, PollStats, Poller};
pub use record::JsonlRecorder;
pub use replay::ReplaySource;
pub use source::{Poll, RawSnapshot, SourceKind, TelemetrySource};
pub use state::{Engine, FlightState};
