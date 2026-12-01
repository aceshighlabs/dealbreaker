//! Structured validation errors for [`crate::rules::Rules`].

use std::fmt;

/// Category of a rules validation error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RulesErrorKind {
    /// Referenced a group name that does not exist.
    UnknownGroup,
    /// Two groups share the same name.
    DuplicateGroup,
    /// A count, capacity, or dimension is zero or out of range.
    InvalidCount,
    /// Two or more rules settings conflict or are unsupported together.
    IncompatibleRules,
    /// Exceeded an internal engine limit (pile count, card count, etc.).
    CapacityExceeded,
    /// A field value is otherwise invalid (rank out of range, bad index, etc.).
    InvalidValue,
}

/// Why a [`crate::rules::Rules`] value can't be compiled into a [`crate::Game`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct RulesError {
    /// RFC 6901 JSON Pointer to the offending field (e.g. `"/groups/2/refill_from"`),
    /// or `""` for root-level errors.
    pub path: String,
    /// Machine-readable category of the validation error.
    pub kind: RulesErrorKind,
    /// Human-readable description of what went wrong.
    pub message: String,
}

impl RulesError {
    /// Construct a structured rules validation error at the given RFC 6901 JSON Pointer.
    pub fn at(path: impl Into<String>, kind: RulesErrorKind, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            kind,
            message: message.into(),
        }
    }
}

impl fmt::Display for RulesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.is_empty() {
            write!(f, "invalid rules: {}", self.message)
        } else {
            write!(f, "invalid rules at {}: {}", self.path, self.message)
        }
    }
}

impl std::error::Error for RulesError {}

pub(crate) fn err_at<T>(
    path: impl Into<String>,
    kind: RulesErrorKind,
    msg: impl Into<String>,
) -> Result<T, RulesError> {
    Err(RulesError::at(path, kind, msg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_formats_root_and_pointer_paths() {
        let root = RulesError::at("", RulesErrorKind::InvalidValue, "bad deck");
        assert_eq!(root.to_string(), "invalid rules: bad deck");

        let nested = RulesError::at(
            "/groups/2/refill_from/0",
            RulesErrorKind::UnknownGroup,
            "no group named \"nope\"",
        );
        assert_eq!(
            nested.to_string(),
            "invalid rules at /groups/2/refill_from/0: no group named \"nope\""
        );
    }

    #[test]
    fn serializes_structured_fields() {
        let err = RulesError::at(
            "/groups/0/count",
            RulesErrorKind::InvalidCount,
            "group \"cell\" has no piles",
        );
        let v: serde_json::Value = serde_json::to_value(&err).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "path": "/groups/0/count",
                "kind": "invalid_count",
                "message": "group \"cell\" has no piles",
            })
        );
    }
}
