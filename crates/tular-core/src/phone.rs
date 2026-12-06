/// Normalize a phone number to digits only in international form (Indonesia default).
/// "08.." -> "628..", "+62.." -> "62..", "8.." -> "628..". Fewer than 8 digits -> None.
pub fn normalize(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() < 8 || digits.len() > 16 {
        return None;
    }
    let out = if let Some(rest) = digits.strip_prefix("00") {
        rest.to_string()
    } else if let Some(rest) = digits.strip_prefix('0') {
        format!("62{rest}")
    } else if digits.starts_with('8') {
        format!("62{digits}")
    } else {
        digits
    };
    if out.len() < 8 || out.len() > 16 {
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::normalize;

    #[test]
    fn local_formats() {
        assert_eq!(
            normalize("0812-3456-7890").as_deref(),
            Some("6281234567890")
        );
        assert_eq!(
            normalize("+62 812 3456 7890").as_deref(),
            Some("6281234567890")
        );
        assert_eq!(normalize("6281234567890").as_deref(), Some("6281234567890"));
        assert_eq!(normalize("81234567890").as_deref(), Some("6281234567890"));
        assert_eq!(
            normalize("(0812) 3456.7890").as_deref(),
            Some("6281234567890")
        );
    }

    #[test]
    fn international_kept() {
        assert_eq!(normalize("+1 415 555 2671").as_deref(), Some("14155552671"));
        assert_eq!(
            normalize("0044 20 7946 0958").as_deref(),
            Some("442079460958")
        );
    }

    #[test]
    fn rejects_short_or_junk() {
        assert_eq!(normalize(""), None);
        assert_eq!(normalize("abc"), None);
        assert_eq!(normalize("0812345"), None);
        assert_eq!(normalize("12345678901234567890"), None);
    }
}
