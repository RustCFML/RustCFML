//! `CfmStr`: the text of a CFML string value plus a cached *encoding class*.
//!
//! CFML positions count UTF-16 code units while the text stays UTF-8 (see
//! [`crate::utf16`]). Every position BIF therefore needs to know whether a
//! string is ASCII (byte offset == unit offset, O(1) `len`), BMP-only (one
//! `char` == one unit) or *wide* (holds a 4-byte sequence: astral char or
//! lone-surrogate marker, so the unit-aware slow path applies). Deriving that
//! per call is an O(n) scan; this type derives it once per string.
//!
//! The class is a lattice `UNKNOWN < ASCII < BMP < WIDE` kept in a relaxed
//! atomic:
//!
//! * `ASCII`  — every byte is `< 0x80` (exact).
//! * `BMP`    — no 4-byte sequence (an upper bound: an ASCII string may carry it).
//! * `WIDE`   — has a 4-byte sequence (exact).
//! * `UNKNOWN`— not derived yet; [`CfmStr::enc`] scans once and caches.
//!
//! Strings are immutable once built (an in-place append goes through
//! [`CfmStr::into_string`], which hands the text out and drops the flag), so
//! there is nothing to "reset on write": a flag is only ever produced by a
//! scan, by [`Enc::concat`] over flagged parts, or by the substring rules
//! ([`Enc::substring_of`]). `Deref<Target = String>` is read-only; no `&mut
//! String` is exposed.

use std::fmt;
use std::sync::atomic::{AtomicU8, Ordering};

/// Encoding class of a string. Order is the lattice order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[repr(u8)]
pub enum Enc {
    Unknown = 0,
    Ascii = 1,
    Bmp = 2,
    Wide = 3,
}

impl Enc {
    #[inline]
    fn from_u8(v: u8) -> Enc {
        match v {
            1 => Enc::Ascii,
            2 => Enc::Bmp,
            3 => Enc::Wide,
            _ => Enc::Unknown,
        }
    }

    /// Scan `s` and return its exact class (`Ascii`, `Bmp` or `Wide`).
    pub fn scan(s: &str) -> Enc {
        if s.is_ascii() {
            Enc::Ascii
        } else if crate::utf16::has_wide(s) {
            Enc::Wide
        } else {
            Enc::Bmp
        }
    }

    /// Class of `a` followed by `b`: the max when both are known, else unknown.
    /// (`join_seam` can fuse two lone markers into an astral char, but a marker
    /// is already `Wide`, so the result stays `Wide`.)
    #[inline]
    pub fn concat(a: Enc, b: Enc) -> Enc {
        if a == Enc::Unknown || b == Enc::Unknown {
            Enc::Unknown
        } else {
            a.max(b)
        }
    }

    /// Class a substring of a parent of class `self` can claim: ASCII stays
    /// ASCII, BMP stays "no 4-byte" (may be ASCII, never wide), and a substring
    /// of a wide string may have shed every wide char, so it is unknown.
    #[inline]
    pub fn substring_of(self) -> Enc {
        match self {
            Enc::Ascii => Enc::Ascii,
            Enc::Bmp => Enc::Bmp,
            _ => Enc::Unknown,
        }
    }

    /// Class a case-mapped copy can claim: only ASCII is provably preserved.
    #[inline]
    pub fn case_mapped(self) -> Enc {
        if self == Enc::Ascii { Enc::Ascii } else { Enc::Unknown }
    }

    /// Is a claimed class consistent with the text? (`Bmp` is an upper bound.)
    pub fn holds_for(self, s: &str) -> bool {
        match self {
            Enc::Unknown => true,
            Enc::Ascii => s.is_ascii(),
            Enc::Bmp => !crate::utf16::has_wide(s),
            Enc::Wide => crate::utf16::has_wide(s),
        }
    }
}

/// An immutable CFML string with its cached encoding class.
pub struct CfmStr {
    text: String,
    enc: AtomicU8,
}

impl CfmStr {
    /// Class unknown; derived lazily on the first [`enc`](Self::enc).
    #[inline]
    pub fn new(text: String) -> Self {
        CfmStr { text, enc: AtomicU8::new(Enc::Unknown as u8) }
    }

