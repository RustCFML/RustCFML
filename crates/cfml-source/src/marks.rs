//! Source marks: in-band position markers a front end plants in the script it
//! generates, so the lexer can report positions in the original template.

/// Opens a source mark. A private-use char: it cannot appear in source the
/// preprocessor reads without the lexer already treating it as a mark.
pub const MARK_START: char = '\u{E000}';
/// Closes a source mark.
pub const MARK_END: char = '\u{E001}';
