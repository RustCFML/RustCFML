//! `<cfloop>` in all its forms and `<cfoutput query=…>`, grouped or not, built as
//! nodes. What each is made of (a counted loop that picks its direction from the
//! sign of a step, a cursor walk with the query on the query scope stack, a
//! control break over collected row numbers) lives in `tag_build.rs`; this file
//! reads the tag's attributes into the expressions those constructors take, walks
//! the body, and places it.
//!
//! A malformed tag is the tag's error, as for every handler of the front-end: an
//! attribute that does not parse, a loop variable that is not a variable, a form
//! no `<cfloop>` has.

use super::*;
use cfml_ast::tag_build as build;
use std::collections::HashMap;

/// `body` with the copies of loop variables into their targets (`Shell::binding`) in front.
fn with_copies(copies: impl IntoIterator<Item = Statement>, body: Vec<Statement>) -> Vec<Statement> {
    let mut all: Vec<Statement> = copies.into_iter().collect();
    all.extend(body);
    all
}

struct Shell<'a> {
    t: &'a Template,
    attrs: HashMap<String, String>,
    start: usize,
    loc: SourceLocation,
    tag: &'static str,
}

impl Shell<'_> {
    /// An attribute's value as an expression (`#x#` and a bare `x` both read `x`).
    fn expr(&self, raw: &str) -> Result<Expression, Fallback> {
        self.t.expression(&tp::strip_hashes(raw), self.start)
    }

    /// The attribute `key` as an expression, or `default` when absent.
    fn opt(&self, key: &str, default: Expression) -> Result<Expression, Fallback> {
        match self.attrs.get(key) {
            Some(raw) => self.expr(raw),
            None => Ok(default),
        }
    }

    fn not_a_variable<T>(&self, attr: &str, text: &str) -> Result<T, Fallback> {
        fb(format!(
            "Parse error [line {}, col {}]: <{}>: {attr}=\"{}\" is not a variable",
            self.loc.start.line, self.loc.start.column, self.tag, text.trim()
        ))
    }

    /// The name a loop attribute gives a variable (`i`, `local.row`).
    fn name(&self, attr: &str, raw: &str) -> Result<String, Fallback> {
        let text = tp::strip_hashes(raw);
        let simple = |part: &str| {
            let mut c = part.chars();
            c.next().is_some_and(|f| f.is_alphabetic() || f == '_' || f == '$')
                && c.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
        };
        if text.trim().split('.').all(simple) {
            Ok(text.trim().to_string())
        } else {
            self.not_a_variable(attr, &text)
        }
    }

    /// The variable a single-binding loop attribute names: the name the loop
    /// statement binds, and (when the attribute is something a loop cannot bind
    /// directly, `request['k']`) the statement that copies the loop's own
    /// variable into it at the top of every pass.
    fn binding(&self, attr: &str, raw: &str) -> Result<(String, Option<Statement>), Fallback> {
        match self.name(attr, raw) {
            Ok(name) => Ok((name, None)),
            Err(_) => {
                let target = self.target(attr, raw)?;
                let temp = format!("__cfloop_{attr}_{}", self.start);
                let copy = build::assign(target, build::ident(&temp, self.loc), self.loc);
                Ok((temp, Some(copy)))
            }
        }
    }

    /// The variable a loop attribute names, as something to assign to.
    fn target(&self, attr: &str, raw: &str) -> Result<Expression, Fallback> {
        let text = tp::strip_hashes(raw);
        match self.t.expression(&text, self.start) {
            Ok(expr) if Parser::assign_target_of(&expr).is_some() => Ok(expr),
            _ => self.not_a_variable(attr, &text),
        }
    }

    fn get(&self, key: &str) -> Option<&String> {
        self.attrs.get(key)
    }

    /// The expression for a `list=` value: a literal string unless it interpolates
    /// (the attribute is text on Lucee and Adobe CF, so `a|b` is not an expression).
    fn list(&self, raw: &str) -> Result<Expression, Fallback> {
        if raw.contains('#') {
            if tp::single_hash_expr(raw).is_some() {
                self.expr(raw)
            } else {
                // Text around the interpolation (`#ids#,0`): the value is the
                // interpolated string, not one expression.
                self.t.expression(&tp::format_attr_value(raw, true), self.start)
            }
        } else {
            Ok(build::string(raw, self.loc))
        }
    }

    fn delimiters(&self) -> Result<Expression, Fallback> {
        match self.get("delimiters") {
            // Written inside a string literal, so `#d#` interpolates.
            Some(d) => self.t.expression(&format!("\"{d}\""), self.start),
            None => Ok(build::string(",", self.loc)),
        }
    }

    /// Every `<cfloop>` form but the query row loop, around `body`.
    fn loop_form(&self, body: impl FnOnce() -> Result<Vec<Statement>, Fallback>) -> Result<Vec<Statement>, Fallback> {
        let loc = self.loc;
        let uniq = self.start;
        // The counted `from`/`to` form comes first but is not a file loop: with
        // `file=` present, `from`/`to` are LINE BOUNDS (GH #367).
        if let (Some(from), Some(to), Some(index), None) = (self.get("from"), self.get("to"), self.get("index"), self.get("file")) {
            let step = self.opt("step", build::int(1, loc))?;
            let (from, to) = (self.expr(from)?, self.expr(to)?);
            let text = tp::strip_hashes(index);
            let counter = match self.t.expression(&text, self.start) {
                Ok(Expression::Identifier(id)) => build::Counter::Local(id.name),
                Ok(other) if Parser::assign_target_of(&other).is_some() => build::Counter::Path(other),
                _ => return self.not_a_variable("index", &text),
            };
            return Ok(build::index_loop(counter, from, to, step, uniq, body()?, loc));
        }
        if let Some(times) = self.get("times") {
            // Lucee: "Wrong Context, when you use attribute times, no other
            // attributes are allowed" (7.0.4). There is no `index` binding.
            if self.attrs.len() > 1 {
                let mut others: Vec<&str> = self.attrs.keys().map(|k| k.as_str()).filter(|k| *k != "times").collect();
                others.sort_unstable();
                return fb(format!(
                    "Wrong Context, when you use attribute times, no other attributes are allowed (found: {})",
                    others.join(", ")
                ));
            }
            return Ok(build::times_loop(self.expr(times)?, uniq, body()?, loc));
        }
        if let Some(condition) = self.get("condition") {
            let condition = self.expr(condition)?;
            return Ok(vec![Statement::While(While { label: None, condition, body: body()?, location: loc })]);
        }
        if let Some(array) = self.get("array") {
            let array = self.expr(array)?;
            if let (Some(item), Some(index)) = (self.get("item"), self.get("index")) {
                let (item, index) = (self.target("item", item)?, self.target("index", index)?);
                return Ok(build::array_loop(array, item, index, uniq, body()?, loc));
            }
            if let Some(binding) = self.get("item").or_else(|| self.get("index")) {
                let (name, copy) = self.binding("item", binding)?;
                return Ok(vec![build::array_items(array, &name, with_copies(copy, body()?), loc)]);
            }
            return fb("<cfloop> array requires an item or index attribute");
        }
        if let (Some(list), Some(binding)) = (self.get("list"), self.get("index").or_else(|| self.get("item"))) {
            let (list, delimiters) = (self.list(list)?, self.delimiters()?);
            // With both, `item` is the element and `index` its 1-based position;
            // with one, that attribute names the element.
            if let (Some(item), Some(index)) = (self.get("item"), self.get("index")) {
                let (item, index) = (self.target("item", item)?, self.target("index", index)?);
                return Ok(build::list_loop(list, delimiters, item, index, uniq, body()?, loc));
            }
            let (name, copy) = self.binding("index", binding)?;
            return Ok(vec![build::list_items(list, delimiters, &name, with_copies(copy, body()?), loc)]);
        }
        if let Some(query) = self.get("query") {
            // The row loop (no `index`/`item`) is `query_rows`; this binds each row.
            let binding = self.get("index").or_else(|| self.get("item")).expect("a query loop without a binding is the row loop");
            let query = self.expr(query)?;
            let (name, copy) = self.binding("index", binding)?;
            return Ok(vec![build::for_in(&name, query, with_copies(copy, body()?), loc)]);
        }
        // `index` is Lucee's alias of `key`, and `value` of `item`.
        let key = self.get("key").or_else(|| self.get("index"));
        let item = self.get("item").or_else(|| self.get("value"));
        if let (Some(only), None) = (self.get("struct"), self.get("collection")) {
            // With one variable the loop is over the keys, and `structKeyArray`
            // refuses what is not a struct, as Lucee's `struct=` does.
            if let (Some(one), None) | (None, Some(one)) = (key, item) {
                let only = self.expr(only)?;
                let (name, copy) = self.binding("key", one)?;
                let keys = build::call("structKeyArray", vec![only], loc);
                return Ok(vec![build::for_in(&name, keys, with_copies(copy, body()?), loc)]);
            }
            if key.is_none() {
                return fb("<cfloop struct> requires a key (index) and/or an item (value) attribute".to_string());
            }
        }
        if let Some(collection) = self.get("collection").or_else(|| self.get("struct")) {
            let collection = self.expr(collection)?;
            let (item, item_copy) = match item {
                Some(item) => self.binding("item", item)?,
                None => ("item".to_string(), None),
            };
            return Ok(vec![match key {
                Some(key) => {
                    let (key, key_copy) = self.binding("key", key)?;
                    let copies = item_copy.into_iter().chain(key_copy);
                    build::collection_loop(collection, &item, &key, with_copies(copies, body()?), loc)
                }
                None => build::for_in(&item, collection, with_copies(item_copy, body()?), loc),
            }]);
        }
        if let (Some(file), Some(index)) = (self.get("file"), self.get("index").or_else(|| self.get("item"))) {
            let file = self.expr(file)?;
            let (index, copy) = self.binding("index", index)?;
            // Positional options, absent ones `null` (`to="0"` means no lines).
            // `startLine`/`endLine` win over their `from`/`to` aliases.
            let opt = |names: [&str; 2]| match names.iter().find_map(|n| self.get(n)) {
                Some(v) => self.expr(v),
                None => Ok(build::null(loc)),
            };
            let charset = match self.get("charset") {
                None => build::null(loc),
                Some(v) if v.contains('#') => self.expr(v)?,
                Some(v) => build::string(v, loc),
            };
            let options = vec![file, opt(["startline", "from"])?, opt(["endline", "to"])?, opt(["characters", "characters"])?, charset];
            return Ok(vec![build::file_loop(&index, options, with_copies(copy, body()?), loc)]);
        }
        // Lucee: a `<cfloop>` with no loop form (bare, or carrying only `group=` /
        // `groupCaseSensitive=`) runs its body once. Inside a grouped tag the nested
        // block of the SAME kind is the one that walks the group (`group_level`); any
        // other `<cfloop>` there, a `<cfloop>` in a grouped `<cfoutput>` for one, is this.
        if self.attrs.keys().all(|k| k == "group" || k == "groupcasesensitive") {
            return body();
        }
        let mut keys: Vec<&str> = self.attrs.keys().map(|k| k.as_str()).collect();
        keys.sort_unstable();
        let form = keys.join(", ");
        fb(format!(
            "<cfloop> has no recognised loop form for attribute(s): {form}. Expected one of from/to, times, condition, array, list, query, collection, struct or file"
        ))
    }

    /// The row window of `<cfloop query=>`: `startrow`/`endrow`, and `maxrows`
    /// (Lucee honours it here too, 7.0.4). An out-of-range window yields no rows.
    fn loop_window(&self, n: &build::QueryNames) -> Result<Vec<Statement>, Fallback> {
        let loc = self.loc;
        let query = self.expr(self.get("query").expect("a query loop names its query"))?;
        let startrow = self.opt("startrow", build::int(1, loc))?;
        let endrow = self.opt("endrow", build::minus_one(loc))?;
        let maxrows = self.opt("maxrows", build::minus_one(loc))?;
        Ok(build::row_window(n, query, startrow, Some(endrow), maxrows, loc))
    }

    /// `<cfloop query=>` with no binding: the query stays the query and its cursor
    /// moves, so `q.col` and `currentRow` read the current row.
    fn query_rows(&self, body: impl FnOnce() -> Result<Vec<Statement>, Fallback>) -> Result<Vec<Statement>, Fallback> {
        let n = build::QueryNames::new("cfloopq", self.start);
        let window = self.loop_window(&n)?;
        Ok(build::query_loop(&n, window, body()?, self.loc))
    }

    /// `<cfoutput query=>`, ungrouped.
    fn output_rows(&self, body: impl FnOnce() -> Result<Vec<Statement>, Fallback>) -> Result<Vec<Statement>, Fallback> {
        let loc = self.loc;
        let n = build::QueryNames::new("cfoq", self.start);
        let query = self.expr(self.get("query").expect("an output loop names its query"))?;
        let startrow = self.opt("startrow", build::int(1, loc))?;
        let maxrows = self.opt("maxrows", build::minus_one(loc))?;
        let window = build::row_window(&n, query, startrow, None, maxrows, loc);
        Ok(build::query_loop(&n, window, body()?, loc))
    }
}