    /// The caller knows `text` is ASCII (checked in debug builds).
    #[inline]
    pub fn from_ascii_known(text: String) -> Self {
        Self::with_enc(text, Enc::Ascii)
    }

    /// Build with a claimed class. The claim must be provable (a scan, the
    /// concat rule, the substring rules); debug builds re-scan and assert.
    #[inline]
    pub fn with_enc(text: String, enc: Enc) -> Self {
        #[cfg(debug_assertions)]
        assert!(enc.holds_for(&text), "CfmStr flag {enc:?} does not hold for {text:?}");
        CfmStr { text, enc: AtomicU8::new(enc as u8) }
    }

    /// Build by scanning now (ingress with a cheap `is_ascii` fast path).
    #[inline]
    pub fn scanned(text: String) -> Self {
        let e = Enc::scan(&text);
        CfmStr { text, enc: AtomicU8::new(e as u8) }
    }

    /// The class if already known; never scans.
    #[inline]
    pub fn enc_hint(&self) -> Enc {
        Enc::from_u8(self.enc.load(Ordering::Relaxed))
    }

    /// The class, derived by one scan and cached when not yet known.
    #[inline]
    pub fn enc(&self) -> Enc {
        let e = self.enc_hint();
        if e != Enc::Unknown {
            #[cfg(debug_assertions)]
            debug_assert!(e.holds_for(&self.text), "stale CfmStr flag {e:?} for {:?}", self.text);
            return e;
        }
        let e = Enc::scan(&self.text);
        self.enc.store(e as u8, Ordering::Relaxed);
        e
    }

    /// True when positions are UTF-16 units that differ from chars.
    #[inline]
    pub fn is_wide(&self) -> bool {
        self.enc() == Enc::Wide
    }

    #[inline]
    pub fn is_ascii_flag(&self) -> bool {
        self.enc() == Enc::Ascii
    }

    #[inline]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The backing `String` (read-only).
    #[inline]
    pub fn text(&self) -> &String {
        &self.text
    }

    /// Move the text out; the flag is dropped with the shell.
    #[inline]
    pub fn into_string(self) -> String {
        self.text
    }
}

impl std::ops::Deref for CfmStr {
    type Target = String;
    #[inline]
    fn deref(&self) -> &String {
        &self.text
    }
}

impl Clone for CfmStr {
    fn clone(&self) -> Self {
        CfmStr { text: self.text.clone(), enc: AtomicU8::new(self.enc.load(Ordering::Relaxed)) }
    }
}

impl Default for CfmStr {
    fn default() -> Self {
        CfmStr::from_ascii_known(String::new())
    }
}

impl From<String> for CfmStr {
    #[inline]
    fn from(s: String) -> Self {
        CfmStr::new(s)
    }
}

impl From<&str> for CfmStr {
    #[inline]
    fn from(s: &str) -> Self {
        CfmStr::new(s.to_string())
    }
}

impl PartialEq for CfmStr {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
    }
}
impl Eq for CfmStr {}

impl PartialEq<String> for CfmStr {
    fn eq(&self, other: &String) -> bool {
        &self.text == other
    }
}
impl PartialEq<str> for CfmStr {
    fn eq(&self, other: &str) -> bool {
        self.text == other
    }
}
impl PartialEq<&str> for CfmStr {
    fn eq(&self, other: &&str) -> bool {
        self.text == *other
    }
}

impl std::hash::Hash for CfmStr {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.text.hash(state)
    }
}

impl PartialOrd for CfmStr {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for CfmStr {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.text.cmp(&other.text)
    }
}

impl fmt::Debug for CfmStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.text, f)
    }
}
impl fmt::Display for CfmStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.text, f)
    }
}

impl AsRef<str> for CfmStr {
    fn as_ref(&self) -> &str {
        &self.text
    }
}
impl std::borrow::Borrow<str> for CfmStr {
    fn borrow(&self) -> &str {
        &self.text
    }
}

impl serde::Serialize for CfmStr {
    fn serialize<S: serde::Serializer>(&self, ser: S) -> Result<S::Ok, S::Error> {
        ser.serialize_str(&self.text)
    }
}

