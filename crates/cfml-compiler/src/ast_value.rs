//! The parsed program as CFML data: what `astFromString` / `astFromPath` return.
//!
//! The shape follows Lucee 7.1's (ESTree-flavoured, one struct per node with a
//! string `type` and `start` / `end` positions of `{ line, column, offset }`),
//! with these deliberate differences:
//!
//! * `column` is 0-based and `line` 1-based, as in Lucee; `offset` counts CODE POINTS
//!   (Unicode scalar values) from the start of the source, the unit of RustCFML's
//!   own `mid()` and `len()`, so `mid(src, start.offset + 1, end.offset - start.offset)`
//!   is the node's text. (Lucee counts UTF-16 code units: the two differ only past
//!   the Basic Multilingual Plane, an emoji say.) A leading BOM is not part of the
//!   source and is not counted.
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
//!   `quoteChar`. See known-issues section 124 for what still differs.
//! * A node's `start` is where its source text begins (an `IfStatement` starts at
//!   `if`; Lucee's starts at the condition).
//!
//! * A node the engine invented around a construct (the `if` a `param` default
//!   lowers to, the `try` of a `lock`) has `generated: true`: it is not code the
//!   author wrote, and spans the construct it stands for.
//!
//! Only `type`, `start`, `end` and the `Program` fields are meant to be stable
//! across engines; the other field names are RustCFML's.

mod tag_tree;

use crate::ast::*;
use cfml_common::dynamic::{CfmlValue, ValueMap};
use cfml_common::position::SourceLocation;

/// Converts a parsed [`Program`] to CFML data.
pub struct AstValue {
    /// Upper-case identifier names, as Lucee reports them (`dotNotationUpperCase`).
    upper: bool,
    /// The source, by code point: a name the tree does not locate (the member of
    /// `a.b`) is found, and checked, in it.
    chars: Vec<char>,
}

type Fields = Vec<(&'static str, CfmlValue)>;

impl AstValue {
    /// `source` is the text the offsets index into. Offsets are code points, as
    /// the lexer counts them, so nothing needs converting.
    pub fn new(source: &str) -> Self {
        AstValue { upper: true, chars: source.chars().collect() }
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
        m.insert("body".to_string(), arr(p.statements.iter().map(|n| match n {
            CfmlNode::Statement(st) => self.stmt(st),
            CfmlNode::Expression(e) => self.expr(e),
        })));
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
        m.insert("body".to_string(), arr(body.iter().map(|x| self.stmt(x))));
        CfmlValue::strukt(m)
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

    fn function(&self, f: &Function) -> CfmlValue {
        self.node("FunctionDeclaration", &f.location, vec![
            ("name", s(&f.name)),
            ("access", s(&format!("{:?}", f.access).to_uppercase())),
            ("returnType", f.return_type.as_deref().map(s).unwrap_or(s("any"))),
            ("static", CfmlValue::Bool(f.is_static)),
            ("abstract", CfmlValue::Bool(f.is_abstract)),
            ("params", arr(f.params.iter().map(|p| self.param(p)))),
            ("body", self.block(&f.body)),
        ])
    }

    pub fn stmt(&self, st: &Statement) -> CfmlValue {
        match st {
            Statement::Expression(e) => self.node("ExpressionStatement", &e.location, vec![("expression", self.expr(&e.expr))]),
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
                self.node("ComponentDeclaration", &c.location, vec![
                    ("name", s(&c.name)),
                    ("extends", c.extends.as_deref().map(s).unwrap_or(CfmlValue::Null)),
                    ("implements", arr(c.implements.iter().map(|i| s(i)))),
                    ("accessors", CfmlValue::Bool(c.accessors)),
                    ("properties", arr(c.properties.iter().map(|p| self.node("PropertyDeclaration", &p.location, vec![
                        ("name", s(&p.name)),
                        ("propertyType", p.prop_type.as_deref().map(s).unwrap_or(CfmlValue::Null)),
                        ("default", self.opt_expr(&p.default)),
                    ])))),
                    ("functions", arr(c.functions.iter().map(|f| self.function(f)))),
                    ("body", self.block(&c.body)),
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
            Expression::UnaryOp(u) => self.node("UnaryExpression", &u.location, vec![
                ("operator", s(match u.operator {
                    UnaryOpType::Minus => "NEGATE",
                    UnaryOpType::Not => "NOT",
                    UnaryOpType::PrefixIncrement => "++",
                    UnaryOpType::PrefixDecrement => "--",
                })),
                ("prefix", CfmlValue::Bool(true)),
                ("argument", self.expr(&u.operand)),
            ]),
            Expression::BinaryOp(b) => {
                let ty = match b.operator {
                    BinaryOpType::Assign => "AssignmentExpression",
                    _ => "BinaryExpression",
                };
                self.node(ty, &b.location, vec![("operator", s(binary_name(b.operator))), ("left", self.expr(&b.left)), ("right", self.expr(&b.right))])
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
    if tag && source.to_ascii_lowercase().contains("<cfimport") {
        return Err("<cfimport> is not supported when parsing to an AST".to_string());
    }
    // Describing a source never reads the file system: a `<cfimport taglib=...>` inside a tag island of
    // a script or component would otherwise open the taglib's directory, outside the sandbox.
    crate::tag_parser::without_taglib_reads(|| ast_from_source_inner(source, tag))
}

fn ast_from_source_inner(source: &str, tag: bool) -> Result<CfmlValue, String> {
    if tag {
        // Tag mode reports the tag tree (`CFMLTag` nodes), as Lucee does.
        return AstValue::new(source).tag_program(source);
    }
    let program = if source.contains(crate::tag_parser::FENCE) {
        crate::tag_ast::parse_script(source, "").map_err(|f| f.0)?
    } else {
        crate::parser::Parser::new(source.to_string()).parse().map_err(|e| e.message)?
    };
    Ok(AstValue::new(source).program(&program, "script"))
}
