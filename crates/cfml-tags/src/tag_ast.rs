//! Tag front-end: builds the syntax tree of a template straight from its tags,
//! with no round trip through generated CFScript (PR 5 of the tag-front-end /
//! coverage train).
//!
//! This is a scaffold. It handles itself:
//!   * template text            -> `__writeText("…")`
//!   * `<!--- comments --->`    -> dropped
//!   * `<cfset>`, `<cfreturn>`  -> the expression, parsed by the script parser
//!   * `<cfif>`/`<cfelseif>`/`<cfelse>` -> a nested `If`, arms with their own locations
//! Every other tag is *delegated*: its element (the open tag through the
//! matching close tag, when there is one) is lowered by the existing tag
//! lowering and parsed, and the statements are spliced in. Tags move from
//! delegated to handled here one family at a time; the differential test in
//! `cfml-vm/tests/tag_ast_diff.rs` holds the two paths to the same bytecode.
//!
//! Anything this front-end does not take on (a component, a taglib import, an
//! unbalanced tag, a parse error) is a [`Fallback`]: the caller runs the old
//! path, which then produces the same result or error it always did.
//!
//! Switched on with `RUSTCFML_TAG_AST=1`.

use cfml_ast::ast::*;
use cfml_script::parser::Parser;
use crate::tag_parser as tp;
use cfml_source::position::SourceLocation;

/// The template is not handled by this front-end; use the old path.
#[derive(Debug, Clone)]
pub struct Fallback(pub String);

impl Fallback {
    /// The message of the compile error this becomes, naming the template.
    pub fn compile_message(&self, path: &str) -> String {
        match self.0.strip_prefix("Parse error ") {
            Some(rest) => format!("Parse error in '{path}' {rest}"),
            None => format!("{} in '{path}'", self.0),
        }
    }
}

fn parse_failure(e: &cfml_script::parser::ParseError) -> Fallback {
    Fallback(format!("Parse error [line {}, col {}]: {}", e.line, e.column, e.message))
}

fn fb<T>(why: impl Into<String>) -> Result<T, Fallback> {
    Err(Fallback(why.into()))
}

thread_local! {
    static DELEGATED: std::cell::RefCell<std::collections::BTreeMap<String, usize>> =
        const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

/// How often each tag was delegated to the old lowering since the last call,
/// by tag name. This is the to-do list for porting tags to the front-end.
pub fn take_delegation_stats() -> std::collections::BTreeMap<String, usize> {
    DELEGATED.with(|d| std::mem::take(&mut *d.borrow_mut()))
}

/// Parse CFML source of any kind into a program, positions in `source`: a tag
/// template through the tag front-end (the preprocessor reports a malformed one),
/// script as it is. For callers that have only a string and no VM compile path
/// (the wasm and worker hosts).
pub fn program_from_source(source: &str, path: &str) -> Result<Program, String> {
    if !tp::has_cfml_tags(source) {
        return Parser::new(source.to_string())
            .parse()
            .map_err(|e| format!("Parse error in '{path}' [line {}, col {}]: {}", e.line, e.column, e.message));
    }
    parse_template(source, path).map_err(|f| f.compile_message(path))
}

/// Build the program for the tag template `source` read from `path`.
pub fn parse_template(source: &str, path: &str) -> Result<Program, Fallback> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    // Source must not carry the characters the lowering uses as in-band markers.
    let source = &*tp::neutralize_marks(source);
    tp::frontend_session(source, path, || {
        let tpl = Template { chars: source.chars().collect(), depth: std::cell::Cell::new(0) };
        let mut i = 0;
        let (statements, stop) = tpl.nodes(&mut i, &[], false)?;
        if !matches!(stop, Stop::Eof) {
            return fb("unexpected stop at top level");
        }
        if let Some(msg) = tp::take_preprocess_error() {
            return fb(msg);
        }
        let location = tp::location_of(0, tpl.chars.len());
        Ok(Program { statements: statements.into_iter().map(CfmlNode::Statement).collect(), location })
    })
}

