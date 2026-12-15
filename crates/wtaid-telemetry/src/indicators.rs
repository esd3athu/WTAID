//! Parsing of the undocumented `/indicators` payload.
//!
//! The game returns a flat JSON object whose keys may carry a unit suffix:
//!
//! ```json
//! { "valid": true, "type": "a6m2", "oil_temp, C": 82.0, "flaps, %": 0 }
//! ```
//!
//! [`Indicators`] normalises those keys into a `(name, unit)` pair. Values are
//! stored untouched and read through checked accessors, so a field that
//! disappears in a future game patch simply reads as `None`.
//!
//! Two field names are misleading and are wrapped in typed accessors:
//! `speed` is equivalent airspeed in m/s, in the game's actual air (not true
//! airspeed and not the standard-atmosphere IAS of `/state`), and the
//! `altitude_*` family is in feet (not metres). True airspeed, load factor and
//! flap position are not in this payload at all; they come from `/state`, see
//! [`crate::state::FlightState`].

use std::borrow::Cow;
use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

use crate::error::TelemetryError;

/// Feet to metres. The altitude fields are imperial even though everything
/// else in the payload is metric.
pub const FEET_TO_METRES: f64 = 0.304_8;

/// Unit suffixes recognised on key names, lowercased.
///
/// This list only affects how a key is split. An unrecognised suffix stays part
/// of the name, so a missed unit degrades to a longer field name rather than an
/// error.
const KNOWN_UNITS: &[&str] = &[
    "%", "°c", "c", "deg", "deg/s", "rad/s", "atm", "hp", "kw", "ps", "rpm", "g", "kg", "kgs",
    "kg/min", "kg/s", "km", "km/h", "m/s", "m", "mm", "l", "s", "min", "pa", "n",
];

/// A single indicator as reported by the game.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Field {
    /// Normalised key without the unit suffix, for example `oil_temp`.
    pub name: String,
    /// Unit parsed from the key suffix, for example `c` or `m/s`.
    pub unit: Option<String>,
    /// Raw value, untouched.
    pub value: Value,
}

impl Field {
    /// The value as a number, accepting numeric strings as well.
    #[must_use]
    pub fn number(&self) -> Option<f64> {
        as_number(&self.value)
    }

    /// The value as a boolean.
    #[must_use]
    pub fn boolean(&self) -> Option<bool> {
        self.value.as_bool()
    }

    /// The value as a string slice.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        self.value.as_str()
    }

    /// The value as a list of numbers, for fields such as
    /// `aileron,elevator,rudder`.
    #[must_use]
    pub fn vector(&self) -> Option<Vec<f64>> {
        self.value.as_array()?.iter().map(as_number).collect()
    }
}

/// A parsed `/indicators` payload.
#[derive(Debug, Clone, Default)]
pub struct Indicators {
    fields: BTreeMap<String, Field>,
    bytes: usize,
}

struct IndicatorsVisitor {
    bytes: usize,
}

impl<'de> serde::de::Visitor<'de> for IndicatorsVisitor {
    type Value = Indicators;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON object")
    }

    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: serde::de::MapAccess<'de>,
    {
        let mut fields: BTreeMap<String, Field> = BTreeMap::new();
        while let Some(raw_key) = map.next_key::<String>()? {
            let raw_value: Value = map.next_value()?;
            let (name, unit) = normalise_key(&raw_key);
            if name.is_empty() {
                continue;
            }
            // A later duplicate of the same normalised name never overrides the
            // first one: key order in the payload is not meaningful, so the
            // choice has to be stable across polls.
            if let std::collections::btree_map::Entry::Vacant(entry) = fields.entry(name) {
                let key = entry.key().clone();
                entry.insert(Field {
                    name: key,
                    unit,
                    value: raw_value,
                });
            }
        }
        Ok(Indicators {
            fields,
            bytes: self.bytes,
        })
    }
}

impl Indicators {
    /// Parse a raw `/indicators` response body.
    ///
    /// # Errors
    ///
    /// Returns [`TelemetryError::Json`] if the body is not JSON (even after
    /// sanitising `NaN`/`Infinity`) and [`TelemetryError::NotAnObject`] if the
    /// top level value is not an object.
    pub fn parse(body: &str) -> Result<Self, TelemetryError> {
        use serde::Deserializer as _;

        let sanitised = sanitise_json_literals(body);
        let mut deserializer = serde_json::Deserializer::from_str(sanitised.as_ref());
        let visitor = IndicatorsVisitor { bytes: body.len() };
        deserializer.deserialize_map(visitor).map_err(|error| {
            // Non-object JSON (an array, string, number...) is a valid document
            // of the wrong shape; malformed JSON stays a parse error.
            if error.to_string().starts_with("invalid type:") {
                TelemetryError::NotAnObject
            } else {
                TelemetryError::Json(error)
            }
        })
    }

