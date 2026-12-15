//! Shared pieces of the record types: the unknown-field bag and the null-aware optional.

use serde_json::{Map, Value};

/// Fields a record's type does not name, kept in the order read and written back, so an older reader never
/// drops a newer writer's field.
pub type Extra = Map<String, Value>;

/// `Option<Option<T>>` for a field that is absent, `null` or a value (`exit?: number | null`).
/// Use as `#[serde(default, skip_serializing_if = "Option::is_none", with = "nullable")]`.
pub mod nullable {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    /// Absent is the outer `None`; `null` is `Some(None)`.
    ///
    /// # Errors
    /// The inner value does not deserialize as `T`.
    pub fn deserialize<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
    where
        D: Deserializer<'de>,
        T: Deserialize<'de>,
    {
        Option::<T>::deserialize(deserializer).map(Some)
    }

    /// Writes the inner value, or `null`; the caller skips the outer `None`.
    ///
    /// # Errors
    /// The serializer fails.
    pub fn serialize<S, T>(value: &Option<Option<T>>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
        T: Serialize,
    {
        match value {
            Some(inner) => inner.serialize(serializer),
            None => serializer.serialize_none(),
        }
    }
}