impl<'de> serde::Deserialize<'de> for CfmStr {
    /// The class is not persisted (it is derivable and a stale one would be a
    /// correctness bug): a deserialised string is scanned once.
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        Ok(CfmStr::scanned(String::deserialize(de)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn lazy_scan_caches() {
        let a = CfmStr::new("héllo".into());
        assert_eq!(a.enc_hint(), Enc::Unknown);
        assert_eq!(a.enc(), Enc::Bmp);
        assert_eq!(a.enc_hint(), Enc::Bmp);
        assert_eq!(CfmStr::new("abc".into()).enc(), Enc::Ascii);
        assert_eq!(CfmStr::new("a😀".into()).enc(), Enc::Wide);
        assert_eq!(CfmStr::new(String::new()).enc(), Enc::Ascii);
        // lone-surrogate marker (U+10D800) is wide
        let m = crate::utf16::lone_marker(0xD800).to_string();
        assert_eq!(CfmStr::new(m).enc(), Enc::Wide);
    }

    #[test]
    fn concat_rule() {
        use Enc::*;
        assert_eq!(Enc::concat(Ascii, Ascii), Ascii);
        assert_eq!(Enc::concat(Ascii, Bmp), Bmp);
        assert_eq!(Enc::concat(Bmp, Wide), Wide);
        assert_eq!(Enc::concat(Ascii, Unknown), Unknown);
        assert_eq!(Enc::concat(Unknown, Wide), Unknown);
    }

    #[test]
    fn concat_rule_matches_scan_exhaustively() {
        let samples = ["", "a", "é", "😀", "\u{10D800}", "\u{10DC00}", "xyz", "日本"];
        for a in samples {
            for b in samples {
                let mut joined = String::from(a);
                let seam = joined.len();
                joined.push_str(b);
                crate::utf16::join_seam(&mut joined, seam);
                let claimed = Enc::concat(Enc::scan(a), Enc::scan(b));
                assert!(claimed.holds_for(&joined), "{a:?}+{b:?} claimed {claimed:?}");
                if claimed != Enc::Unknown {
                    assert_eq!(claimed, Enc::scan(&joined), "{a:?}+{b:?}");
                }
            }
        }
    }

    #[test]
    fn substring_rule_is_never_narrower_than_provable() {
        use Enc::*;
        assert_eq!(Ascii.substring_of(), Ascii);
        assert_eq!(Bmp.substring_of(), Bmp);
        assert_eq!(Wide.substring_of(), Unknown);
        assert_eq!(Unknown.substring_of(), Unknown);
        // A BMP parent's substring may be ASCII: Bmp is only an upper bound.
        let parent = CfmStr::new("aé".into());
        assert_eq!(parent.enc(), Bmp);
        let sub = CfmStr::with_enc("a".into(), parent.enc().substring_of());
        assert_eq!(sub.enc(), Bmp);
        // A wide parent's substring can be plain ASCII.
        assert_eq!(Wide.substring_of(), Unknown);
        assert_eq!(Ascii.case_mapped(), Ascii);
        assert_eq!(Bmp.case_mapped(), Unknown);
    }

    #[test]
    #[should_panic]
    #[cfg(debug_assertions)]
    fn wrong_ascii_claim_is_caught_in_debug() {
        let _ = CfmStr::from_ascii_known("é".into());
    }

    #[test]
    #[should_panic]
    #[cfg(debug_assertions)]
    fn wrong_bmp_claim_is_caught_in_debug() {
        let _ = CfmStr::with_enc("😀".into(), Enc::Bmp);
    }

    #[test]
    fn into_string_and_deref() {
        let a = Arc::new(CfmStr::from_ascii_known("abc".into()));
        assert_eq!(a.len(), 3);
        assert_eq!(&**a, "abc");
        let s = Arc::try_unwrap(a).unwrap().into_string();
        assert_eq!(s, "abc");
    }

    #[test]
    fn clone_keeps_flag() {
        let a = CfmStr::scanned("é".into());
        assert_eq!(a.clone().enc_hint(), Enc::Bmp);
    }
}