struct Template {
    chars: Vec<char>,
    /// Current `nodes` nesting.
    depth: std::cell::Cell<usize>,
}

/// Why `nodes` stopped.
enum Stop {
    Eof,
    /// An opening tag named in `stops` (not consumed).
    Open { name: String, start: usize, name_end: usize },
    /// A closing tag named in `stops` (not consumed).
    Close { name_end: usize },
}

fn is_tag_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Template {
    fn len(&self) -> usize {
        self.chars.len()
    }

    fn comment_open_at(&self, i: usize) -> bool {
        tp::is_cfml_comment_open(&self.chars, i, self.len())
    }

    /// End (exclusive) of the CFML comment opening at `i`. Comments nest.
    fn comment_end(&self, i: usize) -> usize {
        let (c, len) = (&self.chars, self.len());
        let mut j = i + 5;
        let mut depth = 1usize;
        while j < len {
            if self.comment_open_at(j) {
                depth += 1;
                j += 5;
            } else if j + 2 < len && c[j] == '-' && c[j + 1] == '-' && c[j + 2] == '>' {
                depth -= 1;
                j += 3;
                if depth == 0 {
                    return j;
                }
            } else {
                j += 1;
            }
        }
        len
    }

    fn parse_script(&self, script: String) -> Result<Vec<Statement>, Fallback> {
        let program = Parser::new(script).parse().map_err(|e| parse_failure(&e))?;
        Ok(program
            .statements
            .into_iter()
            .filter_map(|n| if let CfmlNode::Statement(s) = n { Some(s) } else { None })
            .collect())
    }

    fn expression(&self, body: &str, tag_start: usize) -> Result<Expression, Fallback> {
        Parser::parse_expression_source(format!("{}{}", tp::mark_abs('F', tag_start), body))
            .map_err(|e| parse_failure(&e))
    }

    /// Parse nodes from `*i` until the end, or until a tag named in `stops`
    /// (an opening tag by its name, a closing tag as `/name`). `out` is true
    /// inside `<cfoutput>`, where text is written with `writeOutput` and
    /// `#expr#` is an expression.
    fn nodes(&self, i: &mut usize, stops: &[&str], out: bool) -> Result<(Vec<Statement>, Stop), Fallback> {
        // Same bound as the preprocessor's tag nesting; past it the old path
        // reports "tag nesting too deep" as a normal error.
        let depth = self.depth.get() + 1;
        if depth > 64 {
            return fb("tag nesting too deep");
        }
        self.depth.set(depth);
        let result = self.nodes_inner(i, stops, out);
        self.depth.set(depth - 1);
        result
    }

    fn nodes_inner(&self, i: &mut usize, stops: &[&str], out: bool) -> Result<(Vec<Statement>, Stop), Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let mut stmts = Vec::new();
        while *i < len {
            if self.comment_open_at(*i) {
                *i = self.comment_end(*i);
                continue;
            }
            if out && chars[*i] == '#' && *i + 1 < len {
                if chars[*i + 1] == '#' {
                    // `##` is a literal `#`.
                    let loc = tp::location_of(*i, *i + 2);
                    stmts.push(write_call("writeOutput", "#".to_string(), loc));
                    *i += 2;
                } else {
                    let Some(end) = tp::find_closing_hash(chars, *i + 1, len) else {
                        return fb("unterminated # expression");
                    };
                    let expr: String = chars[*i + 1..end].iter().collect();
                    let mark = tp::mark_abs('F', *i);
                    let script = match tp::current_encode_for() {
                        Some(kind) => format!("{mark}writeOutput(encodeFor(\"{kind}\", {expr}));"),
                        None => format!("{mark}writeOutput({expr});"),
                    };
                    stmts.extend(self.parse_script(script)?);
                    *i = end + 1;
                }
                continue;
            }
            if chars[*i] == '<' && tp::is_imported_tag_at(chars, *i, len) {
                // `<prefix:tag>` of a `<cfimport>`ed taglib: the old lowering owns it,
                // body included.
                let start = *i;
                let closing = chars.get(start + 1) == Some(&'/');
                let mut p = start + if closing { 2 } else { 1 };
                while p < len && chars[p] != ':' {
                    p += 1;
                }
                p += 1;
                while p < len && is_tag_name_char(chars[p]) {
                    p += 1;
                }
                let full: String = chars[start + if closing { 2 } else { 1 }..p].iter().collect();
                let open_end = tp::find_tag_end(chars, p, len);
                let end = if closing {
                    open_end
                } else {
                    match tp::find_closing_tag(chars, open_end, len, &full) {
                        Some(close) => tp::find_tag_end(chars, close, len),
                        None => open_end,
                    }
                };
                self.delegate_range(i, start, end, &full, out, &mut stmts)?;
                continue;
            }
            if chars[*i] == '<' && tp::is_cf_tag_start(chars, *i, len) {
                let start = *i;
                let closing = chars.get(start + 1) == Some(&'/');
                let name_start = start + if closing { 2 } else { 1 };
                let mut name_end = name_start;
                while name_end < len && is_tag_name_char(chars[name_end]) {
                    name_end += 1;
                }
                let name: String = chars[name_start..name_end].iter().collect::<String>().to_lowercase();
                let key = if closing { format!("/{name}") } else { name.clone() };
                if stops.contains(&key.as_str()) {
                    return Ok((
                        stmts,
                        if closing { Stop::Close { name_end } } else { Stop::Open { name, start, name_end } },
                    ));
                }
                if closing {
                    // A closing tag nothing opened is ignored, as the old conversion did.
                    *i = tp::find_tag_end(chars, name_end, len);
                    continue;
                }
                match name.as_str() {
                    "cfset" | "cfreturn" => {
                        let (body, tag_end) = tp::expr_tag_body(chars, name_end, len);
                        let mark = tp::mark_abs('F', start);
                        let script = if name == "cfset" {
                            format!("{mark}{body};\n")
                        } else {
                            format!("{mark}return {body};\n")
                        };
                        stmts.extend(self.parse_script(script)?);
                        *i = tag_end;
                    }
                    "cfif" => stmts.push(self.if_statement(i, start, name_end, out)?),
                    "cfelseif" | "cfelse" => return fb(format!("stray <{name}>")),
                    "cftry" => {
                        let (try_stmt, trailing) = self.try_statement(i, start, name_end, out)?;
                        stmts.push(try_stmt);
                        stmts.extend(trailing);
                    }
                    "cfcatch" | "cffinally" => return fb(format!("<{name}> outside <cftry>")),
                    "cfoutput" if self.plain_cfoutput(name_end) => {
                        let (attrs, _, tag_end) = tp::parse_tag_attributes(chars, name_end, len);
                        *i = tag_end;
                        // `encodeFor` encodes every `#expr#` in the body, nested tags included.
                        let encode_for = attrs
                            .get("encodefor")
                            .map(|v| tp::strip_hashes(v).trim_matches(|c| c == '"' || c == '\'').to_lowercase())
                            .filter(|v| !v.is_empty());
                        if let Some(kind) = &encode_for {
                            tp::push_encode_for(kind.clone());
                        }
                        let walked = self.nodes(i, &["/cfoutput"], true);
                        if encode_for.is_some() {
                            tp::pop_encode_for();
                        }
                        let (body, stop) = walked?;
                        let Stop::Close { name_end: ne } = stop else { return fb("No matching end tag found for tag [cfoutput]") };
                        *i = tp::find_tag_end(chars, ne, len);
                        stmts.extend(body);
                    }
                    "cfsavecontent" | "cfsilent" | "cflock" | "cfloop" | "cfthread"
                        if self.has_close(name_end, &name) && !self.is_grouped(name_end) =>
                    {
                        match self.wrapper(i, start, name_end, &name, out)? {
                            Some(shell) => stmts.extend(shell),
                            None => self.delegate(i, start, name_end, &name, out, &mut stmts)?,
                        }
                    }
                    "cfcomponent" | "cfinterface" if stops.is_empty() => {
                        // Lucee ignores everything outside the top-level component
                        // element: what came before is dropped, and so is what follows.
                        if !self.has_close(name_end, &name) {
                            return fb(format!("No matching end tag found for tag [{name}]"));
                        }
                        stmts.clear();
                        self.delegate(i, start, name_end, &name, out, &mut stmts)?;
                        *i = len;
                    }
                    "cfscript" if self.plain_cfscript(start, name_end).is_some() => {
                        let (body_start, body_end, close_end) = self.plain_cfscript(start, name_end).unwrap();
                        let body: String = chars[body_start..body_end].iter().collect();
                        // The body is original source: positions count on from its start.
                        stmts.extend(self.parse_script(format!("{}{body}", tp::mark_abs('R', body_start)))?);
                        *i = close_end;
                    }
                    _ => self.delegate(i, start, name_end, &name, out, &mut stmts)?,
                }
                continue;
            }
            // Plain text, up to the next tag, comment, or (in <cfoutput>) `#`.
            let start = *i;
            while *i < len
                && !(chars[*i] == '<' && (tp::is_cf_tag_start(chars, *i, len) || tp::is_imported_tag_at(chars, *i, len)))
                && !self.comment_open_at(*i)
                && !(out && chars[*i] == '#' && *i + 1 < len)
            {
                *i += 1;
            }
            let text: String = chars[start..*i].iter().collect();
            // Whitespace between `</cfcatch>` and the next `<cfcatch>` /
            // `<cffinally>` is structure, not output (see the old lowering).
            let junction = {
                let peek: String = chars[*i..(*i + 10).min(len)].iter().collect::<String>().to_lowercase();
                peek.starts_with("<cffinally") || peek.starts_with("<cfcatch")
            };
            if !text.is_empty() && !(junction && text.trim().is_empty()) {
                let f = if out { "writeOutput" } else { "__writeText" };
                stmts.push(write_call(f, text, tp::location_of(start, *i)));
            }
        }
        Ok((stmts, Stop::Eof))
    }

    /// Hand one tag element to the old lowering and splice its statements in.
    fn delegate(
        &self,
        i: &mut usize,
        start: usize,
        name_end: usize,
        name: &str,
        out: bool,
        stmts: &mut Vec<Statement>,
    ) -> Result<(), Fallback> {
        let end = self.element_end(name_end, name);
        self.delegate_range(i, start, end, name, out, stmts)
    }

    /// [`delegate`] for the element `start..end`.
    fn delegate_range(
        &self,
        i: &mut usize,
        start: usize,
        end: usize,
        name: &str,
        out: bool,
        stmts: &mut Vec<Statement>,
    ) -> Result<(), Fallback> {
        DELEGATED.with(|d| *d.borrow_mut().entry(name.to_string()).or_default() += 1);
        let fragment: String = self.chars[start..end].iter().collect();
        let script = tp::lower_fragment(&fragment, start, out);
        if let Some(msg) = tp::take_preprocess_error() {
            return fb(msg);
        }
        stmts.extend(self.parse_script(script)?);
        *i = end;
        Ok(())
    }

    /// A tag that wraps its body in generated code. The old lowering builds the
    /// wrapper around a marker; the body is parsed natively and spliced in where
    /// the marker sits. `None` when the wrapper does not hold the body exactly
    /// once in a place we can splice (the caller then delegates the element).
    fn wrapper(
        &self,
        i: &mut usize,
        start: usize,
        name_end: usize,
        name: &str,
        out: bool,
    ) -> Result<Option<Vec<Statement>>, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let open_end = tp::find_tag_end(chars, name_end, len);
        let close = tp::find_closing_tag(chars, open_end, len, name).unwrap();
        let close_end = tp::find_tag_end(chars, close, len);
        let open: String = chars[start..open_end].iter().collect();
        let fragment = format!("{open}{BODY_MARKER}</{name}>");
        let script = tp::lower_fragment(&fragment, start, out);
        if tp::take_preprocess_error().is_some() {
            return Ok(None);
        }
        let mut shell = self.parse_script(script)?;
        if count_markers(&shell) != 1 {
            return Ok(None);
        }
        let body_out = if matches!(name, "cfsavecontent" | "cfloop") { out } else { false };
        let mut j = open_end;
        let (body, stop) = self.nodes(&mut j, &[&format!("/{name}")], body_out)?;
        if !matches!(stop, Stop::Close { .. }) || j != close {
            return fb(format!("<{name}> body did not end at its close tag"));
        }
        let mut body = Some(body);
        if !splice_body(&mut shell, &mut body) || body.is_some() {
            return Ok(None);
        }
        *i = close_end;
        Ok(Some(shell))
    }

    /// `group=` loops lower their body together with the nested detail loop.
    fn is_grouped(&self, name_end: usize) -> bool {
        let (attrs, _, _) = tp::parse_tag_attributes(&self.chars, name_end, self.len());
        attrs.keys().any(|k| k.eq_ignore_ascii_case("group"))
    }

    fn has_close(&self, name_end: usize, name: &str) -> bool {
        let (chars, len) = (&self.chars, self.len());
        let open_end = tp::find_tag_end(chars, name_end, len);
        !tp::is_self_closing_tag(chars, open_end) && tp::find_closing_tag(chars, open_end, len, name).is_some()
    }

    /// `<cfoutput>` with no attribute but (optionally) `encodeFor`.
    fn plain_cfoutput(&self, name_end: usize) -> bool {
        let (attrs, _, _) = tp::parse_tag_attributes(&self.chars, name_end, self.len());
        attrs.keys().all(|k| k.eq_ignore_ascii_case("encodefor"))
    }

    /// For a `<cfscript>` whose body the old lowering copies verbatim (no tag
    /// island, and the closing tag is not hidden in a string or comment):
    /// (body start, body end, end of the closing tag).
    fn plain_cfscript(&self, _start: usize, name_end: usize) -> Option<(usize, usize, usize)> {
        let (chars, len) = (&self.chars, self.len());
        let tag_end = tp::find_tag_end(chars, name_end, len);
        let end = tp::find_closing_tag(chars, tag_end, len, "cfscript")?;
        let body: String = chars[tag_end..end].iter().collect();
        let probe = format!("{body}</cfscript>");
        (!body.contains(tp::FENCE) && tp::script_end(&probe, 0, 0) == Some(body.len()))
            .then(|| (tag_end, end, tp::find_tag_end(chars, end, len)))
    }

    /// Where the element of the tag whose name ends at `name_end` ends: through
    /// its matching close tag when it has one, else just the tag.
    fn element_end(&self, name_end: usize, name: &str) -> usize {
        let (chars, len) = (&self.chars, self.len());
        let open_end = tp::find_tag_end(chars, name_end, len);
        if tp::is_self_closing_tag(chars, open_end) {
            return open_end;
        }
        match tp::find_closing_tag(chars, open_end, len, name) {
            Some(close) => tp::find_tag_end(chars, close, len),
            None => open_end,
        }
    }

    /// `<cftry>`: a `Try` with its catches and finally. The old lowering emits
    /// whatever sits between the last `</cfcatch>`/`</cffinally>` and `</cftry>`
    /// AFTER the closing brace, so it is returned separately, to follow the `Try`.
    fn try_statement(
        &self,
        i: &mut usize,
        start: usize,
        name_end: usize,
        out: bool,
    ) -> Result<(Statement, Vec<Statement>), Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let tag_end = tp::find_tag_end(chars, name_end, len);
        *i = tag_end;
        let arms = ["cfcatch", "cffinally", "/cftry"];
        let (body, mut stop) = self.nodes(i, &arms, out)?;
        let mut catches = Vec::new();
        let mut finally_body = None;
        let mut finally_location = None;
        let mut trailing = Vec::new();
        loop {
            match stop {
                Stop::Open { name, start: s, name_end: ne } if name == "cfcatch" => {
                    let (attrs, _, te) = tp::parse_tag_attributes(chars, ne, len);
                    *i = te;
                    let var_type = attrs.get("type").cloned().unwrap_or_else(|| "any".to_string());
                    let (cbody, st) = self.nodes(i, &["/cfcatch"], out)?;
                    let Stop::Close { name_end: ce } = st else { return fb("No matching end tag found for tag [cfcatch]") };
                    *i = tp::find_tag_end(chars, ce, len);
                    catches.push(Catch {
                        var_type: Some(var_type),
                        var_name: "cfcatch".to_string(),
                        body: cbody,
                        location: tp::location_of(s, te),
                    });
                    let (gap, next) = self.nodes(i, &arms, out)?;
                    if !gap.is_empty() && !matches!(next, Stop::Close { .. }) {
                        return fb("statements between <cfcatch> blocks");
                    }
                    trailing = gap;
                    stop = next;
                }
                Stop::Open { start: s, name_end: ne, .. } => {
                    let te = tp::find_tag_end(chars, ne, len);
                    *i = te;
                    let (fbody, st) = self.nodes(i, &["/cffinally"], out)?;
                    let Stop::Close { name_end: ce } = st else { return fb("No matching end tag found for tag [cffinally]") };
                    *i = tp::find_tag_end(chars, ce, len);
                    finally_body = Some(fbody);
                    finally_location = Some(tp::location_of(s, te));
                    let (gap, next) = self.nodes(i, &["/cftry"], out)?;
                    trailing = gap;
                    stop = next;
                }
                Stop::Close { name_end: ce } => {
                    *i = tp::find_tag_end(chars, ce, len);
                    break;
                }
                Stop::Eof => return fb("No matching end tag found for tag [cftry]"),
            }
        }
        if catches.is_empty() && finally_body.is_none() {
            return fb("<cftry> with neither <cfcatch> nor <cffinally>");
        }
        let try_stmt = Statement::Try(Try {
            body,
            catches,
            finally_body,
            finally_location,
            location: tp::location_of(start, tag_end), generated: false,
        });
        Ok((try_stmt, trailing))
    }

    fn if_statement(&self, i: &mut usize, start: usize, name_end: usize, out: bool) -> Result<Statement, Fallback> {
        let chars = &self.chars;
        let len = self.len();
        let (cond_src, tag_end) = tp::expr_tag_body(chars, name_end, len);
        let condition = self.expression(&cond_src, start)?;
        *i = tag_end;
        let (then_branch, mut stop) = self.nodes(i, &["cfelseif", "cfelse", "/cfif"], out)?;
        let mut else_if = Vec::new();
        let mut else_branch = None;
        let mut else_location = None;
        let end;
        loop {
            match stop {
                Stop::Open { name, start: s, name_end: ne } if name == "cfelseif" => {
                    let (src, te) = tp::expr_tag_body(chars, ne, len);
                    let condition = self.expression(&src, s)?;
                    *i = te;
                    let (body, next) = self.nodes(i, &["cfelseif", "cfelse", "/cfif"], out)?;
                    else_if.push(ElseIf { condition, body, location: tp::location_of(s, te) });
                    stop = next;
                }
                Stop::Open { start: s, name_end: ne, .. } => {
                    let te = tp::find_tag_end(chars, ne, len);
                    *i = te;
                    let (body, next) = self.nodes(i, &["/cfif"], out)?;
                    else_branch = Some(body);
                    else_location = Some(tp::location_of(s, te));
                    stop = next;
                }
                Stop::Close { name_end: ne } => {
                    end = tp::find_tag_end(chars, ne, len);
                    break;
                }
                Stop::Eof => return fb("No matching end tag found for tag [cfif]"),
            }
        }
        *i = end;
        Ok(Statement::If(Box::new(If {
            condition,
            then_branch,
            else_if,
            else_branch,
            else_location,
            location: tp::location_of(start, tag_end), generated: false,
        })))
    }
}

