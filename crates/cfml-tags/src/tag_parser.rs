//! What the tag front-end (`tag_ast`) shares with nothing else: the helpers under
//! it. No tag is lowered to script text any more; `tag_ast` builds every node
//! itself (the iterating shells, `<cfloop>` and `<cfoutput query=...>`, through
//! the constructors of `tag_build.rs`).
//!
//! What lives here: attribute reading (`parse_tag_attributes*`), attribute values
//! as expressions (`format_attr_value`, `strip_hashes`), tag and element extents
//! (`find_tag_end`, `find_closing_tag`), the source marks that give the script
//! parser a position inside the template, the `<cfimport>`/TLD registry, and the
//! plain-tag argument builders (`cffile_parts`, `cfinvoke_parts`,
//! `cfquery_plain_parts`, ...).
//!
//! Script with ```` ``` ```` tag islands is read by `tag_ast::parse_script`.

use cfml_source::lowering::*;
pub use cfml_source::scan::FENCE;
pub(crate) use cfml_source::scan::script_end;
pub(crate) use cfml_source::scan::*;
use std::cell::RefCell;
use std::collections::HashMap;

// TLD cache: prefix → (tag-name → file-name) parsed from .tld files.
thread_local! {
    /// prefix -> (tag name -> tag file), from the `.tld` files of the taglibs
    /// imported by the template being compiled. Reset per compile: it used to
    /// live for the whole thread, so a later template importing the same
    /// prefix picked up an earlier template's tag mapping.
    static TLD_CACHE: RefCell<HashMap<String, HashMap<String, String>>> = RefCell::new(HashMap::new());
    /// Directory of the template being compiled, when the caller knows it.
    /// A relative `<cfimport taglib=...>` is resolved against it, like the
    /// runtime resolves the emitted custom-tag path.
    static SOURCE_DIR: RefCell<Option<std::path::PathBuf>> = RefCell::new(None);
    /// Set while a source is parsed only to be described (`astFromString`/`astFromPath`):
    /// `<cfimport>` then records its prefix but never opens the taglib directory.
    static NO_TAGLIB_READS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `f` with `<cfimport taglib=...>` unable to read the taglib's `.tld` files from disk.
///
/// A parse that only describes a source must not touch the file system: the taglib path comes from
/// the source, and the read goes through `std::fs`, outside the sandbox and the virtual file system
/// the engine's own file functions honour. Tags of an imported prefix are then described by name.
pub fn without_taglib_reads<T>(f: impl FnOnce() -> T) -> T {
    let prev = NO_TAGLIB_READS.with(|c| c.replace(true));
    let out = f();
    NO_TAGLIB_READS.with(|c| c.set(prev));
    out
}

/// Parse a .tld file and return tag-name → file-name mapping.
fn parse_tld_file(tld_path: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let content = match std::fs::read_to_string(tld_path) {
        Ok(c) => c,
        Err(_) => return map,
    };
    // Best-effort parsing: find <tag><name>foo</name></tag> blocks
    // and optional <tag-class> or <tag-file> elements
    // ASCII folding keeps byte offsets, so positions found in `lower` can slice
    // `content`. A full Unicode lowercase shifts them past any `İ`.
    let lower = content.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut pos = 0;
    while pos < bytes.len() {
        if let Some(tag_start) = lower[pos..].find("<tag>") {
            let abs_start = pos + tag_start;
            if let Some(tag_end) = lower[abs_start..].find("</tag>") {
                let block = &content[abs_start..abs_start + tag_end + 6];
                let block_lower = block.to_ascii_lowercase();
                // Extract <name>
                let name = extract_tld_element(&block_lower, block, "name");
                if let Some(tag_name) = name {
                    // Extract optional <tag-file>
                    let file = extract_tld_element(&block_lower, block, "tag-file")
                        .unwrap_or_else(|| format!("{}.cfm", tag_name));
                    map.insert(tag_name.to_lowercase(), file);
                }
                pos = abs_start + tag_end + 6;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    map
}

/// Extract text content of a simple XML element from a TLD block.
fn extract_tld_element(block_lower: &str, block_orig: &str, element: &str) -> Option<String> {
    let open = format!("<{}>", element);
    let close = format!("</{}>", element);
    if let Some(start) = block_lower.find(&open) {
        if let Some(end) = block_lower[start..].find(&close) {
            let text = &block_orig[start + open.len()..start + end];
            return Some(text.trim().to_string());
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Source marks
//
// The preprocessor rewrites a template into longer CFScript, so a position in
// the script is not a position in the file. When marks are on, it plants
// `MARK_START <mode> line:col:offset MARK_END` between the pieces it emits. The
// lexer strips them (also inside string literals) and reports positions from
// the most recent mark:
//   `F` (freeze)  — every char until the next mark sits at that position. Used
//                   for generated code, which has no source text of its own.
//   `R` (resume)  — counting continues from that position. Used for text that
//                   is the original source (a `<cfscript>` body).
// A mark is a statement-boundary tool; it makes positions exact at tag
// granularity, not inside an expression of a tag attribute. Offsets are char
// indices into the (BOM-stripped) top-level source.
// ---------------------------------------------------------------------------

pub use cfml_source::marks::{neutralize_marks, BODY_MARK, MARK_END, MARK_START};

thread_local! {
    /// Whether the conversion in progress plants marks.
    static MARKS_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Char index at which each line of the top-level source starts.
    static LINE_STARTS: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

/// A source mark for offset `off` of the top-level source.
pub(crate) fn mark_abs(mode: char, off: usize) -> String {
    if !MARKS_ON.with(|m| m.get()) {
        return String::new();
    }
    let (line, col) = LINE_STARTS.with(|ls| {
        let ls = ls.borrow();
        let idx = ls.partition_point(|&s| s <= off).max(1);
        (idx, off - ls[idx - 1] + 1)
    });
    format!("{MARK_START}{mode}{line}:{col}:{off}{MARK_END}")
}

/// Where each line of `source` starts, counted as the lexer counts: a line
/// ends at LF, or at a CR that is not followed by LF.
fn line_starts_of(source: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    let mut it = source.chars().enumerate().peekable();
    while let Some((i, c)) = it.next() {
        if c == '\n' || (c == '\r' && it.peek().map(|&(_, n)| n) != Some('\n')) {
            starts.push(i + 1);
        }
    }
    starts
}

/// Run `f` with source marks on for `source` (the text `f` converts).
fn with_marks<T>(source: &str, f: impl FnOnce() -> T) -> T {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let prev = MARKS_ON.with(|m| m.replace(true));
    let prev_lines = LINE_STARTS.with(|l| std::mem::replace(&mut *l.borrow_mut(), line_starts_of(source)));
    let out = f();
    MARKS_ON.with(|m| m.set(prev));
    LINE_STARTS.with(|l| *l.borrow_mut() = prev_lines);
    out
}

/// Everything the tag front-end needs from the preprocessor, for one template:
/// runs `f` with the preprocessor's per-conversion state reset, source marks on
/// and relative `<cfimport>`/`<cfinclude>` paths resolving against `path`.
pub(crate) fn frontend_session<T>(source: &str, path: &str, f: impl FnOnce() -> T) -> T {
    TLD_CACHE.with(|c| c.borrow_mut().clear());
    FRONTEND_IMPORTS.with(|m| m.borrow_mut().clear());
    TXN_TAG_DEPTH.with(|d| d.set(0));
    let dir = std::path::Path::new(path).parent().map(|p| p.to_path_buf());
    SOURCE_DIR.with(|d| *d.borrow_mut() = dir);
    let out = with_marks(source, f);
    SOURCE_DIR.with(|d| *d.borrow_mut() = None);
    out
}


thread_local! {
    /// `<cfimport prefix=... taglib=...>` mappings of the template being converted
    /// by the tag front-end.
    static FRONTEND_IMPORTS: std::cell::RefCell<HashMap<String, String>> = std::cell::RefCell::new(HashMap::new());
}

/// Whether the tag at `pos` is `<prefix:name` or `</prefix:name` of an imported prefix.
pub(crate) fn is_imported_tag_at(chars: &[char], pos: usize, len: usize) -> bool {
    FRONTEND_IMPORTS.with(|m| {
        let m = m.borrow();
        !m.is_empty() && is_import_tag_start(chars, pos, len, &m)
    })
}

/// Location of chars `start..end` of the template being converted.
pub(crate) fn location_of(start: usize, end: usize) -> cfml_source::position::SourceLocation {
    use cfml_source::position::{Position, SourceLocation};
    LINE_STARTS.with(|ls| {
        let ls = ls.borrow();
        let at = |off: usize| {
            let idx = ls.partition_point(|&s| s <= off).max(1);
            Position::at(idx, off - ls[idx - 1] + 1, off)
        };
        SourceLocation::new(at(start), at(end))
    })
}

/// `script` without its source marks, for display.
pub fn strip_source_marks(script: &str) -> String {
    let mut out = String::with_capacity(script.len());
    let mut in_mark = false;
    for c in script.chars() {
        match c {
            MARK_START => in_mark = true,
            MARK_END => in_mark = false,
            _ if !in_mark => out.push(c),
            _ => {}
        }
    }
    out
}

/// Check if source contains CFML tags or CFML comments
pub fn has_cfml_tags(source: &str) -> bool {
    // Scan for a real CFML tag — `<cf...>`, `</cf...>`, or a `<!--- --->`
    // comment — while skipping CFScript comments (`/* */`, `//`) and quoted
    // strings. A `<cf...>` that appears ONLY inside a script comment or string
    // (e.g. a doc comment in a script-component body, issue #69) must NOT force
    // the whole file through the template tag preprocessor, which would mangle
    // the component into __writeText() echoes. Template extensions (.cfm/.css/
    // …) are tag-parsed unconditionally by callers regardless of this result,
    // so skipping script comments/strings here only affects script files (.cfc).
    let b = source.as_bytes();
    let n = b.len();
    // `<cf` / `</cf` at byte i, case-insensitive on the c/f.
    let is_cf_at = |i: usize| -> bool {
        if i + 2 >= n || b[i] != b'<' {
            return false;
        }
        let (c1, c2) = if b[i + 1] == b'/' {
            if i + 3 >= n {
                return false;
            }
            (b[i + 2], b[i + 3])
        } else {
            (b[i + 1], b[i + 2])
        };
        c1.eq_ignore_ascii_case(&b'c') && c2.eq_ignore_ascii_case(&b'f')
    };
    let mut i = 0;
    while i < n {
        let c = b[i];
        // Tags inside a script island do not make the enclosing CFC a template.
        // An unclosed fence is literal text (a template may contain stray
        // backticks), so keep scanning after it rather than skipping the file.
        if b[i..].starts_with(FENCE.as_bytes()) {
            i = tag_island_end(source, i + FENCE.len(), 0)
                .map_or(i + FENCE.len(), |end| end + FENCE.len());
            continue;
        }
        // Block comment /* ... */
        if c == b'/' && i + 1 < n && b[i + 1] == b'*' {
            i += 2;
            while i + 1 < n && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        // Line comment // ... to end of line
        if c == b'/' && i + 1 < n && b[i + 1] == b'/' {
            i += 2;
            while i < n && !matches!(b[i], b'\n' | b'\r') {
                i += 1;
            }
            continue;
        }
        // Quoted string ("" / '' escape by doubling the quote)
        if c == b'"' || c == b'\'' {
            i += 1;
            while i < n {
                if b[i] == c {
                    if i + 1 < n && b[i + 1] == c {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        // A `<!--- --->` CFML comment must NOT force tag mode. It is a valid
        // comment inside a script-based `.cfc` body (Preside preside-objects
        // use `<!--- properties --->` markers), and the CFScript lexer strips
        // it. Skip the whole comment so neither it, nor a `<cf...>` tag that is
        // commented out *inside* it, triggers tag preprocessing.
        if c == b'<'
            && i + 4 < n
            && b[i + 1] == b'!'
            && b[i + 2] == b'-'
            && b[i + 3] == b'-'
            && b[i + 4] == b'-'
        {
            // CFML comments nest — track depth so an inner `<!--- … --->` does
            // not end the outer comment early (which could expose a commented-out
            // `<cf…>` and wrongly force tag mode).
            i += 5;
            let mut depth = 1usize;
            while i < n && depth > 0 {
                if i + 4 < n
                    && b[i] == b'<'
                    && b[i + 1] == b'!'
                    && b[i + 2] == b'-'
                    && b[i + 3] == b'-'
                    && b[i + 4] == b'-'
                {
                    depth += 1;
                    i += 5;
                } else if i + 3 < n && b[i] == b'-' && b[i + 1] == b'-' && b[i + 2] == b'-' && b[i + 3] == b'>' {
                    depth -= 1;
                    i += 4;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if c == b'<' && is_cf_at(i) {
            return true;
        }
        i += 1;
    }
    false
}

thread_local! {
    /// Active `<cfoutput encodeFor="...">` encodings, innermost last.
    ///
    /// `encodeFor` is an XSS control: every `#expr#` interpolated inside the tag
    /// body is passed through `encodeFor(type, value)`. It was parsed and then
    /// dropped — the attribute appeared nowhere in the workspace — so pages that
    /// asked for auto-encoding emitted raw, unescaped markup and the protection
    /// silently did not exist.
    ///
    /// A stack rather than a single value so nested tags inherit the enclosing
    /// encoding (verified on Lucee 7.0.4: `#x#` inside a `<cfif>` nested in an
    /// `encodeFor` body IS encoded), and so an inner `<cfoutput>` restores the
    /// outer encoding when it closes.
    static ENCODE_FOR: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Enter / leave a `<cfoutput encodeFor=…>` region.
pub(crate) fn push_encode_for(kind: String) {
    ENCODE_FOR.with(|e| e.borrow_mut().push(kind));
}

pub(crate) fn pop_encode_for() {
    ENCODE_FOR.with(|e| {
        e.borrow_mut().pop();
    });
}

/// The innermost active `encodeFor` type, if any.
pub(crate) fn current_encode_for() -> Option<String> {
    ENCODE_FOR.with(|e| e.borrow().last().cloned())
}

thread_local! {
    /// How many `<cftransaction>` blocks enclose the tag being converted —
    /// Lucee's "has an ancestor transaction tag" test, which makes a nested
    /// cftransaction with an `action` attribute bodyless.
    static TXN_TAG_DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether a `<cftransaction>` encloses the tag being read.
pub(crate) fn in_txn_tag() -> bool {
    TXN_TAG_DEPTH.with(|d| d.get()) > 0
}

/// First `<cfquery>` opening tag in `body` (for its datasource), as written.
pub(crate) fn first_cfquery_open(body: &str) -> Option<String> {
    // ASCII-only lowering keeps every byte offset of `body` (a full Unicode
    // lowering does not: `İ` grows and `ẞ` shrinks, so its offsets landed inside
    // a character of `body`, or past its end, and sliced it).
    let lower = body.to_ascii_lowercase();
    let pos = lower.find("<cfquery")?;
    let chars: Vec<char> = body.chars().collect();
    let byte_to_char = body[..pos].chars().count();
    let end = find_tag_end(&chars, byte_to_char + 8, chars.len());
    Some(chars[byte_to_char..end].iter().collect())
}

/// Guard that decrements [`TXN_TAG_DEPTH`] however the body conversion exits.
pub(crate) struct TxnTagGuard;

impl TxnTagGuard {
    pub(crate) fn enter() -> Self {
        TXN_TAG_DEPTH.with(|d| d.set(d.get() + 1));
        TxnTagGuard
    }
}

impl Drop for TxnTagGuard {
    fn drop(&mut self) {
        TXN_TAG_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}


/// Check if chars at pos start an import prefix tag: <prefix:tagname> or </prefix:tagname>
fn is_import_tag_start(chars: &[char], pos: usize, len: usize, imports: &std::collections::HashMap<String, String>) -> bool {
    let name_start = if pos + 1 < len && chars[pos + 1] == '/' { pos + 2 } else { pos + 1 };
    // Read prefix (alphanumeric until :)
    let mut end = name_start;
    while end < len && (chars[end].is_alphanumeric() || chars[end] == '_') {
        end += 1;
    }
    if end >= len || chars[end] != ':' || end == name_start {
        return false;
    }
    // Check there's a tag name after the colon
    if end + 1 >= len || !chars[end + 1].is_alphabetic() {
        return false;
    }
    let prefix: String = chars[name_start..end].iter().collect();
    imports.contains_key(&prefix.to_lowercase())
}

pub fn is_cf_tag_start(chars: &[char], pos: usize, len: usize) -> bool {
    if pos + 3 >= len {
        return false;
    }
    let next_two: String = chars[pos + 1..pos + 3].iter().collect();
    let next_lower = next_two.to_lowercase();
    next_lower == "cf" || (chars[pos + 1] == '/' && pos + 4 < len && {
        let after_slash: String = chars[pos + 2..pos + 4].iter().collect();
        after_slash.to_lowercase() == "cf"
    })
}

pub fn find_closing_hash(chars: &[char], start: usize, len: usize) -> Option<usize> {
    let mut i = start;
    let mut depth = 0;
    while i < len {
        if chars[i] == '#' && depth == 0 {
            return Some(i);
        }
        // Skip nested string literals so that `#` characters living inside a
        // quoted string (which are themselves nested interpolations, e.g.
        // `#"line #tc.line#"#`) are not mistaken for the closing delimiter.
        if chars[i] == '"' || chars[i] == '\'' {
            i = skip_cfml_string(chars, i, len);
            continue;
        }
        if chars[i] == '(' {
            depth += 1;
        }
        if chars[i] == ')' && depth > 0 {
            depth -= 1;
        }
        i += 1;
    }
    None
}

/// The expression text of a `<cfset>` / `<cfif>` / `<cfelseif>` / `<cfreturn>`
/// tag whose name ends at `name_end`, and where the tag ends.
pub(crate) fn expr_tag_body(chars: &[char], name_end: usize, len: usize) -> (String, usize) {
    let tag_end = find_tag_end(chars, name_end, len);
    // An unterminated tag (source cut off) has no `>` to drop.
    let body_end = if tag_end > name_end && chars.get(tag_end - 1) == Some(&'>') {
        tag_end - 1
    } else {
        tag_end.max(name_end).min(len)
    };
    let raw: String = chars[name_end..body_end].iter().collect();
    // Lucee ignores CFML comments (`<!--- ... --->`) embedded inside a
    // tag-mode expression body — e.g. section comments inside a
    // multi-line array/struct literal. Strip them before the script
    // parser sees the body, or the leftover `<!---` mis-parses.
    let raw = strip_cfml_comments(&raw);
    let body = raw.trim();
    let body = if body.ends_with('/') {
        body[..body.len() - 1].trim()
    } else {
        body
    };
    (strip_hashes(body), tag_end)
}


/// The bare name (`pdf` for `cfpdf`) of a tag the engine does not implement
/// itself, if it is shaped like one: `cf` followed by letters, digits and
/// underscores. Such a tag lowers to `__cftag_start`/`__cftag_end`.
pub(crate) fn extension_tag_name(tag_lower: &str) -> Option<&str> {
    let bare = tag_lower.strip_prefix("cf")?;
    let mut chars = bare.chars();
    let first = chars.next()?;
    (first.is_ascii_alphabetic() && chars.all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .then_some(bare)
}

pub fn find_tag_end(chars: &[char], start: usize, len: usize) -> usize {
    let mut i = start;
    // Bracket depth, so a `>` belonging to an expression rather than to the tag
    // does not end the tag. Two shapes need this, both from tag-mode
    // expressions (`<cfset>`/`<cfif>`/`<cfreturn>`):
    //   * arrow functions — `<cfset t = arr.reduce((s, r) => s + r.count, 0)>`
    //     truncated at the `>` of `=>`, leaving `arr.reduce((s, r) =` and the
    //     misleading error "Expected RParen, found Comma";
    //   * any `>`/`>=` comparison inside a call — `<cfset x = max(a, b > c)>`.
    // The arrow's `>` is inside `reduce(`, so depth alone covers it; a
    // top-level arrow (`<cfset f = (a) => a * 2>`) is caught by the explicit
    // `=>` check below.
    let mut depth: i32 = 0;
    // Fallback: the first `>` seen at ANY depth. If the tag has no depth-0 `>`
    // at all (unbalanced brackets outside strings — malformed, but it may have
    // parsed before this change), use that instead of swallowing the rest of
    // the file. Keeps this strictly more permissive than the old scanner.
    let mut first_any: Option<usize> = None;
    while i < len {
        // A CFML comment embedded in the tag (e.g. inside a multi-line cfset
        // expression body) may contain `>` in its `--->` terminator — skip the
        // whole comment so it doesn't prematurely end the tag.
        if i + 4 < len && chars[i] == '<' && chars[i + 1] == '!'
            && chars[i + 2] == '-' && chars[i + 3] == '-' && chars[i + 4] == '-'
        {
            i = skip_cfml_comment(chars, i, len);
            continue;
        }
        let c = chars[i];
        if c == '"' || c == '\'' {
            // Skip the whole CFML string, honouring `""`/`''` escapes and
            // `#...#` interpolations (which may themselves contain nested
            // strings — e.g. `'"#replaceNoCase(v,'"','""','all')#"'`). A naive
            // quote toggle mis-tokenises those and loses the tag's `>`.
            i = skip_cfml_string(chars, i, len);
            continue;
        }
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ => {}
        }
        if c == '>' {
            if first_any.is_none() {
                first_any = Some(i + 1);
            }
            // `=>` is an arrow, never this tag's terminator. Guarded so `>=`,
            // `==>`, `!=>` and `<=>` are not mistaken for one.
            let is_arrow = i > start
                && chars[i - 1] == '='
                && !(i >= 2 && matches!(chars[i - 2], '=' | '!' | '<' | '>'));
            if depth <= 0 && !is_arrow {
                return i + 1;
            }
        }
        i += 1;
    }
    first_any.unwrap_or(len)
}

/// Advance past a CFML string literal. `start` must point at the opening quote.
/// Returns the index just past the closing quote (or `len` if unterminated).
/// Handles `""`/`''` doubled-quote escapes, `##` escaped hashes, and `#...#`
/// interpolations whose expressions may contain their own nested strings.
fn skip_cfml_string(chars: &[char], start: usize, len: usize) -> usize {
    let quote = chars[start];
    let mut i = start + 1;
    while i < len {
        let c = chars[i];
        if c == quote {
            if i + 1 < len && chars[i + 1] == quote {
                i += 2; // escaped doubled quote — stays inside the string
                continue;
            }
            return i + 1;
        }
        if c == '#' {
            if i + 1 < len && chars[i + 1] == '#' {
                i += 2; // escaped `##` — a literal hash
                continue;
            }
            i = skip_interpolation(chars, i, len);
            continue;
        }
        i += 1;
    }
    len
}

/// Advance past a `#...#` interpolation. `start` must point at the opening `#`.
/// Returns the index just past the closing `#`. Nested strings inside the
/// interpolated expression are skipped so their quotes don't leak out.
fn skip_interpolation(chars: &[char], start: usize, len: usize) -> usize {
    let mut i = start + 1;
    while i < len {
        let c = chars[i];
        if c == '#' {
            return i + 1;
        }
        if c == '"' || c == '\'' {
            i = skip_cfml_string(chars, i, len);
            continue;
        }
        i += 1;
    }
    len
}

pub fn is_self_closing_tag(chars: &[char], tag_end: usize) -> bool {
    let mut i = tag_end.saturating_sub(1);
    while i > 0 {
        i -= 1;
        if chars[i].is_whitespace() {
            continue;
        }
        return chars[i] == '/';
    }
    false
}

pub(crate) fn parse_tag_attributes(
    chars: &[char],
    start: usize,
    len: usize,
) -> (std::collections::HashMap<String, String>, std::collections::HashSet<String>, usize) {
    let (attrs, quoted, _order, end) = parse_tag_attributes_ordered(chars, start, len);
    (attrs, quoted, end)
}

/// Like `parse_tag_attributes` but also returns the attribute keys in the order
/// they appear in the source. Tag attributes are otherwise stored in a HashMap,
/// whose iteration order is non-deterministic across processes — fine for tags
/// that emit key:value struct literals (order-irrelevant), but NOT for
/// `<cfproperty>`, whose attribute order is preserved into component metadata
/// and feeds identity hashes (e.g. Preside's FK constraint names are
/// `Hash(SerializeJson(property))`). Emitting attributes in source order keeps
/// that hash stable run-to-run and matches Lucee.
pub fn parse_tag_attributes_ordered(
    chars: &[char],
    start: usize,
    len: usize,
) -> (std::collections::HashMap<String, String>, std::collections::HashSet<String>, Vec<String>, usize) {
    let (attrs, quoted, order, end, _) = parse_tag_attributes_spans(chars, start, len);
    (attrs, quoted, order, end)
}

/// `parse_tag_attributes_ordered`, plus where each attribute's value starts in `chars`
/// (inside the quotes of a quoted one), keyed like the attributes.
pub fn parse_tag_attributes_spans(
    chars: &[char],
    start: usize,
    len: usize,
) -> (
    std::collections::HashMap<String, String>,
    std::collections::HashSet<String>,
    Vec<String>,
    usize,
    std::collections::HashMap<String, usize>,
) {
    let mut value_at: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut attrs = std::collections::HashMap::new();
    let mut quoted: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut order: Vec<String> = Vec::new();
    let mut i = start;

    // Skip whitespace
    while i < len && chars[i].is_whitespace() {
        i += 1;
    }

    while i < len && chars[i] != '>' && !(chars[i] == '/' && i + 1 < len && chars[i + 1] == '>') {
        // Parse attribute name
        let attr_start = i;
        while i < len && chars[i] != '=' && chars[i] != '>' && !chars[i].is_whitespace() {
            i += 1;
        }
        let attr_name: String = chars[attr_start..i].iter().collect();

        // Skip whitespace
        while i < len && chars[i].is_whitespace() {
            i += 1;
        }

        if i < len && chars[i] == '=' {
            i += 1; // skip =
            // Skip whitespace
            while i < len && chars[i].is_whitespace() {
                i += 1;
            }

            // Parse attribute value
            if i < len && (chars[i] == '"' || chars[i] == '\'') {
                let quote = chars[i];
                i += 1;
                let val_start = i;
                // Parse attribute value, handling:
                // - #expr# hash expressions (may contain quotes internally)
                // - Doubled-quote escaping ("" or '')
                while i < len {
                    if chars[i] == '#' && i + 1 < len && chars[i + 1] != '#' {
                        // Hash expression: skip to closing # (respecting nested strings)
                        i += 1;
                        let mut hash_depth = 0;
                        while i < len {
                            if chars[i] == '#' && hash_depth == 0 {
                                i += 1; // skip closing #
                                break;
                            }
                            if chars[i] == '"' || chars[i] == '\'' {
                                // Skip string literal inside hash expression
                                // CFML does NOT use backslash escaping — quotes are
                                // escaped by doubling ("" or '')
                                let inner_quote = chars[i];
                                i += 1;
                                while i < len {
                                    if chars[i] == inner_quote {
                                        if i + 1 < len && chars[i + 1] == inner_quote {
                                            i += 2; // doubled quote escape
                                            continue;
                                        }
                                        break; // closing quote
                                    }
                                    i += 1;
                                }
                                if i < len { i += 1; } // skip closing inner quote
                                continue;
                            }
                            if chars[i] == '(' { hash_depth += 1; }
                            if chars[i] == ')' && hash_depth > 0 { hash_depth -= 1; }
                            i += 1;
                        }
                        continue;
                    }
                    if chars[i] == '#' && i + 1 < len && chars[i + 1] == '#' {
                        i += 2; // escaped ##
                        continue;
                    }
                    if chars[i] == quote {
                        // Check for doubled quote (e.g., "" inside "...")
                        if i + 1 < len && chars[i + 1] == quote {
                            i += 2;
                            continue;
                        }
                        break; // closing quote
                    }
                    i += 1;
                }
                let raw_val: String = chars[val_start..i].iter().collect();
                // Store the DECODED value — `""`/`''` are source escaping for
                // the delimiting quote, not part of the value (GH #287).
                let val = decode_attr_escapes(&raw_val, quote);
                if i < len {
                    i += 1; // skip closing quote
                }
                let key = attr_name.to_lowercase();
                quoted.insert(key.clone());
                value_at.insert(key.clone(), val_start);
                if !attrs.contains_key(&key) {
                    order.push(key.clone());
                }
                attrs.insert(key, val);
            } else {
                // Unquoted value
                let val_start = i;
                if i < len && chars[i] == '#' {
                    // Hash-wrapped unquoted value — `<cfargument default=#{ "a":
                    // 1 }#>`, the ACF/Lucee spelling for "evaluate this
                    // expression". It may contain whitespace, quotes and commas,
                    // so the whitespace/`>` scan below would cut it after `#{`
                    // and read the remainder as further attributes (the reported
                    // symptom was a bogus "Unterminated '#' interpolation" from
                    // somewhere else in the tag entirely). Consume the whole
                    // interpolation, nested strings included.
                    i = skip_interpolation(chars, i, len);
                    // A trailing `##` would have been an escaped literal hash;
                    // anything else non-delimiting after the closing `#` (e.g.
                    // `default=#x#&"y"`) still belongs to this value.
                    while i < len && !chars[i].is_whitespace() && chars[i] != '>' {
                        if chars[i] == '#' {
                            i = skip_interpolation(chars, i, len);
                            continue;
                        }
                        if chars[i] == '"' || chars[i] == '\'' {
                            i = skip_cfml_string(chars, i, len);
                            continue;
                        }
                        i += 1;
                    }
                } else {
                    while i < len && !chars[i].is_whitespace() && chars[i] != '>' {
                        i += 1;
                    }
                }
                let val: String = chars[val_start..i].iter().collect();
                let key = attr_name.to_lowercase();
                value_at.insert(key.clone(), val_start);
                if !attrs.contains_key(&key) {
                    order.push(key.clone());
                }
                attrs.insert(key, val);
            }
        } else if !attr_name.is_empty() {
            let key = attr_name.to_lowercase();
            if !attrs.contains_key(&key) {
                order.push(key.clone());
            }
            attrs.insert(key, String::new());
        }

        // Skip whitespace
        while i < len && chars[i].is_whitespace() {
            i += 1;
        }
    }

    // Find the actual end of the tag
    let tag_end = find_tag_end(chars, i, len);
    (attrs, quoted, order, tag_end, value_at)
}

/// Decode the CFML source escaping of a *quoted* tag attribute value (GH #287).
///
/// `parse_tag_attributes_ordered` scans past a doubled delimiter (`""` inside a
/// double-quoted attribute, `''` inside a single-quoted one) as an escape but
/// stores the raw source slice, so the stored value is still source-escaped.
/// Every downstream consumer — `format_attr_value`'s `escape_literal_segment`,
/// and the handful of tags that build their own string literal with
/// `.replace('"', "\"\"")` — then escapes it a *second* time, so
/// `<cflog text="p ""q"" r">` logged `p ""q"" r`. Decoding here, where the
/// delimiting quote is still known, makes the stored value the real CFML value
/// and leaves exactly one escaping pass downstream.
///
/// `#...#` interpolations are left untouched: quotes doubled inside an
/// interpolated expression belong to a *nested* string literal
/// (`text="#f("a""b")#"`) and are the expression parser's to decode. `##` stays
/// doubled for the same reason — `format_attr_value` decodes it when it splits
/// literal segments from expressions.
fn decode_attr_escapes(raw: &str, quote: char) -> String {
    if !raw.contains(quote) {
        return raw.to_string();
    }
    let chars: Vec<char> = raw.chars().collect();
    let len = chars.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    while i < len {
        let c = chars[i];
        if c == '#' {
            if i + 1 < len && chars[i + 1] == '#' {
                out.push_str("##"); // escaped literal hash — leave for format_attr_value
                i += 2;
                continue;
            }
            let end = skip_interpolation(&chars, i, len);
            out.extend(&chars[i..end]);
            i = end;
            continue;
        }
        if c == quote && i + 1 < len && chars[i + 1] == quote {
            out.push(quote);
            i += 2;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Format an attribute value for emission inside a script struct literal.
///
/// A tag attribute value is a STRING, quoted or not — `#expr#` is the only way
/// to make it dynamic. `<cfparam name="z" default=a.b>` yields the six
/// characters `a.b`, not a lookup of `a.b` (GH #331, was known-issues §52).
/// Lucee's transformer says exactly this: `attributeValue` →
/// `transformAsString` tries, in order, a quoted string, then ONE whole `#…#`
/// (`sharp()`), then `simple()` — a literal run terminated by whitespace, `>`
/// or `/>`. It never reaches the expression parser. So both branches below are
/// the same rule; only the paren-wrapping of a bare `#expr#` differs, because
/// an unquoted value is emitted into contexts where precedence could leak.
///
/// We are deliberately a superset in one place: Lucee makes a `#`, `"` or `'`
/// *inside* an unquoted value a compile error ("Simple attribute value can't
/// contain [#]"), where we interpolate/quote it. That direction can only accept
/// source Lucee rejects — it can never produce a different value.
/// Render a tag attribute name as a struct-literal KEY.
///
/// Custom tags (`<cf_name …>`, `<cfmodule …>`) have an open attribute
/// vocabulary, and HTML-flavoured names are ordinary there: `x-ref`, `x-data`,
/// `data-foo`, `aria-label`. Emitted bare into the generated struct literal,
/// `x-ref: "r1"` parses as the EXPRESSION `x - ref`, so the tag threw
/// "Variable 'x' is undefined" before it ever ran — and the reported line
/// pointed nowhere near the attribute (GH #364). Quote any name that is not a
/// plain CFML identifier so it stays a literal key. Identifiers are emitted
/// unchanged, keeping the generated source (and its casing) exactly as it was.
pub(crate) fn format_attr_key(k: &str) -> String {
    let is_identifier = !k.is_empty()
        && k.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if is_identifier {
        k.to_string()
    } else {
        format!("\"{}\"", escape_for_string_literal(k))
    }
}

pub(crate) fn format_attr_value(raw: &str, was_quoted: bool) -> String {
    // Pure `#expr#` (whole value is one expression) — preserve native type
    // rather than coercing through string concat. Custom-tag attrs in
    // particular need this so attributeCollection="#someStruct#" arrives as
    // a struct, not its stringified form, and `<cfargument default=#{ "a": 1 }#>`
    // is a struct rather than the string `{ "a": 1 }`.
    if let Some(inner) = single_hash_expr(raw) {
        return if was_quoted { inner } else { format!("({})", inner) };
    }
    // Split into literal segments and `#...#` expressions.
    let chars: Vec<char> = raw.chars().collect();
    let len = chars.len();
    let mut parts: Vec<String> = Vec::new();
    let mut buf = String::new();
    let mut i = 0;
    while i < len {
        if chars[i] == '#' {
            // Doubled '##' is a literal '#'
            if i + 1 < len && chars[i + 1] == '#' {
                buf.push('#');
                i += 2;
                continue;
            }
            // Flush literal, then collect expression up to closing '#'
            if !buf.is_empty() || parts.is_empty() {
                parts.push(format!("\"{}\"", escape_literal_segment(&buf)));
                buf.clear();
            }
            i += 1;
            let expr_start = i;
            let mut depth = 0usize;
            while i < len {
                if chars[i] == '#' && depth == 0 {
                    break;
                }
                if chars[i] == '(' { depth += 1; }
                if chars[i] == ')' && depth > 0 { depth -= 1; }
                i += 1;
            }
            let expr: String = chars[expr_start..i].iter().collect();
            parts.push(format!("({})", expr));
            if i < len { i += 1; } // skip closing '#'
        } else {
            buf.push(chars[i]);
            i += 1;
        }
    }
    if !buf.is_empty() || parts.is_empty() {
        parts.push(format!("\"{}\"", escape_literal_segment(&buf)));
    }
    if parts.len() == 1 {
        parts.remove(0)
    } else {
        parts.join(" & ")
    }
}

/// If `raw` is exactly one `#expr#` spanning the whole value (no surrounding
/// literal text and no second `#...#` segment), return the inner expression.
/// Such a value keeps the expression's native type instead of being coerced to a
/// string — e.g. cfparam default="#[]#" must yield an array, not "", and
/// `attributeCollection="#getQueryAttrs(...)#"` must arrive as a struct.
///
/// A nested `#...#` living inside a string literal *within* the expression is
/// fine: `#f(x='#g()#')#` is still ONE expression. We locate the hash that
/// closes the opening `#` with `find_closing_hash` (string/paren aware) and only
/// treat the value as a single expression when that closing hash is the very
/// last character.
/// Unwrap a name attribute that is itself wrapped in quotes (`name="'myVar'"`),
/// leaving every interior quote alone so bracket keys survive
/// (`item['x-bind:href']`). Only strips when the first and last characters are
/// the SAME quote and nothing between them closes it early — so
/// `'a' & x & 'b'` is left untouched rather than becoming `a' & x & 'b`.
pub(crate) fn unwrap_quoted_name(name: &str) -> String {
    let t = name.trim();
    let chars: Vec<char> = t.chars().collect();
    if chars.len() >= 2 {
        let q = chars[0];
        if (q == '"' || q == '\'') && chars[chars.len() - 1] == q {
            let interior_closes = chars[1..chars.len() - 1].iter().any(|&c| c == q);
            if !interior_closes {
                return chars[1..chars.len() - 1].iter().collect();
            }
        }
    }
    t.to_string()
}

pub fn single_hash_expr(raw: &str) -> Option<String> {
    if !raw.starts_with('#') || raw.len() < 2 {
        return None;
    }
    let chars: Vec<char> = raw.chars().collect();
    let len = chars.len();
    let close = find_closing_hash(&chars, 1, len)?;
    if close != len - 1 {
        return None;
    }
    let inner: String = chars[1..close].iter().collect();
    if inner.is_empty() {
        return None;
    }
    Some(inner)
}

/// Remove CFML comments (`<!--- ... --->`) from a string, honouring nesting
/// (CFML allows `<!--- outer <!--- inner ---> --->`). An unclosed comment is
/// dropped through end-of-input, matching the document-level stripper.
pub(crate) fn strip_cfml_comments(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let len = chars.len();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < len {
        if is_cfml_comment_open(&chars, i, len) {
            i = skip_cfml_comment(&chars, i, len);
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

pub(crate) fn escape_for_string_literal(s: &str) -> String {
    // CFML double-quoted strings escape `"` by doubling. We emit script-style
    // string literals into generated code that goes through the script parser;
    // the script parser supports both `\"` and `""`. Use `""` to keep it CFML-native.
    s.replace('"', "\"\"")
}

/// Escape a value that is KNOWN to be a pure literal segment (no interpolation)
/// for emission into a generated script double-quoted string. In addition to
/// doubling `"`, a literal `#` must be doubled to `##` — otherwise the script
/// lexer reads it as the start of `#expr#` interpolation. Used for attribute
/// literal segments where any `#...#` interpolation has already been split out
/// into separate expression parts, so every remaining `#` is genuinely literal.
fn escape_literal_segment(s: &str) -> String {
    s.replace('"', "\"\"").replace('#', "##")
}

// NOTE: the old `quote_if_needed` expression-or-literal heuristic lived here.
// It guessed whether an UNQUOTED attribute value was an expression by looking
// for `(`, `.`, `/`, `[`, arithmetic operators etc., which is how
// `default=a.b` silently became a variable read (GH #331). Tag attribute values
// are always strings — `format_attr_value` now applies that rule uniformly, so
// nothing needs to guess.

pub(crate) fn strip_hashes(s: &str) -> String {
    let s = s.trim();
    // If the entire string is wrapped in #...#, just strip outer hashes
    if s.starts_with('#') && s.ends_with('#') && s.len() > 2 && s[1..s.len()-1].find('#').is_none() {
        return s[1..s.len() - 1].to_string();
    }
    // Handle embedded #expr# within larger expressions
    // Replace #expr# with just expr (strip the hash delimiters), but preserve
    // hashes that sit inside string literals (CFML uses `#expr#` for string
    // interpolation and the script lexer will handle it later).
    if !s.contains('#') {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let len = chars.len();
    let mut result = String::new();
    let mut i = 0;
    let mut string_quote: Option<char> = None;
    while i < len {
        let c = chars[i];
        if let Some(q) = string_quote {
            // A `#...#` interpolation inside the string is EXPRESSION context:
            // its contents (including nested quotes, e.g. `'#gv('a')#'`) must not
            // be mistaken for the string's closing delimiter. Copy the whole
            // interpolation across verbatim using the same string/paren-aware
            // scanner the rest of the preprocessor uses. Without this, the first
            // inner quote flipped `string_quote` off mid-string and the hashes
            // were then mangled — producing an "unterminated '#'" from Mura/Masa
            // expressions like `'#iif(a eq '',de('#x#'),de('#y# #z#'))#'`.
            if c == '#' {
                result.push(c);
                if let Some(end) = find_closing_hash(&chars, i + 1, len) {
                    for k in (i + 1)..=end {
                        result.push(chars[k]);
                    }
                    i = end + 1;
                    continue;
                }
                i += 1;
                continue;
            }
            // Inside a string literal — preserve everything, watch for the
            // closing quote (with `""`/`''` doubling treated as an escape).
            result.push(c);
            if c == q {
                if i + 1 < len && chars[i + 1] == q {
                    result.push(chars[i + 1]);
                    i += 2;
                    continue;
                }
                string_quote = None;
            }
            i += 1;
            continue;
        }
        if c == '"' || c == '\'' {
            string_quote = Some(c);
            result.push(c);
            i += 1;
            continue;
        }
        if c == '#' {
            // Look for closing # at the same nesting level (skip string contents).
            let mut j = i + 1;
            let mut inner_quote: Option<char> = None;
            while j < len {
                let cj = chars[j];
                if let Some(q) = inner_quote {
                    if cj == q {
                        if j + 1 < len && chars[j + 1] == q {
                            j += 2;
                            continue;
                        }
                        inner_quote = None;
                    }
                    j += 1;
                    continue;
                }
                if cj == '"' || cj == '\'' {
                    inner_quote = Some(cj);
                    j += 1;
                    continue;
                }
                if cj == '#' {
                    break;
                }
                j += 1;
            }
            if j < len && chars[j] == '#' {
                let expr: String = chars[i + 1..j].iter().collect();
                result.push_str(&expr);
                i = j + 1;
                continue;
            }
            result.push(c);
            i += 1;
            continue;
        }
        result.push(c);
        i += 1;
    }
    result
}

pub fn find_closing_tag(chars: &[char], start: usize, len: usize, tag_name: &str) -> Option<usize> {
    if tag_name.eq_ignore_ascii_case("cfthread") {
        // `<cfthread action="join" name="a"> … </cfthread>` can hold a body that
        // its own end tag closes (Lucee skips the body), or be bodyless with
        // the end tag belonging to the thread around it. Take the first reading
        // that leaves the thread being searched for closed.
        return find_closing_tag_in(chars, start, len, tag_name, true)
            .or_else(|| find_closing_tag_in(chars, start, len, tag_name, false));
    }
    find_closing_tag_in(chars, start, len, tag_name, false)
}

/// `find_closing_tag`; `nonrun_threads_nest` says whether a `<cfthread>` whose
/// action is not `run` (and that is not self-closed) opens a level.
fn find_closing_tag_in(chars: &[char], start: usize, len: usize, tag_name: &str, nonrun_threads_nest: bool) -> Option<usize> {
    let close_target = format!("</{}", tag_name);
    let close_lower = close_target.to_lowercase();
    let open_target = format!("<{}", tag_name);
    let open_lower = open_target.to_lowercase();
    let mut depth = 0;
    let mut i = start;
    while i < len {
        // A CFML comment is not code: a tag written inside one opens and
        // closes nothing. CFML comments nest.
        if is_cfml_comment_open(chars, i, len) {
            i = skip_cfml_comment(chars, i, len);
            continue;
        }
        if chars[i] == '<' {
            if chars.get(i + 1) == Some(&'/') {
                // Potential closing tag
                let remaining: String = chars[i..].iter().take(close_target.len() + 1).collect();
                // The name must END here: `</cfdocument` is a prefix of
                // `</cfdocumentitem>`, and `</cf_box` of `</cf_boxed>`. Without
                // this a child tag's end tag closed its parent's body.
                let name_ends = matches!(
                    remaining.chars().nth(close_target.chars().count()),
                    Some('>') | Some(' ') | Some('\t') | Some('\n') | Some('\r') | None
                );
                if name_ends && remaining.to_lowercase().starts_with(&close_lower) {
                    if depth == 0 {
                        return Some(i);
                    }
                    depth -= 1;
                    i += close_target.len();
                    continue;
                }
            } else {
                // Potential opening tag (same name = nested)
                let remaining: String = chars[i..].iter().take(open_target.len() + 1).collect();
                let rem_lower = remaining.to_lowercase();
                if rem_lower.starts_with(&open_lower) {
                    // Verify it's actually a tag (next char is space, >, or /)
                    let next_char = remaining.chars().nth(open_target.len());
                    if matches!(next_char, Some(' ') | Some('>') | Some('/') | Some('\t') | Some('\n') | Some('\r') | None) {
                        // A nested tag of the same name with no body opens no
                        // level: `<cftransaction action="commit" />` inside a
                        // transaction block (or its slash-less
                        // `action="rollback">` form) has no end tag, so
                        // counting it left the outer block unmatched.
                        let tag_end = find_tag_end(chars, i, len);
                        let self_closing = tag_end >= 2 && chars[tag_end - 2] == '/';
                        // Lucee's rule (transformer.cfml.attributes.impl.
                        // Transaction): a cftransaction inside another one is
                        // bodyless whenever it has an `action` attribute — any
                        // value, `begin` and `#dynamic#` included, quoted or not.
                        let bodyless_action = tag_name.eq_ignore_ascii_case("cftransaction")
                            && parse_tag_attributes_ordered(chars, i + open_target.len(), len)
                                .0
                                .contains_key("action");
                        // In the second reading `<cfthread action="join" name="a">`
                        // opens no level (see `find_closing_tag`): counting it
                        // paired it with the end tag of the enclosing thread and
                        // the code after it was lost.
                        let bodyless_thread = !nonrun_threads_nest
                            && tag_name.eq_ignore_ascii_case("cfthread")
                            && parse_tag_attributes_ordered(chars, i + open_target.len(), len)
                                .0
                                .get("action")
                                .is_some_and(|a| !a.trim().eq_ignore_ascii_case("run"));
                        if !self_closing && !bodyless_action && !bodyless_thread {
                            depth += 1;
                        }
                        i = tag_end;
                        continue;
                    }
                }
                // Any other tag: its attributes and expression are not markup
                // for this search, so `<cfset s = '</cfloop>'>` or
                // `<cfset s = '<cfloop'>` must not open or close anything. A
                // `<cfscript>` body is skipped the same way, comments and
                // strings included.
                if is_cf_tag_start(chars, i, len) {
                    if !tag_name.eq_ignore_ascii_case("cfscript") {
                        if let Some(after) = skip_cfscript_body(chars, i, len) {
                            i = after;
                            continue;
                        }
                    }
                    i = find_tag_end(chars, i, len).max(i + 1);
                    continue;
                }
            }
        }
        i += 1;
    }
    None
}

/// When a `<cfscript>` opening tag starts at `i`, the index just past its
/// `</cfscript>`: the body is scanned as script, so a `</cfloop>` or `<cfloop`
/// in a string or a comment of it is not markup. `None` when `i` is not a
/// `<cfscript>` or its end tag is missing (the caller then scans plainly).
fn skip_cfscript_body(chars: &[char], i: usize, len: usize) -> Option<usize> {
    const NAME: &str = "<cfscript";
    if i + NAME.len() >= len || !chars[i..i + NAME.len()].iter().zip(NAME.chars()).all(|(a, b)| a.eq_ignore_ascii_case(&b)) {
        return None;
    }
    if !matches!(chars[i + NAME.len()], '>' | '/' | ' ' | '\t' | '\n' | '\r') {
        return None;
    }
    let open_end = find_tag_end(chars, i, len);
    if open_end >= 2 && chars[open_end - 2] == '/' {
        return None; // `<cfscript/>` has no body
    }
    let end_tag: Vec<char> = "</cfscript".chars().collect();
    let mut j = open_end;
    while j < len {
        let c = chars[j];
        if c == '"' || c == '\'' {
            j = skip_cfml_string(chars, j, len);
        } else if c == '/' && chars.get(j + 1) == Some(&'/') {
            while j < len && !matches!(chars[j], '\n' | '\r') {
                j += 1;
            }
        } else if c == '/' && chars.get(j + 1) == Some(&'*') {
            j += 2;
            while j + 1 < len && !(chars[j] == '*' && chars[j + 1] == '/') {
                j += 1;
            }
            j = (j + 2).min(len);
        } else if c == '<' && j + end_tag.len() < len && chars[j..j + end_tag.len()].iter().zip(&end_tag).all(|(a, b)| a.eq_ignore_ascii_case(b)) {
            return Some(find_tag_end(chars, j, len));
        } else {
            j += 1;
        }
    }
    None
}

/// True when `<!---` (a CFML comment) starts at `i`.
pub fn is_cfml_comment_open(chars: &[char], i: usize, len: usize) -> bool {
    i + 4 < len && chars[i] == '<' && chars[i + 1] == '!'
        && chars[i + 2] == '-' && chars[i + 3] == '-' && chars[i + 4] == '-'
}

/// End (exclusive) of the CFML comment that opens at `i` (`is_cfml_comment_open`).
/// Comments nest and a comment ends at `--->`, never at a bare `-->`; an unclosed
/// one runs to `len`. The one scanner every comment skip goes through.
pub fn skip_cfml_comment(chars: &[char], i: usize, len: usize) -> usize {
    let mut j = i + 5;
    let mut nest = 1usize;
    while j < len {
        if is_cfml_comment_open(chars, j, len) {
            nest += 1;
            j += 5;
        } else if j + 3 < len && chars[j] == '-' && chars[j + 1] == '-' && chars[j + 2] == '-' && chars[j + 3] == '>' {
            nest -= 1;
            j += 4;
            if nest == 0 {
                return j;
            }
        } else {
            j += 1;
        }
    }
    len
}

/// The `<cfargument>` tags a `<cffunction>` opens with: where each starts and
/// where its name ends (as the attribute reader wants them), and where the run
/// ends (`start` if there is none). The run stops at the first tag that opens
/// the function's body, so an argument declared after one is read as a body
/// element, which only tests its default.
pub(crate) fn scan_cfargument_run(chars: &[char], start: usize, len: usize) -> (Vec<(usize, usize)>, usize) {
    let mut found = Vec::new();
    let mut i = start;
    let mut last_end = start;

    while i < len {
        while i < len && chars[i].is_whitespace() {
            i += 1;
        }
        // A `<cfargument>` inside a comment declares nothing.
        if is_cfml_comment_open(chars, i, len) {
            i = skip_cfml_comment(chars, i, len);
            continue;
        }
        // The tag name must be followed by a word boundary — ANY whitespace
        // (space, newline, tab), `>` or `/` — not just a literal space:
        // MockBox-style multi-line `<cfargument\n  name="..."/>` declarations put
        // a newline after the name (GitHub #177).
        if i + 11 <= len && chars[i] == '<' {
            let tag: String = chars[i..i + 11].iter().collect();
            let boundary = chars
                .get(i + 11)
                .is_some_and(|c| c.is_whitespace() || *c == '>' || *c == '/');
            if tag.eq_ignore_ascii_case("<cfargument") && boundary {
                let mut j = i + 1;
                while j < len && chars[j].is_alphanumeric() {
                    j += 1;
                }
                found.push((i, j));
                i = find_tag_end(chars, j, len);
                last_end = i;
                continue;
            }
            // Any other CF tag that starts the body, or the closing tag, ends the run.
            let next_chars: String = chars[i..std::cmp::min(i + 15, len)].iter().collect();
            let next_lower = next_chars.to_lowercase();
            if next_lower.starts_with("</cffunction") || next_lower.starts_with("<cfreturn")
                || next_lower.starts_with("<cfset") || next_lower.starts_with("<cfif")
                || next_lower.starts_with("<cfloop") || next_lower.starts_with("<cfoutput")
                || next_lower.starts_with("<cftry")
            {
                break;
            }
        }
        i += 1;
    }

    (found, last_end)
}

/// Read the `groupCaseSensitive` attribute. ACF documents the default as `Yes`,
/// but the reference engine disagrees: on Lucee 7.0.4 a `group=` break with no
/// `groupCaseSensitive` merges `eng` and `ENG` into one group, and only
/// `groupCaseSensitive="true"` splits them (probed). Defaulting to `true` here
/// split groups Lucee merges.
pub(crate) fn group_case_sensitive(attrs: &std::collections::HashMap<String, String>) -> bool {
    attrs
        .get("groupcasesensitive")
        .map(|v| {
            !matches!(
                strip_hashes(v).to_lowercase().as_str(),
                "false" | "no" | "0"
            )
        })
        .unwrap_or(false)
}

/// Index of the opening `<` of the first `<cfoutput ...>`/`<cfloop ...>`
/// (word-bounded) at or after `from`. Locates the nested detail block inside a
/// grouped `<cfoutput query group=>` / `<cfloop query group=>`.
pub(crate) fn find_nested_tag(chars: &[char], from: usize, len: usize, tag: &str) -> Option<usize> {
    let needle: Vec<char> = tag.chars().collect();
    let mut i = from;
    while i < len {
        // A tag written inside a comment is not the nested block.
        if is_cfml_comment_open(chars, i, len) {
            i = skip_cfml_comment(chars, i, len);
            continue;
        }
        if chars[i] == '<' {
            let name_start = i + 1;
            if name_start + needle.len() <= len
                && (0..needle.len()).all(|k| chars[name_start + k].eq_ignore_ascii_case(&needle[k]))
            {
                let after = name_start + needle.len();
                let boundary = after >= len
                    || chars[after].is_whitespace()
                    || chars[after] == '>'
                    || chars[after] == '/';
                if boundary {
                    return Some(i);
                }
            }
        }
        i += 1;
    }
    None
}




/// A `<cffile>` as (assignment target, call expression), both CFML text.
pub(crate) fn cffile_parts(
    attrs: &std::collections::HashMap<String, String>,
    quoted: &std::collections::HashSet<String>,
) -> (Option<String>, String) {
    let action = attrs.get("action").cloned().unwrap_or("read".to_string()).to_lowercase();

    // Route a path/value attribute through format_attr_value so `#...#`
    // segments interpolate and literal text is preserved — uniform with
    // cfparam (Lucee parity). A quoted value that is exactly one `#expr#`
    // keeps the expression's native type; an unquoted value falls back to the
    // expr-or-literal heuristic. Replaces the prior `.`/`(` guesswork that
    // mis-quoted single-variable paths and mis-parsed literal paths.
    let attr_expr = |key: &str| -> String {
        match attrs.get(key) {
            Some(raw) if quoted.contains(key) => match single_hash_expr(raw) {
                Some(expr) => format!("({})", expr),
                None => format_attr_value(raw, true),
            },
            Some(raw) => format_attr_value(raw, false),
            None => "\"\"".to_string(),
        }
    };

    // `charset` names the encoding for read/write/append. It used to be dropped
    // here — and the BIFs ignored it too — so every file was UTF-8 whatever the
    // tag asked for (docs known-issues §27). Only emitted when supplied, so a
    // charset-less tag keeps the shorter call.
    let charset_arg = attrs
        .get("charset")
        .map(|_| format!(", {}", attr_expr("charset")))
        .unwrap_or_default();
    // `<cffile action="write"/"append">` appends the platform line separator
    // unless `addNewLine="false"` — Lucee 7.0.4 writes 4 bytes for `abc` from the
    // TAG and 3 from the `fileWrite()` BIF (probed). RustCFML wrote 3 from both
    // and ignored `addNewLine` entirely, so a file written through the tag was a
    // separator short of Lucee's. The flag rides as a fourth argument, which only
    // this lowering passes, so a direct `fileWrite(path, data[, charset])` keeps
    // its exact-bytes behaviour. Charset must be present for the flag to sit in
    // the right slot, hence the explicit `""` charset when none was given.
    let add_newline = attrs
        .get("addnewline")
        .map(|v| !matches!(strip_hashes(v).to_lowercase().as_str(), "false" | "no" | "0"))
        .unwrap_or(true);
    let write_extra_args = format!(
        "{}, {}",
        if charset_arg.is_empty() { ", \"\"".to_string() } else { charset_arg.clone() },
        if add_newline { "true" } else { "false" }
    );
    match action.as_str() {
        "read" => {
            let variable = attrs.get("variable").cloned().unwrap_or("cffile".to_string());
            (Some(variable), format!("fileRead({}{})", attr_expr("file"), charset_arg))
        }
        "readbinary" => {
            let variable = attrs.get("variable").cloned().unwrap_or("cffile".to_string());
            (Some(variable), format!("fileReadBinary({})", attr_expr("file")))
        }
        "write" => {
            (None, format!("fileWrite({}, {}{})", attr_expr("file"), attr_expr("output"), write_extra_args))
        }
        "append" => {
            (None, format!("fileAppend({}, {}{})", attr_expr("file"), attr_expr("output"), write_extra_args))
        }
        // `nameConflict` rides as a third argument: overwrite (the default),
        // skip, error, or makeunique. It used to be dropped here, so every
        // conflicting copy/move silently overwrote (docs known-issues §27).
        "copy" => {
            (None, format!("fileCopy({}, {}, {})", attr_expr("source"), attr_expr("destination"), attr_expr("nameconflict")))
        }
        "move" | "rename" => {
            (None, format!("fileMove({}, {}, {})", attr_expr("source"), attr_expr("destination"), attr_expr("nameconflict")))
        }
        "delete" => {
            (None, format!("fileDelete({})", attr_expr("file")))
        }
        // The whole attribute set rides as one struct — `action` included, so
        // the VM can tell upload from uploadAll — and the result struct lands
        // in `cffile`, or in the variable `result` names, as on Lucee. The
        // attribute used to be dropped and the return value discarded, so a
        // tag-form upload could not report what it saved.
        "upload" | "uploadall" => {
            let mut parts = Vec::new();
            for (k, v) in attrs {
                if k == "result" { continue; }
                parts.push(format!("{}: {}", k, format_attr_value(v, quoted.contains(k.as_str()))));
            }
            let target = attrs
                .get("result")
                .map(|r| strip_hashes(r).trim().to_string())
                .filter(|r| !r.is_empty())
                .unwrap_or_else(|| "cffile".to_string());
            (Some(target), format!("__cffile_upload({{ {} }})", parts.join(", ")))
        }
        _ => {
            (None, format!("throw(\"cffile action='{}' is not implemented.\")", action))
        }
    }
}

/// Extract datasource from the first <cfquery> tag in a body string
pub(crate) fn extract_datasource_from_body(body: &str) -> Option<String> {
    let open: Vec<char> = first_cfquery_open(body)?.chars().collect();
    let len = open.len();
    // Skip the tag name (`<cfquery`).
    let mut i = 8;
    while i < len && open[i].is_alphanumeric() {
        i += 1;
    }
    let (attrs, _, _) = parse_tag_attributes(&open, i, len);
    attrs.get("datasource").cloned()
}

// -----------------------------------------------
// cfqueryparam scanning
// -----------------------------------------------

/// A boolean tag attribute: a literal (`null="true"`) is decided here, while
/// one holding `#expr#` (`null="#len(x) EQ 0#"`) is evaluated when the query
/// runs, as on Lucee.
enum BoolAttr {
    Literal(bool),
    Expr(String),
}

impl BoolAttr {
    fn parse(raw: Option<&String>) -> BoolAttr {
        match raw {
            Some(v) if v.contains('#') => BoolAttr::Expr(format_attr_value(v, true)),
            Some(v) => BoolAttr::Literal(v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes")),
            None => BoolAttr::Literal(false),
        }
    }

    /// The script expression for a param struct's member.
    fn to_script(&self) -> String {
        match self {
            BoolAttr::Literal(b) => b.to_string(),
            BoolAttr::Expr(e) => format!("({})", e),
        }
    }

    /// Known to be true before the query runs?
    fn is_literal_true(&self) -> bool {
        matches!(self, BoolAttr::Literal(true))
    }
}

struct CfQueryParam {
    value_expr: String,  // The value expression (script-ready: variable ref or string literal)
    cfsqltype: String,
    null: BoolAttr,
    list: BoolAttr,
    separator: String,
    // Optional bare script expression supplied via `attributeCollection="#expr#"`.
    // When Some, the param item is built by overlaying the explicit attrs on top
    // of this struct so explicit `value=`/`cfsqltype=` win, per Lucee semantics.
    attribute_collection_expr: Option<String>,
    explicit_value: bool,
    explicit_cfsqltype: bool,
    explicit_null: bool,
    explicit_list: bool,
    explicit_separator: bool,
}

/// Build a `CfQueryParam` from a parsed `<cfqueryparam>` attribute map.
fn parse_cfqueryparam_attrs(tag_attrs: &std::collections::HashMap<String, String>) -> CfQueryParam {
    let explicit_value = tag_attrs.contains_key("value");
    let explicit_cfsqltype = tag_attrs.contains_key("cfsqltype");
    let explicit_null = tag_attrs.contains_key("null");
    let explicit_list = tag_attrs.contains_key("list");
    let explicit_separator = tag_attrs.contains_key("separator");

    let value_raw = tag_attrs.get("value").cloned().unwrap_or_default();
    let cfsqltype = tag_attrs.get("cfsqltype").cloned()
        .unwrap_or_else(|| "cf_sql_varchar".to_string());
    let null = BoolAttr::parse(tag_attrs.get("null"));
    let list = BoolAttr::parse(tag_attrs.get("list"));
    let separator = tag_attrs.get("separator").cloned().unwrap_or_else(|| ",".to_string());

    // attributeCollection="#expr#" — bare script expression that
    // evaluates to a struct of param attributes.
    let attribute_collection_expr = tag_attrs.get("attributecollection").and_then(|raw| {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let stripped = strip_hashes(trimmed);
        if stripped != trimmed {
            Some(stripped)
        } else {
            // Bare identifier (no hashes) — treat as variable reference.
            Some(trimmed.to_string())
        }
    });

    // Convert value to script expression
    let value_expr = if null.is_literal_true() {
        "\"\"".to_string()
    } else if value_raw.is_empty() {
        "\"\"".to_string()
    } else if !value_raw.contains('#') {
        // Pure literal string
        format!("\"{}\"", escape_for_string_literal(&value_raw))
    } else {
        let trimmed = value_raw.trim();
        let is_pure_expr = trimmed.starts_with('#')
            && trimmed.ends_with('#')
            && trimmed.len() > 2
            && trimmed[1..trimmed.len() - 1].find('#').is_none();
        if is_pure_expr {
            // Single bare expression — emit unquoted
            trimmed[1..trimmed.len() - 1].to_string()
        } else {
            // Mixed literal text + #expr# interpolation — emit as a quoted
            // CFML string with hashes intact; the lexer handles `#expr#`
            // interpolation inside double-quoted strings. Quotes are doubled
            // (escape_for_string_literal), not backslash-escaped.
            format!("\"{}\"", escape_for_string_literal(&value_raw))
        }
    };

    CfQueryParam {
        value_expr,
        cfsqltype,
        null,
        list,
        separator,
        attribute_collection_expr,
        explicit_value,
        explicit_cfsqltype,
        explicit_null,
        explicit_list,
        explicit_separator,
    }
}

/// Format a `CfQueryParam` as a CFScript struct literal for the queryExecute
/// params array.
fn cfqueryparam_to_literal(p: &CfQueryParam) -> String {
    if let Some(ac_expr) = &p.attribute_collection_expr {
        // Build explicit-only overrides; if none, just hand the
        // user's struct straight through.
        let mut explicit = Vec::new();
        if p.explicit_value || p.explicit_null {
            explicit.push(format!("value: {}", p.value_expr));
        }
        if p.explicit_cfsqltype {
            explicit.push(format!("cfsqltype: \"{}\"", p.cfsqltype));
        }
        if p.explicit_null {
            explicit.push(format!("null: {}", p.null.to_script()));
        }
        if p.explicit_list {
            explicit.push(format!("list: {}", p.list.to_script()));
        }
        if p.explicit_separator {
            explicit.push(format!("separator: \"{}\"", p.separator));
        }
        if explicit.is_empty() {
            ac_expr.clone()
        } else {
            // duplicate() so we don't mutate the user's struct;
            // structAppend(..., ..., true) lets the explicit
            // overrides win.
            format!(
                "structAppend(duplicate({}), {{ {} }}, true)",
                ac_expr,
                explicit.join(", ")
            )
        }
    } else {
        let mut parts = Vec::new();
        parts.push(format!("value: {}", p.value_expr));
        parts.push(format!("cfsqltype: \"{}\"", p.cfsqltype));
        match &p.null {
            BoolAttr::Literal(true) => parts.push("null: true".to_string()),
            BoolAttr::Literal(false) => {}
            expr => parts.push(format!("null: {}", expr.to_script())),
        }
        if !matches!(p.list, BoolAttr::Literal(false)) {
            parts.push(format!("list: {}", p.list.to_script()));
            if p.separator != "," {
                parts.push(format!("separator: \"{}\"", p.separator));
            }
        }
        format!("{{ {} }}", parts.join(", "))
    }
}

/// Does a cfquery body contain control-flow / script tags (anything other than
/// plain SQL text and `<cfqueryparam>`)? If so the SQL and bound-param set can
/// vary at runtime and must be built by executing the body.
fn body_has_control_flow(body: &str) -> bool {
    body_has_control_flow_except(body, &["cfqueryparam"])
}

/// Emit a `{ type:..., name:..., value:..., file:..., encoded:..., mimeType:... }`
/// struct literal from parsed `<cfhttpparam>` attributes.
fn cfhttpparam_attrs_to_literal(
    tag_attrs: &std::collections::HashMap<String, String>,
    quoted: &std::collections::HashSet<String>,
) -> String {
    let mut parts = Vec::new();
    if let Some(t) = tag_attrs.get("type") {
        parts.push(format!("type: \"{}\"", t.to_lowercase()));
    }
    if let Some(n) = tag_attrs.get("name") {
        parts.push(format!("name: {}", format_attr_value(n, quoted.contains("name"))));
    }
    if let Some(v) = tag_attrs.get("value") {
        parts.push(format!("value: {}", format_attr_value(v, quoted.contains("value"))));
    }
    if let Some(f) = tag_attrs.get("file") {
        parts.push(format!("file: {}", format_attr_value(f, quoted.contains("file"))));
    }
    if let Some(e) = tag_attrs.get("encoded") {
        parts.push(format!("encoded: \"{}\"", e));
    }
    if let Some(m) = tag_attrs.get("mimetype") {
        parts.push(format!("mimeType: \"{}\"", m));
    }
    format!("{{ {} }}", parts.join(", "))
}

/// Emit a `{ name:..., value:..., file:..., type:..., disposition:... }` struct
/// literal from parsed `<cfmailparam>` attributes.
fn cfmailparam_attrs_to_literal(
    tag_attrs: &std::collections::HashMap<String, String>,
    quoted: &std::collections::HashSet<String>,
) -> String {
    let mut parts = Vec::new();
    if let Some(n) = tag_attrs.get("name") {
        parts.push(format!("name: {}", format_attr_value(n, quoted.contains("name"))));
    }
    if let Some(v) = tag_attrs.get("value") {
        parts.push(format!("value: {}", format_attr_value(v, quoted.contains("value"))));
    }
    if let Some(f) = tag_attrs.get("file") {
        parts.push(format!("file: {}", format_attr_value(f, quoted.contains("file"))));
    }
    if let Some(t) = tag_attrs.get("type") {
        parts.push(format!("type: \"{}\"", t.to_lowercase()));
    }
    if let Some(d) = tag_attrs.get("disposition") {
        parts.push(format!("disposition: \"{}\"", d));
    }
    format!("{{ {} }}", parts.join(", "))
}

/// Emit a `<cfmailpart>` attrs-only literal (everything except body, which is
/// captured separately via savecontent in the runtime path).
fn cfmailpart_attrs_only_literal(
    tag_attrs: &std::collections::HashMap<String, String>,
) -> String {
    let mut parts = Vec::new();
    if let Some(t) = tag_attrs.get("type") {
        parts.push(format!("type: \"{}\"", t.to_lowercase()));
    }
    if let Some(c) = tag_attrs.get("charset") {
        parts.push(format!("charset: \"{}\"", c));
    }
    format!("{{ {} }}", parts.join(", "))
}

/// Emit a `{ value:..., cfsqltype:... }` struct literal from parsed
/// `<cfprocparam>` attributes.
fn cfprocparam_attrs_to_literal(
    tag_attrs: &std::collections::HashMap<String, String>,
    quoted: &std::collections::HashSet<String>,
) -> String {
    let mut parts = Vec::new();
    match tag_attrs.get("value") {
        Some(v) => parts.push(format!("value: {}", format_attr_value(v, quoted.contains("value")))),
        None => parts.push("value: \"\"".to_string()),
    }
    if let Some(t) = tag_attrs.get("cfsqltype") {
        parts.push(format!("cfsqltype: \"{}\"", t));
    }
    if let Some(n) = tag_attrs.get("null") {
        parts.push(format!("null: {}", format_attr_value(n, quoted.contains("null"))));
    }
    if let (Some(t), Some(v)) = (tag_attrs.get("type"), tag_attrs.get("variable")) {
        parts.push(format!("type: \"{}\", variable: \"{}\"", t.to_ascii_lowercase(), v));
    }
    format!("{{ {} }}", parts.join(", "))
}

/// Same as `body_has_control_flow` but treats the named cf-tags as inert
/// (i.e. they don't count as control flow). Used by the container-tag
/// runtime-vs-static decision: `cfhttp`/`cfmail`/`cfstoredproc` bodies
/// holding only their own child tags can stay on the cheap static-scan
/// path, while bodies wrapping those children in `<cfif>`/`<cfloop>`
/// must switch to runtime assembly.
fn body_has_control_flow_except(body: &str, allowed: &[&str]) -> bool {
    let lower = body.to_lowercase();
    let mut search = lower.as_str();
    while let Some(pos) = search.find("<cf") {
        let rest = &search[pos + 1..]; // after '<'
        let name: String = rest.chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if !allowed.iter().any(|a| a.eq_ignore_ascii_case(&name)) {
            return true;
        }
        search = &search[pos + 3..];
    }
    false
}

/// Scan SQL body for <cfqueryparam> tags, replace them with ? placeholders,
/// and collect structured parameter info.
fn scan_cfqueryparam_tags(sql_body: &str) -> (String, Vec<CfQueryParam>) {
    let mut result = String::with_capacity(sql_body.len());
    let mut params = Vec::new();
    let chars: Vec<char> = sql_body.chars().collect();
    let len = chars.len();
    let mut i = 0;

    while i < len {
        // Look for <cfqueryparam
        if i + 14 < len && chars[i] == '<' {
            let ahead: String = chars[i..std::cmp::min(i + 14, len)].iter().collect();
            if ahead.to_lowercase().starts_with("<cfqueryparam") {
                // Check if followed by space or > (not a different tag)
                let next_after = chars.get(i + 13);
                if next_after == Some(&' ') || next_after == Some(&'>') || next_after == Some(&'/') || next_after == Some(&'\t') || next_after == Some(&'\n') {
                    // Parse the tag attributes
                    let name_end = i + 13; // after "cfqueryparam"
                    let (tag_attrs, _, _) = parse_tag_attributes(&chars, name_end, len);

                    params.push(parse_cfqueryparam_attrs(&tag_attrs));

                    // Replace with ? placeholder
                    result.push('?');

                    // Skip to end of <cfqueryparam> tag
                    while i < len && chars[i] != '>' {
                        i += 1;
                    }
                    if i < len {
                        i += 1; // skip >
                    }
                    continue;
                }
            }
        }
        result.push(chars[i]);
        i += 1;
    }

    (result, params)
}

/// Process hash expressions in SQL for cfquery.
/// Converts #var# to string concatenation: `"..." & var & "..."`
/// Returns a script expression that builds the final SQL string.
fn process_sql_hashes(sql: &str) -> String {
    // Preserve line breaks: SQL `--` comments are line-scoped, so flattening
    // newlines to spaces would make the comment swallow the rest of the
    // statement (e.g. `SELECT a\n-- note\nFROM t` -> `SELECT a -- note FROM t`).
    // Normalize CRLF / bare CR to LF so the generated string keeps real breaks.
    let sql = sql.trim().replace("\r\n", "\n").replace('\r', "\n");

    if !sql.contains('#') {
        // No hash expressions — simple string literal. CFML escapes an embedded
        // double-quote by DOUBLING it (""), not with a backslash; SQL bodies use
        // double-quoted identifiers (AS "where"), so a backslash escape would
        // terminate the string early and fail to parse.
        return format!("\"{}\"", sql.replace('"', "\"\""));
    }

    // Split on hash pairs and build concatenation
    let chars: Vec<char> = sql.chars().collect();
    let len = chars.len();
    let mut parts: Vec<String> = Vec::new();
    let mut current_text = String::new();
    let mut i = 0;

    while i < len {
        if chars[i] == '#' {
            // `##` is an ESCAPED literal hash, not the start of an expression.
            // Without this, `SELECT 'Order ###x#'` (literal `#` then `#x#`)
            // matched the closing hash at the second `#`, emitted an EMPTY
            // expression, and produced malformed script — reported as the
            // baffling "Expected RParen, found Identifier(\"x\")".
            //
            // The doubled form is kept, not collapsed to one `#`: this text is
            // emitted into a CFML string literal below, so a bare `#` would be
            // read back as an interpolation opener by our own lexer. `##` is
            // exactly how that literal hash is spelled in the generated source.
            if i + 1 < len && chars[i + 1] == '#' {
                current_text.push_str("##");
                i += 2;
                continue;
            }
            // Look for the MATCHING closing `#`, skipping `#` that live inside
            // nested string literals (and honouring paren depth). A naive
            // "next `#`" scan split a nested interpolation like
            // `#right("IX_#arguments.table#",30)#` at the inner `#`, extracting
            // the malformed expression `right("IX_` and failing to parse — this
            // is exactly what broke Mura/Masa's `dbCreateIndex` SQL. Reuse the
            // same string-aware scanner the general interpolation path uses.
            if let Some(end) = find_closing_hash(&chars, i + 1, len) {
                // Flush current text
                if !current_text.is_empty() {
                    parts.push(format!("\"{}\"", current_text.replace('"', "\"\"")));
                    current_text = String::new();
                }
                // Extract expression
                let expr: String = chars[i + 1..end].iter().collect();
                parts.push(expr);
                i = end + 1;
                continue;
            }
        }
        current_text.push(chars[i]);
        i += 1;
    }

    // Flush remaining text
    if !current_text.is_empty() {
        parts.push(format!("\"{}\"", current_text.replace('"', "\"\"")));
    }

    if parts.len() == 1 {
        parts.into_iter().next().unwrap()
    } else {
        parts.join(" & ")
    }
}

/// Parse <cfhttpparam> tags from the body of a <cfhttp> tag.
/// Returns a vector of struct literal strings like: { type: "header", name: "X-Custom", value: "foo" }
/// NOTE (issue #55): this is a compile-time scan — it does not execute control
/// flow, so cfhttpparams inside a <cfloop>/<cfif> are missed. Needs the runtime
/// param-building treatment cfquery received in 28af97d.
fn parse_cfhttpparam_tags(body: &str) -> Vec<String> {
    let mut params = Vec::new();
    let chars: Vec<char> = body.chars().collect();
    let len = chars.len();
    let mut i = 0;

    while i < len {
        if i + 13 < len && chars[i] == '<' {
            let ahead: String = chars[i..std::cmp::min(i + 13, len)].iter().collect();
            if ahead.to_lowercase().starts_with("<cfhttpparam") {
                let next_after = chars.get(i + 12);
                if next_after == Some(&' ') || next_after == Some(&'>') || next_after == Some(&'/') || next_after == Some(&'\t') || next_after == Some(&'\n') {
                    let name_end = i + 12;
                    let (tag_attrs, quoted, _) = parse_tag_attributes(&chars, name_end, len);

                    let mut parts = Vec::new();
                    if let Some(t) = tag_attrs.get("type") {
                        parts.push(format!("type: \"{}\"", t.to_lowercase()));
                    }
                    // name/value/file may contain #expr# interpolation inside an
                    // otherwise-literal quoted string (e.g. value="value-#x#").
                    // format_attr_value emits literal segments quoted and only
                    // evaluates the #...# parts, instead of strip_hashes turning the
                    // whole thing into a bare (mis-parsed) expression.
                    if let Some(n) = tag_attrs.get("name") {
                        parts.push(format!("name: {}", format_attr_value(n, quoted.contains("name"))));
                    }
                    if let Some(v) = tag_attrs.get("value") {
                        parts.push(format!("value: {}", format_attr_value(v, quoted.contains("value"))));
                    }
                    if let Some(f) = tag_attrs.get("file") {
                        parts.push(format!("file: {}", format_attr_value(f, quoted.contains("file"))));
                    }
                    if let Some(e) = tag_attrs.get("encoded") {
                        parts.push(format!("encoded: \"{}\"", e));
                    }
                    if let Some(m) = tag_attrs.get("mimetype") {
                        parts.push(format!("mimeType: \"{}\"", m));
                    }

                    params.push(format!("{{ {} }}", parts.join(", ")));

                    // Skip to end of tag
                    while i < len && chars[i] != '>' {
                        i += 1;
                    }
                    if i < len { i += 1; }
                    continue;
                }
            }
        }
        i += 1;
    }

    params
}

/// Parse <cfmailparam> tags from the body of a <cfmail> tag.
/// Returns a vector of struct literal strings like: { name: "X-Header", value: "foo" }
fn parse_cfmailparam_tags(body: &str) -> Vec<String> {
    let mut params = Vec::new();
    let chars: Vec<char> = body.chars().collect();
    let len = chars.len();
    let mut i = 0;

    while i < len {
        if i + 12 < len && chars[i] == '<' {
            let ahead: String = chars[i..std::cmp::min(i + 13, len)].iter().collect();
            if ahead.to_lowercase().starts_with("<cfmailparam") {
                let next_after = chars.get(i + 12);
                if next_after == Some(&' ') || next_after == Some(&'>') || next_after == Some(&'/') || next_after == Some(&'\t') || next_after == Some(&'\n') {
                    let name_end = i + 12;
                    let (tag_attrs, quoted, _) = parse_tag_attributes(&chars, name_end, len);

                    let mut parts = Vec::new();
                    // name/value/file may contain #expr# interpolation inside an
                    // otherwise-literal quoted string (e.g. value="x-#var#").
                    // format_attr_value emits literal segments quoted and only
                    // evaluates the #...# parts, instead of strip_hashes turning the
                    // whole thing into a bare (mis-parsed) expression.
                    if let Some(n) = tag_attrs.get("name") {
                        parts.push(format!("name: {}", format_attr_value(n, quoted.contains("name"))));
                    }
                    if let Some(v) = tag_attrs.get("value") {
                        parts.push(format!("value: {}", format_attr_value(v, quoted.contains("value"))));
                    }
                    if let Some(f) = tag_attrs.get("file") {
                        parts.push(format!("file: {}", format_attr_value(f, quoted.contains("file"))));
                    }
                    if let Some(t) = tag_attrs.get("type") {
                        parts.push(format!("type: \"{}\"", t.to_lowercase()));
                    }
                    if let Some(d) = tag_attrs.get("disposition") {
                        parts.push(format!("disposition: \"{}\"", d));
                    }

                    params.push(format!("{{ {} }}", parts.join(", ")));

                    while i < len && chars[i] != '>' { i += 1; }
                    if i < len { i += 1; }
                    continue;
                }
            }
        }
        i += 1;
    }

    params
}

/// Parse <cfmailpart> tags from the body of a <cfmail> tag.
/// Returns (parts_vec, remaining_body_text) where remaining_body_text has child tags stripped.
fn parse_cfmailpart_tags(body: &str) -> (Vec<String>, String) {
    let mut parts = Vec::new();
    let mut remaining = body.to_string();
    let chars: Vec<char> = body.chars().collect();
    let len = chars.len();
    let mut i = 0;
    let mut remove_ranges: Vec<(usize, usize)> = Vec::new();

    while i < len {
        if i + 11 < len && chars[i] == '<' {
            let ahead: String = chars[i..std::cmp::min(i + 12, len)].iter().collect();
            if ahead.to_lowercase().starts_with("<cfmailpart") {
                let next_after = chars.get(i + 11);
                if next_after == Some(&' ') || next_after == Some(&'>') || next_after == Some(&'/') || next_after == Some(&'\t') || next_after == Some(&'\n') {
                    let tag_start = i;
                    let name_end = i + 11;
                    let (tag_attrs, _, _) = parse_tag_attributes(&chars, name_end, len);

                    // Find > to get start of body content
                    while i < len && chars[i] != '>' { i += 1; }
                    if i < len { i += 1; }
                    let content_start = i;

                    // Find closing </cfmailpart>
                    let close_tag = "</cfmailpart>";
                    let mut found_close = false;
                    let close_len = close_tag.len();
                    while i + close_len <= len {
                        let slice: String = chars[i..i + close_len].iter().collect();
                        if slice.to_lowercase() == close_tag {
                            let content: String = chars[content_start..i].iter().collect();
                            let mut part_parts = Vec::new();
                            if let Some(t) = tag_attrs.get("type") {
                                part_parts.push(format!("type: \"{}\"", t.to_lowercase()));
                            }
                            if let Some(c) = tag_attrs.get("charset") {
                                part_parts.push(format!("charset: \"{}\"", c));
                            }
                            let content_trimmed = content.trim();
                            part_parts.push(format!("body: \"{}\"", content_trimmed.replace('"', "\"\"")));
                            parts.push(format!("{{ {} }}", part_parts.join(", ")));

                            i += close_len;
                            // Skip past >
                            while i < len && chars[i] != '>' { i += 1; }
                            if i < len { i += 1; }
                            remove_ranges.push((tag_start, i));
                            found_close = true;
                            break;
                        }
                        i += 1;
                    }
                    if found_close { continue; }
                }
            }
            // Also remove <cfmailparam> tags from remaining body
            if ahead.to_lowercase().starts_with("<cfmailparam") {
                let tag_start = i;
                while i < len && chars[i] != '>' { i += 1; }
                if i < len { i += 1; }
                remove_ranges.push((tag_start, i));
                continue;
            }
        }
        i += 1;
    }

    // Remove child tag ranges from remaining body (reverse order to preserve indices)
    for (start, end) in remove_ranges.iter().rev() {
        let start_byte = chars[..*start].iter().collect::<String>().len();
        let end_byte = chars[..*end].iter().collect::<String>().len();
        remaining.replace_range(start_byte..end_byte, "");
    }

    (parts, remaining)
}

/// Represents a stored procedure parameter
struct ProcParam {
    value: Option<String>,
    cfsqltype: Option<String>,
    null: Option<String>,
    /// `type`: in (default), out or inout.
    mode: Option<String>,
    /// `variable`: where an OUT/INOUT value is assigned.
    variable: Option<String>,
}

impl ProcParam {
    /// The variable an OUT/INOUT parameter assigns, if it is one.
    fn out_variable(&self) -> Option<&str> {
        let mode = self.mode.as_deref().unwrap_or("in").to_ascii_lowercase();
        if mode == "out" || mode == "inout" {
            self.variable.as_deref().filter(|v| !v.is_empty())
        } else {
            None
        }
    }
}

/// Parse <cfprocparam> tags from the body of a <cfstoredproc> tag.
fn parse_cfprocparam_tags(body: &str) -> Vec<ProcParam> {
    let mut params = Vec::new();
    let chars: Vec<char> = body.chars().collect();
    let len = chars.len();
    let mut i = 0;

    while i < len {
        if i + 12 < len && chars[i] == '<' {
            let ahead: String = chars[i..std::cmp::min(i + 13, len)].iter().collect();
            if ahead.to_lowercase().starts_with("<cfprocparam") {
                let next_after = chars.get(i + 12);
                if next_after == Some(&' ') || next_after == Some(&'>') || next_after == Some(&'/') || next_after == Some(&'\t') || next_after == Some(&'\n') {
                    let name_end = i + 12;
                    let (tag_attrs, _, _) = parse_tag_attributes(&chars, name_end, len);

                    params.push(ProcParam {
                        value: tag_attrs.get("value").cloned(),
                        cfsqltype: tag_attrs.get("cfsqltype").cloned(),
                        null: tag_attrs.get("null").cloned(),
                        mode: tag_attrs.get("type").cloned(),
                        variable: tag_attrs.get("variable").cloned(),
                    });

                    while i < len && chars[i] != '>' { i += 1; }
                    if i < len { i += 1; }
                    continue;
                }
            }
        }
        i += 1;
    }

    params
}

/// Parse <cfprocresult> tags from the body of a <cfstoredproc> tag.
/// Returns Vec<(result_variable_name, resultset_number, maxrows attribute)>
fn parse_cfprocresult_tags(body: &str) -> Vec<(String, usize, Option<String>)> {
    let mut results = Vec::new();
    let chars: Vec<char> = body.chars().collect();
    let len = chars.len();
    let mut i = 0;

    while i < len {
        if i + 13 < len && chars[i] == '<' {
            let ahead: String = chars[i..std::cmp::min(i + 14, len)].iter().collect();
            if ahead.to_lowercase().starts_with("<cfprocresult") {
                let next_after = chars.get(i + 13);
                if next_after == Some(&' ') || next_after == Some(&'>') || next_after == Some(&'/') || next_after == Some(&'\t') || next_after == Some(&'\n') {
                    let name_end = i + 13;
                    let (tag_attrs, _, _) = parse_tag_attributes(&chars, name_end, len);

                    let name = tag_attrs.get("name").cloned().unwrap_or_else(|| "cfresult".to_string());
                    let resultset: usize = tag_attrs.get("resultset")
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(1);
                    results.push((name, resultset, tag_attrs.get("maxrows").cloned()));

                    while i < len && chars[i] != '>' { i += 1; }
                    if i < len { i += 1; }
                    continue;
                }
            }
        }
        i += 1;
    }

    results
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tree of `src`, rendered, for assertions on what was built.
    fn built(src: &str) -> String {
        format!("{:?}", crate::tag_ast::program_from_source(src, "t.cfm").unwrap())
    }

    /// The string literals of the call to `name`, in order (its first few arguments).
    fn string_args(tree: &str, name: &str) -> Vec<String> {
        let at = tree.find(&format!("name: \"{name}\"")).expect("call");
        let mut out = Vec::new();
        let mut rest = &tree[at..];
        while let Some(i) = rest.find("String(\"") {
            let tail = &rest[i + 8..];
            let end = tail.find("\")").unwrap();
            out.push(tail[..end].to_string());
            rest = &tail[end..];
            if out.len() == 4 {
                break;
            }
        }
        out
    }

    /// `İ` lowercases to two characters (3 bytes vs 2). The parser found tag
    /// positions in a lowercased copy and sliced the ORIGINAL with them, so one
    /// `İ` before a tag and a multi-byte character after it put the slice
    /// inside that character and panicked the compiler.
    #[test]
    fn test_tld_offsets_survive_length_changing_lowercase() {
        let dir = std::env::temp_dir().join(format!("rustcfml_tld_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lib.tld");
        std::fs::write(
            &path,
            "<taglib><description>\u{130}</description>\
             <tag><name>Hello</name><tag-file>hello.cfm</tag-file></tag>\u{e9}\
             <tag><name>upper</name></tag></taglib>",
        )
        .unwrap();
        let map = parse_tld_file(&path.to_string_lossy());
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(map.get("hello").map(String::as_str), Some("hello.cfm"));
        assert_eq!(map.get("upper").map(String::as_str), Some("upper.cfm"));
    }

    /// Every `<cfhttp>` attribute must reach the options struct. The lowering
    /// used to copy a fixed ten-key whitelist, so `name=`/`file=`/`path=` (and
    /// throwOnError/redirect/port/proxyPort/encodeURL, all implemented in the
    /// runtime) were discarded at compile time — docs known-issues §27.
    /// `<cfdump>` forwarded only var/label/expand/top, so `output=` (console or
    /// a file) and `abort=` were discarded — docs known-issues §27.
    #[test]
    fn test_cfdump_forwards_output_and_abort() {
        let result = format!(
            "{:?}",
            crate::tag_ast::program_from_source(
                r##"<cfdump var="#x#" label="L" output="console" abort="true" top="3">"##,
                "t.cfm"
            )
            .unwrap()
        );
        for key in ["label", "output", "abort", "top"] {
            assert!(result.contains(&format!("\"{key}\"")), "cfdump dropped `{}`: {}", key, result);
        }
    }

    /// `<cffile action="copy"/"move">` dropped `nameConflict=`, so every
    /// conflicting copy silently overwrote — docs known-issues §27.
    #[test]
    fn test_cffile_forwards_nameconflict() {
        let copied = built(r#"<cffile action="copy" source="a.txt" destination="b.txt" nameConflict="makeunique">"#);
        assert!(copied.contains("filecopy") || copied.contains("fileCopy"), "unexpected: {copied}");
        assert!(copied.contains("makeunique"), "unexpected: {copied}");
        let moved = built(r#"<cffile action="move" source="a.txt" destination="b.txt" nameConflict="error">"#);
        assert!(moved.contains("filemove") || moved.contains("fileMove"), "unexpected: {moved}");
        assert!(moved.contains("\"error\""), "unexpected: {moved}");
    }

    /// `<cfinvoke webservice=…>` used to pass the WSDL URL as a method ARGUMENT
    /// with an empty component. There is no SOAP client, so say so — at runtime,
    /// not compile time, so an app containing an unreached SOAP call still starts.
    #[test]
    fn test_cfinvoke_webservice_throws_at_runtime() {
        let result = format!(
            "{:?}",
            crate::tag_ast::program_from_source(r#"<cfinvoke webservice="http://x/y?wsdl" method="m" returnvariable="r">"#, "t.cfm").unwrap()
        );
        assert!(result.contains(r#"name: "throw""#), "unexpected build: {result}");
        assert!(result.contains("webservice= is not supported"), "unexpected message: {result}");
        assert!(!result.contains("__cfinvoke"), "still invokes a component: {result}");
    }

    #[test]
    fn test_cfhttp_forwards_every_attribute() {
        let result = format!(
            "{:?}",
            crate::tag_ast::program_from_source(
                r#"<cfhttp url="http://x/y" name="q" file="a.txt" path="/tmp" throwOnError="true" redirect="false" port="8080" encodeURL="false" delimiter="|" firstRowAsHeaders="false" columns="a,b" result="r">"#,
                "t.cfm"
            )
            .unwrap()
        )
        .to_lowercase();
        for key in [
            "name", "file", "path", "throwonerror", "redirect", "port", "encodeurl",
            "delimiter", "firstrowasheaders", "columns",
        ] {
            assert!(
                result.contains(&format!("\"{}\"", key)),
                "cfhttp dropped `{}` when built: {}",
                key,
                result
            );
        }
        // `result` is the assignment target, not an option.
        assert!(result.contains(r#"left: identifier(identifier { name: "r""#) && result.contains("operator: assign"), "unexpected target: {result}");
        assert!(!result.contains(r#"string("result")"#), "result is not an option: {result}");
    }

    /// `<cfloop query>`'s row window (`startrow`/`endrow`/`maxrows`) and
    /// `group=` reached the lowering and were dropped, so every row was
    /// iterated and a grouped loop had no control break — docs known-issues §27.
    #[test]
    fn test_cfloop_query_window_and_group_are_lowered() {
        let windowed = built(r#"<cfloop query="q" startrow="2" endrow="4">X</cfloop>"#);
        assert!(windowed.contains("__cfloopq_sr_"), "startrow dropped: {windowed}");
        assert!(windowed.contains("__cfloopq_er_"), "endrow dropped: {windowed}");

        let grouped = built(r#"<cfloop query="q" group="dept">A<cfloop>B</cfloop></cfloop>"#);
        // Control break: compareNoCase is the default (Lucee-probed), and the
        // bare inner <cfloop> becomes the per-group detail iteration.
        assert!(grouped.contains("compareNoCase"), "group break missing: {grouped}");
        assert!(grouped.contains("__cfg_sub_"), "detail block missing: {grouped}");
    }

    /// The block form must be wrapped in a `finally` that ends the transaction
    /// however control leaves the body — a `return`/`break` out of it otherwise
    /// ran neither the commit nor the rollback (GH #308).
    #[test]
    fn test_cftransaction_block_ends_in_a_finally() {
        let tree = built(r#"<cftransaction>X</cftransaction>"#);
        assert!(
            tree.contains("finally_body: Some") && tree.contains("__cftransaction_end"),
            "block has no finally: {tree}"
        );
    }

    /// `__cftransaction_start` takes (action, isolation, datasource) in FIXED
    /// positions. Emitting only the attributes present shifted `isolation` into
    /// the datasource slot, so `<cftransaction isolation="serializable">` tried
    /// to open a connection to a datasource named "serializable".
    #[test]
    fn test_cftransaction_emits_all_three_argument_positions() {
        let iso_only = built(r#"<cftransaction isolation="serializable">X</cftransaction>"#);
        assert_eq!(string_args(&iso_only, "__cftransaction_start"), ["begin", "serializable", "", "block"]);
        let ds_only = built(r#"<cftransaction datasource="ds1">X</cftransaction>"#);
        assert_eq!(string_args(&ds_only, "__cftransaction_start"), ["begin", "", "ds1", "block"]);
    }

    #[test]
    fn test_cfset() {
        let input = "<cfset x = 5>";
        assert!(has_cfml_tags(input));
        let result = built(input);
        assert!(result.contains("name: \"x\"") && result.contains("Int(5)"), "{result}");
    }

    /// `<cfloop times=N>` must lower to a counted `for`, never to the
    /// `while (true)` fallback that used to hang the request.
    #[test]
    fn test_cfloop_times_is_a_counted_loop() {
        let result = built(r#"<cfloop times="3">X</cfloop>"#);
        assert!(!result.contains("While("), "times= fell through to the infinite-loop fallback: {result}");
        assert!(result.contains("__cfloop_timesmax_"), "unexpected build: {result}");
    }

    /// Lucee 7.0.4: "Wrong Context, when you use attribute times, no other
    /// attributes are allowed". There is no `index` binding for this form.
    #[test]
    fn test_cfloop_times_rejects_other_attributes() {
        let err = crate::tag_ast::program_from_source(r#"<cfloop times="3" index="i">X</cfloop>"#, "t.cfm")
            .expect_err("times= with index= must be a compile error");
        assert!(err.contains("no other attributes are allowed"), "unexpected error: {err}");
    }

    /// An unrecognised loop form must fail loudly. Emitting `while (true)` for
    /// it turned every unimplemented attribute into an unbounded hang.
    #[test]
    fn test_cfloop_unknown_form_is_an_error_not_an_infinite_loop() {
        let err = crate::tag_ast::program_from_source(r#"<cfloop wibble="3">X</cfloop>"#, "t.cfm")
            .expect_err("an unrecognised <cfloop> form must be a compile error");
        assert!(err.contains("no recognised loop form"), "unexpected error: {err}");
    }

    /// Lucee runs a `<cfloop>` with no loop form once, rather than refusing it (7.1.2).
    #[test]
    fn test_cfloop_no_attributes_runs_its_body_once() {
        crate::tag_ast::program_from_source("<cfloop>X</cfloop>", "t.cfm").expect("<cfloop> with no attributes compiles");
    }

    #[test]
    fn test_cfif() {
        let input = "<cfif x GT 5>yes</cfif>";
        let result = built(input);
        assert!(result.contains("If(") && result.contains("name: \"x\""), "{result}");
    }

    #[test]
    fn test_cfoutput_hash() {
        let input = "<cfoutput>#name#</cfoutput>";
        let result = built(input);
        assert!(result.contains("name: \"writeOutput\"") && result.contains("name: \"name\""), "{result}");
    }

    #[test]
    fn test_cfloop_index() {
        let input = r#"<cfloop from="1" to="10" index="i">body</cfloop>"#;
        let result = built(input);
        // cfloop chooses its direction at runtime from the sign of the step
        // (matching Lucee), so the step is hoisted into a temp.
        assert!(result.contains("__cfloop_step_"), "{result}");
        assert!(result.contains("name: \"i\""), "{result}");
    }

    #[test]
    fn test_single_hash_expr_with_nested_interpolation() {
        // A whole-value `#expr#` whose expression contains a nested `#...#`
        // inside a string literal is still ONE expression and must keep its
        // native type — NOT be coerced through `"" & (...)` string concat.
        // Regression: <cfdbinfo attributeCollection="#getQueryAttrs(name='rs',
        // table='#qualifySchema(t)#',type='columns')#"> was arriving as a
        // STRING, so cfdbinfo could not find [name] (Masa admin boot).
        let raw = "#getQueryAttrs(name='rs',table='#qualifySchema(t)#',type='columns')#";
        let out = format_attr_value(raw, true);
        assert!(!out.starts_with("\"\" &"), "must not string-coerce: {out}");
        assert_eq!(
            out,
            "getQueryAttrs(name='rs',table='#qualifySchema(t)#',type='columns')"
        );

        // Plain single-expression case still works (no nested hash).
        assert_eq!(format_attr_value("#getQueryAttrs(x=1)#", true), "getQueryAttrs(x=1)");

        // Two separate interpolations are NOT a single expression — the
        // interpolation (concat) path must still apply.
        assert!(format_attr_value("#a#-#b#", true).contains(" & "));
        // Trailing literal after the expression is also interpolation.
        assert!(format_attr_value("#a#x", true).contains(" & "));
    }

    #[test]
    fn a_child_end_tag_does_not_close_a_parent_whose_name_it_extends() {
        // `</cfdocument` is a prefix of `</cfdocumentitem>`: the parent's body
        // must run to ITS end tag, child included.
        let out = built(
            r#"<cfdocument format="pdf">A<cfdocumentitem type="header">H</cfdocumentitem>B</cfdocument>"#,
        );
        assert_eq!(out.matches("name: \"__cftag_start\"").count(), 2, "{out}");
        assert_eq!(out.matches("name: \"__cftag_end\"").count(), 2, "{out}");
        let item = out.find("String(\"documentitem\")").unwrap();
        let b = out.find("String(\"B\")").unwrap();
        let last_end = out.rfind("name: \"__cftag_end\"").unwrap();
        assert!(item < b && b < last_end, "B belongs to the document body: {out}");

        // The same for custom tags: `</cf_box` is a prefix of `</cf_boxed>`.
        let out = built(r#"<cf_box>x<cf_boxed>y</cf_boxed>z</cf_box>"#);
        assert_eq!(out.matches("name: \"__cfcustomtag_start\"").count(), 2, "{out}");
    }

    #[test]
    fn an_unimplemented_tag_lowers_to_the_extension_tag_pair() {
        let out = built(r##"<cfpdf action="merge" name="out"><cfpdfparam source="#f#"/></cfpdf>"##);
        assert_eq!(out.matches("name: \"__cftag_start\"").count(), 2, "{out}");
        assert!(out.contains("String(\"pdf\")") && out.contains("String(\"pdfparam\")"), "{out}");
        assert!(out.contains("String(\"merge\")") && out.contains("String(\"out\")"), "{out}");
        assert_eq!(out.matches("name: \"__cftag_end\"").count(), 2, "{out}");
        assert!(!out.contains("name: \"throw\""), "{out}");
    }

    #[test]
    fn test_cfhttpparam_value_interpolation() {
        // A quoted attr with #expr# must interpolate (literal segment quoted,
        // expression in parens), NOT be stripped into a bare expression that
        // parses as `value - paramValue`.
        let input = r#"<cfhttp url="http://x"><cfhttpparam type="url" name="probe" value="value-#paramValue#"></cfhttp>"#;
        let result = built(input);
        assert!(result.contains(r#"String("value-")"#) && result.contains(r#"name: "paramValue""#), "got: {result}");
        assert!(!result.contains(r#""value-paramValue""#), "got: {result}");
        // Plain literal (no hashes) stays a quoted literal string.
        let input2 = r#"<cfhttp url="http://x"><cfhttpparam type="url" name="probe" value="static-val"></cfhttp>"#;
        let plain = built(input2);
        assert!(plain.contains(r#"String("static-val")"#) && !plain.contains("paramValue"), "got: {plain}");
    }

    #[test]
    fn test_cfmailparam_value_interpolation() {
        let input = r#"<cfmail to="a@b.c" from="c@d.e" subject="s"><cfmailparam name="X-Tag" value="tok-#mailVar#"></cfmail>"#;
        let result = format!("{:?}", crate::tag_ast::program_from_source(input, "t.cfm").unwrap());
        assert!(result.contains(r#"String("tok-")"#) && result.contains(r#"name: "mailVar""#), "got: {result}");
        assert!(!result.contains(r#""tok-mailVar""#), "got: {result}");
    }

    #[test]
    fn test_cfquery_preserves_sql_line_comment_newlines() {
        // A `--` SQL comment is line-scoped; the lowered query string must keep
        // the newline so the comment does not swallow the following clauses.
        let input = "<cfquery name=\"q\" dbtype=\"query\">\nSELECT name\n-- comment\nFROM src\nWHERE id = #targetId#\n</cfquery>";
        let result = built(input);
        assert!(
            result.contains("SELECT name\\n-- comment\\nFROM src\\nWHERE id = "),
            "got: {result}"
        );
        assert!(
            !result.contains("SELECT name -- comment FROM src"),
            "got: {result}"
        );
    }

    #[test]
    fn test_unclosed_cfscript_is_a_compile_error() {
        // A <cfscript> with no </cfscript> before EOF is rejected by Lucee/ACF
        // at compile time. The strict entry point must surface that rather than
        // silently emitting the unterminated body as literal output.
        let input = "<cfscript>\nwriteOutput(\"hi\");\nx = 1 + 1;\n";
        let err = crate::tag_ast::program_from_source(input, "t.cfm")
            .expect_err("unclosed <cfscript> must be a compile error");
        assert!(err.contains("cfscript"), "got: {err}");
    }

    #[test]
    fn test_closed_cfscript_is_ok() {
        let input = "<cfscript>\nx = 1 + 1;\n</cfscript>";
        let out = built(input);
        assert!(out.contains("name: \"x\""), "got: {out}");
    }
}

/// The pieces of a `<cfquery>` whose body is plain SQL (no control-flow tags),
/// as CFML expression text: (sql, params array, options struct). The caller has
/// checked the body is not dynamic ([`cfquery_body_is_dynamic`]).
pub(crate) fn cfquery_plain_parts(
    body: &str,
    attrs: &std::collections::HashMap<String, String>,
    attr_order: &[String],
) -> (String, String, String) {
    let sql_raw = strip_cfml_comments(body);
    debug_assert!(!body_has_control_flow(&sql_raw), "a dynamic body is built at run time");
    let (cleaned_sql, query_params) = scan_cfqueryparam_tags(&sql_raw);
    let sql = process_sql_hashes(&cleaned_sql);
    let params = if query_params.is_empty() {
        "[]".to_string()
    } else {
        format!("[{}]", query_params.iter().map(cfqueryparam_to_literal).collect::<Vec<_>>().join(", "))
    };
    (sql, params, cfquery_options(attrs, attr_order))
}

/// A `<cfquery>`'s options struct as expression text: every attribute, then the
/// marker the VM uses to tell the tag from a `queryExecute` call.
pub(crate) fn cfquery_options(
    attrs: &std::collections::HashMap<String, String>,
    attr_order: &[String],
) -> String {
    let mut opts_parts = Vec::new();
    for key in attr_order {
        let Some(raw) = attrs.get(key) else { continue };
        let target = match key.as_str() {
            "returntype" => "returnType",
            "attributecollection" => "attributeCollection",
            "columnkey" => "columnKey",
            "keycolumn" => "keyColumn",
            other => other,
        };
        let target = if !target.is_empty()
            && target.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !target.starts_with(|c: char| c.is_ascii_digit())
        {
            target.to_string()
        } else {
            format!("\"{}\"", target.replace('"', "\"\""))
        };
        let val = strip_hashes(raw);
        if raw != &val {
            opts_parts.push(format!("{}: {}", target, val));
        } else {
            opts_parts.push(format!("{}: \"{}\"", target, raw));
        }
    }
    if !attrs.contains_key("name") && !attrs.contains_key("attributecollection") {
        opts_parts.push("name: \"queryResult\"".to_string());
    }
    opts_parts.push("__cfquery_tag: true".to_string());
    format!("{{ {} }}", opts_parts.join(", "))
}

/// The options struct of a `<cfhttp>` (with its `<cfhttpparam>` children) as
/// expression text. The caller has checked the body holds no control flow.
pub(crate) fn cfhttp_plain_options(
    body: Option<&str>,
    attrs: &std::collections::HashMap<String, String>,
    quoted: &std::collections::HashSet<String>,
    attr_order: &[String],
) -> String {
    let mut opts = cfhttp_option_parts(attrs, quoted, attr_order);
    if let Some(body) = body {
        debug_assert!(!cfhttp_body_is_dynamic(body), "a dynamic body is built at run time");
        let params = parse_cfhttpparam_tags(body);
        if !params.is_empty() {
            opts.push(format!("params: [{}]", params.join(", ")));
        }
    }
    format!("{{ {} }}", opts.join(", "))
}

/// The `key: value` parts of a `<cfhttp>`'s options, one per attribute.
pub(crate) fn cfhttp_option_parts(
    attrs: &std::collections::HashMap<String, String>,
    quoted: &std::collections::HashSet<String>,
    attr_order: &[String],
) -> Vec<String> {
    let mut opts = Vec::new();
    if let Some(ac) = attrs.get("attributecollection") {
        opts.push(format!("attributeCollection: {}", format_attr_value(ac, quoted.contains("attributecollection"))));
    }
    for key in attr_order {
        if key == "result" || key == "attributecollection" {
            continue;
        }
        let Some(v) = attrs.get(key) else { continue };
        opts.push(format!("{}: {}", key, format_attr_value(v, quoted.contains(key))));
    }
    opts
}

/// The options struct of a `<cfmail>` whose body holds no control flow (only
/// `<cfmailparam>` / `<cfmailpart>` children and text), as expression text.
pub(crate) fn cfmail_plain_options(
    body: &str,
    attrs: &std::collections::HashMap<String, String>,
    quoted: &std::collections::HashSet<String>,
    attr_order: &[String],
) -> String {
    debug_assert!(!cfmail_body_is_dynamic(body), "a dynamic body is built at run time");
    let mut opts = cfmail_option_parts(attrs, quoted, attr_order);
    let params = parse_cfmailparam_tags(body);
    if !params.is_empty() {
        opts.push(format!("params: [{}]", params.join(", ")));
    }
    let (parts, remaining_body) = parse_cfmailpart_tags(body);
    if !parts.is_empty() {
        opts.push(format!("parts: [{}]", parts.join(", ")));
    }
    let body_text = remaining_body.trim();
    if !body_text.is_empty() {
        opts.push(format!("body: \"{}\"", body_text.replace('"', "\"\"")));
    }
    format!("{{ {} }}", opts.join(", "))
}

/// A `<cfinvoke>` as (assignment target, call expression, characters consumed),
/// the call as CFML text. `Err(consumed)` for `webservice=`, which is a run-time
/// error (`WEBSERVICE_REFUSAL`).
pub(crate) fn cfinvoke_parts(
    chars: &[char],
    start: usize,
    tag_end: usize,
    len: usize,
    attrs: &std::collections::HashMap<String, String>,
    quoted: &std::collections::HashSet<String>,
    order: &[String],
) -> Result<(Option<String>, String, usize), usize> {
    // <cfinvoke component="MyComp" method="greet" name="World" returnvariable="msg">
    // → msg = __cfinvoke(MyComp, "greet", {name: "World"});
    let component = attrs.get("component").cloned().unwrap_or_default();
    let method = attrs.get("method").cloned().unwrap_or_default();
    let return_var = attrs.get("returnvariable").cloned();
    let arg_collection = attrs.get("argumentcollection").cloned();

    // Component: strip hashes for dynamic (#var#), quote for static name
    let comp_expr = if component.starts_with('#') && component.ends_with('#') && component.len() > 2 {
        strip_hashes(&component)
    } else {
        format!("\"{}\"", component)
    };

    // Method: always quoted
    let method_expr = format!("\"{}\"", method);

    // `<cfinvoke>` may be a container with `<cfinvokeargument name= value=>`
    // children (each a distinct method argument) — e.g. Mura/Masa's event
    // dispatch passes the scope object as an argument literally named `$`.
    // The children are the ONLY place those args live, so a self-closing
    // parse silently dropped every argument. If a matching `</cfinvoke>`
    // exists (and the open tag isn't self-closed), harvest the children.
    let mut child_parts: Vec<String> = Vec::new();
    let mut consumed = tag_end - start;
    if !is_self_closing_tag(chars, tag_end) {
        if let Some(close_pos) = find_closing_tag(chars, tag_end, len, "cfinvoke") {
            let mut i = tag_end;
            while i < close_pos {
                if chars[i] == '<' {
                    let rem: String =
                        chars[i..].iter().take(17).collect::<String>().to_lowercase();
                    if rem.starts_with("<cfinvokeargument") {
                        // Name-end: skip past the tag name to its attributes.
                        let mut ne = i + 1;
                        while ne < len
                            && (chars[ne].is_alphanumeric() || chars[ne] == '_')
                        {
                            ne += 1;
                        }
                        let (cattrs, cquoted, _order, cend) =
                            parse_tag_attributes_ordered(chars, ne, len);
                        if let Some(argname) = cattrs.get("name") {
                            // `name` is an ordinary interpolated attribute
                            // (GH #545), same as `value`: `#listFirst(key,"=")#`,
                            // `#n#`, and `x#n#` must evaluate at runtime.
                            // format_attr_value yields the right expression, but a
                            // bare identifier as a struct-literal key is a
                            // *literal* key name (`{ n: 1 }` → key "n"), so
                            // concatenate onto "" to force a computed key —
                            // `("" & n)`, `("" & listFirst(...))`,
                            // `("" & "x" & (n))`. (`omit` is webservice-only;
                            // RustCFML rejects webservice= and never reads it.)
                            let key = format!(
                                "(\"\" & {})",
                                format_attr_value(argname, cquoted.contains("name"))
                            );
                            let val = cattrs
                                .get("value")
                                .map(|v| format_attr_value(v, cquoted.contains("value")))
                                .unwrap_or_else(|| "\"\"".to_string());
                            child_parts.push(format!("{}: {}", key, val));
                        }
                        i = cend;
                        continue;
                    }
                }
                i += 1;
            }
            consumed = find_tag_end(chars, close_pos, len) - start;
        }
    }

    // Third argument: argumentcollection or struct of remaining attrs +
    // any harvested `<cfinvokeargument>` children.
    let third_arg = if let Some(ac) = arg_collection {
        let ac = strip_hashes(&ac);
        if child_parts.is_empty() {
            ac
        } else {
            // Base collection plus per-arg overrides (individual args win).
            format!("structAppend(duplicate({}), {{ {} }}, true)", ac, child_parts.join(", "))
        }
    } else {
        let reserved = ["component", "method", "returnvariable", "argumentcollection"];
        let mut extra_parts = Vec::new();
        // In the order they are written: it is the order the method sees its arguments.
        for k in order {
            let Some(v) = attrs.get(k) else { continue };
            if reserved.contains(&k.as_str()) {
                continue;
            }
            extra_parts.push(format!("{}: {}", k, format_attr_value(v, quoted.contains(k))));
        }
        extra_parts.extend(child_parts);
        format!("{{ {} }}", extra_parts.join(", "))
    };

    // `webservice=` invokes a SOAP endpoint. RustCFML has no web-service
    // client, and because `webservice` was not a reserved attribute it
    // used to ride along as a METHOD ARGUMENT while `component` resolved
    // to `""` — a confusing "component not found" at best, a silent call
    // on the wrong object at worst (docs known-issues §27). Fail with the
    // reason instead. Deliberately a runtime throw, not a compile error:
    // Lucee compiles the tag happily, so an app that merely *contains* an
    // unreached SOAP call must still start.

    if attrs.contains_key("webservice") {
        return Err(consumed);
    }
    let call = format!("__cfinvoke({}, {}, {})", comp_expr, method_expr, third_arg);
    Ok((return_var, call, consumed))
}

/// The `key: value` parts of a `<cfmail>`'s options, one per attribute.
pub(crate) fn cfmail_option_parts(
    attrs: &std::collections::HashMap<String, String>,
    quoted: &std::collections::HashSet<String>,
    attr_order: &[String],
) -> Vec<String> {
    let mut opts = Vec::new();
    for k in attr_order {
        let Some(v) = attrs.get(k) else { continue };
        opts.push(format!("{}: {}", k, format_attr_value(v, quoted.contains(k.as_str()))));
    }
    opts
}

/// A `<cfmarkdown>`'s options struct as expression text.
pub(crate) fn cfmarkdown_options(attrs: &std::collections::HashMap<String, String>, order: &[String]) -> String {
    let mut opts: Vec<String> = vec!["\"dedent\": true".to_string()];
    for k in order {
        if k.eq_ignore_ascii_case("variable") {
            continue;
        }
        let Some(v) = attrs.get(k) else { continue };
        opts.push(format!("\"{}\": \"{}\"", k.replace('"', ""), v.replace('"', "\"\"")));
    }
    format!("{{ {} }}", opts.join(", "))
}

/// Whether a `<cfquery>` body has control flow, so its SQL and parameters are
/// built at run time.
pub(crate) fn cfquery_body_is_dynamic(body: &str) -> bool {
    body_has_control_flow(&strip_cfml_comments(body))
}

/// Same for `<cfhttp>` (control flow other than `<cfhttpparam>`).
pub(crate) fn cfhttp_body_is_dynamic(body: &str) -> bool {
    body_has_control_flow_except(body, &["cfhttpparam"])
}

/// Same for `<cfmail>` (control flow other than `<cfmailparam>` / `<cfmailpart>`).
pub(crate) fn cfmail_body_is_dynamic(body: &str) -> bool {
    body_has_control_flow_except(body, &["cfmailparam", "cfmailpart"])
}

/// The calls a child tag of a run-time-built body (`<cfqueryparam>`,
/// `<cfhttpparam>`, `<cfmailparam>`, `<cfprocparam>`) makes, as expression text:
/// each appends its parameter to the accumulator the enclosing tag declared.
pub(crate) fn runtime_param_calls(
    name: &str,
    attrs: &std::collections::HashMap<String, String>,
    quoted: &std::collections::HashSet<String>,
) -> Vec<String> {
    match name {
        "cfhttpparam" => vec![format!("arrayAppend(__cfhttp_params, {})", cfhttpparam_attrs_to_literal(attrs, quoted))],
        "cfqueryparam" => {
            let lit = cfqueryparam_to_literal(&parse_cfqueryparam_attrs(attrs));
            vec!["writeOutput(\"?\")".to_string(), format!("arrayAppend(__cfquery_params, {lit})")]
        }
        "cfmailparam" => vec![format!("arrayAppend(__cfmail_params, {})", cfmailparam_attrs_to_literal(attrs, quoted))],
        "cfprocparam" => vec![format!("arrayAppend(__cfproc_params, {})", cfprocparam_attrs_to_literal(attrs, quoted))],
        _ => unreachable!("runtime_param_calls is for the four param tags"),
    }
}

/// A `<cfmailpart>`'s attributes as a struct literal (text).
pub(crate) fn cfmailpart_literal(attrs: &std::collections::HashMap<String, String>) -> String {
    cfmailpart_attrs_only_literal(attrs)
}

/// The tags the engine knows by name (all but the extension tags). The front-end
/// builds each of them; this is not the list of lowering arms.
pub(crate) fn is_builtin_tag(tag_lower: &str) -> bool {
    const ARMS: &[&str] = &[
        "cfabort", "cfadmin", "cfapplication", "cfargument", "cfbreak", "cfcache", "cfcatch", "cfcomponent",
        "cfcontent", "cfcontinue", "cfcookie", "cfdbinfo", "cfdirectory", "cfdump", "cfelse", "cfelseif",
        "cfexecute", "cfexit", "cffile", "cffinally", "cfflush", "cffunction", "cfheader", "cfhtmlbody",
        "cfhtmlhead", "cfhttp", "cfhttpparam", "cfif", "cfimage", "cfimport", "cfinclude", "cfinterface",
        "cfinvoke", "cflocation", "cflock", "cflog", "cfloginuser", "cflogout", "cfloop", "cfmail",
        "cfmailparam", "cfmailpart", "cfmarkdown", "cfmodule", "cfoutput", "cfparam", "cfprocessingdirective",
        "cfprocparam", "cfprocresult", "cfproperty", "cfquery", "cfqueryparam", "cfrethrow", "cfreturn",
        "cfsavecontent", "cfscript", "cfset", "cfsetting", "cfsilent", "cfsleep", "cfspreadsheet", "cfstatic",
        "cfstoredproc", "cfswitch", "cfthread", "cfthrow", "cftransaction", "cftry", "cfwhile", "cfzip",
        "cfzipparam",
    ];
    ARMS.contains(&tag_lower)
}

/// For `<prefix:tag>` of an imported taglib: the template path and the tag's
/// name, each as a string-literal expression (text).
pub(crate) fn imported_tag_target(prefix: &str, tag_name: &str) -> (String, String) {
    let prefix_lower = prefix.to_lowercase();
    let taglib = FRONTEND_IMPORTS.with(|m| m.borrow().get(&prefix_lower).cloned()).unwrap_or_default();
    let tag_file = TLD_CACHE
        .with(|cache| cache.borrow().get(&prefix_lower).and_then(|tld| tld.get(&tag_name.to_lowercase())).cloned())
        .unwrap_or_else(|| format!("{}.cfm", tag_name.to_lowercase()));
    let path = format!("{}/{}", taglib.trim_end_matches('/'), tag_file);
    (
        format!("\"{}\"", escape_for_string_literal(&path)),
        format!("\"{}\"", escape_for_string_literal(&tag_name.to_lowercase())),
    )
}

/// What `<cfinvoke webservice=...>` does: fail at run time with the reason (the
/// tag compiles, as on Lucee, so an unreached SOAP call must not stop startup).
pub(crate) const WEBSERVICE_REFUSAL: &str = "throw(type=\"Application\", message=\"cfinvoke webservice= is not supported: RustCFML has no SOAP web-service client. Call the endpoint with cfhttp instead.\")";

/// A `<cfspreadsheet>` as (assignment target, call expression), both CFML text.
/// `read` assigns the workbook (or query / CSV) read; `write` and `update` call
/// `spreadsheetWrite`. `None` for a write naming neither `query` nor `name`.
pub(crate) fn cfspreadsheet_parts(
    attrs: &std::collections::HashMap<String, String>,
    quoted: &std::collections::HashSet<String>,
) -> Option<(Option<String>, String)> {
    let action = attrs.get("action").map(|s| s.to_lowercase()).unwrap_or_else(|| "read".to_string());
    let overwrite = attrs.get("overwrite").map(|v| strip_hashes(v)).unwrap_or_else(|| "false".to_string());
    match action.as_str() {
        "write" | "update" => {
            let filename = attrs
                .get("filename")
                .or_else(|| attrs.get("src"))
                .map(|v| format_attr_value(v, quoted.contains("filename") || quoted.contains("src")))
                .unwrap_or_else(|| "\"\"".to_string());
            if let Some(qv) = attrs.get("query") {
                Some((None, format!("spreadsheetWrite( spreadsheet(\"xlsx\").addRows({}, 1, 1, true), {}, {} )", strip_hashes(qv), filename, overwrite)))
            } else {
                attrs.get("name").map(|nm| (None, format!("spreadsheetWrite({}, {}, {})", strip_hashes(nm), filename, overwrite)))
            }
        }
        _ => {
            let src = attrs
                .get("src")
                .or_else(|| attrs.get("filename"))
                .map(|v| format_attr_value(v, quoted.contains("src") || quoted.contains("filename")))
                .unwrap_or_else(|| "\"\"".to_string());
            let mut expr = format!("spreadsheetRead({})", src);
            if let Some(sheet) = attrs.get("sheet") {
                expr = format!("{}.setActiveSheetNumber({})", expr, strip_hashes(sheet));
            } else if let Some(sn) = attrs.get("sheetname") {
                expr = format!("{}.setActiveSheet({})", expr, format_attr_value(sn, quoted.contains("sheetname")));
            }
            let (target, suffix) = if let Some(qv) = attrs.get("query") {
                (strip_hashes(qv), ".toQuery()".to_string())
            } else {
                let nm = attrs.get("name").map(|v| strip_hashes(v)).unwrap_or_else(|| "cfspreadsheet".to_string());
                let suf = match attrs.get("format").map(|f| f.to_lowercase()).as_deref() {
                    Some("csv") => ".toCsv()".to_string(),
                    _ => String::new(),
                };
                (nm, suf)
            };
            Some((Some(target), format!("{}{}", expr, suffix)))
        }
    }
}

/// What a `<cfstoredproc>` with a body shares between its plain and run-time-built
/// forms, as script text.
pub(crate) struct StoredProcParts {
    /// Declares the start time, when the call is timed.
    pub pre: String,
    /// The variable the call's result is assigned to (`var x` when it is made up).
    pub result_var: String,
    /// Statements that unpack result sets, output parameters and `result=`.
    pub assign_results: String,
    /// `, { datasource: ..., returnType: ... }`, or empty.
    pub opts_str: String,
}

pub(crate) fn cfstoredproc_parts(
    attrs: &std::collections::HashMap<String, String>,
    body: &str,
    datasource: &Option<String>,
) -> StoredProcParts {
        let proc_results = parse_cfprocresult_tags(body);
        let result_var = proc_results.first()
            .map(|(name, _, _)| name.clone())
            .unwrap_or_else(|| "cfresult".to_string());

        // OUT/INOUT parameters, found statically even when the body
        // wraps them in control flow: their `variable` is an assignment
        // target, so it has to be known at compile time.
        let out_vars: Vec<String> = parse_cfprocparam_tags(body)
            .iter()
            .filter_map(|p| p.out_variable().map(str::to_string))
            .collect();

        let mut query_opts = Vec::new();
        if let Some(ds) = &datasource {
            query_opts.push(format!("datasource: \"{}\"", ds));
        }
        // With cfprocresult tags, fetch every result set and give each
        // tag the one its resultSet names (default 1). A set the
        // procedure didn't return leaves its variable unset. With OUT
        // parameters the result is `{ resultSets, outputs }`, and each
        // `variable` takes its value (NULL as "").
        // returnCode="true": the procedure's return value, as
        // result.statusCode. result="x": { executionTime, statusCode }.
        // (Lucee sets no `cfstoredproc` variable, so neither do we.)
        let want_rc = attrs
            .get("returncode")
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "yes" | "1"));
        let result_attr = attrs.get("result").filter(|r| !r.is_empty()).cloned();
        let proc_mode = !out_vars.is_empty() || want_rc;
        let timed = want_rc || result_attr.is_some();
        use std::fmt::Write as _;
        let pre = if timed { format!("var {PROC_START_TICK_VAR} = getTickCount();\n") } else { String::new() };
        let (result_var, mut assign_results) = if proc_results.is_empty() && !proc_mode {
            (result_var, String::new())
        } else {
            let (sets, proc_result) = (PROC_RESULT_SETS_VAR, PROC_RESULT_VAR);
            let mut code = String::new();
            let return_type = if !proc_mode {
                cfml_source::query_options::RESULT_SETS_RETURN_TYPE
            } else {
                // Writing to a String cannot fail.
                let _ = writeln!(code, "var {sets} = {proc_result}.resultSets;");
                if want_rc {
                    cfml_source::query_options::PROC_RESULT_RC_RETURN_TYPE
                } else {
                    cfml_source::query_options::PROC_RESULT_RETURN_TYPE
                }
            };
            query_opts.push(format!("returnType: \"{return_type}\""));
            if !proc_results.is_empty() {
                // A driver without multi-set support may hand back one query, and a
                // procedure that returns no result set yields the mutation struct.
                let _ = writeln!(
                    code,
                    "{sets} = isArray({sets}) ? {sets} : (isQuery({sets}) ? [{sets}] : []);"
                );
                for (name, n, maxrows) in &proc_results {
                    // maxRows caps the rows kept (a negative value is no limit).
                    let cap = match maxrows {
                        Some(m) => {
                            let m = format_attr_value(m, true);
                            format!(" if (val({m}) >= 0 AND {name}.recordCount GT val({m})) {{ {name} = val({m}) ? querySlice({name}, 1, val({m})) : queryNew({name}.columnList); }}")
                        }
                        None => String::new(),
                    };
                    let _ = writeln!(code, "if (arrayLen({sets}) >= {n}) {{ {name} = {sets}[{n}];{cap} }}");
                }
            }
            for v in &out_vars {
                let _ = writeln!(code, "{v} = {proc_result}.outputs[\"{v}\"] ?: \"\";");
            }
            let target = if proc_mode { proc_result } else { sets };
            (format!("var {target}"), code)
        };
        let status = if want_rc { format!("{PROC_RESULT_VAR}.statusCode") } else { "0".to_string() };
        if let Some(r) = &result_attr {
            // Writing to a String cannot fail.
            let _ = writeln!(
                assign_results,
                "{r} = {{ executionTime: getTickCount() - {PROC_START_TICK_VAR}, statusCode: {status} }};"
            );
        }
        let opts_str = if query_opts.is_empty() {
            String::new()
        } else {
            format!(", {{ {} }}", query_opts.join(", "))
        };

        // Runtime body assembly when the body wraps cfprocparams in
        // control flow (issue #55).

    StoredProcParts { pre, result_var, assign_results, opts_str }
}

/// The script of a `<cfstoredproc>` whose body is plain (`<cfprocparam>` /
/// `<cfprocresult>` children only), or `None` when the body has control flow.
pub(crate) fn cfstoredproc_plain_script(
    attrs: &std::collections::HashMap<String, String>,
    body: &str,
) -> Option<String> {
    if body_has_control_flow_except(body, &["cfprocparam", "cfprocresult"]) {
        return None;
    }
    let procedure = attrs.get("procedure").cloned().unwrap_or_default();
    let datasource = attrs.get("datasource").cloned();
    let StoredProcParts { pre, result_var, assign_results, opts_str } = cfstoredproc_parts(attrs, body, &datasource);
    let proc_params = parse_cfprocparam_tags(body);
    let placeholders: Vec<&str> = proc_params.iter().map(|_| "?").collect();
    let sql = format!("CALL {}({})", procedure, placeholders.join(","));
    let params_arr: Vec<String> = proc_params
        .iter()
        .map(|p| {
            let mut parts = Vec::new();
            parts.push(format!("value: {}", format_attr_value(p.value.as_deref().unwrap_or(""), true)));
            if let Some(ref t) = p.cfsqltype {
                parts.push(format!("cfsqltype: \"{}\"", t));
            }
            if let Some(ref n) = p.null {
                parts.push(format!("null: {}", format_attr_value(n, true)));
            }
            if let Some(v) = p.out_variable() {
                let mode = p.mode.as_deref().unwrap_or("out").to_ascii_lowercase();
                parts.push(format!("type: \"{mode}\", variable: \"{v}\""));
            }
            format!("{{ {} }}", parts.join(", "))
        })
        .collect();
    Some(format!(
        "{}{} = queryExecute(\"{}\", [{}]{});\n{}",
        pre, result_var, sql, params_arr.join(", "), opts_str, assign_results
    ))
}

/// What follows a run-time-built `<cfstoredproc>` body: the placeholders for the
/// parameters the body collected, the call, and the unpacking of its results.
pub(crate) fn cfstoredproc_dynamic_tail(attrs: &std::collections::HashMap<String, String>, body: &str) -> String {
    let procedure = attrs.get("procedure").cloned().unwrap_or_default();
    let datasource = attrs.get("datasource").cloned();
    let StoredProcParts { pre, result_var, assign_results, opts_str } = cfstoredproc_parts(attrs, body, &datasource);
    format!(
        "{}var __cfproc_placeholders = arrayLen(__cfproc_params) == 0 ? \"\" : reReplace(repeatString(\"?,\", arrayLen(__cfproc_params)), \",$\", \"\", \"one\");\n{}{} = queryExecute(\"CALL {}(\" & __cfproc_placeholders & \")\", __cfproc_params{});\n{}",
        "", pre, result_var, procedure, opts_str, assign_results
    )
}

/// `<cfimport>`: register the prefix → taglib mapping in `imports` (and read the
/// taglib's `.tld` files). `Err` carries the script of the run-time error a
/// `<cfimport>` that is not a CFML taglib import becomes.
pub(crate) fn register_cfimport(
    attrs: &std::collections::HashMap<String, String>,
    imports: &mut std::collections::HashMap<String, String>,
) -> Result<(), String> {
    if let (Some(taglib), Some(prefix)) = (attrs.get("taglib"), attrs.get("prefix")) {
        let prefix_lower = prefix.to_lowercase();
        imports.insert(prefix_lower.clone(), taglib.clone());
        // Check for .tld files in the taglib directory. A relative
        // taglib is relative to the template, not the process CWD.
        let taglib_dir = {
            let p = std::path::Path::new(taglib.as_str());
            match SOURCE_DIR.with(|d| d.borrow().clone()) {
                Some(dir) if p.is_relative() => dir.join(p),
                _ => p.to_path_buf(),
            }
        };
        TLD_CACHE.with(|cache| {
            cache.borrow_mut().remove(&prefix_lower);
        });
        if NO_TAGLIB_READS.with(|c| c.get()) {
            return Ok(());
        }
        if let Ok(entries) = std::fs::read_dir(&taglib_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().map_or(false, |e| e == "tld") {
                    let tld_map = parse_tld_file(&path.to_string_lossy());
                    if !tld_map.is_empty() {
                        TLD_CACHE.with(|cache| {
                            cache.borrow_mut().insert(prefix_lower.clone(), tld_map);
                        });
                    }
                }
            }
        }
    } else {
        // Non-taglib imports (e.g. Java class imports) are not supported
        let detail = attrs.get("prefix")
            .or_else(|| attrs.get("name"))
            .cloned()
            .unwrap_or_else(|| "unknown".to_string());
        return Err(format!("throw(\"cfimport without taglib is not implemented ({}). Only CFML taglib imports are supported.\");\n", escape_for_string_literal(&detail)));
    }
    Ok(())
}

/// [`register_cfimport`] against the prefixes the front-end carries along the template.
pub(crate) fn frontend_cfimport(attrs: &std::collections::HashMap<String, String>) -> Result<(), String> {
    let mut imports = FRONTEND_IMPORTS.with(|m| std::mem::take(&mut *m.borrow_mut()));
    let result = register_cfimport(attrs, &mut imports);
    FRONTEND_IMPORTS.with(|m| *m.borrow_mut() = imports);
    result
}