    /// Build an [`Indicators`] view from an already parsed JSON value.
    ///
    /// `bytes` is only used for reporting and may be zero.
    ///
    /// # Errors
    ///
    /// Returns [`TelemetryError::NotAnObject`] if `value` is not a JSON object.
    pub fn from_value(value: &Value, bytes: usize) -> Result<Self, TelemetryError> {
        let object = value.as_object().ok_or(TelemetryError::NotAnObject)?;

        let mut fields: BTreeMap<String, Field> = BTreeMap::new();
        for (raw_key, raw_value) in object {
            let (name, unit) = normalise_key(raw_key);
            if name.is_empty() {
                continue;
            }
            // A later duplicate of the same normalised name never overrides the
            // first one: key order in the payload is not meaningful, so the
            // choice has to be stable across polls.
            fields.entry(name.clone()).or_insert(Field {
                name,
                unit,
                value: raw_value.clone(),
            });
        }

        Ok(Self { fields, bytes })
    }

    /// The `valid` flag. `false` means the player is not in an aircraft (hangar,
    /// spectator, tank battle, loading screen, and so on).
    #[must_use]
    pub fn valid(&self) -> bool {
        self.boolean("valid").unwrap_or(false)
    }

    /// Internal aircraft identifier used by the game, for example `a6m2_zero`.
    #[must_use]
    pub fn aircraft_type(&self) -> Option<&str> {
        self.text("type")
    }

    /// Nation of the current vehicle, for example `japan`.
    #[must_use]
    pub fn army(&self) -> Option<&str> {
        self.text("army")
    }

    /// Look up a single field by normalised name.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.get(name)
    }

    /// Look up a raw value by normalised name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.fields.get(name).map(|field| &field.value)
    }

    /// Read a field as `f64`.
    #[must_use]
    pub fn number(&self, name: &str) -> Option<f64> {
        self.fields.get(name)?.number()
    }

    /// Read a field as `bool`.
    #[must_use]
    pub fn boolean(&self, name: &str) -> Option<bool> {
        self.fields.get(name)?.boolean()
    }

    /// Read a field as a string.
    #[must_use]
    pub fn text(&self, name: &str) -> Option<&str> {
        self.fields.get(name)?.text()
    }

    /// Read a field as a list of numbers.
    #[must_use]
    pub fn vector(&self, name: &str) -> Option<Vec<f64>> {
        self.fields.get(name)?.vector()
    }

    /// Normalised field names in stable (sorted) order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.fields.keys().map(String::as_str)
    }

    /// All fields in stable (sorted) order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Field)> {
        self.fields
            .iter()
            .map(|(name, field)| (name.as_str(), field))
    }

    /// Number of distinct fields.
    #[must_use]
    pub fn len(&self) -> usize {
        self.fields.len()
    }

    /// `true` if the payload contained no usable fields.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// Size of the original response body in bytes.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    // The accessors below encode the unit facts verified against a real
    // capture and against `/state` (see docs/telemetry.md). Field names alone
    // are ambiguous, so every place that reads them goes through here.

    /// Indicated (equivalent) airspeed in m/s (`speed`).
    ///
    /// `speed` is true airspeed scaled to the density of the air the aircraft is
    /// actually in. `/state` `IAS, km/h` is the same quantity scaled to the
    /// standard atmosphere instead, so the two agree only when the air is at ISA
    /// temperature: they matched within 3 km/h at 24 266 ft, but `speed` was 9%
    /// lower at 580 m in warm weather. This is the instrument feed and has no
    /// compressibility correction, so it is equivalent, not calibrated,
    /// airspeed.
    #[must_use]
    pub fn ias_mps(&self) -> Option<f64> {
        self.number("speed")
    }

    /// Indicated (equivalent) airspeed in km/h (`speed`).
    #[must_use]
    pub fn ias_kmh(&self) -> Option<f64> {
        self.ias_mps().map(|ias| ias * 3.6)
    }

    /// Mach number (`mach`), identical to `M` in `/state`.
    #[must_use]
    pub fn mach(&self) -> Option<f64> {
        self.number("mach")
    }

    /// Altitude in feet (`altitude_10k`).
    ///
    /// The game's altimeter is imperial: the value is in feet even though every
    /// other distance is metric. `altitude_hour` and `altitude_min` are the
    /// same number wrapped to its last four and three digits, not duplicates.
    #[must_use]
    pub fn altitude_ft(&self) -> Option<f64> {
        self.number("altitude_10k")
    }

    /// Altitude in metres, converted from [`Indicators::altitude_ft`].
    #[must_use]
    pub fn altitude_m(&self) -> Option<f64> {
        self.altitude_ft().map(|feet| feet * FEET_TO_METRES)
    }

    /// Vertical speed in m/s (`vario`), identical to `Vy, m/s` in `/state`.
    #[must_use]
    pub fn vertical_speed_mps(&self) -> Option<f64> {
        self.number("vario")
    }

    /// Compass heading in degrees (`compass`).
    #[must_use]
    pub fn heading_deg(&self) -> Option<f64> {
        self.number("compass")
    }

    /// Heading rate in degrees per second (`turn`, reported in rad/s).
    #[must_use]
    pub fn turn_rate_deg_s(&self) -> Option<f64> {
        self.number("turn").map(f64::to_degrees)
    }

    /// Pitch in degrees (`aviahorizon_pitch`), **positive nose down**.
    #[must_use]
    pub fn pitch_deg(&self) -> Option<f64> {
        self.number("aviahorizon_pitch")
    }

    /// Roll in degrees (`aviahorizon_roll`), positive left wing down.
    #[must_use]
    pub fn roll_deg(&self) -> Option<f64> {
        self.number("aviahorizon_roll")
    }

    /// Remaining fuel in kilograms (`fuel`), identical to `Mfuel, kg`.
    #[must_use]
    pub fn fuel_kg(&self) -> Option<f64> {
        self.number("fuel")
    }

    /// Fuel flow in kilograms per minute (`fuel_consume`).
    #[must_use]
    pub fn fuel_flow_kg_min(&self) -> Option<f64> {
        self.number("fuel_consume")
    }

    /// Coolant temperature in degrees Celsius (`water_temperature`, tenths).
    #[must_use]
    pub fn coolant_temperature_c(&self) -> Option<f64> {
        self.number("water_temperature")
            .map(|tenths| tenths / 10.0)
            .or_else(|| {
                self.number("water_temperature1")
                    .map(|tenths| tenths / 10.0)
            })
            .or_else(|| self.number("water_temp"))
            .or_else(|| self.number("water_temp1"))
    }

    /// Cylinder-head temperature in degrees Celsius (`head_temp, C`).
    #[must_use]
    pub fn head_temperature_c(&self) -> Option<f64> {
        self.number("head_temp")
            .or_else(|| self.number("head_temp1"))
            .or_else(|| self.number("head_temperature"))
            .or_else(|| self.number("head_temperature1"))
    }

    /// Rebuild a JSON object keyed by normalised name.
    #[must_use]
    pub fn as_json(&self) -> Value {
        let mut object = serde_json::Map::with_capacity(self.fields.len());
        for (name, field) in &self.fields {
            object.insert(name.clone(), field.value.clone());
        }
        Value::Object(object)
    }
}

