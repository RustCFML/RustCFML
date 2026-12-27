//! Tag front-end: builds the syntax tree of a template straight from its tags,
//! with no round trip through generated CFScript for the file as a whole.
//!
//! `nodes` walks the tag stream and builds, itself: template text
//! (`__writeText`), `<cfset>` / `<cfreturn>` / `<cfif>` / `<cftry>` / `<cfswitch>` /
//! `<cfwhile>`, `<cfscript>` bodies (with their ```` ``` ```` tag islands),
//! `<cfsavecontent>` / `<cfsilent>` / `<cflock>` / `<cfthread>` /
//! `<cftransaction>`, plain `<cfoutput>`, the declarations (`<cffunction>` with its
//! `<cfargument>`s, `<cfcomponent>`, `<cfproperty>`, `<cfinterface>`, `<cfstatic>`),
//! custom tags, imported taglibs and extension tags, and every simple tag
//! (`native.rs`). Positions are the template's own: every statement carries the
//! location of the source it came from.
//!
//! A declaration is not written as text and re-parsed. The attributes of its tags
//! are read into the specs of `decl.rs` — the same plain data the script parser
//! gathers from `function`/`component`/`property` syntax — and built by the same
//! builders, so what a declaration means (access and return-type precedence,
//! metadata order, `extends`/`implements`, accessors, property attributes) is
//! decided once. `tag_build.rs` holds the constructors for scaffolding: the one a
//! transaction block shares with the script parser, and the loop shapes.
//!
//! The iterating shells are built the same way. `<cfloop>` in its forms and
//! `<cfoutput query=...>` (grouped or not) are a protocol written as statements (a
//! counted loop that picks its direction from the sign of a step evaluated once,
//! a cursor walk with the query on the VM's query scope stack, a control break over
//! collected row numbers, temporaries named after the tag's source offset). The
//! constructors for each shape are in `tag_build.rs`; `tag_ast/loops.rs` reads the
//! tag's attributes into the expressions they take, walks the body and places it.
//! Every handler is total: an element the front-end cannot take (a value that does
//! not parse, a result that is not a variable, a body tag with no closer) is a
//! [`Fallback`], a compile error naming the template, the tag and its position
//! (`tests/tag_errors.rs`).
//!
//! `cfml-vm/tests/tag_ast_golden.rs` pins the bytecode of every template of the
//! test corpus; `tag_positions.rs` pins the source lines.

use cfml_ast::ast::*;
use cfml_ast::decl::*;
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

/// A body tag with no `</name>`: Lucee's wording.
fn missing_end<T>(name: &str) -> Result<T, Fallback> {
    fb(format!("No matching end tag found for tag [{name}]"))
}


/// Parse CFML source of any kind into a program, positions in `source`: a tag
/// template through the tag front-end (the preprocessor reports a malformed one),
/// script as it is. For callers that have only a string and no VM compile path
/// (the wasm and worker hosts).
pub fn program_from_source(source: &str, path: &str) -> Result<Program, String> {
    if !tp::has_cfml_tags(source) {
        if source.contains(tp::FENCE) {
            return parse_script(source, path).map_err(|f| f.compile_message(path));
        }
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
        let tpl = Template::over(source);
        let mut i = 0;
        let (statements, stop) = tpl.nodes(&mut i, &[], false)?;
        if !matches!(stop, Stop::Eof) {
            return fb("unexpected stop at top level");
        }
        let location = tp::location_of(0, tpl.chars.len());
        let mut statements: Vec<CfmlNode> = statements.into_iter().map(CfmlNode::Statement).collect();
        // Which components are template classes depends on the whole file.
        Parser::resolve_template_classes(&mut statements).map_err(|e| parse_failure(&e))?;
        Ok(Program { statements, location })
    })
}

/// Parse a script (a script component, or code to evaluate) that may hold tag
/// islands, positions in `source`.
pub fn parse_script(source: &str, path: &str) -> Result<Program, Fallback> {
    parse_script_in_output(source, path, false)
}