impl Template {
    /// The body of the element whose open tag ends at `open_end` and whose closer
    /// begins at `close`, walked with `out` as the output context.
    fn shell_body(&self, open_end: usize, close: usize, name: &str, out: bool) -> Result<Vec<Statement>, Fallback> {
        let mut j = open_end;
        let (body, stop) = self.nodes(&mut j, &[&format!("/{name}")], out)?;
        if !matches!(stop, Stop::Close { .. }) || j != close {
            return fb(format!("<{name}> body did not end at its close tag"));
        }
        Ok(body)
    }

    fn shell<'a>(&'a self, start: usize, name_end: usize, tag: &'static str) -> (Shell<'a>, usize, usize, usize) {
        let (chars, len) = (&self.chars, self.len());
        let open_end = tp::find_tag_end(chars, name_end, len);
        let close = tp::find_closing_tag(chars, open_end, len, tag).expect("the caller checked the closer");
        let close_end = tp::find_tag_end(chars, close, len);
        let (attrs, _, _) = tp::parse_tag_attributes(chars, name_end, len);
        let shell = Shell { t: self, attrs, start, loc: tp::location_of(start, open_end), tag };
        (shell, open_end, close, close_end)
    }

    /// `<cfloop …>…</cfloop>`, every form.
    pub(super) fn cfloop_block(&self, i: &mut usize, start: usize, name_end: usize, out: bool) -> Result<Vec<Statement>, Fallback> {
        let (shell, open_end, close, close_end) = self.shell(start, name_end, "cfloop");
        let row_loop = shell.get("query").is_some() && shell.get("index").is_none() && shell.get("item").is_none();
        let body = || self.shell_body(open_end, close, "cfloop", out);
        let stmts = if row_loop && shell.get("group").is_some() {
            self.grouped_loop(&shell, open_end, close, out)?
        } else if row_loop {
            shell.query_rows(body)?
        } else {
            shell.loop_form(body)?
        };
        *i = close_end;
        Ok(stmts)
    }

    /// `<cfoutput …>…</cfoutput>` with an attribute beyond `encodeFor`. Without a
    /// `query` it is plain output, whatever else it says.
    pub(super) fn cfoutput_block(&self, i: &mut usize, start: usize, name_end: usize) -> Result<Vec<Statement>, Fallback> {
        let (shell, open_end, close, close_end) = self.shell(start, name_end, "cfoutput");
        // `encodeFor` encodes every `#expr#` of the body, nested tags included.
        let encode_for = shell
            .get("encodefor")
            .map(|v| tp::strip_hashes(v).trim_matches(|c| c == '"' || c == '\'').to_lowercase())
            .filter(|v| !v.is_empty());
        if let Some(kind) = &encode_for {
            tp::push_encode_for(kind.clone());
        }
        let built = (|| {
            let body = || self.shell_body(open_end, close, "cfoutput", true);
            if shell.get("query").is_none() {
                body()
            } else if shell.get("group").is_some() {
                self.grouped_output(&shell, open_end, close)
            } else {
                shell.output_rows(body)
            }
        })();
        if encode_for.is_some() {
            tp::pop_encode_for();
        }
        *i = close_end;
        built
    }

    /// The nested detail block of a grouped body `from..to`, if it has one: the
    /// first `<inner_tag>` (for `<cfloop>`, one that carries nothing but `group=`
    /// and `groupCaseSensitive=`, so an unrelated loop in the body stays in it).
    fn detail_block(&self, from: usize, to: usize, inner_tag: &str) -> Option<usize> {
        let chars = &self.chars;
        let mut at = from;
        loop {
            let open = tp::find_nested_tag(chars, at, to, inner_tag)?;
            let name_end = open + 1 + inner_tag.len();
            let (attrs, _, _) = tp::parse_tag_attributes(chars, name_end, to);
            if inner_tag != "cfloop" || attrs.keys().all(|k| k == "group" || k == "groupcasesensitive") {
                return Some(open);
            }
            at = open + 1;
        }
    }

    /// Run `f` with `level` the innermost grouped tag, as a `<cfscript>` in the
    /// body must see it: `Some((query, suffix))` for the body of a grouped level,
    /// `None` for a block with no group to walk.
    fn in_group<T>(&self, level: Option<(String, String)>, f: impl FnOnce() -> T) -> T {
        self.group_ctx.borrow_mut().push(level);
        let result = f();
        self.group_ctx.borrow_mut().pop();
        result
    }

    /// One level of a control break over the body `from..to` of a grouped tag:
    /// what comes before the detail block runs once per group, the detail block
    /// walks the group's rows (or breaks again on its own `group=`), what comes
    /// after runs once. `uid` and `depth` keep the temporaries unique.
    #[allow(clippy::too_many_arguments)]
    fn group_level(
        &self,
        shell: &Shell<'_>,
        rows: &str,
        q: &str,
        group: &str,
        case_sensitive: bool,
        range: (usize, usize),
        inner_tag: &str,
        out: bool,
        depth: usize,
        at: SourceLocation,
    ) -> Result<Vec<Statement>, Fallback> {
        let (chars, (from, to)) = (&self.chars, range);
        let column = self.expression(&format!("\"{}\"", tp::strip_hashes(group)), shell.start)?;
        let compare = if case_sensitive { "compare" } else { "compareNoCase" };
        let sfx = format!("{}_{depth}", shell.start);
        let brk = build::ControlBreak { rows, q, column, compare, sfx: &sfx };
        // The loop of this level is the statement of the tag that opens it: the
        // outer tag at depth 0, the nested detail tag below.
        let loc = at;
        let Some(open) = self.detail_block(from, to, inner_tag) else {
            let body = self.in_group(Some((q.to_string(), sfx.clone())), || self.range_nodes(from, to, out))?;
            return Ok(brk.build(body, vec![], vec![], loc));
        };
        let name_end = open + 1 + inner_tag.len();
        let (attrs, _, tag_end) = tp::parse_tag_attributes(chars, name_end, to);
        let (inner, close_end) = match tp::find_closing_tag(chars, tag_end, to, inner_tag) {
            Some(close) => ((tag_end, close), tp::find_tag_end(chars, close, to)),
            None => ((tag_end, to), to),
        };
        let sub = brk.sub();
        // The detail block is built here, not through `cfoutput_block`, so its own `encodeFor` is
        // pushed here: it wins over the outer's, and an absent one inherits it (GH review #86).
        let detail_encode_for = (inner_tag == "cfoutput")
            .then(|| attrs.get("encodefor").map(|v| tp::strip_hashes(v).trim_matches(|c| c == '"' || c == '\'').to_lowercase()))
            .flatten()
            .filter(|v| !v.is_empty());
        if let Some(kind) = &detail_encode_for {
            tp::push_encode_for(kind.clone());
        }
        let inner_loc = tp::location_of(open, tag_end);
        let detail = if let Some(next) = attrs.get("group") {
            self.group_level(shell, &sub, q, next, tp::group_case_sensitive(&attrs), inner, inner_tag, out, depth + 1, inner_loc)
        } else {
            // Inside the detail block there is no further group to walk.
            self.in_group(None, || self.range_nodes(inner.0, inner.1, out)).map(|body| brk.rows_of_group(body, inner_loc))
        };
        if detail_encode_for.is_some() {
            tp::pop_encode_for();
        }
        let detail = detail?;
        // The block may stand inside other tags of the body (`<cfif>`, a `<cfloop>`
        // of the other kind that runs once), so the body is walked once, whole, and
        // the detail is put where the block stands rather than the body cut around it.
        self.detail_slots.borrow_mut().insert(open, (detail, close_end));
        let body = self.in_group(Some((q.to_string(), sfx.clone())), || self.range_nodes(from, to, out));
        if self.detail_slots.borrow_mut().remove(&open).is_some() {
            return fb(format!("the nested <{inner_tag}> of a grouped tag is not a block of its body"));
        }
        Ok(brk.build(body?, vec![], vec![], loc))
    }

    /// The row numbers a grouped tag walks: its window (`startrow`, and `endrow` /
    /// `maxrows` where the tag has them), the window finished out to the end of the
    /// group its last row lands in when `endrow` or `maxrows` ended it, then the row
    /// numbers of what is left. `window` is `build::row_window`'s statements.
    fn grouped_rows(&self, shell: &Shell<'_>, n: &build::QueryNames, rows: &str, group: &str, mut window: Vec<Statement>) -> Result<Vec<Statement>, Fallback> {
        let loc = shell.loc;
        if shell.get("endrow").is_some() || shell.get("maxrows").is_some() {
            let column = self.expression(&format!("\"{}\"", tp::strip_hashes(group)), shell.start)?;
            let compare = if tp::group_case_sensitive(&shell.attrs) { "compare" } else { "compareNoCase" };
            window.extend(build::finish_group(n, &n.q, column, compare, loc));
        }
        window.extend(build::collect_rows(rows, &n.i, ident_of(&n.sr, loc), ident_of(&n.er, loc), vec![], loc));
        Ok(window)
    }

    /// A grouped `<cfloop query= group=>`: the window, the row numbers in it, then
    /// the control break. Grouping applies after the window (Lucee 7.0.4:
    /// `group="dept" startrow="3"` groups only rows 3 and after).
    fn grouped_loop(&self, shell: &Shell<'_>, open_end: usize, close: usize, out: bool) -> Result<Vec<Statement>, Fallback> {
        let loc = shell.loc;
        let n = build::QueryNames::new("cfloopq", shell.start);
        let window = shell.loop_window(&n)?;
        let rows = format!("__cfloopq_rows_{}", shell.start);
        let group = shell.get("group").expect("a grouped loop has its group").clone();
        let prelude = self.grouped_rows(shell, &n, &rows, &group, window)?;
        let level = self.group_level(shell, &rows, &n.q, &group, tp::group_case_sensitive(&shell.attrs), (open_end, close), "cfloop", out, 0, loc)?;
        Ok(build::grouped_query(prelude, &n.cur, &n.q, &n.depth, level, loc))
    }

    /// A grouped `<cfoutput query= group=>`, windowed by `startrow` and `maxrows`.
    fn grouped_output(&self, shell: &Shell<'_>, open_end: usize, close: usize) -> Result<Vec<Statement>, Fallback> {
        let loc = shell.loc;
        let n = build::QueryNames::new("cfoq", shell.start);
        let query = shell.expr(shell.get("query").expect("a grouped output names its query"))?;
        let startrow = shell.opt("startrow", build::int(1, loc))?;
        let maxrows = shell.opt("maxrows", build::minus_one(loc))?;
        let window = build::row_window(&n, query, startrow, None, maxrows, loc);
        let rows = format!("__cfoq_rows_{}", shell.start);
        let group = shell.get("group").expect("a grouped output has its group").clone();
        let prelude = self.grouped_rows(shell, &n, &rows, &group, window)?;
        let level = self.group_level(shell, &rows, &n.q, &group, tp::group_case_sensitive(&shell.attrs), (open_end, close), "cfoutput", true, 0, loc)?;
        Ok(build::grouped_query(prelude, &n.cur, &n.q, &n.depth, level, loc))
    }
}

fn ident_of(name: &str, loc: SourceLocation) -> Expression {
    build::ident(name, loc)
}
