//! The parsed program as CFML data: what `astFromString` / `astFromPath` return.
//!
//! The shape follows Lucee 7.1's (ESTree-flavoured, one struct per node with a
//! string `type` and `start` / `end` positions of `{ line, column, offset }`),
//! with these deliberate differences:
//!
//! * `column` is 0-based and `line` 1-based, as in Lucee; `offset` and `column` count CODE
//!   POINTS (Unicode scalar values) from the start of the source / the line. Since
//!   strings count UTF-16 units (`len()`, `mid()`: known-issues section 124) this is NOT
//!   `mid()`'s unit: the two differ only past the Basic Multilingual Plane (an emoji is one
//!   code point, two units), and Lucee reports UTF-16 units, so offsets after such a
//!   character differ from Lucee's. The coverage provider says so in
//!   `capabilities().offsetUnit` (`"codepoint"`); to slice a source by an offset, convert
//!   it to a unit index first (skip a surrogate pair per code point). A leading BOM is
//!   not part of the source and is not counted.
//! * `end` is exclusive and every node is its construct's real extent: an expression
//!   statement ends before its trailing `;` (as Lucee's expression does), a keyword
//!   statement (`return`, `throw`, ...) includes it, a block ends at its `}`, and `#...#` delimiters and
//!   grouping parentheses are not part of the expression inside them. See
//!   `crate::ast` for the rules.
//! * Identifier names are upper-cased, as Lucee reports them
//!   (`dotNotationUpperCase: true`); [`AstValue::keep_case`] turns that off.
//! * A tag template yields Lucee's `CFMLTag` nodes (see `tag_tree`), built by a
//!   parse-only pass over the tag stream; `cfscript` bodies and `#expr#` /
//!   `cfset` expressions are ordinary expression and statement nodes.
//! * Operators and literals use Lucee's spellings: `&&` / `||` / `xor` / `eqv` / `imp` / `?:` are
//!   `BinaryExpression` (`AND` `OR` ... `ELVIS`); `NumberLiteral` / `StringLiteral` carry Lucee's
//!   normalised `raw` (not the source slice: `.5` is `0.5`, `'s'` is `"s"`) and `StringLiteral` a
//!   `quoteChar`. See known-issues section 134 for what still differs.
//! * A `-` written directly against a numeric literal (`-3600`) is one negative `NumberLiteral`
//!   (`raw` `"-3600"`), as Lucee reports it; see `AstValue::negative_literal`.
//! * A node's `start` is where its source text begins (an `IfStatement` starts at
//!   `if`; Lucee's starts at the condition).
//!
//! * A script-form tag (`param`, `lock`, `savecontent`, `setting`, `thread`, `abort`, `exit`,
//!   `location`, `header`, ...) is a `CFMLTag` with positioned `Attribute` children, as Lucee
//!   reports it (see `crate::script_tag`). A node the engine invented around a construct that is
//!   still lowered (`transaction`, `mail`, `query`, `http`, `loop` ...) has `generated: true`
//!   when it is an `if` / `try`: it is not code the author wrote, and spans the construct it
//!   stands for.
//!
//! Only `type`, `start`, `end` and the `Program` fields are meant to be stable
//! across engines; the other field names are RustCFML's.

mod tag_tree;

use crate::ast::*;
use cfml_common::dynamic::{CfmlValue, ValueMap};
use cfml_common::position::{Position, SourceLocation};

/// Converts a parsed [`Program`] to CFML data.
pub struct AstValue {
    /// Upper-case identifier names, as Lucee reports them (`dotNotationUpperCase`).
    upper: bool,
    /// The source, by code point: a name the tree does not locate (the member of
    /// `a.b`) is found, and checked, in it.
    chars: Vec<char>,
    /// The script-form tags the parse recorded (see `crate::script_tag`), by the extent of
    /// the statement each was lowered to.
    tags: std::cell::RefCell<std::collections::HashMap<(u32, u32), crate::script_tag::ScriptTag>>,
    /// The tag islands the parse recorded, by where they start (outermost and nested alike).
    islands: std::cell::RefCell<Vec<crate::script_tag::TagIsland>>,
    /// The `inner` extents of the tag islands being read, innermost last: a script inside one
    /// sees only the islands written within it.
    island_scope: std::cell::RefCell<Vec<(u32, u32)>>,
}