/// [`parse_script`] for a script that stands inside a `<cfoutput>`: `#expr#` in the text of
/// its tag islands is interpolated there.
pub fn parse_script_in_output(source: &str, path: &str, output: bool) -> Result<Program, Fallback> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let source = &*tp::neutralize_marks(source);
    tp::frontend_session(source, path, || {
        let tpl = Template::over(source);
        let statements = tpl.script_range(0, tpl.chars.len(), output)?;
        let location = tp::location_of(0, tpl.chars.len());
        let mut statements: Vec<CfmlNode> = statements.into_iter().map(CfmlNode::Statement).collect();
        // Which components are template classes depends on the whole file.
        Parser::resolve_template_classes(&mut statements).map_err(|e| parse_failure(&e))?;
        Ok(Program { statements, location })
    })
}

/// The index of the `</cfscript>` that closes a block whose open tag ends at
/// `tag_end`. A `</cfscript>` inside a string, a comment or a tag island does not
/// close it. Scanning the rest of the file copies it once per block, so the first
/// `</cfscript>` is tried first and accepted when the block has no fence and the
/// script scanner agrees.
pub fn cfscript_close(chars: &[char], tag_end: usize) -> Option<usize> {
    let len = chars.len();
    if let Some(end) = tp::find_closing_tag(chars, tag_end, len, "cfscript") {
        let body: String = chars[tag_end..end].iter().collect();
        let probe = format!("{body}</cfscript>");
        if !body.contains(tp::FENCE) && tp::script_end(&probe, 0, 0) == Some(body.len()) {
            return Some(end);
        }
    }
    let remaining: String = chars[tag_end..len].iter().collect();
    tp::script_end(&remaining, 0, 0).map(|end_byte| tag_end + remaining[..end_byte].chars().count())
}

mod loops;
mod native;

/// A location the source marks froze at a tag's start (`start == end == tag_start`)
/// ends where the tag's opening tag does: the text it stands for is in there.
fn fill_frozen(l: &mut cfml_source::position::SourceLocation, tag_start: u32, opening_tag: cfml_source::position::SourceLocation) {
    if l.start.offset == tag_start && l.end.offset == tag_start {
        l.end = opening_tag.end;
    }
}

struct Template {
    chars: Vec<char>,
    /// Current `nodes` nesting.
    depth: std::cell::Cell<usize>,
    /// True while the members of a `<cfcomponent>` are being read, where a
    /// `<cffunction>` / `<cfproperty>` is a member of the component.
    in_component: std::cell::Cell<bool>,
    /// Where the part of the source being read ends, while a range inside a
    /// tag's body is (`usize::MAX` for the whole template).
    limit: std::cell::Cell<usize>,
    /// The `<cfproperty>` members read so far for the component being built.
    properties: std::cell::RefCell<Vec<Property>>,
    /// The statements of the `<cfstatic>` blocks read so far for it.
    static_body: std::cell::RefCell<Vec<Statement>>,
    /// Statements already built for a nested `<cfloop>`/`<cfoutput>` of a grouped
    /// tag, by the offset of its open tag, with where its closer ends: the walk of
    /// the grouped body puts them where that tag stands (see `group_level`).
    detail_slots: std::cell::RefCell<std::collections::HashMap<usize, (Vec<Statement>, usize)>>,
    /// The grouped tags the body being built stands in, innermost last, as the
    /// script parser reads them (see `Parser::with_group_ctx`): a `<cfscript>` in
    /// the body holds the bare `loop { }` that walks the group.
    group_ctx: std::cell::RefCell<Vec<Option<(String, String)>>>,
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
    fn over(source: &str) -> Self {
        Template {
            chars: source.chars().collect(),
            depth: std::cell::Cell::new(0),
            in_component: std::cell::Cell::new(false),
            limit: std::cell::Cell::new(usize::MAX),
            properties: Default::default(),
            static_body: Default::default(),
            detail_slots: Default::default(),
            group_ctx: Default::default(),
        }
    }

    fn len(&self) -> usize {
        self.chars.len().min(self.limit.get())
    }

    fn comment_open_at(&self, i: usize) -> bool {
        tp::is_cfml_comment_open(&self.chars, i, self.len())
    }

    /// End (exclusive) of the CFML comment opening at `i`. Comments nest and end at `--->`.
    fn comment_end(&self, i: usize) -> usize {
        tp::skip_cfml_comment(&self.chars, i, self.len())
    }

