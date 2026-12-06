/// New prefixed id, e.g. `prm_01jf3k...` (ULID, lowercase).
pub fn new_id(prefix: &str) -> String {
    format!(
        "{prefix}_{}",
        ulid::Ulid::generate().to_string().to_lowercase()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_has_prefix_and_is_lowercase_unique() {
        let a = new_id("prm");
        let b = new_id("prm");
        assert!(a.starts_with("prm_"));
        assert_eq!(a, a.to_lowercase());
        assert_ne!(a, b);
        assert_eq!(a.len(), 4 + 26);
    }
}