type Fields = Vec<(&'static str, CfmlValue)>;

impl AstValue {
    /// `source` is the text the offsets index into. Offsets are code points, as
    /// the lexer counts them, so nothing needs converting.
    pub fn new(source: &str) -> Self {
        AstValue { upper: true, chars: source.chars().collect(), tags: Default::default(), islands: Default::default(), island_scope: Default::default() }
    }

    /// The script-form tags and tag islands the parse of this source recorded: a statement
    /// lowered from a tag is reported as the `CFMLTag` it was written as, the statements
    /// of an island as one `TagIsland`.
    pub fn add_script_tags(&self, rec: crate::script_tag::Recorded) {
        self.tags.borrow_mut().extend(rec.tags.into_iter().map(|t| (t.statement, t)));
        let mut islands = self.islands.borrow_mut();
        for i in rec.islands {
            if !islands.contains(&i) {
                islands.push(i);
            }
        }
        islands.sort_by_key(|i| i.inner.0);
    }

    /// Report identifiers as written instead of upper-cased.
    pub fn keep_case(mut self) -> Self {
        self.upper = false;
        self
    }

    /// An identifier's name as reported: Lucee upper-cases the names it reads
    /// as identifiers (variables, function and member names in dot notation).
    fn id(&self, name: &str) -> CfmlValue {
        if self.upper { s(&name.to_uppercase()) } else { s(name) }
    }

    /// Tag mode: the template as `CFMLTag` nodes (a parse-only pass, see `tag_tree`).
    pub fn tag_program(&self, source: &str) -> Result<CfmlValue, String> {
        tag_tree::TagTree::new(self, source).program()
    }

    pub fn program(&self, p: &Program, source_type: &str) -> CfmlValue {
        let mut m = ValueMap::default();
        self.put_range(&mut m, &p.location);
        m.insert("type".to_string(), s("Program"));
        let stmts: Vec<&Statement> = p.statements.iter().filter_map(|n| if let CfmlNode::Statement(st) = n { Some(st) } else { None }).collect();
        let body = if stmts.len() == p.statements.len() {
            self.stmt_list(&stmts, (!p.location.is_synthetic()).then_some((p.location.start.offset, p.location.end.offset)))
        } else {
            p.statements.iter().map(|n| match n {
                CfmlNode::Statement(st) => self.stmt(st),
                CfmlNode::Expression(e) => self.expr(e),
            }).collect()
        };
        m.insert("body".to_string(), arr(body));
        m.insert("sourceType".to_string(), s(source_type));
        m.insert("dotNotationUpperCase".to_string(), CfmlValue::Bool(self.upper));
        CfmlValue::strukt(m)
    }

    fn pos(&self, line: u32, column: u32, offset: u32) -> CfmlValue {
        let mut m = ValueMap::default();
        m.insert("line".to_string(), CfmlValue::Int(line as i64));
        m.insert("column".to_string(), CfmlValue::Int(column.saturating_sub(1) as i64));
        m.insert("offset".to_string(), CfmlValue::Int(offset as i64));
        CfmlValue::strukt(m)
    }

    fn put_range(&self, m: &mut ValueMap, loc: &SourceLocation) {
        if loc.is_synthetic() {
            return;
        }
        m.insert("start".to_string(), self.pos(loc.start.line, loc.start.column, loc.start.offset));
        m.insert("end".to_string(), self.pos(loc.end.line, loc.end.column, loc.end.offset));
    }

    /// The word that ends `outer` (the member of `a.b`): `word`'s length back from
    /// `outer`'s end, which holds when the member is the construct's last token.
    /// `SYNTHETIC` when `outer` has no extent or the source there is not `word`
    /// (a name that was not written in this place).
    fn last_word(&self, outer: &SourceLocation, word: &str) -> SourceLocation {
        if outer.is_synthetic() {
            return SourceLocation::SYNTHETIC;
        }
        let n = word.chars().count() as u32;
        let mut start = outer.end;
        start.column = start.column.saturating_sub(n);
        start.offset = start.offset.saturating_sub(n);
        let found: String = self.chars.get(start.offset as usize..outer.end.offset as usize).map(|c| c.iter().collect()).unwrap_or_default();
        if found.eq_ignore_ascii_case(word) {
            SourceLocation::new(start, outer.end)
        } else {
            SourceLocation::SYNTHETIC
        }
    }

    /// A number literal's `raw`, as Lucee spells it: the source text with `e` lower-cased
    /// and a missing leading zero supplied (`.5` is `0.5`, `1E3` is `1e3`); `007`, `1.50`
    /// and `1e+3` keep their digits. Falls back to `fallback` when the source is not at hand.
    fn number_raw(&self, loc: &SourceLocation, fallback: String) -> String {
        if loc.is_synthetic() {
            return fallback;
        }
        let text: String = self.chars.get(loc.start.offset as usize..loc.end.offset as usize).map(|c| c.iter().collect()).unwrap_or_default();
        if text.is_empty() || !text.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-')) {
            return fallback;
        }
        let text = text.to_ascii_lowercase();
        if text.starts_with('.') { format!("0{text}") } else { text }
    }

    /// A `-` written directly against a numeric literal (`-3600`, `a - -3`, `a[-1]`) as ONE
    /// `NumberLiteral` over `-3600` with a negative `value` and `raw` `"-3600"`, as Lucee reports
    /// it. Nothing is lost: the sign is the first character of the extent and of `raw`, and the
    /// literal's own extent is its tail. NOT folded: `-x`, `- 3600` (a blank between), `-(3600)`,
    /// `--3` (the outer `-` has a unary operand), and a unary node with no source extent.
    fn negative_literal(&self, u: &UnaryOp) -> Option<CfmlValue> {
        let Expression::Literal(l) = &*u.operand else { return None };
        if !matches!(u.operator, UnaryOpType::Minus) || u.location.is_synthetic() || l.location.is_synthetic() {
            return None;
        }
        let at = u.location.start.offset;
        if l.location.start.offset != at + 1 || self.chars.get(at as usize) != Some(&'-') {
            return None;
        }
        let raw = self.number_raw(&u.location, String::new());
        if !raw.starts_with('-') || raw.len() < 2 {
            return None;
        }
        // `-.5` is `-0.5`, as `.5` is `0.5`.
        let raw = if raw.starts_with("-.") { format!("-0{}", &raw[1..]) } else { raw };
        let value = match &l.value {
            LiteralValue::Int(i) => CfmlValue::Int(i.checked_neg()?),
            LiteralValue::Double(d) => CfmlValue::Double(-d),
            _ => return None,
        };
        Some(self.node("NumberLiteral", &u.location, vec![("raw", s(&raw)), ("value", value)]))
    }

    /// The quote a string literal was written with (`"` when the source is not at hand).
    fn quote_char(&self, loc: &SourceLocation) -> String {
        let q = if loc.is_synthetic() { None } else { self.chars.get(loc.start.offset as usize) };
        if q == Some(&'\'') { "'" } else { "\"" }.to_string()
    }

    fn node(&self, ty: &str, loc: &SourceLocation, fields: Fields) -> CfmlValue {
        let mut m = ValueMap::default();
        self.put_range(&mut m, loc);
        m.insert("type".to_string(), s(ty));
        for (k, v) in fields {
            m.insert(k.to_string(), v);
        }
        CfmlValue::strukt(m)
    }

    fn block(&self, body: &[Statement]) -> CfmlValue {
        let mut m = ValueMap::default();
        m.insert("type".to_string(), s("BlockStatement"));
        let refs: Vec<&Statement> = body.iter().collect();
        m.insert("body".to_string(), arr(self.stmt_list(&refs, None)));
        CfmlValue::strukt(m)
    }

    /// The statements of one block as values. The statements a tag island spliced in are
    /// reported as the `TagIsland` the source wrote (built from the island's tag source), as
    /// Lucee does. An island with no statements of its own (` `````` `) is put between the
    /// two statements it stood between, or, at `span`'s edges, first or last.
    pub(crate) fn stmt_list(&self, body: &[&Statement], span: Option<(u32, u32)>) -> Vec<CfmlValue> {
        self.stmt_list_anchored(body, span, &[])
    }

    /// The islands the list being read can see: those written inside the island being read, or all of them.
    fn visible_islands(&self) -> Vec<crate::script_tag::TagIsland> {
        let scope = self.island_scope.borrow().last().copied();
        self.islands
            .borrow()
            .iter()
            .filter(|i| scope.is_none_or(|sc| sc.0 <= i.inner.0 && i.inner.1 <= sc.1 && i.inner != sc))
            .copied()
            .collect()
    }

    /// [`stmt_list`](Self::stmt_list), where the islands in `anchors` are placed too although no
    /// statement of the list is theirs (an island that only declared functions, which are
    /// reported apart from the body).
    fn stmt_list_anchored(&self, body: &[&Statement], span: Option<(u32, u32)>, anchors: &[crate::script_tag::TagIsland]) -> Vec<CfmlValue> {
        let islands = self.visible_islands();
        if islands.is_empty() {
            return body.iter().map(|x| self.stmt(x)).collect();
        }
        // The outermost island holding `offset` (an island's statements are all this list sees of it).
        let holding = |at: u32| islands.iter().find(|i| i.inner.0 <= at && at < i.inner.1).copied();
        let located = |st: &Statement| {
            let l = st.location();
            (!l.is_synthetic()).then_some((l.start.offset, l.end.offset))
        };
        let mut out = Vec::new();
        let mut placed: Vec<crate::script_tag::TagIsland> = Vec::new();
        // Islands without statements that stand in the gap `lo..hi` (not inside either neighbour).
        let gap = |out: &mut Vec<CfmlValue>, placed: &mut Vec<crate::script_tag::TagIsland>, lo: u32, hi: u32| {
            let here: Vec<_> = islands.iter().filter(|i| (i.inner.0 == i.inner.1 || anchors.contains(i)) && i.inner.0 >= lo && i.end <= hi && !placed.contains(i)).copied().collect();
            for i in here {
                placed.push(i);
                out.extend(self.tag_island(&i));
            }
        };
        // Anchored islands may stand at either edge of a list that has no extent of its own.
        let span = span.or(if anchors.is_empty() { None } else { Some((0, u32::MAX)) });
        let mut prev_end: Option<u32> = span.map(|sp| sp.0);
        let mut k = 0;
        while k < body.len() {
            let loc = located(body[k]);
            if let Some((start, end)) = loc {
                gap(&mut out, &mut placed, prev_end.unwrap_or(start), start);
                prev_end = Some(end);
                if let Some(isl) = holding(start) {
                    // Every following statement the same island holds is one of its.
                    let mut j = k + 1;
                    while j < body.len() && located(body[j]).is_some_and(|(s, _)| isl.inner.0 <= s && s < isl.inner.1) {
                        j += 1;
                    }
                    if !placed.contains(&isl) {
                        placed.push(isl);
                        match self.tag_island(&isl) {
                            Some(node) => out.push(node),
                            // Not readable as tag source: the statements it lowered to.
                            None => out.extend(body[k..j].iter().map(|x| self.stmt(x))),
                        }
                    }
                    prev_end = Some(isl.end);
                    k = j;
                    continue;
                }
            }
            out.push(self.stmt(body[k]));
            k += 1;
        }
        if let (Some(from), Some(sp)) = (prev_end, span) {
            gap(&mut out, &mut placed, from, sp.1);
        }
        out
    }

    /// A tag island as Lucee reports it: the tags and text written in it, read from the tag
    /// source itself; `None` where that cannot be read.
    fn tag_island(&self, island: &crate::script_tag::TagIsland) -> Option<CfmlValue> {
        tag_tree::TagTree::island(self, island)
    }

    fn opt_expr(&self, e: &Option<Expression>) -> CfmlValue {
        e.as_ref().map(|e| self.expr(e)).unwrap_or(CfmlValue::Null)
    }

    fn exprs(&self, v: &[Expression]) -> CfmlValue {
        arr(v.iter().map(|e| self.expr(e)))
    }

    fn param(&self, p: &Param) -> CfmlValue {
        let mut f: Fields = vec![
            ("name", s(&p.name)),
            ("paramType", p.param_type.as_deref().map(s).unwrap_or(s("any"))),
            ("required", CfmlValue::Bool(p.required)),
        ];
        if let Some(d) = &p.default {
            f.push(("defaultValue", self.expr(d)));
        }
        self.node("Parameter", &p.location, f)
    }

    /// The attributes a declaration header was written with, as positioned `Attribute` nodes
    /// (`accessors=true`: from `accessors` through `true`; the `value` literal has its own
    /// tight extent). A bare attribute (`singleton`) has no value text: its `value` is an
    /// unpositioned `BooleanLiteral` `true` (what it means) and `bare` is `true`.
    fn source_attributes(&self, attrs: &[SourceAttribute]) -> CfmlValue {
        arr(attrs.iter().map(|a| {
            let (value, separator, bare) = match &a.value {
                Some(v) => (self.expr(v), "=", false),
                None => (self.node("BooleanLiteral", &SourceLocation::SYNTHETIC, vec![("value", CfmlValue::Bool(true))]), "", true),
            };
            let mut f: Fields = vec![("name", s(&a.name)), ("separator", s(separator)), ("value", value)];
            if bare {
                f.push(("bare", CfmlValue::Bool(true)));
            }
            self.node("Attribute", &a.location, f)
        }))
    }

    fn function(&self, f: &Function) -> CfmlValue {
        self.node("FunctionDeclaration", &f.location, vec![
            ("attributes", self.source_attributes(&f.source_attributes)),
            ("name", s(&f.name)),
            ("access", s(&format!("{:?}", f.access).to_uppercase())),
            ("returnType", f.return_type.as_deref().map(s).unwrap_or(s("any"))),
            ("static", CfmlValue::Bool(f.is_static)),
            ("abstract", CfmlValue::Bool(f.is_abstract)),
            ("params", arr(f.params.iter().map(|p| self.param(p)))),
            ("body", self.block(&f.body)),
        ])
    }

    /// A statement lowered from a script-form tag, as the `CFMLTag` the source wrote (Lucee's
    /// shape): the tag's name, its attributes from the source (each positioned, with its value),
    /// and its body as the `body` block. `None` when `st` is not such a statement, or the
    /// lowering is not the shape the recorded tag says (then the lowered statement is reported).
    fn script_tag(&self, st: &Statement) -> Option<CfmlValue> {
        use crate::script_tag::Lowering;
        // Cloned out: converting the body can read a tag island, which records more tags.
        let tag = {
            let tags = self.tags.borrow();
            if tags.is_empty() {
                return None;
            }
            let loc = st.location();
            if loc.is_synthetic() {
                return None;
            }
            tags.get(&(loc.start.offset, loc.end.offset))?.clone()
        };
        let tag = &tag;
        // The body statements, found where the lowering puts them.
        let body: Option<&[Statement]> = match (tag.lowering, st) {
            (Lowering::Bodyless, _) => None,
            (Lowering::ThreadRun, Statement::Expression(e)) => match &e.expr {
                Expression::FunctionCall(c) => match c.arguments.get(1) {
                    Some(Expression::Closure(cl)) => Some(&cl.body[..]),
                    _ => return None,
                },
                _ => return None,
            },
            (Lowering::Lock, Statement::Output(o)) => match o.body.first() {
                Some(Statement::If(i)) => match i.then_branch.first() {
                    Some(Statement::Try(t)) => Some(&t.body[..]),
                    _ => return None,
                },
                _ => return None,
            },
            (Lowering::Savecontent, Statement::Output(o)) if o.body.len() >= 2 => Some(&o.body[1..o.body.len() - 1]),
            (Lowering::Extension { has_body: true }, Statement::Output(o)) if o.body.len() >= 2 => Some(&o.body[1..o.body.len() - 1]),
            (Lowering::Extension { has_body: false }, Statement::Output(_)) => None,
            _ => return None,
        };
        let mut f: Fields = vec![("isBuiltIn", CfmlValue::Bool(true)), ("name", s(&tag.name))];
        f.push(("nameSpace", s("cf")));
        f.push(("nameSpaceSeparator", s("")));
        f.push(("fullname", s(&format!("cf{}", tag.name))));
        if let Some(module) = crate::ext_tags::provider(&tag.name) {
            f.push(("extension", s(&module)));
        }
        f.push(("attributes", self.source_attributes(&tag.attributes)));
        if let Some(b) = body {
            f.push(("body", self.block(b)));
        }
        Some(self.node("CFMLTag", &tag.extent, f))
    }

    pub fn stmt(&self, st: &Statement) -> CfmlValue {
        if let Some(tag) = self.script_tag(st) {
            return tag;
        }
        match st {
            // A script expression statement (`x = 1;`, `foo();`, `x++;`) is its expression, bare in the
            // body, as Lucee lists it (Lucee wraps only output text and `#..#` in an
            // `ExpressionStatement`: `tag_tree` builds those). Nothing is lost: the statement and the
            // expression have the same extent, except when the statement is parenthesised
            // (`(foo());`); then the statement's wider extent is kept as `statementStart` /
            // `statementEnd`. (A script-form tag, `abort;`, `location url="x";`, never gets here: it is a `CFMLTag`.)
            Statement::Expression(e) => {
                let inner = self.expr(&e.expr);
                let (stmt, expr) = (&e.location, e.expr.location());
                let same = |a: &Position, b: &Position| a.offset == b.offset;
                match inner.as_struct() {
                    Some(mut m) if !stmt.is_synthetic() && !expr.is_synthetic() && !(same(&stmt.start, &expr.start) && same(&stmt.end, &expr.end)) => {
                        m.insert("statementStart".to_string(), self.pos(stmt.start.line, stmt.start.column, stmt.start.offset));
                        m.insert("statementEnd".to_string(), self.pos(stmt.end.line, stmt.end.column, stmt.end.offset));
                        CfmlValue::strukt(m)
                    }
                    _ => inner,
                }
            }
            Statement::Assignment(a) => {
                let tl = &a.target_location;
                let left = match &a.target {
                    AssignTarget::Variable(n) => self.node("Identifier", tl, vec![("name", self.id(n))]),
                    AssignTarget::ArrayAccess(o, i) => self.node("MemberExpression", tl, vec![
                        ("computed", CfmlValue::Bool(true)),
                        ("object", self.expr(o)),
                        ("property", self.expr(i)),
                    ]),
                    AssignTarget::StructAccess(o, k) => self.node("MemberExpression", tl, vec![
                        ("computed", CfmlValue::Bool(false)),
                        ("object", self.expr(o)),
                        ("property", self.node("Identifier", &self.last_word(tl, k), vec![("name", self.id(k))])),
                    ]),
                };
                let op = match a.operator {
                    AssignOp::Equal => "ASSIGN",
                    AssignOp::PlusEqual => "PLUS_ASSIGN",
                    AssignOp::MinusEqual => "MINUS_ASSIGN",
                    AssignOp::StarEqual => "MUL_ASSIGN",
                    AssignOp::SlashEqual => "DIV_ASSIGN",
                    AssignOp::PercentEqual => "MOD_ASSIGN",
                    AssignOp::ConcatEqual => "CONCAT_ASSIGN",
                };
                self.node("AssignmentExpression", &a.location, vec![("operator", s(op)), ("left", left), ("right", self.expr(&a.value))])
            }
            Statement::Return(r) => self.node("ReturnStatement", &r.location, vec![("argument", self.opt_expr(&r.value))]),
            Statement::If(i) => {
                // `else if` arms nest as the `alternate` of the arm before them.
                let mut alt = i.else_branch.as_ref().map(|b| self.block(b)).unwrap_or(CfmlValue::Null);
                for arm in i.else_if.iter().rev() {
                    // An arm is the `alternate` of the one before it, so it spans from its own
                    // `else if` to the end of the chain (a trailing `else` included).
                    let chain = SourceLocation::new(arm.location.start, i.location.end);
                    let mut f: Fields = vec![
                        ("test", self.expr(&arm.condition)),
                        ("consequent", self.block(&arm.body)),
                        ("alternate", alt),
                    ];
                    if i.generated {
                        f.push(("generated", CfmlValue::Bool(true)));
                    }
                    alt = self.node("IfStatement", &chain, f);
                }
                let mut f: Fields = vec![
                    ("test", self.expr(&i.condition)),
                    ("consequent", self.block(&i.then_branch)),
                    ("alternate", alt),
                ];
                if i.generated {
                    f.push(("generated", CfmlValue::Bool(true)));
                }
                self.node("IfStatement", &i.location, f)
            }
            Statement::Switch(sw) => {
                let mut cases: Vec<CfmlValue> = sw.cases.iter().map(|c| {
                    self.node("SwitchCase", &c.location, vec![
                        ("test", self.exprs(&c.values)),
                        ("consequent", self.block(&c.body)),
                    ])
                }).collect();
                if let Some(d) = &sw.default_case {
                    let loc = sw.default_location.unwrap_or(SourceLocation::SYNTHETIC);
                    cases.push(self.node("SwitchCase", &loc, vec![("test", CfmlValue::Null), ("consequent", self.block(d))]));
                }
                self.node("SwitchStatement", &sw.location, vec![("discriminant", self.expr(&sw.expression)), ("cases", arr(cases))])
            }
            Statement::For(f) => self.node("ForStatement", &f.location, vec![
                ("init", f.init.as_ref().map(|i| self.stmt(i)).unwrap_or(CfmlValue::Null)),
                ("test", self.opt_expr(&f.condition)),
                ("update", f.increment.as_ref().map(|e| self.expr(e)).unwrap_or(CfmlValue::Null)),
                ("body", self.block(&f.body)),
            ]),
            Statement::ForIn(f) => self.node("ForInStatement", &f.location, vec![
                ("left", s(&f.variable)),
                ("declared", CfmlValue::Bool(f.var_declared)),
                ("right", self.expr(&f.iterable)),
                ("body", self.block(&f.body)),
            ]),
            Statement::While(w) => self.node("WhileStatement", &w.location, vec![("test", self.expr(&w.condition)), ("body", self.block(&w.body))]),
            Statement::Do(d) => self.node("DoWhileStatement", &d.location, vec![("body", self.block(&d.body)), ("test", self.expr(&d.condition))]),
            Statement::Break(b) => self.node("BreakStatement", &b.location, vec![("label", b.label.as_deref().map(s).unwrap_or(CfmlValue::Null))]),
            Statement::Continue(c) => self.node("ContinueStatement", &c.location, vec![("label", c.label.as_deref().map(s).unwrap_or(CfmlValue::Null))]),
            Statement::Try(t) => {
                let mut f: Fields = vec![
                    ("body", self.block(&t.body)),
                    ("handlers", arr(t.catches.iter().map(|c| {
                        self.node("CatchClause", &c.location, vec![
                            ("param", self.node("Identifier", &SourceLocation::SYNTHETIC, vec![
                                ("name", self.id(&c.var_name)),
                                ("exceptionType", c.var_type.as_deref().map(s).unwrap_or(s("any"))),
                            ])),
                            ("body", self.block(&c.body)),
                        ])
                    }))),
                ];
                f.push(("finalizer", t.finally_body.as_ref().map(|b| self.block(b)).unwrap_or(CfmlValue::Null)));
                if t.generated {
                    f.push(("generated", CfmlValue::Bool(true)));
                }
                self.node("TryStatement", &t.location, f)
            }
            Statement::Throw(t) => self.node("ThrowStatement", &t.location, vec![
                ("argument", self.opt_expr(&t.message)),
                ("exceptionType", t.type_.as_deref().map(s).unwrap_or(CfmlValue::Null)),
            ]),
            Statement::Rethrow(l) => self.node("RethrowStatement", l, vec![]),
            Statement::Import(i) => self.node("ImportStatement", &i.location, vec![
                ("path", s(&i.path)),
                ("alias", i.alias.as_deref().map(s).unwrap_or(CfmlValue::Null)),
            ]),
            Statement::Var(v) => self.node("VariableDeclaration", &v.location, vec![("name", s(&v.name)), ("init", self.opt_expr(&v.value))]),
            Statement::ComponentDecl(c) => {
                let c = &c.component;
                // A function a tag island declares is reported by the island (a `TagIsland` in the body).
                let islands = self.visible_islands();
                let hosted = |f: &Function| {
                    let l = &f.location;
                    (!l.is_synthetic()).then(|| islands.iter().find(|i| i.inner.0 != i.inner.1 && i.inner.0 <= l.start.offset && l.start.offset < i.inner.1).copied()).flatten()
                };
                let anchors: Vec<_> = c.functions.iter().filter_map(|f| hosted(f)).collect();
                let body_refs: Vec<&Statement> = c.body.iter().collect();
                let body = {
                    let mut m = ValueMap::default();
                    m.insert("type".to_string(), s("BlockStatement"));
                    m.insert("body".to_string(), arr(self.stmt_list_anchored(&body_refs, None, &anchors)));
                    CfmlValue::strukt(m)
                };
                self.node("ComponentDeclaration", &c.location, vec![
                    ("name", s(&c.name)),
                    ("extends", c.extends.as_deref().map(s).unwrap_or(CfmlValue::Null)),
                    ("implements", arr(c.implements.iter().map(|i| s(i)))),
                    ("accessors", CfmlValue::Bool(c.accessors)),
                    ("attributes", self.source_attributes(&c.source_attributes)),
                    ("properties", arr(c.properties.iter().map(|p| self.node("PropertyDeclaration", &p.location, vec![
                        ("name", s(&p.name)),
                        ("propertyType", p.prop_type.as_deref().map(s).unwrap_or(CfmlValue::Null)),
                        ("default", self.opt_expr(&p.default)),
                        ("attributes", self.source_attributes(&p.source_attributes)),
                    ])))),
                    ("functions", arr(c.functions.iter().filter(|f| hosted(f).is_none()).map(|f| self.function(f)))),
                    ("body", body),
                ])
            }
            Statement::InterfaceDecl(i) => {
                let i = &i.interface;
                self.node("InterfaceDeclaration", &i.location, vec![
                    ("name", s(&i.name)),
                    ("extends", arr(i.extends.iter().map(|e| s(e)))),
                    ("functions", arr(i.functions.iter().map(|f| self.function(f)))),
                ])
            }
            Statement::FunctionDecl(f) => self.function(&f.func),
            Statement::Output(o) => self.node("OutputStatement", &o.location, vec![("body", self.block(&o.body))]),
            Statement::Include(i) => self.node("IncludeStatement", &i.location, vec![("path", self.expr(&i.path))]),
        }
    }

    pub fn expr(&self, e: &Expression) -> CfmlValue {
        match e {
            Expression::Literal(l) => match &l.value {
                LiteralValue::Null => self.node("NullLiteral", &l.location, vec![]),
                LiteralValue::Bool(b) => self.node("BooleanLiteral", &l.location, vec![("value", CfmlValue::Bool(*b))]),
                LiteralValue::Int(i) => self.node("NumberLiteral", &l.location, vec![("raw", s(&self.number_raw(&l.location, i.to_string()))), ("value", CfmlValue::Int(*i))]),
                LiteralValue::Double(d) => self.node("NumberLiteral", &l.location, vec![("raw", s(&self.number_raw(&l.location, d.to_string()))), ("value", CfmlValue::Double(*d))]),
                LiteralValue::String(t) => self.node("StringLiteral", &l.location, vec![
                    ("value", s(t)),
                    ("raw", s(&format!("\"{}\"", t.replace('"', "\"\"")))),
                    ("quoteChar", s(&self.quote_char(&l.location))),
                ]),
            },
            Expression::Identifier(i) => self.node("Identifier", &i.location, vec![("name", self.id(&i.name))]),
            Expression::Array(a) => self.node("ArrayExpression", &a.location, vec![("elements", self.exprs(&a.elements))]),
            Expression::Struct(st) => self.node("StructExpression", &st.location, vec![
                ("ordered", CfmlValue::Bool(st.ordered)),
                ("properties", arr(st.pairs.iter().map(|(k, v)| {
                    // A pair spans its key through its value (a shorthand `{x}` is one token).
                    let (ks, vs) = (k.location(), v.location());
                    let loc = if ks.is_synthetic() || vs.is_synthetic() { SourceLocation::SYNTHETIC } else { ks.merge(vs) };
                    self.node("Property", &loc, vec![("key", self.expr(k)), ("value", self.expr(v))])
                }))),
            ]),
            Expression::FunctionCall(c) => self.node("CallExpression", &c.location, vec![("callee", self.expr(&c.name)), ("arguments", self.exprs(&c.arguments))]),
            Expression::MethodCall(c) => self.node("CallExpression", &c.location, vec![
                ("callee", self.node("MemberExpression", &SourceLocation::SYNTHETIC, vec![
                    ("computed", CfmlValue::Bool(false)),
                    ("nullSafe", CfmlValue::Bool(c.null_safe)),
                    ("object", self.expr(&c.object)),
                    ("property", self.node("Identifier", &SourceLocation::SYNTHETIC, vec![("name", self.id(&c.method))])),
                ])),
                ("arguments", self.exprs(&c.arguments)),
            ]),
            Expression::StaticCall(c) => self.node("StaticCallExpression", &c.location, vec![("class", self.expr(&c.class)), ("method", s(&c.method)), ("arguments", self.exprs(&c.arguments))]),
            Expression::StaticMember(m) => self.node("StaticMemberExpression", &m.location, vec![("class", self.expr(&m.class)), ("member", s(&m.member))]),
            Expression::MemberAccess(m) => self.node("MemberExpression", &m.location, vec![
                ("computed", CfmlValue::Bool(false)),
                ("nullSafe", CfmlValue::Bool(m.null_safe)),
                ("object", self.expr(&m.object)),
                ("property", self.node("Identifier", &self.last_word(&m.location, &m.member), vec![("name", self.id(&m.member))])),
            ]),
            Expression::ArrayAccess(a) => self.node("MemberExpression", &a.location, vec![
                ("computed", CfmlValue::Bool(true)),
                ("object", self.expr(&a.array)),
                ("property", self.expr(&a.index)),
            ]),
            Expression::UnaryOp(u) if self.negative_literal(u).is_some() => self.negative_literal(u).unwrap(),
            // `++x` / `--x` are an `UpdateExpression` like `x++` / `x--` (contract word
            // `ast-update-expression-node`: all four increments are that node; Lucee 7.0 says
            // `UnaryExpression`, 7.1 / 8.0 `UpdateExpression`). `prefix` tells them apart.
            Expression::UnaryOp(u) if matches!(u.operator, UnaryOpType::PrefixIncrement | UnaryOpType::PrefixDecrement) => {
                self.node("UpdateExpression", &u.location, vec![
                    ("operator", s(if matches!(u.operator, UnaryOpType::PrefixIncrement) { "++" } else { "--" })),
                    ("prefix", CfmlValue::Bool(true)),
                    ("argument", self.expr(&u.operand)),
                ])
            }
            Expression::UnaryOp(u) => self.node("UnaryExpression", &u.location, vec![
                ("operator", s(match u.operator {
                    // Not `PLUS`: that is the binary operator (and Lucee's spelling of `++`).
                    UnaryOpType::Plus => "UNARY_PLUS",
                    UnaryOpType::Minus => "NEGATE",
                    UnaryOpType::Not => "NOT",
                    // Handled by the `UpdateExpression` arm above.
                    UnaryOpType::PrefixIncrement => "++",
                    UnaryOpType::PrefixDecrement => "--",
                })),
                ("prefix", CfmlValue::Bool(true)),
                ("argument", self.expr(&u.operand)),
            ]),
            Expression::BinaryOp(b) => {
                // `a + b + c + ...` parses to a LEFT-deep tree (up to the parser's
                // chain-term limit); recursing on `left` cost one native frame per
                // operand and overflowed the stack on a chain the engine itself
                // runs. Walk the left spine down, then build the nodes bottom-up.
                let mut spine: Vec<&BinaryOp> = vec![b];
                let mut leftmost: &Expression = &b.left;
                while let Expression::BinaryOp(inner) = leftmost {
                    spine.push(inner);
                    leftmost = &inner.left;
                }
                let mut acc = self.expr(leftmost);
                for node in spine.iter().rev() {
                    let ty = match node.operator {
                        BinaryOpType::Assign => "AssignmentExpression",
                        _ => "BinaryExpression",
                    };
                    let right = self.expr(&node.right);
                    acc = self.node(ty, &node.location, vec![("operator", s(binary_name(node.operator))), ("left", acc), ("right", right)]);
                }
                acc
            }
            Expression::Ternary(t) => self.node("ConditionalExpression", &t.location, vec![
                ("test", self.expr(&t.condition)),
                ("consequent", self.expr(&t.then_expr)),
                ("alternate", self.expr(&t.else_expr)),
            ]),
            Expression::New(n) => self.node("NewExpression", &n.location, vec![("callee", self.expr(&n.class)), ("arguments", self.exprs(&n.arguments))]),
            Expression::Closure(c) => self.node("ClosureExpression", &c.location, vec![
                ("params", arr(c.params.iter().map(|p| self.param(p)))),
                ("body", self.block(&c.body)),
            ]),
            Expression::ArrowFunction(a) => self.node("ArrowFunctionExpression", &a.location, vec![
                ("params", arr(a.params.iter().map(|p| self.param(p)))),
                ("body", self.expr(&a.body)),
            ]),
            Expression::This(t) => self.node("ThisExpression", &t.location, vec![]),
            Expression::Super(t) => self.node("SuperExpression", &t.location, vec![]),
            Expression::PostfixOp(p) => self.node("UpdateExpression", &p.location, vec![
                ("operator", s(match p.operator { PostfixOpType::Increment => "++", PostfixOpType::Decrement => "--" })),
                ("prefix", CfmlValue::Bool(false)),
                ("argument", self.expr(&p.operand)),
            ]),
            Expression::StringInterpolation(si) => self.node("TemplateLiteral", &si.location, vec![("parts", self.exprs(&si.parts))]),
            Expression::Elvis(el) => self.node("BinaryExpression", &el.location, vec![("operator", s("ELVIS")), ("left", self.expr(&el.left)), ("right", self.expr(&el.right))]),
            Expression::Spread(inner) => self.node("SpreadElement", &SourceLocation::SYNTHETIC, vec![("argument", self.expr(inner))]),
            Expression::NamedArgument(n) => self.node("NamedArgument", &n.location, vec![("name", s(&n.name)), ("value", self.expr(&n.value))]),
            Expression::Empty => self.node("EmptyExpression", &SourceLocation::SYNTHETIC, vec![]),
        }
    }
}