    fn parse_script(&self, script: String) -> Result<Vec<Statement>, Fallback> {
        let program = Parser::new(script).with_group_ctx(self.group_ctx.borrow().clone()).parse_unresolved().map_err(|e| parse_failure(&e))?;
        Ok(program
            .statements
            .into_iter()
            .filter_map(|n| if let CfmlNode::Statement(s) = n { Some(s) } else { None })
            .collect())
    }

    fn expression(&self, body: &str, tag_start: usize) -> Result<Expression, Fallback> {
        let mut e = Parser::parse_expression_source(format!("{}{}", tp::mark_abs('F', tag_start), body))
            .map_err(|x| parse_failure(&x))?;
        let open_end = tp::find_tag_end(&self.chars, tag_start + 1, self.len());
        let frozen = tp::location_of(tag_start, open_end);
        e.visit_locations_mut(&mut |l| fill_frozen(l, tag_start as u32, frozen));
        Ok(e)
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
                    // Keyed at the expression, not the `#` (as Lucee's agent does).
                    let mark = tp::mark_abs('F', *i + 1);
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
                let key = if closing { format!("/{}", full.to_lowercase()) } else { full.to_lowercase() };
                if stops.contains(&key.as_str()) {
                    return Ok((stmts, if closing { Stop::Close { name_end: p } } else { Stop::Open { name: full.to_lowercase(), start, name_end: p } }));
                }
                self.imported_tag(i, start, p, &full, closing, out, &mut stmts)?;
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
                let built_from = stmts.len();
                match name.as_str() {
                    "cfloop" | "cfoutput" if self.take_detail(i, start, &mut stmts) => {}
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
                    "cfwhile" => stmts.push(self.while_statement(i, start, name_end, out)?),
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
                    "cfsavecontent" | "cfsilent" | "cflock" if self.has_close(name_end, &name) => {
                        stmts.extend(self.capture_block(i, start, name_end, &name, out)?)
                    }
                    "cfthread" if self.has_close(name_end, &name) => stmts.extend(self.thread_block(i, start, name_end)?),
                    "cfloop" if self.has_close(name_end, &name) => stmts.extend(self.cfloop_block(i, start, name_end, out)?),
                    "cfoutput" if self.has_close(name_end, &name) => stmts.extend(self.cfoutput_block(i, start, name_end)?),
                    "cfcomponent" | "cfinterface" => {
                        if !self.has_close(name_end, &name) {
                            return fb(format!("No matching end tag found for tag [{name}]"));
                        }
                        let decl = if name == "cfcomponent" { self.component(start, name_end)? } else { self.interface(start, name_end)? };
                        if stops.is_empty() {
                            // Lucee ignores everything outside the top-level
                            // component element: what came before is dropped, and
                            // so is what follows.
                            stmts.clear();
                            stmts.push(decl);
                            *i = len;
                        } else {
                            stmts.push(decl);
                            *i = self.element_end(name_end, &name);
                        }
                    }
                    "cfscript" => {
                        let (body_start, body_end, close_end) = self.cfscript_extent(name_end)?;
                        // The body is original source: positions count on from its
                        // start, and a tag island in it is read by the front-end.
                        stmts.extend(self.script_range(body_start, body_end, out)?);
                        *i = close_end;
                    }
                    _ => {
                        if !self.native(i, start, name_end, &name, out, &mut stmts)? {
                            self.unbuilt(&name)?
                        }
                    }
                }
                if !matches!(name.as_str(), "cfscript" | "cfcomponent" | "cfinterface") && stmts.len() >= built_from {
                    // The expressions the lowering parsed from the tag's attributes sit
                    // at the tag's start: they are somewhere in the opening tag.
                    let frozen = tp::location_of(start, tp::find_tag_end(chars, name_end, len));
                    for s in &mut stmts[built_from..] {
                        s.visit_locations_mut(&mut |l| fill_frozen(l, start as u32, frozen));
                    }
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
                // Comments and whitespace may stand between the text and the next
                // `<cfcatch>`/`<cffinally>`: they are structure too.
                let mut p = *i;
                loop {
                    while p < len && chars[p].is_whitespace() {
                        p += 1;
                    }
                    if p < len && tp::is_cfml_comment_open(chars, p, len) {
                        p = tp::skip_cfml_comment(chars, p, len);
                    } else {
                        break;
                    }
                }
                let peek: String = chars[p..(p + 10).min(len)].iter().collect::<String>().to_lowercase();
                peek.starts_with("<cffinally") || peek.starts_with("<cfcatch")
            };
            if !text.is_empty() && !(junction && text.trim().is_empty()) {
                let f = if out { "writeOutput" } else { "__writeText" };
                stmts.push(write_call(f, text, tp::location_of(start, *i)));
            }
        }
        Ok((stmts, Stop::Eof))
    }

    /// A tag no builder took: a body tag whose closer is missing (Lucee refuses
    /// to compile it), or a tag with no form here.
    fn unbuilt(&self, name: &str) -> Result<(), Fallback> {
        if matches!(
            name,
            "cfsavecontent" | "cfsilent" | "cflock" | "cfloop" | "cfswitch" | "cfstatic" | "cfmail" | "cfmarkdown" | "cfoutput" | "cftransaction"
                | "cfwhile" | "cfthread"
        ) {
            return missing_end(name);
        }
        fb(format!("internal error: <{name}> has no builder"))
    }

    /// `<cfwhile condition="…">…</cfwhile>`.
    fn while_statement(&self, i: &mut usize, start: usize, name_end: usize, out: bool) -> Result<Statement, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let (attrs, _, tag_end) = tp::parse_tag_attributes(chars, name_end, len);
        if !self.has_close(name_end, "cfwhile") {
            return missing_end("cfwhile");
        }
        let condition = tp::strip_hashes(&attrs.get("condition").cloned().unwrap_or_else(|| "true".to_string()));
        let condition = self.expression(&condition, start)?;
        let mut j = tag_end;
        let (body, stop) = self.nodes(&mut j, &["/cfwhile"], out)?;
        let Stop::Close { name_end: ce } = stop else { return missing_end("cfwhile") };
        *i = tp::find_tag_end(chars, ce, len);
        Ok(Statement::While(While { label: None, condition, body, location: tp::location_of(start, tag_end) }))
    }

    /// The elements of `from..to`, as statements.
    pub(super) fn range_nodes(&self, from: usize, to: usize, out: bool) -> Result<Vec<Statement>, Fallback> {
        let was = self.limit.replace(to);
        let mut j = from;
        let walked = self.nodes(&mut j, &["/__range"], out);
        self.limit.set(was);
        let (body, stop) = walked?;
        if !matches!(stop, Stop::Eof) {
            return fb("range body stopped early");
        }
        Ok(body)
    }

    /// The statements built beforehand for the nested block of a grouped tag, if
    /// the tag at `start` is that block: they stand for it, closer included.
    fn take_detail(&self, i: &mut usize, start: usize, stmts: &mut Vec<Statement>) -> bool {
        let Some((built, close_end)) = self.detail_slots.borrow_mut().remove(&start) else { return false };
        stmts.extend(built);
        *i = close_end;
        true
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

    /// (body start, body end, end of the closing tag) of the `<cfscript>` whose
    /// name ends at `name_end`. The end is the `</cfscript>` `script_end` finds,
    /// which steps over strings, comments and tag islands (any may hold a literal
    /// `</cfscript>`). Running it over the rest of the file copies the rest of the
    /// file once per block, so the first `</cfscript>` is tried first and
    /// accepted when the block has no fence and `script_end` agrees.
    fn cfscript_extent(&self, name_end: usize) -> Result<(usize, usize, usize), Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let tag_end = tp::find_tag_end(chars, name_end, len);
        match cfscript_close(chars, tag_end) {
            Some(end) => Ok((tag_end, end, tp::find_tag_end(chars, end, len))),
            // Lucee/ACF reject this at compile time. The scanner also gives up
            // on islands nested past its bound.
            None if chars[tag_end..len].iter().collect::<String>().contains(tp::FENCE) => {
                fb("Unclosed <cfscript> tag: missing </cfscript> (or its tag islands nest too deeply)")
            }
            None => fb("Unclosed <cfscript> tag: missing </cfscript>"),
        }
    }

    /// Script source `start..end` of the template, which may hold tag islands
    /// (```` ```<cfset …>``` ````). Each island is read by the tag front-end and
    /// put where it stands: the script is parsed with a placeholder statement
    /// for it, and the placeholder replaced by the island's own statements.
    fn script_range(&self, start: usize, end: usize, out: bool) -> Result<Vec<Statement>, Fallback> {
        let text: String = self.chars[start..end].iter().collect();
        let mut script = tp::mark_abs('R', start);
        // In a tag component the script is the component's body (`property`,
        // `static {}`, doc comments, `final`/`abstract` are members of it), so it
        // is read as the body of a component and its members are taken back out.
        let wrap = self.in_component.get();
        if !text.contains(tp::FENCE) {
            script.push_str(&text);
            return if wrap { self.component_script(script) } else { self.parse_script(script) };
        }
        let chars_before = |byte: usize| start + text[..byte].chars().count();
        let mut islands: Vec<(usize, usize)> = Vec::new();
        let (mut i, mut copied) = (0, 0);
        while i < text.len() {
            if let Some(e) = tp::skip_script_literal(&text, i) {
                i = e;
                continue;
            }
            if text[i..].starts_with(tp::FENCE) {
                script.push_str(&text[copied..i]);
                let Some(e) = tp::tag_island_end(&text, i + tp::FENCE.len(), 0) else {
                    let line = self.chars[..chars_before(i)].iter().filter(|c| **c == '\n').count() + 1;
                    return fb(format!(
                        "Unclosed tag island at line {line}: missing closing ``` (or nesting too deep)"
                    ));
                };
                let after = e + tp::FENCE.len();
                script.push_str(&format!(
                    "__tag_island(\"{}\");{}",
                    island_marker(islands.len()),
                    tp::mark_abs('R', chars_before(after))
                ));
                islands.push((chars_before(i + tp::FENCE.len()), chars_before(e)));
                if cfml_script::script_tag::recording() {
                    cfml_script::script_tag::record_island(cfml_script::script_tag::TagIsland {
                        inner: (chars_before(i + tp::FENCE.len()) as u32, chars_before(e) as u32),
                        end: chars_before(after) as u32,
                        output: out,
                    });
                }
                i = after;
                copied = i;
            } else {
                i += text[i..].chars().next().map_or(1, char::len_utf8);
            }
        }
        script.push_str(&text[copied..]);
        let mut stmts = if wrap { self.parse_script(format!("component {{{script}\n}}"))? } else { self.parse_script(script)? };
        for (k, (from, to)) in islands.iter().enumerate() {
            let saved = self.limit.replace(*to);
            let mut j = *from;
            let walked = self.nodes(&mut j, &[], out);
            self.limit.set(saved);
            let (body, stop) = walked?;
            if !matches!(stop, Stop::Eof) {
                return fb("unexpected stop inside a tag island");
            }
            let mut body = Some(body);
            if !splice_interface_marker(&mut stmts, &island_marker(k), &mut body) && !splice_marker(&mut stmts, &island_marker(k), &mut body) {
                return fb("a tag island stands where its statements cannot be placed");
            }
        }
        if wrap {
            return self.unwrap_component_script(stmts);
        }
        hoist_component_members(&mut stmts);
        Ok(stmts)
    }

    /// `script`, the source of a `<cfscript>` in a tag component, as the members
    /// of that component: functions as declarations, `property` and `static {}`
    /// into the component being built, the rest as statements.
    fn component_script(&self, script: String) -> Result<Vec<Statement>, Fallback> {
        let stmts = self.parse_script(format!("component {{{script}\n}}"))?;
        self.unwrap_component_script(stmts)
    }

    fn unwrap_component_script(&self, stmts: Vec<Statement>) -> Result<Vec<Statement>, Fallback> {
        let mut decls = stmts.into_iter().filter_map(|s| if let Statement::ComponentDecl(c) = s { Some(c.component) } else { None });
        let (Some(comp), None) = (decls.next(), decls.next()) else {
            return fb("a <cfscript> in a component must not close the component's braces");
        };
        if !comp.inner_classes.is_empty() {
            return fb("a class cannot be declared inside a <cfscript> of a component");
        }
        self.properties.borrow_mut().extend(comp.properties);
        self.static_body.borrow_mut().extend(comp.static_body);
        let mut out: Vec<Statement> = comp.functions.into_iter().map(|f| Statement::FunctionDecl(Box::new(FunctionDecl { func: f }))).collect();
        out.extend(comp.body);
        Ok(out)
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
                    else_if.push(ElseIf { condition, body, location: tp::location_of(s, te), if_location: tp::location_of(s, te) });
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


/// Text the placeholder of tag island `k` carries.
fn island_marker(k: usize) -> String {
    format!("\u{FDD2}I{k}\u{FDD2}")
}

/// A tag island may hold `<cffunction>` / `<cfproperty>` where the script is a
/// component's body: they are members of the component, not statements of it.
fn hoist_component_members(stmts: &mut [Statement]) {
    for st in stmts.iter_mut() {
        if let Statement::ComponentDecl(c) = st {
            let comp = &mut c.component;
            let body = std::mem::take(&mut comp.body);
            for m in body {
                match m {
                    Statement::FunctionDecl(f) => comp.functions.push(f.func),
                    other => comp.body.push(other),
                }
            }
        }
    }
}

fn is_marker_stmt(stmt: &Statement, marker: &str) -> bool {
    let Statement::Expression(e) = stmt else { return false };
    let Expression::FunctionCall(call) = &e.expr else { return false };
    matches!(call.arguments.first(), Some(Expression::Literal(l)) if matches!(&l.value, LiteralValue::String(s) if s == marker))
}

/// Replace the statement that writes `marker`, wherever the shell nests it, with `body`.
fn splice_marker(stmts: &mut Vec<Statement>, marker: &str, body: &mut Option<Vec<Statement>>) -> bool {
    if let Some(pos) = stmts.iter().position(|s| is_marker_stmt(s, marker)) {
        let Some(b) = body.take() else { return false };
        stmts.splice(pos..=pos, b);
        return true;
    }
    for st in stmts.iter_mut() {
        for b in child_bodies(st) {
            if splice_marker(b, marker, body) {
                return true;
            }
        }
    }
    false
}

/// An island in the body of a script interface stands as a function named by its
/// marker (the interface body has no statements). Replace that placeholder by the
/// functions the island declares; anything else in it cannot be an interface member.
fn splice_interface_marker(stmts: &mut [Statement], marker: &str, body: &mut Option<Vec<Statement>>) -> bool {
    for st in stmts.iter_mut() {
        let Statement::InterfaceDecl(decl) = st else { continue };
        let funcs = &mut decl.interface.functions;
        if let Some(pos) = funcs.iter().position(|f| f.name == marker) {
            let Some(b) = body.take() else { return false };
            let members: Vec<Function> = b
                .into_iter()
                .filter_map(|s| if let Statement::FunctionDecl(f) = s { Some(f.func) } else { None })
                .collect();
            funcs.splice(pos..=pos, members);
            return true;
        }
    }
    false
}

/// Mark every `if` and `try` in `stmts` as lowering scaffolding (not measured as
/// a decision of the user's source). Used on what the old lowering produces for a
/// tag that is not a decision of its own: a `cfparam` default test, a lock's
/// acquire test.
fn mark_generated(stmts: &mut Vec<Statement>) {
    for st in stmts.iter_mut() {
        match st {
            Statement::If(f) => f.generated = true,
            Statement::Try(t) => t.generated = true,
            _ => {}
        }
        for b in child_bodies(st) {
            mark_generated(b);
        }
    }
}

/// The bodies of the closures an expression holds, wherever it holds them: as a
/// call argument (`__cfthread_run(name, function() { ... })`, a method call's, a
/// named argument), an operand, a ternary branch, an immediately invoked function.
fn closure_bodies<'a>(e: &'a mut Expression, out: &mut Vec<&'a mut Vec<Statement>>) {
    match e {
        Expression::Closure(c) => out.push(&mut c.body),
        Expression::ArrowFunction(f) => closure_bodies(&mut f.body, out),
        Expression::FunctionCall(c) => {
            closure_bodies(&mut c.name, out);
            for a in c.arguments.iter_mut() {
                closure_bodies(a, out);
            }
        }
        Expression::MethodCall(c) => {
            closure_bodies(&mut c.object, out);
            for a in c.arguments.iter_mut() {
                closure_bodies(a, out);
            }
        }
        Expression::StaticCall(c) => {
            closure_bodies(&mut c.class, out);
            for a in c.arguments.iter_mut() {
                closure_bodies(a, out);
            }
        }
        Expression::New(c) => {
            closure_bodies(&mut c.class, out);
            for a in c.arguments.iter_mut() {
                closure_bodies(a, out);
            }
        }
        Expression::StaticMember(m) => closure_bodies(&mut m.class, out),
        Expression::MemberAccess(m) => closure_bodies(&mut m.object, out),
        Expression::ArrayAccess(a) => {
            closure_bodies(&mut a.array, out);
            closure_bodies(&mut a.index, out);
        }
        Expression::UnaryOp(u) => closure_bodies(&mut u.operand, out),
        Expression::PostfixOp(u) => closure_bodies(&mut u.operand, out),
        Expression::BinaryOp(b) => {
            closure_bodies(&mut b.left, out);
            closure_bodies(&mut b.right, out);
        }
        Expression::Ternary(t) => {
            closure_bodies(&mut t.condition, out);
            closure_bodies(&mut t.then_expr, out);
            closure_bodies(&mut t.else_expr, out);
        }
        Expression::Elvis(t) => {
            closure_bodies(&mut t.left, out);
            closure_bodies(&mut t.right, out);
        }
        Expression::Spread(x) => closure_bodies(x, out),
        Expression::NamedArgument(n) => closure_bodies(&mut n.value, out),
        Expression::StringInterpolation(s) => {
            for p in s.parts.iter_mut() {
                closure_bodies(p, out);
            }
        }
        Expression::Struct(st) => {
            for (k, v) in st.pairs.iter_mut() {
                closure_bodies(k, out);
                closure_bodies(v, out);
            }
        }
        Expression::Array(a) => {
            for v in a.elements.iter_mut() {
                closure_bodies(v, out);
            }
        }
        Expression::Literal(_) | Expression::Identifier(_) | Expression::This(_) | Expression::Super(_) | Expression::Empty => {}
    }
}

