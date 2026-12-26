//! Tag mode's Lucee-shaped tree: `CFMLTag` nodes straight from the tag stream.
//!
//! A parse-only pass. It does not lower anything; it records each tag as Lucee
//! does (`name`, `nameSpace`, `fullname`, ordered `attributes`, a `body`
//! `BlockStatement` holding the nested tags and text), with positions into the
//! source. Expression-valued tags (`cfset`, `cfif`, `cfelseif`, `cfreturn`) carry
//! their expression as the one attribute (`noname` / `condition`).
//!
//! What it does not reproduce (known-issues §134): Lucee types some attribute
//! values by the tag's definition (`from="1"` is a `NumberLiteral` there; here a
//! `StringLiteral`), attribute nodes carry no `start` / `end`, and a tag that
//! takes a body but is written without one (`<cfparam>`) has no `body` here.

use super::*;
use crate::tag_parser as tp;

const MAX_DEPTH: usize = 64;

pub(super) struct TagTree<'a> {
    av: &'a AstValue,
    chars: Vec<char>,
    /// Char offset of each line's start.
    lines: Vec<usize>,
    /// How many `<cftransaction>` bodies the tag being read is inside.
    txn_depth: std::cell::Cell<usize>,
}

impl<'a> TagTree<'a> {
    pub(super) fn new(av: &'a AstValue, source: &str) -> Self {
        let chars: Vec<char> = source.chars().collect();
        let mut lines = vec![0];
        for (i, c) in chars.iter().enumerate() {
            if *c == '\n' {
                lines.push(i + 1);
            }
        }
        TagTree { av, chars, lines, txn_depth: std::cell::Cell::new(0) }
    }

    /// A tag island of the source: a `TagIsland` whose body is the tags and text written in it
    /// (read from the source between the fences, positions in the whole source). It starts
    /// after the opening fence and ends after the closing one, as on Lucee; an island with
    /// nothing in it has an empty `body`. `None` when the island does not read as tag source.
    pub(super) fn island(av: &'a AstValue, isl: &crate::script_tag::TagIsland) -> Option<CfmlValue> {
        let (from, to, end) = (isl.inner.0 as usize, isl.inner.1 as usize, isl.end as usize);
        if from > to || to > av.chars.len() {
            return None;
        }
        // The text of the island alone, at its own offsets: blanks before it, nothing after.
        let padded: String = av.chars[..from].iter().map(|&c| if c == '\n' { '\n' } else { ' ' }).chain(av.chars[from..to].iter().copied()).collect();
        let tree = TagTree::new(av, &padded);
        let mut i = from;
        av.island_scope.borrow_mut().push(isl.inner);
        let body = tree.nodes(&mut i, None, isl.output, 0);
        av.island_scope.borrow_mut().pop();
        let body = body.ok()?;
        if i != to {
            return None;
        }
        let mut m = ValueMap::default();
        tree.put_range(&mut m, from, end);
        m.insert("type".to_string(), s("TagIsland"));
        m.insert("body".to_string(), arr(body));
        Some(CfmlValue::strukt(m))
    }

    fn pos(&self, at: usize) -> CfmlValue {
        let line = self.lines.partition_point(|&s| s <= at).max(1);
        self.av.pos(line as u32, (at - self.lines[line - 1] + 1) as u32, at as u32)
    }

    fn put_range(&self, m: &mut ValueMap, start: usize, end: usize) {
        m.insert("start".to_string(), self.pos(start));
        m.insert("end".to_string(), self.pos(end));
    }

    pub(super) fn program(&self) -> Result<CfmlValue, String> {
        let mut i = 0;
        let body = self.nodes(&mut i, None, false, 0)?;
        let mut m = ValueMap::default();
        self.put_range(&mut m, 0, self.chars.len());
        m.insert("type".to_string(), s("Program"));
        m.insert("body".to_string(), arr(body));
        m.insert("sourceType".to_string(), s("tag"));
        m.insert("dotNotationUpperCase".to_string(), CfmlValue::Bool(self.av.upper));
        m.insert("handleUnquotedAttrValueAsString".to_string(), CfmlValue::Bool(true));
        Ok(CfmlValue::strukt(m))
    }