fn binary_name(op: BinaryOpType) -> &'static str {
    use BinaryOpType::*;
    match op {
        Add => "PLUS", Sub => "MINUS", Mul => "MULTIPLY", Div => "DIVIDE", Mod => "MODULUS", Pow => "EXPONENT", IntDiv => "INTDIV",
        Concat => "CONCAT", Equal => "EQ", NotEqual => "NEQ", StrictEqual => "STRICT_EQ", StrictNotEqual => "STRICT_NEQ",
        Greater => "GT", GreaterEqual => "GTE", Less => "LT", LessEqual => "LTE", And => "AND", Or => "OR", Xor => "XOR",
        Contains => "CONTAINS", DoesNotContain => "NOT_CONTAINS", Eqv => "EQV", Imp => "IMP", Assign => "ASSIGN",
    }
}

fn s(v: &str) -> CfmlValue {
    CfmlValue::string(v.to_string())
}

fn arr(items: impl IntoIterator<Item = CfmlValue>) -> CfmlValue {
    CfmlValue::array(items.into_iter().collect())
}

/// Largest source the AST functions parse.
pub const MAX_AST_SOURCE: usize = 8 * 1024 * 1024;

/// Parse `source` and return its AST as CFML data. `tag` selects tag mode (a
/// template: text, `<cf…>` tags and `<cfscript>`) over script mode. `_path` names
/// the source for callers; the parse itself does not read it.
pub fn ast_from_source(source: &str, _path: &str, tag: bool) -> Result<CfmlValue, String> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    if source.len() > MAX_AST_SOURCE {
        return Err(format!("source is {} bytes; astFromString/astFromPath accept at most {MAX_AST_SOURCE}", source.len()));
    }
    // Describing a source never reads the file system: a `<cfimport>` tag is refused where the tag tree
    // meets it (`tag_tree.rs`), and a `<cfimport taglib=...>` inside a tag island of
    // a script or component would otherwise open the taglib's directory, outside the sandbox.
    crate::tag_parser::without_taglib_reads(|| ast_from_source_inner(source, tag))
}

fn ast_from_source_inner(source: &str, tag: bool) -> Result<CfmlValue, String> {
    if tag {
        // Tag mode reports the tag tree (`CFMLTag` nodes), as Lucee does.
        return AstValue::new(source).tag_program(source);
    }
    let (program, tags) = crate::script_tag::collect(|| -> Result<Program, String> {
        Ok(if source.contains(crate::tag_parser::FENCE) {
            crate::tag_ast::parse_script(source, "").map_err(|f| f.0)?
        } else {
            crate::parser::Parser::new(source.to_string()).parse().map_err(|e| e.message)?
        })
    });
    let program = program?;
    let av = AstValue::new(source);
    av.add_script_tags(tags);
    Ok(av.program(&program, "script"))
}