/// Split a raw key into a canonical name and an optional unit.
///
/// ```text
/// "Oil Temp, C"              -> ("oil_temp", Some("c"))
/// "Vy, m/s"                  -> ("vy", Some("m/s"))
/// "flaps, %"                 -> ("flaps", Some("%"))
/// "aileron, elevator, rudder"-> ("aileron,elevator,rudder", None)
/// "AoA"                      -> ("aoa", None)
/// ```
fn normalise_key(raw: &str) -> (String, Option<String>) {
    let parts: Vec<&str> = raw
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();

    if let Some((last, rest)) = parts.split_last() {
        if !rest.is_empty() && is_unit(last) {
            return (canonical_name(&rest.join(",")), Some(last.to_lowercase()));
        }
    }

    (canonical_name(&parts.join(",")), None)
}

fn is_unit(candidate: &str) -> bool {
    KNOWN_UNITS
        .iter()
        .any(|known| candidate.eq_ignore_ascii_case(known))
}

/// Lowercase a field name and turn whitespace runs into single underscores.
fn canonical_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut separator_pending = false;

    for ch in raw.chars() {
        if ch.is_whitespace() {
            separator_pending = !out.is_empty();
            continue;
        }
        if separator_pending {
            out.push('_');
            separator_pending = false;
        }
        out.extend(ch.to_lowercase());
    }

    out
}

