//! Source code position tracking

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Position {
    /// `u32`, not `usize`: a position sits in every token and every syntax-tree
    /// node (twice, start and end), and halving it shrank a big component's
    /// compile-time allocation. No source file reaches 4 billion lines.
    pub line: u32,
    pub column: u32,
    /// 0-based index of the character in the lexed source (a Unicode scalar
    /// index, not a byte offset: the lexer works on `Vec<char>`). It is
    /// relative to the text the lexer was given, so until the tag front-end
    /// parses templates directly it is an offset into the *preprocessed*
    /// script for tag files. This is also the unit the AST functions report
    /// (code points, `mid()`'s unit); convert with a source index to get byte
    /// or UTF-16 offsets. `u32` for the same reason as `line`.
    pub offset: u32,
}

impl Position {
    pub fn new(line: usize, column: usize) -> Self {
        Self { line: line as u32, column: column as u32, offset: 0 }
    }

    pub fn at(line: usize, column: usize, offset: usize) -> Self {
        Self { line: line as u32, column: column as u32, offset: offset as u32 }
    }

    pub fn start() -> Self {
        Self { line: 1, column: 1, offset: 0 }
    }
}

impl Default for Position {
    fn default() -> Self {
        Self::start()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SourceLocation {
    pub start: Position,
    pub end: Position,
}

impl SourceLocation {
    /// The location of code that has no source text: scaffolding a front-end
    /// generates around the program's own statements. Lines are 1-based, so
    /// line 0 cannot be a real position; coverage and line tracking skip it.
    pub const SYNTHETIC: Self = Self {
        start: Position { line: 0, column: 0, offset: 0 },
        end: Position { line: 0, column: 0, offset: 0 },
    };

    pub fn is_synthetic(&self) -> bool {
        self.start.line == 0
    }

    /// The same place, marked as code the front-end invented around a source
    /// construct (a loop's setup, a lock's acquire call): it keeps its line, so
    /// an error raised inside it still reports the tag, but it is not a
    /// statement OF the source and coverage does not count it. The mark is
    /// column 0: real columns are 1-based, so no parsed node carries it.
    pub fn generated(self) -> Self {
        Self { start: Position { column: 0, ..self.start }, end: self.end }
    }

    /// See [`SourceLocation::generated`].
    pub fn is_generated(&self) -> bool {
        self.start.column == 0 && self.start.line != 0
    }

    /// Not a statement of the source: synthetic or generated. Coverage counts
    /// only the rest.
    pub fn is_uncounted(&self) -> bool {
        self.start.column == 0
    }

    pub fn new(start: Position, end: Position) -> Self {
        Self { start, end }
    }

    pub fn merge(self, other: Self) -> Self {
        Self {
            start: self.start,
            end: other.end,
        }
    }
}

impl Default for SourceLocation {
    fn default() -> Self {
        Self {
            start: Position::default(),
            end: Position::default(),
        }
    }
}
