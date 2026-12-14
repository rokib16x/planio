//! Custom scalars: `Time`, `Cursor`, `Map`, `Any`.

use async_graphql::{InputValueError, InputValueResult, Scalar, ScalarType, Value};
use chrono::{DateTime, Utc};

/// RFC 3339 timestamp (`Time`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Time(pub DateTime<Utc>);

#[Scalar(name = "Time")]
impl ScalarType for Time {
    fn parse(value: Value) -> InputValueResult<Self> {
        match &value {
            Value::String(s) => DateTime::parse_from_rfc3339(s)
                .map(|t| Time(t.with_timezone(&Utc)))
                .map_err(|_| InputValueError::custom("expected an RFC 3339 timestamp")),
            _ => Err(InputValueError::expected_type(value)),
        }
    }
    fn to_value(&self) -> Value {
        Value::String(self.0.to_rfc3339())
    }
}

/// Opaque Relay cursor. Encodes the row id.
#[derive(Debug, Clone, PartialEq)]
pub struct Cursor(pub String);

#[Scalar(name = "Cursor")]
impl ScalarType for Cursor {
    fn parse(value: Value) -> InputValueResult<Self> {
        match &value {
            Value::String(s) => Ok(Cursor(s.clone())),
            _ => Err(InputValueError::expected_type(value)),
        }
    }
    fn to_value(&self) -> Value {
        Value::String(self.0.clone())
    }
}

/// Arbitrary JSON object (`Map`), used for rich-text descriptions.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Map(pub serde_json::Value);

#[Scalar(name = "Map")]
impl ScalarType for Map {
    fn parse(value: Value) -> InputValueResult<Self> {
        value
            .into_json()
            .map(Map)
            .map_err(|e| InputValueError::custom(e.to_string()))
    }
    fn to_value(&self) -> Value {
        Value::from_json(self.0.clone()).unwrap_or(Value::Null)
    }
}

/// Any JSON value (`Any`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Any(pub serde_json::Value);

#[Scalar(name = "Any")]
impl ScalarType for Any {
    fn parse(value: Value) -> InputValueResult<Self> {
        value
            .into_json()
            .map(Any)
            .map_err(|e| InputValueError::custom(e.to_string()))
    }
    fn to_value(&self) -> Value {
        Value::from_json(self.0.clone()).unwrap_or(Value::Null)
    }
}

/// Format a timestamp for `String!` date fields: RFC 3339 with whole seconds
/// and `Z` for UTC (`2006-01-02T15:04:05Z`).
pub fn fmt_time(t: &DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Nullable timestamps are exposed as `String!`; null becomes `""`.
pub fn fmt_opt_time(t: &Option<DateTime<Utc>>) -> String {
    t.as_ref().map(fmt_time).unwrap_or_default()
}
