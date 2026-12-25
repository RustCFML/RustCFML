//! UTF-16 code-unit semantics on top of Rust's UTF-8 `String`.
//!
//! A CFML string is a Java `String`: a sequence of UTF-16 code units. Every
//! position-based function (`len`, `mid`, `find`, ...) counts those units, so a
//! character above U+FFFF counts as two, and a string may hold a *lone*
//! surrogate half, which a Rust `String` cannot represent.
//!
//! Representation (documented in `docs/known-issues.md`):
//!
//! * Strings stay UTF-8. For text without a 4-byte sequence (ASCII and all of
//!   the BMP) one `char` is one code unit, so every existing fast path is
//!   untouched; [`has_wide`] is the single cheap test that routes a string to
//!   the unit-aware slow path.
//! * A lone surrogate `U+D800..=U+DFFF` is stored as the private-use scalar
//!   `U+10D800..=U+10DFFF` (`unit + 0x100000`), a "marker". A marker counts as
//!   ONE unit. A high marker immediately followed by a low marker is joined
//!   into the real astral character wherever strings are concatenated (see
//!   [`join_seam`]) and wherever units are re-assembled ([`from_units`]).
//! * On the way out (files, HTTP, charset encoders) a marker is written as `?`,
//!   which is what Java's encoders do for an unpaired surrogate
//!   ([`lossy_java`]).
//!
//! The only collision is a genuine private-use character in
//! `U+10D800..=U+10DFFF`, which then reads as a lone surrogate.

use std::borrow::Cow;
use std::cmp::Ordering;

const MARKER_OFFSET: u32 = 0x100000;
const MARKER_LO: u32 = 0x10D800;
const MARKER_HI: u32 = 0x10DFFF;

/// The scalar standing in for the lone surrogate `unit` (`0xD800..=0xDFFF`).
#[inline]
pub fn lone_marker(unit: u16) -> char {
    debug_assert!((0xD800..=0xDFFF).contains(&unit));
    char::from_u32(unit as u32 + MARKER_OFFSET).unwrap_or('\u{FFFD}')
}

/// The lone surrogate unit a marker scalar stands for.
#[inline]
pub fn marker_unit(c: char) -> Option<u16> {
    let u = c as u32;
    if (MARKER_LO..=MARKER_HI).contains(&u) {
        Some((u - MARKER_OFFSET) as u16)
    } else {
        None
    }
}

/// True when `s` has a 4-byte UTF-8 sequence, i.e. when its code-unit
/// positions can differ from its char positions (astral char or marker).
///
/// The common answer is "no" after scanning the whole string, so this is a
/// word-at-a-time check (a byte is a 4-byte lead byte when its top four bits
/// are all set) rather than `bytes().any(..)`, which is ~8x slower.
#[inline]
pub fn has_wide(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 4 {
        return false;
    }
    let mut chunks = b.chunks_exact(8);
    let mut acc = 0u64;
    for c in &mut chunks {
        let w = u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]);
        acc |= w & (w << 1) & (w << 2) & (w << 3);
    }
    acc & 0x8080_8080_8080_8080 != 0 || chunks.remainder().iter().any(|&x| x >= 0xF0)
}

/// Number of chars (bytes that are not UTF-8 continuation bytes): the length of
/// a string known to have no 4-byte sequence, where chars are code units.
pub fn char_count(s: &str) -> usize {
    let mut n = 0usize;
    for block in s.as_bytes().chunks(255) {
        let mut c = 0u8;
        for &b in block {
            c += ((b as i8) >= -0x40) as u8;
        }
        n += c as usize;
    }
    n
}

/// Length in UTF-16 code units.
pub fn unit_len(s: &str) -> usize {
    // One SIMD-friendly pass: count chars (bytes that are not UTF-8 continuation
    // bytes) and 4-byte lead bytes together, with u8 accumulators over blocks of
    // 255 bytes so they cannot overflow and the compiler vectorises the inner loop.
    let mut n = 0usize;
    let mut lead4 = 0usize;
    for block in s.as_bytes().chunks(255) {
        let mut c = 0u8;
        let mut l = 0u8;
        for &b in block {
            c += ((b as i8) >= -0x40) as u8;
            l += (b >= 0xF0) as u8;
        }
        n += c as usize;
        lead4 += l as usize;
    }
    if lead4 == 0 {
        return n;
    }
    n + s.chars().filter(|c| (*c as u32) >= 0x10000 && marker_unit(*c).is_none()).count()
}

