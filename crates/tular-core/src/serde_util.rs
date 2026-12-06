//! Serde helpers shared by the patch DTOs.

use serde::{Deserialize, Deserializer};

/// For `Option<Option<T>>` patch fields, together with `#[serde(default)]`:
/// field absent = `None` (no change), JSON `null` = `Some(None)` (clear),
/// a value = `Some(Some(v))` (set).
///
/// ```ignore
/// #[serde(default, deserialize_with = "tular_core::double_option")]
/// pub landing_url: Option<Option<String>>,
/// ```
pub fn double_option<'de, T, D>(de: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(de).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize, Debug, PartialEq)]
    struct P {
        #[serde(default, deserialize_with = "double_option")]
        v: Option<Option<i64>>,
    }

    #[test]
    fn absent_null_value() {
        assert_eq!(serde_json::from_str::<P>("{}").unwrap().v, None);
        assert_eq!(
            serde_json::from_str::<P>(r#"{"v":null}"#).unwrap().v,
            Some(None)
        );
        assert_eq!(
            serde_json::from_str::<P>(r#"{"v":5}"#).unwrap().v,
            Some(Some(5))
        );
    }
}
