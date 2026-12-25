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
use std::sync::{Arc, Weak};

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

    /// Debug-assertion variant of [`holds_for`](Self::holds_for) with a bounded
    /// cost. Texts up to `SAMPLE_FULL_MAX` bytes are checked in full; longer
    /// ones only their first and last `SAMPLE_EDGE` bytes (moved inward to char
    /// boundaries), so a debug build does not rescan a megabyte string on every
    /// concat/`len`/`mid`. A `Wide` claim cannot be refuted from the edges and
    /// passes. Release builds never call this. Unit tests use `holds_for`.
    pub fn holds_for_sampled(self, s: &str) -> bool {
        const SAMPLE_FULL_MAX: usize = 64 * 1024;
        const SAMPLE_EDGE: usize = 4 * 1024;
        if s.len() <= SAMPLE_FULL_MAX {
            return self.holds_for(s);
        }
        if self == Enc::Wide {
            return true;
        }
        let mut head = SAMPLE_EDGE;
        while !s.is_char_boundary(head) {
            head -= 1;
        }
        let mut tail = s.len() - SAMPLE_EDGE;
        while !s.is_char_boundary(tail) {
            tail += 1;
        }
        self.holds_for(&s[..head]) && self.holds_for(&s[tail..])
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
        assert!(enc.holds_for_sampled(&text), "CfmStr flag {enc:?} does not hold for {text:?}");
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
            debug_assert!(e.holds_for_sampled(&self.text), "stale CfmStr flag {e:?} for {:?}", self.text);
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

    /// Append `s`, joining a surrogate pair split across the seam, and carry the
    /// class forward by [`Enc::concat`].
    #[inline]
    fn append(&mut self, s: &str, enc: Enc) {
        crate::utf16::push_joined(&mut self.text, s);
        let joined = Enc::concat(Enc::from_u8(*self.enc.get_mut()), enc);
        #[cfg(debug_assertions)]
        assert!(joined.holds_for_sampled(&self.text), "CfmStr flag {joined:?} does not hold after append");
        *self.enc.get_mut() = joined as u8;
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


/// Handle to a shared [`CfmStr`]; the payload of `CfmlValue::String`.
///
/// It exists to keep the embedder API close to the old `Arc<String>` payload:
/// it derefs straight to `String`, converts from `String`/`&str`/`Cow<str>`/
/// `Arc<String>` and back, and offers the few `Arc` functions embedders used
/// (`try_unwrap`, `ptr_eq`, `as_ptr`) as methods.
#[derive(Clone)]
pub struct CfmString(Arc<CfmStr>);

impl CfmString {
    /// Append in place when nothing else holds this string, reusing both its
    /// buffer and its shell. `false`, with nothing changed, when it is shared.
    #[inline]
    pub fn try_append(&mut self, s: &str, enc: Enc) -> bool {
        match Arc::get_mut(&mut self.0) {
            Some(own) => {
                own.append(s, enc);
                true
            }
            None => false,
        }
    }

    #[inline]
    pub fn new(text: String) -> Self {
        CfmString(Arc::new(CfmStr::new(text)))
    }
    #[inline]
    pub fn with_enc(text: String, enc: Enc) -> Self {
        CfmString(Arc::new(CfmStr::with_enc(text, enc)))
    }
    #[inline]
    pub fn scanned(text: String) -> Self {
        CfmString(Arc::new(CfmStr::scanned(text)))
    }
    #[inline]
    pub fn from_arc(a: Arc<CfmStr>) -> Self {
        CfmString(a)
    }
    #[inline]
    pub fn into_arc(self) -> Arc<CfmStr> {
        self.0
    }
    #[inline]
    pub fn arc(&self) -> &Arc<CfmStr> {
        &self.0
    }
    #[inline]
    pub fn enc(&self) -> Enc {
        self.0.enc()
    }
    #[inline]
    pub fn enc_hint(&self) -> Enc {
        self.0.enc_hint()
    }
    #[inline]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
    #[inline]
    pub fn text(&self) -> &String {
        self.0.text()
    }
    /// The text without a copy when this is the only handle, else `Err(self)`
    /// (the `Arc::try_unwrap` an embedder used on the payload).
    #[inline]
    pub fn try_unwrap(self) -> Result<String, Self> {
        match Arc::try_unwrap(self.0) {
            Ok(c) => Ok(c.into_string()),
            Err(a) => Err(CfmString(a)),
        }
    }
    /// The text: moved out when unique, cloned when shared.
    #[inline]
    pub fn into_string(self) -> String {
        match Arc::try_unwrap(self.0) {
            Ok(c) => c.into_string(),
            Err(a) => a.text().clone(),
        }
    }
    /// `Arc::ptr_eq` on the payload.
    #[inline]
    pub fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    /// The payload's identity pointer (what `Arc::as_ptr(&payload)` was). Not
    /// named `as_ptr` on purpose: `s.as_ptr()` must keep meaning `String::as_ptr`
    /// (the text pointer) through `Deref`, exactly as it did on `Arc<String>`.
    #[inline]
    pub fn identity_ptr(&self) -> *const CfmStr {
        Arc::as_ptr(&self.0)
    }
    #[inline]
    pub fn downgrade(&self) -> Weak<CfmStr> {
        Arc::downgrade(&self.0)
    }
}

impl std::ops::Deref for CfmString {
    type Target = String;
    #[inline]
    fn deref(&self) -> &String {
        self.0.text()
    }
}
impl Default for CfmString {
    fn default() -> Self {
        CfmString(Arc::new(CfmStr::default()))
    }
}
impl From<String> for CfmString {
    #[inline]
    fn from(s: String) -> Self {
        CfmString::new(s)
    }
}
impl From<&str> for CfmString {
    fn from(s: &str) -> Self {
        CfmString::new(s.to_string())
    }
}
impl From<&String> for CfmString {
    fn from(s: &String) -> Self {
        CfmString::new(s.clone())
    }
}
impl From<std::borrow::Cow<'_, str>> for CfmString {
    fn from(s: std::borrow::Cow<'_, str>) -> Self {
        CfmString::new(s.into_owned())
    }
}
impl From<Arc<String>> for CfmString {
    /// No copy when `a` is unique, else a copy; the class starts unknown.
    fn from(a: Arc<String>) -> Self {
        CfmString::new(Arc::try_unwrap(a).unwrap_or_else(|a| (*a).clone()))
    }
}
impl From<CfmStr> for CfmString {
    fn from(c: CfmStr) -> Self {
        CfmString(Arc::new(c))
    }
}
impl From<Arc<CfmStr>> for CfmString {
    fn from(a: Arc<CfmStr>) -> Self {
        CfmString(a)
    }
}
impl From<CfmString> for String {
    fn from(s: CfmString) -> String {
        s.into_string()
    }
}
impl From<CfmString> for Arc<String> {
    /// Copies (or moves when unique); the class is dropped.
    fn from(s: CfmString) -> Arc<String> {
        Arc::new(s.into_string())
    }
}
impl From<CfmString> for Arc<str> {
    fn from(s: CfmString) -> Arc<str> {
        Arc::from(s.as_str())
    }
}
impl From<CfmString> for Box<str> {
    fn from(s: CfmString) -> Box<str> {
        s.into_string().into_boxed_str()
    }
}
impl AsRef<str> for CfmString {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}
impl AsRef<String> for CfmString {
    fn as_ref(&self) -> &String {
        self.text()
    }
}
impl std::borrow::Borrow<str> for CfmString {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}
impl std::borrow::Borrow<String> for CfmString {
    fn borrow(&self) -> &String {
        self.text()
    }
}
impl PartialEq for CfmString {
    fn eq(&self, o: &Self) -> bool {
        self.text() == o.text()
    }
}
impl Eq for CfmString {}
impl PartialEq<str> for CfmString {
    fn eq(&self, o: &str) -> bool {
        self.as_str() == o
    }
}
impl PartialEq<&str> for CfmString {
    fn eq(&self, o: &&str) -> bool {
        self.as_str() == *o
    }
}
impl PartialEq<String> for CfmString {
    fn eq(&self, o: &String) -> bool {
        self.text() == o
    }
}
impl std::hash::Hash for CfmString {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.text().hash(h)
    }
}
impl PartialOrd for CfmString {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for CfmString {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.text().cmp(o.text())
    }
}
impl fmt::Debug for CfmString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.text(), f)
    }
}
impl fmt::Display for CfmString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self.text(), f)
    }
}
impl serde::Serialize for CfmString {
    fn serialize<S: serde::Serializer>(&self, ser: S) -> Result<S::Ok, S::Error> {
        ser.serialize_str(self.as_str())
    }
}
impl<'de> serde::Deserialize<'de> for CfmString {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        Ok(CfmString::scanned(String::deserialize(de)?))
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
    fn sampled_check_bounds_and_edges() {
        let big_ascii = "a".repeat(1 << 20);
        assert!(Enc::Ascii.holds_for_sampled(&big_ascii));
        assert!(Enc::Bmp.holds_for_sampled(&big_ascii));
        // bad byte in the sampled head / tail is detected
        let head_bad = format!("é{}", "a".repeat(100_000));
        assert!(!Enc::Ascii.holds_for_sampled(&head_bad));
        let tail_bad = format!("{}é", "a".repeat(100_000));
        assert!(!Enc::Ascii.holds_for_sampled(&tail_bad));
        let wide_tail = format!("{}😀", "a".repeat(100_000));
        assert!(!Enc::Bmp.holds_for_sampled(&wide_tail));
        // short strings are still checked in full
        assert!(!Enc::Ascii.holds_for_sampled(&format!("{}é{}", "a".repeat(100), "a".repeat(100))));
        // multi-byte chars straddling the 4 KiB edges never panic
        for pad in 0..4 {
            let mid = "a".repeat(70_000);
            let t = format!("{}{}{}{}", "a".repeat(4094 + pad), "日本語".repeat(2000), mid, "é".repeat(3000));
            for e in [Enc::Unknown, Enc::Ascii, Enc::Bmp, Enc::Wide] {
                let _ = e.holds_for_sampled(&t);
            }
            let w = format!("{}{}{}", "😀".repeat(2000), mid, "😀".repeat(2000));
            assert!(Enc::Wide.holds_for_sampled(&w));
            assert!(!Enc::Bmp.holds_for_sampled(&w));
        }
        // a Wide char only in the unsampled middle cannot be seen (documented bound)
        let mid_wide = format!("{}😀{}", "a".repeat(100_000), "a".repeat(100_000));
        assert!(Enc::Bmp.holds_for_sampled(&mid_wide));
        assert!(!Enc::Bmp.holds_for(&mid_wide));
    }