/// Byte offset of UTF-16 unit index `unit` (clamped to the end). An index that
/// falls between the two halves of an astral char rounds up past that char.
pub fn unit_to_byte(s: &str, unit: usize) -> usize {
    if !has_wide(s) {
        return s.chars().take(unit).map(char::len_utf8).sum();
    }
    let mut u = 0usize;
    for (b, c) in s.char_indices() {
        if u >= unit {
            return b;
        }
        u += if marker_unit(c).is_none() && (c as u32) >= 0x10000 { 2 } else { 1 };
    }
    s.len()
}

/// The string as UTF-16 code units (astral chars as pairs, markers as the
/// lone unit they stand for).
pub fn to_units(s: &str) -> Vec<u16> {
    let mut out = Vec::with_capacity(s.len());
    for c in s.chars() {
        if let Some(u) = marker_unit(c) {
            out.push(u);
        } else {
            let mut buf = [0u16; 2];
            out.extend_from_slice(c.encode_utf16(&mut buf));
        }
    }
    out
}

/// Re-assemble code units into a string: a valid pair becomes the astral
/// char, an unpaired half becomes its marker.
pub fn from_units(units: &[u16]) -> String {
    let mut out = String::with_capacity(units.len());
    let mut i = 0;
    while i < units.len() {
        let u = units[i];
        if (0xD800..=0xDBFF).contains(&u) {
            if let Some(&l) = units.get(i + 1) {
                if (0xDC00..=0xDFFF).contains(&l) {
                    let cp = 0x10000 + (((u as u32) - 0xD800) << 10) + ((l as u32) - 0xDC00);
                    out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                    i += 2;
                    continue;
                }
            }
            out.push(lone_marker(u));
        } else if (0xDC00..=0xDFFF).contains(&u) {
            out.push(lone_marker(u));
        } else {
            out.push(char::from_u32(u as u32).unwrap_or('\u{FFFD}'));
        }
        i += 1;
    }
    out
}

/// The first code unit of `s` (0 when empty).
pub fn first_unit(s: &str) -> u32 {
    match s.chars().next() {
        None => 0,
        Some(c) => {
            if let Some(u) = marker_unit(c) {
                u as u32
            } else if (c as u32) >= 0x10000 {
                let mut buf = [0u16; 2];
                c.encode_utf16(&mut buf);
                buf[0] as u32
            } else {
                c as u32
            }
        }
    }
}

/// `s` as seen by Java's encoders: every lone surrogate marker becomes `?`.
#[inline]
pub fn lossy_java(s: &str) -> Cow<'_, str> {
    if !has_wide(s) || !s.chars().any(|c| marker_unit(c).is_some()) {
        return Cow::Borrowed(s);
    }
    Cow::Owned(s.chars().map(|c| if marker_unit(c).is_some() { '?' } else { c }).collect())
}

/// After `tail` was appended to `out` at byte offset `seam`, join a high
/// marker ending before the seam with a low marker starting at it.
#[inline]
pub fn join_seam(out: &mut String, seam: usize) {
    let b = out.as_bytes();
    if seam < 4 || seam + 4 > b.len() || b[seam - 4] != 0xF4 || b[seam] != 0xF4 {
        return;
    }
    let hi = out[seam - 4..seam].chars().next().and_then(marker_unit);
    let lo = out[seam..seam + 4].chars().next().and_then(marker_unit);
    if let (Some(h), Some(l)) = (hi, lo) {
        if (0xD800..=0xDBFF).contains(&h) && (0xDC00..=0xDFFF).contains(&l) {
            let cp = 0x10000 + (((h as u32) - 0xD800) << 10) + ((l as u32) - 0xDC00);
            if let Some(c) = char::from_u32(cp) {
                let mut buf = [0u8; 4];
                out.replace_range(seam - 4..seam + 4, c.encode_utf8(&mut buf));
            }
        }
    }
}

/// `a + b`, joining a surrogate pair split across the seam.
pub fn concat(a: &str, b: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len());
    out.push_str(a);
    out.push_str(b);
    join_seam(&mut out, a.len());
    out
}

/// Append `s` to `out`, joining a surrogate pair split across the seam. Two
/// byte tests more than `push_str` when there is nothing to join.
#[inline]
pub fn push_joined(out: &mut String, s: &str) {
    let seam = out.len();
    out.push_str(s);
    join_seam(out, seam);
}