fn as_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// Replace bare `NaN`, `Infinity` and `-Infinity` tokens with `null`.
///
/// Some builds emit those literals, which are not valid JSON and would make the
/// whole frame unparseable. Identical sequences inside strings are left alone.
fn sanitise_json_literals(input: &str) -> Cow<'_, str> {
    if !input.contains("NaN") && !input.contains("Infinity") {
        return Cow::Borrowed(input);
    }

    let source = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(source.len());
    let mut index = 0;
    let mut in_string = false;
    let mut escaped = false;

    while index < source.len() {
        let byte = source[index];

        if in_string {
            out.push(byte);
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            index += 1;
            continue;
        }

        if byte == b'"' {
            in_string = true;
            out.push(byte);
            index += 1;
            continue;
        }

        let rest = &source[index..];
        if rest.starts_with(b"-Infinity") {
            out.extend_from_slice(b"null");
            index += "-Infinity".len();
        } else if rest.starts_with(b"Infinity") {
            out.extend_from_slice(b"null");
            index += "Infinity".len();
        } else if rest.starts_with(b"NaN") {
            out.extend_from_slice(b"null");
            index += "NaN".len();
        } else {
            out.push(byte);
            index += 1;
        }
    }

    // Only ASCII substitutions happened, so the result is still valid UTF-8.
    match String::from_utf8(out) {
        Ok(text) => Cow::Owned(text),
        Err(error) => Cow::Owned(String::from_utf8_lossy(error.as_bytes()).into_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_unit_suffix_from_key() {
        assert_eq!(
            normalise_key("Oil Temp, C"),
            ("oil_temp".to_string(), Some("c".to_string()))
        );
        assert_eq!(
            normalise_key("Vy, m/s"),
            ("vy".to_string(), Some("m/s".to_string()))
        );
        assert_eq!(normalise_key("flaps, %").1.as_deref(), Some("%"));
        assert_eq!(
            normalise_key("manifold_pressure, atm").0,
            "manifold_pressure"
        );
        assert_eq!(normalise_key("fuel_cons, kg/min").0, "fuel_cons");
    }

    #[test]
    fn keeps_comma_separated_field_names_intact() {
        assert_eq!(
            normalise_key("aileron, elevator, rudder"),
            ("aileron,elevator,rudder".to_string(), None)
        );
        assert_eq!(
            normalise_key("aileron,elevator,rudder, %").0,
            "aileron,elevator,rudder"
        );
    }

    #[test]
    fn plain_keys_are_lowercased() {
        assert_eq!(normalise_key("AoA"), ("aoa".to_string(), None));
        assert_eq!(normalise_key("  valid "), ("valid".to_string(), None));
        assert_eq!(normalise_key(""), (String::new(), None));
    }

    #[test]
    fn parses_typical_payload() {
        let indicators = Indicators::parse(
            r#"{
                "valid": true,
                "type": "a6m2_zero",
                "army": "japan",
                "oil_temp, C": 82.0,
                "Vy, m/s": 4.2,
                "head_temp, C": null,
                "aileron,elevator,rudder": [-0.1, 0.3, 0.05],
                "unknown_future_field": 42
            }"#,
        )
        .unwrap();

        assert!(indicators.valid());
        assert_eq!(indicators.aircraft_type(), Some("a6m2_zero"));
        assert_eq!(indicators.army(), Some("japan"));
        assert_eq!(indicators.number("oil_temp"), Some(82.0));
        assert_eq!(indicators.field("vy").unwrap().unit.as_deref(), Some("m/s"));
        assert_eq!(indicators.number("head_temp"), None);
        assert_eq!(
            indicators.vector("aileron,elevator,rudder").unwrap().len(),
            3
        );
        assert_eq!(indicators.number("unknown_future_field"), Some(42.0));
    }

    #[test]
    fn missing_valid_flag_means_not_valid() {
        let indicators = Indicators::parse(r#"{"speed": 100.0}"#).unwrap();
        assert!(!indicators.valid());
    }

    #[test]
    fn rejects_non_object_payload() {
        let error = Indicators::parse("[1, 2, 3]").unwrap_err();
        assert!(matches!(error, TelemetryError::NotAnObject));
    }

    #[test]
    fn sanitises_non_standard_number_literals() {
        let indicators =
            Indicators::parse(r#"{"a": NaN, "b": -Infinity, "c": "NaN is a string", "d": 1.5}"#)
                .unwrap();

        assert_eq!(indicators.number("a"), None);
        assert_eq!(indicators.number("b"), None);
        assert_eq!(indicators.text("c"), Some("NaN is a string"));
        assert_eq!(indicators.number("d"), Some(1.5));
    }

    #[test]
    fn accepts_numeric_strings() {
        let indicators = Indicators::parse(r#"{"rpm": "2350"}"#).unwrap();
        assert_eq!(indicators.number("rpm"), Some(2350.0));
    }

    #[test]
    fn duplicate_normalised_keys_are_stable() {
        let indicators =
            Indicators::parse(r#"{"Oil Temp, C": 80.0, "oil_temp, C": 90.0}"#).unwrap();
        // Key order is not meaningful, so the first occurrence wins.
        assert_eq!(indicators.number("oil_temp"), Some(80.0));
    }
}