    fn string_literal(&self, text: &str, start: usize, end: usize) -> CfmlValue {
        let mut lit = ValueMap::default();
        self.put_range(&mut lit, start, end);
        lit.insert("type".to_string(), s("StringLiteral"));
        lit.insert("value".to_string(), s(text));
        lit.insert("raw".to_string(), s(&format!("\"{}\"", text.replace('"', "\"\""))));
        let mut st = ValueMap::default();
        self.put_range(&mut st, start, end);
        st.insert("type".to_string(), s("ExpressionStatement"));
        st.insert("expression".to_string(), CfmlValue::strukt(lit));
        CfmlValue::strukt(st)
    }

    fn expression(&self, text: &str, at: usize) -> Result<CfmlValue, String> {
        // Pad with blanks (newlines kept) so the expression's positions are the template's.
        let pad: String = self.chars[..at].iter().map(|&c| if c == '\n' { '\n' } else { ' ' }).collect();
        let e = crate::parser::Parser::parse_expression_source(format!("{pad}{text}")).map_err(|e| e.message)?;
        Ok(self.av.expr(&e))
    }

    /// The expression of a `<cfset>`. `<cfset var x = 1>` is not an expression
    /// in the script grammar, so the `var` is read here: Lucee's node is the
    /// assignment with `declaration: "var"`, its target a `LOCAL.x` member
    /// expression of `origin: "var"`.
    fn set_expression(&self, text: &str, at: usize) -> Result<CfmlValue, String> {
        // `get`, not `[..3]`: the third byte may sit inside a multi-byte character (`prénom`).
        let is_var = text.get(..3).is_some_and(|w| w.eq_ignore_ascii_case("var")) && text[3..].starts_with(char::is_whitespace);
        if !is_var {
            return self.expression(text, at);
        }
        let rest = &text[3..];
        // `<cfset var = {}>` / `<cfset var.a = 1>`: a variable named `var`.
        if rest.trim_start().starts_with(['=', '.']) {
            return self.expression(text, at);
        }
        let lead = rest.len() - rest.trim_start().len();
        let value = self.expression(rest.trim_start(), at + 3 + rest[..lead].chars().count())?;
        if let Some(st) = value.as_cfml_struct() {
            if st.get("type").map(|t| t.as_string()).as_deref() == Some("AssignmentExpression") {
                st.insert("declaration", s("var"));
                if let Some(left) = st.get("left").filter(|l| l.as_cfml_struct().is_some()) {
                    let ls = left.as_cfml_struct().unwrap();
                    if ls.get("type").map(|t| t.as_string()).as_deref() == Some("Identifier") {
                        // `var x` is the member `LOCAL.x`.
                        let mut obj = ValueMap::default();
                        obj.insert("type".to_string(), s("Identifier"));
                        obj.insert("name".to_string(), s(if self.av.upper { "LOCAL" } else { "local" }));
                        let mut m = ValueMap::default();
                        for k in ["start", "end"] {
                            if let Some(v) = ls.get(k) {
                                m.insert(k.to_string(), v);
                            }
                        }
                        m.insert("type".to_string(), s("MemberExpression"));
                        m.insert("origin".to_string(), s("var"));
                        m.insert("computed".to_string(), CfmlValue::Bool(false));
                        m.insert("object".to_string(), CfmlValue::strukt(obj));
                        m.insert("property".to_string(), left.clone());
                        st.insert("left", CfmlValue::strukt(m));
                    } else {
                        ls.insert("origin", s("var"));
                    }
                }
            }
        }
        Ok(value)
    }

