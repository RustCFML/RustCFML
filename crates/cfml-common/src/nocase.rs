//! Case-insensitive comparisons that do not allocate in the common (ASCII) case.
//!
//! CFML's `*NoCase` builtins compare `to_lowercase()` forms. Doing that inside a
//! scan lowercases (allocates) every element visited, per call. These helpers give
//! the SAME answer as `a.to_lowercase() == b.to_lowercase()` /
//! `a.to_lowercase().contains(&b.to_lowercase())` but skip the allocation when both
//! sides are ASCII.
//!
//! They are exactly equivalent, not "ASCII-only": a non-ASCII character can
//! lowercase to an ASCII one (the Kelvin sign `K` U+212A lowercases to `k`), so a
//! non-ASCII side always takes the allocating path.

use crate::dynamic::CfmlValue;

/// `a.to_lowercase() == b_lower`, where `b_lower == b.to_lowercase()`.
#[inline]
pub fn str_eq_nocase(a: &str, b: &str, b_lower: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(b)
    } else {
        a.to_lowercase() == b_lower
    }
}

/// `a.to_lowercase().contains(b_lower)`, where `b_lower == b.to_lowercase()`.
#[inline]
pub fn str_contains_nocase(a: &str, b: &str, b_lower: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        let (h, n) = (a.as_bytes(), b.as_bytes());
        n.is_empty() || h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
    } else {
        a.to_lowercase().contains(b_lower)
    }
}

impl CfmlValue {
    /// `self.as_string() == target`, borrowing the text of a string value
    /// instead of copying it.
    #[inline]
    pub fn eq_string(&self, target: &str) -> bool {
        match self {
            CfmlValue::String(s) => s.as_str() == target,
            other => other.as_string() == target,
        }
    }

    /// `self.as_string().to_lowercase() == b_lower`, where `b_lower ==
    /// b.to_lowercase()`; allocation-free for an ASCII string value vs ASCII `b`.
    #[inline]
    pub fn eq_string_nocase(&self, b: &str, b_lower: &str) -> bool {
        match self {
            CfmlValue::String(s) => str_eq_nocase(s.as_str(), b, b_lower),
            other => other.as_string().to_lowercase() == b_lower,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLES: &[&str] = &[
        "", "a", "A", "abc", "ABC", "aBc", "abcd", "xabcx", "XABCX", "hello world",
        "\u{212A}", "k", "K", "\u{212A}elvin", "kelvin", "Σ", "σ", "ς", "ΑΣ", "ας", "İ", "i̇",
        "straße", "STRASSE", "ǅ", "ǆ", "日本", "日本語", "é", "É", "e",
    ];

    #[test]
    fn eq_matches_the_allocating_form() {
        for a in SAMPLES {
            for b in SAMPLES {
                assert_eq!(
                    str_eq_nocase(a, b, &b.to_lowercase()),
                    a.to_lowercase() == b.to_lowercase(),
                    "eq {a:?} vs {b:?}"
                );
                let v = CfmlValue::string(a.to_string());
                assert_eq!(
                    v.eq_string_nocase(b, &b.to_lowercase()),
                    a.to_lowercase() == b.to_lowercase(),
                    "value eq {a:?} vs {b:?}"
                );
                assert_eq!(v.eq_string(b), a == b, "case-sensitive {a:?} vs {b:?}");
            }
        }
    }

    #[test]
    fn contains_matches_the_allocating_form() {
        for a in SAMPLES {
            for b in SAMPLES {
                assert_eq!(
                    str_contains_nocase(a, b, &b.to_lowercase()),
                    a.to_lowercase().contains(&b.to_lowercase()),
                    "contains {a:?} vs {b:?}"
                );
            }
        }
    }

    #[test]
    fn non_string_values_keep_their_string_form() {
        assert!(CfmlValue::Int(42).eq_string("42"));
        assert!(CfmlValue::Int(42).eq_string_nocase("42", "42"));
        assert!(!CfmlValue::Int(42).eq_string_nocase("43", "43"));
        assert!(CfmlValue::Bool(true).eq_string_nocase("TRUE", "true"));
    }
}