/// The statement lists nested directly inside `st`.
fn child_bodies(st: &mut Statement) -> Vec<&mut Vec<Statement>> {
    match st {
        Statement::If(f) => {
            let mut v: Vec<&mut Vec<Statement>> = Vec::new();
            closure_bodies(&mut f.condition, &mut v);
            v.push(&mut f.then_branch);
            for e in f.else_if.iter_mut() {
                closure_bodies(&mut e.condition, &mut v);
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
        Statement::ForIn(f) => {
            let mut v = Vec::new();
            closure_bodies(&mut f.iterable, &mut v);
            v.push(&mut f.body);
            v
        }
        Statement::While(w) => {
            let mut v = Vec::new();
            closure_bodies(&mut w.condition, &mut v);
            v.push(&mut w.body);
            v
        }
        Statement::Do(d) => {
            let mut v = Vec::new();
            closure_bodies(&mut d.condition, &mut v);
            v.push(&mut d.body);
            v
        }
        Statement::Throw(t) => {
            let mut v = Vec::new();
            if let Some(m) = t.message.as_mut() {
                closure_bodies(m, &mut v);
            }
            v
        }
        Statement::Switch(sw) => {
            let mut v: Vec<&mut Vec<Statement>> = sw.cases.iter_mut().map(|c| &mut c.body).collect();
            if let Some(b) = sw.default_case.as_mut() {
                v.push(b);
            }
            v
        }
        Statement::FunctionDecl(f) => vec![&mut f.func.body],
        Statement::ComponentDecl(c) => {
            let comp = &mut c.component;
            let mut v: Vec<&mut Vec<Statement>> = comp.functions.iter_mut().map(|f| &mut f.body).collect();
            v.push(&mut comp.body);
            v.push(&mut comp.static_body);
            v
        }
        Statement::InterfaceDecl(c) => c.interface.functions.iter_mut().map(|f| &mut f.body).collect(),
        Statement::Output(o) => vec![&mut o.body],
        Statement::Expression(e) => {
            let mut v = Vec::new();
            closure_bodies(&mut e.expr, &mut v);
            v
        }
        Statement::Assignment(a) => {
            let mut v = Vec::new();
            closure_bodies(&mut a.value, &mut v);
            v
        }
        Statement::Return(r) => {
            let mut v = Vec::new();
            if let Some(e) = r.value.as_mut() {
                closure_bodies(e, &mut v);
            }
            v
        }
        Statement::Var(d) => {
            let mut v = Vec::new();
            if let Some(e) = d.value.as_mut() {
                closure_bodies(e, &mut v);
            }
            v
        }
        _ => Vec::new(),
    }
}