    fn nodes(&self, i: &mut usize, stop: Option<&str>, out: bool, depth: usize) -> Result<Vec<CfmlValue>, String> {
        if depth > MAX_DEPTH {
            return Err("tag nesting too deep".to_string());
        }
        let (chars, len) = (&self.chars, self.chars.len());
        let mut nodes = Vec::new();
        while *i < len {
            if tp::is_cfml_comment_open(chars, *i, len) {
                // Comments nest and are dropped, as Lucee drops them. One scanner for all:
                // a comment ends at `--->`, never at a bare `-->`.
                *i = tp::skip_cfml_comment(chars, *i, len);
                continue;
            }
            if out && chars[*i] == '#' && *i + 1 < len && chars[*i + 1] != '#' {
                let Some(end) = tp::find_closing_hash(chars, *i + 1, len) else {
                    return Err("unterminated # expression".to_string());
                };
                let text: String = chars[*i + 1..end].iter().collect();
                let arg = self.expression(&text, *i + 1)?;
                let mut cast = ValueMap::default();
                self.put_range(&mut cast, *i + 1, end); // Lucee: the text between the hashes
                cast.insert("type".to_string(), s("CastExpression"));
                cast.insert("typeAnnotation".to_string(), s("string"));
                cast.insert("argument".to_string(), arg);
                let mut st = ValueMap::default();
                self.put_range(&mut st, *i + 1, end);
                st.insert("type".to_string(), s("ExpressionStatement"));
                st.insert("expression".to_string(), CfmlValue::strukt(cast));
                nodes.push(CfmlValue::strukt(st));
                *i = end + 1;
                continue;
            }
            if chars[*i] == '<' && tp::is_cf_tag_start(chars, *i, len) {
                let start = *i;
                let closing = chars.get(start + 1) == Some(&'/');
                let name_start = start + if closing { 2 } else { 1 };
                let mut name_end = name_start;
                while name_end < len && (chars[name_end].is_alphanumeric() || chars[name_end] == '_') {
                    name_end += 1;
                }
                let full: String = chars[name_start..name_end].iter().collect::<String>().to_lowercase();
                if closing {
                    if stop == Some(full.as_str()) {
                        return Ok(nodes);
                    }
                    // A stray closing tag.
                    return Err(format!("unexpected </{full}>"));
                }
                nodes.push(self.tag(i, start, name_end, &full, out, depth)?);
                continue;
            }
            let start = *i;
            while *i < len
                && !(chars[*i] == '<' && tp::is_cf_tag_start(chars, *i, len))
                && !tp::is_cfml_comment_open(chars, *i, len)
                && !(out && chars[*i] == '#' && *i + 1 < len && chars[*i + 1] != '#')
            {
                *i += if out && chars[*i] == '#' { 2 } else { 1 };
                *i = (*i).min(len);
            }
            let text: String = chars[start..*i].iter().collect();
            nodes.push(self.string_literal(&if out { text.replace("##", "#") } else { text }, start, *i));
        }
        if stop.is_some() {
            return Err(format!("No matching end tag found for tag [{}]", stop.unwrap()));
        }
        Ok(nodes)
    }