/// `parts.join(delim)`, joining surrogate pairs split across the seams.
pub fn join<S: AsRef<str> + std::borrow::Borrow<str>>(parts: &[S], delim: &str) -> String {
    let out = parts.join(delim);
    // Halves are rare: one scan of the result beats a test at every seam.
    if !has_wide(&out) || !out.chars().any(|c| marker_unit(c).is_some()) {
        return out;
    }
    let mut out = String::with_capacity(out.len());
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            push_joined(&mut out, delim);
        }
        push_joined(&mut out, p.as_ref());
    }
    out
}

/// The bytes Java's UTF-8 encoder writes for `s`: use this wherever text leaves
/// the engine as bytes, so a lone surrogate marker never does.
pub fn java_bytes(s: String) -> Vec<u8> {
    if let Cow::Owned(lossy) = lossy_java(&s) {
        return lossy.into_bytes();
    }
    s.into_bytes()
}

/// Each code unit of `s` as a string of its own, in order: an astral character
/// yields its two halves.
pub fn unit_strings(s: &str) -> impl Iterator<Item = String> + '_ {
    s.chars().flat_map(|c| {
        let mut buf = [0u16; 2];
        let halves = if (c as u32) >= 0x10000 && marker_unit(c).is_none() {
            c.encode_utf16(&mut buf);
            [Some(lone_marker(buf[0])), Some(lone_marker(buf[1]))]
        } else {
            [Some(c), None]
        };
        halves.into_iter().flatten().map(String::from)
    })
}

/// The code unit at 0-based index `unit`, as a string of its own.
pub fn unit_at(s: &str, unit: usize) -> Option<String> {
    if !has_wide(s) {
        return s.chars().nth(unit).map(String::from);
    }
    unit_strings(s).nth(unit)
}

/// Java `String.compareTo` ordering (by UTF-16 code unit).
pub fn cmp_units(a: &str, b: &str) -> Ordering {
    if !has_wide(a) && !has_wide(b) {
        // Without a 4-byte char, UTF-8 byte order equals code-unit order.
        return a.cmp(b);
    }
    to_units(a).cmp(&to_units(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves_rejoin_and_units_split() {
        let s = "a😀b";
        let units: Vec<String> = unit_strings(s).collect();
        assert_eq!(units.len(), 4);
        assert_eq!(join(&units, ""), s);
        assert_eq!(join(&units[1..3], ","), format!("{},{}", units[1], units[2]));
        for (i, u) in units.iter().enumerate() {
            assert_eq!(unit_at(s, i).as_ref(), Some(u));
        }
        assert_eq!(unit_at(s, 4), None);
        assert_eq!(unit_at("aé", 1).as_deref(), Some("é"));
        let mut out = String::new();
        units.iter().for_each(|u| push_joined(&mut out, u));
        assert_eq!(out, s);
        assert_eq!(java_bytes(units[1].clone()), b"?");
        assert_eq!(java_bytes(s.to_string()), s.as_bytes());
    }

    #[test]
    fn wide_detection() {
        assert!(!has_wide(&"abc\u{e9}\u{20ac}".repeat(40)));
        assert!(has_wide(&format!("{}\u{1F600}", "x".repeat(37))));
        assert!(has_wide(&format!("\u{1F600}{}", "x".repeat(37))));
        assert!(has_wide("ab\u{1F600}"));
        assert!(has_wide(&lone_marker(0xDC00).to_string()));
        assert!(!has_wide("abc"));
    }

    #[test]
    fn lengths() {
        assert_eq!(unit_len("a\u{1F600}b"), 4);
        assert_eq!(unit_len("caf\u{e9}"), 4);
        assert_eq!(unit_len(&lone_marker(0xD83D).to_string()), 1);
    }

    #[test]
    fn round_trip_and_join() {
        let hi = lone_marker(0xD83D).to_string();
        let lo = lone_marker(0xDE00).to_string();
        assert_eq!(concat(&hi, &lo), "\u{1F600}");
        assert_eq!(from_units(&[0xD83D]), hi);
        assert_eq!(from_units(&[0xD83D, 0xDE00]), "\u{1F600}");
        assert_eq!(to_units("a\u{1F600}"), vec![0x61, 0xD83D, 0xDE00]);
        assert_eq!(lossy_java(&hi), "?");
        assert_eq!(first_unit("\u{1F600}"), 0xD83D);
    }
}
