//! Source marks: in-band position markers a front end plants in the script it
//! generates, so the lexer can report positions in the original template.

/// Opens a source mark. A Unicode NONCHARACTER (U+FDD0..U+FDEF are reserved for
/// internal use and are not valid in text exchange), so real template text does
/// not carry it; [`neutralize_marks`] replaces it in any source the marked entry
/// points read, so source can never forge a mark.
pub const MARK_START: char = '\u{FDD0}';
/// Closes a source mark.
pub const MARK_END: char = '\u{FDD1}';
/// Stands in for a template element's body while the lowering builds a wrapper.
pub const BODY_MARK: char = '\u{FDD2}';

/// `source` with the characters this module uses as in-band markers replaced by
/// U+FFFD (one char for one char, so offsets are unchanged).
pub fn neutralize_marks(source: &str) -> std::borrow::Cow<'_, str> {
    if source.contains([MARK_START, MARK_END, BODY_MARK]) {
        std::borrow::Cow::Owned(
            source.chars().map(|c| if matches!(c, MARK_START | MARK_END | BODY_MARK) { '\u{FFFD}' } else { c }).collect(),
        )
    } else {
        std::borrow::Cow::Borrowed(source)
    }
}