/// `<function>("<text>")`, the statement the old lowering emits for text:
/// `__writeText` in a template, `writeOutput` inside `<cfoutput>`.
fn write_call(function: &str, text: String, location: SourceLocation) -> Statement {
    Statement::Expression(ExpressionStatement {
        expr: Expression::FunctionCall(Box::new(FunctionCall {
            name: Box::new(Expression::Identifier(Identifier { name: function.to_string(), location })),
            arguments: vec![Expression::Literal(Literal { value: LiteralValue::String(text), location })],
            location,
        })),
        location,
    })
}


/// Text no template contains; stands in for a wrapper tag's body while the old
/// lowering builds the wrapper around it.
const BODY_MARKER: &str = "\u{FDD2}BODY\u{FDD2}";

fn is_body_marker(stmt: &Statement) -> bool {
    let Statement::Expression(e) = stmt else { return false };
    let Expression::FunctionCall(call) = &e.expr else { return false };
    matches!(call.arguments.first(), Some(Expression::Literal(l)) if matches!(&l.value, LiteralValue::String(s) if s == BODY_MARKER))
}

/// The statement lists nested directly inside `st`.
fn child_bodies(st: &mut Statement) -> Vec<&mut Vec<Statement>> {
    match st {
        Statement::If(f) => {
            let mut v: Vec<&mut Vec<Statement>> = vec![&mut f.then_branch];
            for e in f.else_if.iter_mut() {
                v.push(&mut e.body);
            }
            if let Some(b) = f.else_branch.as_mut() {
                v.push(b);
            }
            v
        }
        Statement::Try(t) => {
            let mut v: Vec<&mut Vec<Statement>> = vec![&mut t.body];
            for c in t.catches.iter_mut() {
                v.push(&mut c.body);
            }
            if let Some(b) = t.finally_body.as_mut() {
                v.push(b);
            }
            v
        }
        Statement::For(f) => vec![&mut f.body],
        Statement::ForIn(f) => vec![&mut f.body],
        Statement::While(w) => vec![&mut w.body],
        Statement::Do(d) => vec![&mut d.body],
        Statement::Switch(sw) => {
            let mut v: Vec<&mut Vec<Statement>> = sw.cases.iter_mut().map(|c| &mut c.body).collect();
            if let Some(b) = sw.default_case.as_mut() {
                v.push(b);
            }
            v
        }
        _ => Vec::new(),
    }
}

fn count_markers(stmts: &[Statement]) -> usize {
    // child_bodies needs `&mut`; count on a clone-free walk via a scratch copy.
    let mut copy: Vec<Statement> = stmts.to_vec();
    fn walk(v: &mut Vec<Statement>) -> usize {
        let mut n = v.iter().filter(|s| is_body_marker(s)).count();
        for st in v.iter_mut() {
            for b in child_bodies(st) {
                n += walk(b);
            }
        }
        n
    }
    walk(&mut copy)
}

/// Replace the marker statement, wherever the wrapper nests it, with `body`.
/// True when the marker was found.
fn splice_body(stmts: &mut Vec<Statement>, body: &mut Option<Vec<Statement>>) -> bool {
    if let Some(pos) = stmts.iter().position(is_body_marker) {
        let Some(b) = body.take() else { return false };
        stmts.splice(pos..=pos, b);
        return true;
    }
    for st in stmts.iter_mut() {
        for b in child_bodies(st) {
            if splice_body(b, body) {
                return true;
            }
        }
    }
    false
}
