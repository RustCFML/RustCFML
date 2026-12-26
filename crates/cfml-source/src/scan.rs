//! Source scanners shared by the script and tag front ends: they find where a
//! string, comment, tag island or `<cfscript>` body ends without building a
//! syntax tree.

/// Maximum body-tag nesting depth handled by the preprocessor.
///
/// `tags_to_script_inner` recurses once per nested body tag (`<cfoutput>`,
/// `<cfif>`, `<cfloop>`, ...) to convert the body, so deeply nested tag source
/// overflows the stack *before* the parser ever runs — the parser's own depth
/// guards cannot reach it. On the 8 MiB main thread a release build overflows
/// at ~1600 levels and a debug build at ~130. Measured against 2985 real files
/// (Preside + `tests/`) the deepest tag nesting anywhere is 4, so 64 leaves
/// ample headroom. As with `MAX_STMT_DEPTH`, the bound is calibrated for the
/// release binary; a debug build on a small stack can still overflow below it.
pub const MAX_TAG_NEST_DEPTH: usize = 64;

/// The fence that opens and closes a tag island inside script.
pub const FENCE: &str = "```";

/// Byte length of the character starting at `i`, so a scanner can step over
/// it without splitting a multi-byte character. Callers keep `i` on a char
/// boundary below `source.len()`; past the end this answers 1.
pub fn char_len_at(source: &str, i: usize) -> usize {
    source[i..].chars().next().map_or(1, char::len_utf8)
}

/// Byte offset of the first tag island (a ``` fence) in `source` that is not
/// inside a string or a comment, or `None`. Cheap for source with no fence at all.
pub fn find_tag_island(source: &str) -> Option<usize> {
    if !source.contains(FENCE) {
        return None;
    }
    let mut i = 0;
    while i < source.len() {
        if let Some(end) = skip_script_literal(source, i) {
            i = end;
        } else if source[i..].starts_with(FENCE) {
            return Some(i);
        } else {
            i += char_len_at(source, i);
        }
    }
    None
}

/// Skip a CFScript string/comment without interpreting delimiters inside it.
pub fn skip_script_literal(source: &str, start: usize) -> Option<usize> {
    let b = source.as_bytes();
    let tail = &source[start..];
    if tail.starts_with("<!---") {
        let mut depth = 1;
        let mut i = start + 5;
        while i < b.len() {
            if source[i..].starts_with("<!---") {
                depth += 1;
                i += 5;
            } else if source[i..].starts_with("--->") {
                depth -= 1;
                i += 4;
                if depth == 0 {
                    return Some(i);
                }
            } else {
                i += char_len_at(source, i);
            }
        }
        return Some(b.len());
    }
    if tail.starts_with("//") {
        // CR-only files exist (classic Mac line endings): a line comment ends
        // at either terminator, or it would swallow the rest of the file.
        return Some(tail.find(['\n', '\r']).map_or(b.len(), |n| start + n));
    }
    if let Some(body) = tail.strip_prefix("/*") {
        return Some(body.find("*/").map_or(b.len(), |n| start + n + 4));
    }
    if matches!(b[start], b'\'' | b'"') {
        return Some(skip_string(source, start, true));
    }
    None
}

/// End of the quoted string opening at `start`. A doubled quote is an escaped
/// quote. With `interpolating`, a `#expr#` inside the string is CFML code and
/// may hold strings of its own using the SAME quote character
/// (`'"#replace( v, '"', '""' )#"'`), so its quotes do not close this string;
/// `##` is a literal hash. Plain HTML attribute values pass `false`: a `#`
/// there is just text (`href="#"`).
pub fn skip_string(source: &str, start: usize, interpolating: bool) -> usize {
    let b = source.as_bytes();
    let quote = b[start];
    let mut i = start + 1;
    while i < b.len() {
        if b[i] == quote {
            if b.get(i + 1) == Some(&quote) {
                i += 2;
            } else {
                return i + 1;
            }
        } else if interpolating && b[i] == b'#' {
            if b.get(i + 1) == Some(&b'#') {
                i += 2;
                continue;
            }
            // Scan the expression to its closing hash, stepping over strings.
            i += 1;
            while i < b.len() && b[i] != b'#' {
                if matches!(b[i], b'\'' | b'"') {
                    i = skip_string(source, i, true);
                } else {
                    i += 1;
                }
            }
            i += 1;
        } else {
            i += 1;
        }
    }
    b.len()
}

pub fn starts_tag(source: &str, at: usize, name: &str) -> bool {
    source
        .get(at..at + name.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(name))
        && source
            .as_bytes()
            .get(at + name.len())
            .is_some_and(|c| c.is_ascii_whitespace() || *c == b'>' || *c == b'/')
}

/// Find the end of a script region, skipping strings, comments and whole tag
/// islands. Shared by island scanning and <cfscript> body extraction.
pub fn script_end(source: &str, mut i: usize, depth: usize) -> Option<usize> {
    if depth > MAX_TAG_NEST_DEPTH {
        return None;
    }
    while i < source.len() {
        if let Some(end) = skip_script_literal(source, i) {
            i = end;
            continue;
        }
        if source[i..].starts_with(FENCE) {
            i = tag_island_end(source, i + FENCE.len(), depth + 1)? + FENCE.len();
        } else if starts_tag(source, i, "</cfscript") {
            return Some(i);
        } else {
            i += char_len_at(source, i);
        }
    }
    None
}

/// Locate a closing fence in template mode. Quotes in ordinary text are just
/// text; quotes in tag attributes and strings/comments in nested cfscript are
/// syntax and may contain literal fences. Do not special-case query tags.
pub fn tag_island_end(source: &str, mut i: usize, depth: usize) -> Option<usize> {
    if depth > MAX_TAG_NEST_DEPTH {
        return None;
    }
    let b = source.as_bytes();
    while i < b.len() {
        if source[i..].starts_with(FENCE) {
            return Some(i);
        }
        if source[i..].starts_with("<!---") {
            i = skip_script_literal(source, i)?;
            continue;
        }
        if source[i..].starts_with("<!--") {
            i = source[i + 4..].find("-->").map_or(b.len(), |n| i + n + 7);
            continue;
        }
        if b[i] == b'<'
            && b.get(i + 1)
                .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'/')
        {
            let script = starts_tag(source, i, "<cfscript");
            // Only CFML tags interpolate `#expr#` in their attribute values.
            let cf_tag = source[i + 1..]
                .trim_start_matches('/')
                .get(..2)
                .is_some_and(|p| p.eq_ignore_ascii_case("cf"));
            i += 1;
            while i < b.len() && b[i] != b'>' {
                if matches!(b[i], b'\'' | b'"') {
                    i = skip_string(source, i, cf_tag);
                } else {
                    i += 1;
                }
            }
            i = (i + 1).min(b.len());
            if script {
                i = script_end(source, i, depth + 1)?;
            }
        } else {
            i += char_len_at(source, i);
        }
    }
    None
}
