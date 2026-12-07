//! Text output helpers for the CLI.

use serde_json::Value;
use wtaid_telemetry::Indicators;

/// Fields shown by default when the user does not pick any.
///
/// Deliberately limited to the `/indicators` fields whose meaning is verified
/// in `docs/telemetry.md`. Adding one here is a claim that the unit is known.
pub const DEFAULT_FIELDS: &[&str] = &[
    "speed",
    "mach",
    "altitude_hour",
    "vario",
    "aoa",
    "throttle",
    "rpm",
    "fuel",
    "fuel_consume",
    "water_temperature",
];

/// Default columns for `replay --state`: the numbers `/indicators` does not have.
pub const DEFAULT_STATE_FIELDS: &[&str] = &["tas", "ias", "m", "h", "ny", "vy", "flaps", "gear"];

/// Canonicalise a field name typed on the command line.
#[must_use]
pub fn normalise_field_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut separator = false;
    for ch in raw.trim().chars() {
        if ch.is_whitespace() || ch == '-' {
            separator = !out.is_empty();
            continue;
        }
        if separator {
            out.push('_');
            separator = false;
        }
        out.extend(ch.to_lowercase());
    }
    out
}

/// Render a single JSON value in a way that fits a terminal.
#[must_use]
pub fn format_value(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => format_number(number.as_f64().unwrap_or_default()),
        Value::String(text) => format!("{text:?}"),
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(format_value).collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Object(_) => value.to_string(),
    }
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        return format!("{value:.0}");
    }
    let mut rendered = format!("{value:.3}");
    if rendered.contains('.') {
        rendered = rendered
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string();
    }
    rendered
}

/// Print every field of a payload as an aligned table.
pub fn field_table(indicators: &Indicators) {
    let width = indicators.names().map(str::len).max().unwrap_or(5).max(5);

    println!("{:<width$}  {:<6}  value", "field", "unit", width = width);
    println!("{}", "-".repeat(width + 15));

    for (name, field) in indicators.iter() {
        println!(
            "{:<width$}  {:<6}  {}",
            name,
            field.unit.as_deref().unwrap_or(""),
            format_value(&field.value),
            width = width
        );
    }
}

/// A fixed set of columns for streaming output.
#[derive(Debug, Clone)]
pub struct Table {
    fields: Vec<String>,
    widths: Vec<usize>,
}

impl Table {
    /// Build a table for the given field list.
    #[must_use]
    pub fn new(fields: &[String]) -> Self {
        let widths = fields.iter().map(|field| field.len().max(8)).collect();
        Self {
            fields: fields.to_vec(),
            widths,
        }
    }

    /// Column headings.
    #[must_use]
    pub fn header(&self) -> String {
        let mut out = format!("{:>6}  {:>8}  ", "seq", "t(s)");
        for (field, width) in self.fields.iter().zip(&self.widths) {
            out.push_str(&format!("{field:>width$}  ", width = width));
        }
        out.trim_end().to_string()
    }

    /// One row of values, with missing fields shown as `-`.
    #[must_use]
    pub fn row(&self, seq: u64, seconds: f64, indicators: &Indicators) -> String {
        let mut out = format!("{seq:>6}  {seconds:>8.3}  ");
        for (field, width) in self.fields.iter().zip(&self.widths) {
            let cell = match indicators.field(field) {
                Some(value) => match value.number() {
                    Some(number) => format_number(number),
                    None => format_value(&value.value),
                },
                None => "-".to_string(),
            };
            out.push_str(&format!("{cell:>width$}  ", width = width));
        }
        out.trim_end().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalises_field_names_from_the_command_line() {
        assert_eq!(normalise_field_name(" AoA "), "aoa");
        assert_eq!(normalise_field_name("Oil Temp"), "oil_temp");
        assert_eq!(normalise_field_name("g-load"), "g_load");
    }

    #[test]
    fn formats_numbers_without_noise() {
        assert_eq!(format_number(152.0), "152");
        assert_eq!(format_number(1.23456), "1.235");
        assert_eq!(format_number(0.5), "0.5");
    }

    #[test]
    fn table_keeps_columns_aligned_and_marks_missing_fields() {
        let indicators = Indicators::parse(r#"{"speed": 152.4}"#).unwrap();
        let table = Table::new(&["speed".to_string(), "aoa".to_string()]);

        let header = table.header();
        let row = table.row(7, 1.5, &indicators);

        assert!(header.contains("speed"));
        assert!(row.contains("152.4"));
        assert!(row.contains('-'));
        assert_eq!(header.len(), row.len());
    }
}