    fn tag(&self, i: &mut usize, start: usize, name_end: usize, full: &str, out: bool, depth: usize) -> Result<CfmlValue, String> {
        let (chars, len) = (&self.chars, self.chars.len());
        let (builtin, name, appendix) = if let Some(rest) = full.strip_prefix("cf_") {
            (false, "_".to_string(), Some(rest.to_string()))
        } else {
            (true, full.strip_prefix("cf").unwrap_or(full).to_string(), None)
        };
        // A tag only: `<cfimport` in a comment or a string is text. Describing a source never reads
        // the file system, so an import is refused (a taglib's directory may lie outside the sandbox).
        if full == "cfimport" {
            return Err("<cfimport> is not supported when parsing to an AST".to_string());
        }
        let expr_tag = matches!(full, "cfset" | "cfif" | "cfelseif" | "cfreturn");
        // Where `#expr#` in the body is interpolated: <cfoutput>, <cfquery>, <cfmail>, and a
        // function or component written `output="true"`. Anywhere else the text stays as written.
        let mut has_action = false;
        let mut interpolates = out || matches!(full, "cfoutput" | "cfquery" | "cfmail");
        let mut attributes = Vec::new();
        let tag_end;
        if expr_tag {
            tag_end = tp::find_tag_end(chars, name_end, len);
            let mut body_end = tag_end.saturating_sub(1).max(name_end);
            if body_end > name_end && chars[body_end - 1] == '/' {
                body_end -= 1;
            }
            let text: String = chars[name_end..body_end].iter().collect();
            let lead = text.len() - text.trim_start().len();
            let at = name_end + text[..lead].chars().count();
            let value = if full == "cfreturn" && text.trim().is_empty() {
                // `<cfreturn>` returns nothing: Lucee's one attribute holds a NullLiteral.
                let mut nul = ValueMap::default();
                nul.insert("type".to_string(), s("NullLiteral"));
                CfmlValue::strukt(nul)
            } else if full == "cfset" { self.set_expression(text.trim(), at)? } else { self.expression(text.trim(), at)? };
            let attr_name = if matches!(full, "cfif" | "cfelseif") { "condition" } else { "noname" };
            attributes.push(self.attribute(attr_name, value));
        } else {
            let (attrs, quoted, order, end, value_at) = tp::parse_tag_attributes_spans(chars, name_end, len);
            tag_end = end;
            has_action = attrs.contains_key("action");
            if matches!(full, "cffunction" | "cfcomponent") {
                interpolates |= attrs.get("output").is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "yes"));
            }
            for key in order {
                let raw = attrs.get(&key).cloned().unwrap_or_default();
                let is_quoted = quoted.contains(&key);
                // The expression of a value that is one `#expr#` sits just inside its `#`.
                let value = match tp::single_hash_expr(&raw) {
                    Some(expr) => match value_at.get(&key) {
                        Some(&at) => self.expression(&expr, at + 1)?,
                        None => self.expression(&expr, start)?,
                    },
                    None => self.attr_string(&raw, is_quoted),
                };
                attributes.push(self.attribute(&key, value));
            }
        }
        // Body: up to the closing tag, when there is one.
        *i = tag_end;
        let self_closing = tp::is_self_closing_tag(chars, tag_end);
        let mut body = None;
        let mut end = tag_end;
        // Lucee's rule: a `<cftransaction action=…>` inside another transaction is bodyless.
        let bodyless_txn = full == "cftransaction" && has_action && self.txn_depth.get() > 0;
        if !self_closing && !bodyless_txn && !matches!(full, "cfelse" | "cfelseif" | "cfset" | "cfreturn" | "cfinclude" | "cfabort") {
            // A `<cfscript>` closes where the front end says, not at the first
            // `</cfscript>` of a string or a tag island.
            let close = if full == "cfscript" {
                crate::tag_ast::cfscript_close(chars, tag_end)
            } else {
                tp::find_closing_tag(chars, tag_end, len, full)
            };
            if let Some(close) = close {
                let inner = if full == "cfscript" {
                    self.script_body(tag_end, close, out)?
                } else {
                    let mut j = tag_end;
                    let in_txn = full == "cftransaction";
                    if in_txn {
                        self.txn_depth.set(self.txn_depth.get() + 1);
                    }
                    let walked = self.nodes(&mut j, Some(full), interpolates, depth + 1);
                    if in_txn {
                        self.txn_depth.set(self.txn_depth.get() - 1);
                    }
                    let b = walked?;
                    if j != close {
                        return Err(format!("<{full}> body did not end at its close tag"));
                    }
                    b
                };
                end = tp::find_tag_end(chars, close, len);
                *i = end;
                let mut blk = ValueMap::default();
                blk.insert("type".to_string(), s("BlockStatement"));
                blk.insert("body".to_string(), arr(inner));
                body = Some(CfmlValue::strukt(blk));
            } else if matches!(
                full,
                "cfif" | "cftry" | "cfswitch" | "cfscript" | "cfcomponent" | "cffunction" | "cfsilent"
                    | "cfsavecontent" | "cflock" | "cfoutput" | "cfloop" | "cfmail" | "cftransaction"
            ) {
                // Lucee: "no matching end tag".
                return Err(format!("No matching end tag found for tag [{full}]"));
            }
        }
        let mut m = ValueMap::default();
        self.put_range(&mut m, start, end);
        m.insert("type".to_string(), s("CFMLTag"));
        if builtin {
            // Every `cf` tag reads as built in, as on Lucee (whose own `cfpdf` is
            // an extension tag too). RustCFML adds which loaded extension
            // provides this one, the answer the front-end resolves it by.
            m.insert("isBuiltIn".to_string(), CfmlValue::Bool(true));
            if let Some(module) = crate::ext_tags::provider(&name) {
                m.insert("extension".to_string(), s(&module));
            }
        }
        m.insert("name".to_string(), s(&name));
        m.insert("nameSpace".to_string(), s("cf"));
        m.insert("nameSpaceSeparator".to_string(), s(""));
        if let Some(a) = appendix {
            m.insert("appendix".to_string(), s(&a));
        }
        m.insert("fullname".to_string(), s(full));
        m.insert("attributes".to_string(), arr(attributes));
        if let Some(b) = body {
            m.insert("body".to_string(), b);
        }
        Ok(CfmlValue::strukt(m))
    }

    fn attribute(&self, name: &str, value: CfmlValue) -> CfmlValue {
        let mut m = ValueMap::default();
        m.insert("name".to_string(), s(name));
        m.insert("type".to_string(), s("Attribute"));
        m.insert("separator".to_string(), s("="));
        m.insert("value".to_string(), value);
        CfmlValue::strukt(m)
    }

    fn attr_string(&self, raw: &str, quoted: bool) -> CfmlValue {
        let mut m = ValueMap::default();
        m.insert("type".to_string(), s("StringLiteral"));
        // `##` is one `#` in a quoted value (the raw text keeps what was written). A value that
        // also interpolates (`a#x#b`) is kept as written.
        let lone_hash = raw.replace("##", "").contains('#');
        let value = if quoted && !lone_hash { raw.replace("##", "#") } else { raw.to_string() };
        m.insert("value".to_string(), s(&value));
        m.insert("raw".to_string(), s(&format!("\"{}\"", raw.replace('"', "\"\""))));
        if quoted {
            m.insert("quoteChar".to_string(), s("\""));
        }
        CfmlValue::strukt(m)
    }

    /// A `<cfscript>` body: script statements positioned in the template.
    fn script_body(&self, from: usize, to: usize, out: bool) -> Result<Vec<CfmlValue>, String> {
        let pad: String = self.chars[..from].iter().map(|&c| if c == '\n' { '\n' } else { ' ' }).collect();
        let body: String = self.chars[from..to].iter().collect();
        let script = format!("{pad}{body}");
        // A body holding tag islands is the tag front end's to read, as in script mode.
        let (program, tags) = crate::script_tag::collect(|| {
            if script.contains(tp::FENCE) {
                crate::tag_ast::parse_script_in_output(&script, "", out).map_err(|f| f.0)
            } else {
                crate::parser::Parser::new(script).parse().map_err(|e| e.message)
            }
        });
        let program = program?;
        self.av.add_script_tags(tags);
        let stmts: Vec<&Statement> = program.statements.iter().filter_map(|n| if let CfmlNode::Statement(st) = n { Some(st) } else { None }).collect();
        if stmts.len() == program.statements.len() {
            // The statements of a tag island in it are one `TagIsland` (`AstValue::stmt_list`).
            return Ok(self.av.stmt_list(&stmts, Some((from as u32, to as u32))));
        }
        Ok(program
            .statements
            .iter()
            .map(|n| match n {
                // A script expression statement is already the bare expression (`AstValue::stmt`).
                CfmlNode::Statement(st) => self.av.stmt(st),
                CfmlNode::Expression(e) => self.av.expr(e),
            })
            .collect())
    }
}