    #[test]
    fn append_in_place_only_when_unshared() {
        let mut s = CfmString::with_enc("a".to_string(), Enc::Ascii);
        let held = s.clone();
        assert!(!s.try_append("b", Enc::Ascii));
        assert_eq!(held.as_str(), "a");
        drop(held);
        assert!(s.try_append("b", Enc::Ascii));
        assert_eq!((s.as_str(), s.enc_hint()), ("ab", Enc::Ascii));
        assert!(s.try_append("é", Enc::Unknown));
        assert_eq!((s.enc_hint(), s.enc()), (Enc::Unknown, Enc::Bmp));
        let halves: Vec<String> = crate::utf16::unit_strings("😀").collect();
        assert!(s.try_append(&halves[0], Enc::Wide) && s.try_append(&halves[1], Enc::Wide));
        assert_eq!((s.as_str(), s.enc()), ("abé😀", Enc::Wide));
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
    fn handle_conversions() {
        let h: CfmString = String::from("abc").into();
        assert_eq!(h, "abc");
        assert_eq!(&**h, "abc");
        let a: CfmString = Arc::new(String::from("x")).into();
        assert_eq!(a.enc_hint(), Enc::Unknown);
        let shared = Arc::new(String::from("shared"));
        let _keep = shared.clone();
        let c: CfmString = shared.into();
        assert_eq!(c.as_str(), "shared");
        let h2 = h.clone();
        assert!(h.ptr_eq(&h2));
        assert!(h.clone().try_unwrap().is_err());
        drop(h2);
        assert_eq!(h.try_unwrap().unwrap(), "abc");
        let w = CfmString::scanned("é".into());
        assert_eq!(w.enc_hint(), Enc::Bmp);
        let back: Arc<String> = w.into();
        assert_eq!(*back, "é");
    }

    #[test]
    fn clone_keeps_flag() {
        let a = CfmStr::scanned("é".into());
        assert_eq!(a.clone().enc_hint(), Enc::Bmp);
    }
}
