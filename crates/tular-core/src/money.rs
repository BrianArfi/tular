/// floor(amount * bp / 10000) using an i128 intermediate.
pub fn bp(amount: i64, bp: i64) -> i64 {
    let v = (amount as i128 * bp as i128).div_euclid(10_000);
    v.clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

fn group(digits: &str, sep: char) -> String {
    let mut out = String::new();
    let n = digits.len();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (n - i).is_multiple_of(3) {
            out.push(sep);
        }
        out.push(c);
    }
    out
}

/// IDR -> "Rp199.000"; other currencies -> "USD 12.50".
pub fn fmt(amount: i64, currency: &str, exponent: u32) -> String {
    let neg = amount < 0;
    let abs = amount.unsigned_abs();
    let scale = 10u64.pow(exponent.min(9));
    let int = abs / scale;
    let frac = abs % scale;
    let sign = if neg { "-" } else { "" };
    if currency.eq_ignore_ascii_case("IDR") {
        let mut s = format!("{sign}Rp{}", group(&int.to_string(), '.'));
        if exponent > 0 {
            s.push_str(&format!(",{:0width$}", frac, width = exponent as usize));
        }
        s
    } else {
        let mut s = format!("{sign}{} {}", currency.to_uppercase(), int);
        if exponent > 0 {
            s.push_str(&format!(".{:0width$}", frac, width = exponent as usize));
        }
        s
    }
}

/// `percent` (basis points) -> "10%" / "12,5%"; `fixed` -> money format.
pub fn fmt_rate(kind: &str, value: i64, currency: &str, exponent: u32) -> String {
    if kind == "percent" {
        let whole = value / 100;
        let frac = value.abs() % 100;
        if frac == 0 {
            format!("{whole}%")
        } else if frac % 10 == 0 {
            format!("{whole},{}%", frac / 10)
        } else {
            format!("{whole},{frac:02}%")
        }
    } else {
        fmt(value, currency, exponent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fmt_idr() {
        assert_eq!(fmt(199_000, "IDR", 0), "Rp199.000");
        assert_eq!(fmt(0, "IDR", 0), "Rp0");
        assert_eq!(fmt(1_234_567, "IDR", 0), "Rp1.234.567");
        assert_eq!(fmt(999, "IDR", 0), "Rp999");
        assert_eq!(fmt(-5_000, "IDR", 0), "-Rp5.000");
    }

    #[test]
    fn fmt_other() {
        assert_eq!(fmt(1250, "USD", 2), "USD 12.50");
        assert_eq!(fmt(5, "usd", 2), "USD 0.05");
        assert_eq!(fmt(300, "JPY", 0), "JPY 300");
    }

    #[test]
    fn bp_floors() {
        assert_eq!(bp(199_000, 1000), 19_900);
        assert_eq!(bp(999, 1000), 99);
        assert_eq!(bp(1, 5000), 0);
        assert_eq!(bp(179_100, 500), 8_955);
        assert_eq!(bp(i64::MAX, 10_000), i64::MAX);
    }

    #[test]
    fn rates() {
        assert_eq!(fmt_rate("percent", 1000, "IDR", 0), "10%");
        assert_eq!(fmt_rate("percent", 1250, "IDR", 0), "12,5%");
        assert_eq!(fmt_rate("percent", 1205, "IDR", 0), "12,05%");
        assert_eq!(fmt_rate("percent", 500, "IDR", 0), "5%");
        assert_eq!(fmt_rate("fixed", 10_000, "IDR", 0), "Rp10.000");
    }
}
