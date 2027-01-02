//! CFML Parser - Converts tokens to AST

use cfml_ast::ast::*;
use cfml_ast::decl::*;
use crate::lexer::{Lexer, TokenWithLoc};
use cfml_ast::tag_build as build;
use crate::token::Token;
use cfml_source::position::{Position, SourceLocation};
use crate::script_tag::{self, Lowering, ScriptTag};
use std::convert::TryFrom;

/// A script-form tag noted by the statement that lowered it, before the statement's
/// extent is known.
struct PendingTag {
    name: String,
    /// Offset of the statement's first token (guards against a stale note).
    stmt_offset: u32,
    extent_start: Position,
    attributes: Vec<SourceAttribute>,
    lowering: Lowering,
}

pub struct Parser {
    tokens: Vec<TokenWithLoc>,
    /// Keyword source spellings by token index (see `Lexer::raw_spellings`).
    raw_spellings: Vec<(u32, Box<str>)>,
    current: usize,
    /// Map from token index → javadoc comment text immediately preceding it.
    doc_comments: std::collections::HashMap<usize, String>,
    /// Current expression-recursion depth, bounded by `MAX_EXPR_DEPTH` so a
    /// deeply nested expression (e.g. `((((...))))`) returns a parse error
    /// instead of overflowing the stack.
    expr_depth: usize,
    /// Set while a statement parses its own left-hand side: a compound operator
    /// found there is left for the statement parser (`Statement::Assignment`).
    stmt_lhs: bool,
    /// Current statement-recursion depth, bounded by `MAX_STMT_DEPTH`. Nested
    /// blocks and function declarations (`if(true){if(true){...}}`, and the
    /// `<cfif>`/`<cfloop>` tags that lower to them) recurse through
    /// `parse_statement` without ever re-entering `parse_expression`, so the
    /// expression guard alone does not bound them.
    stmt_depth: usize,
    /// Where the statement being parsed starts (its first token).
    stmt_start: SourceLocation,
    /// Index of the token the statement being parsed starts at.
    stmt_start_tok: usize,
    /// A script-form tag the statement being parsed lowered, as written (see
    /// `crate::script_tag`); recorded by `parse_statement` once the extent is known.
    pending_tag: Option<PendingTag>,
    /// Set by the statement being parsed when it is an expression statement
    /// (a call, an assignment, `x++`, `var x = 1;`), whose extent ends BEFORE its
    /// trailing `;` as Lucee's does. See [`Parser::statement_span`].
    stmt_ends_before_semicolon: bool,
    /// How many function/closure bodies enclose the current position. A class
    /// may not be declared inside one (BoxLang's rule for template classes).
    fn_body_depth: usize,
    /// The grouped query loops (`loop query=q group="g" { … }`) the loop being
    /// parsed stands in, innermost last. `Some` is a level a bare or group-only
    /// `loop` inside it walks; `None` is a block that has no group to walk
    /// (the detail block itself). A function body starts with none.
    group_ctx: Vec<Option<GroupLevel>>,
}

/// One level of a grouped script `loop`: the query temporary and the suffix of
/// the control break's temporaries (see `tag_build::ControlBreak`).
#[derive(Clone)]
struct GroupLevel {
    q: String,
    sfx: String,
}

/// Maximum expression nesting depth. Deeply nested untrusted source would
/// otherwise recurse until the stack overflows and the process aborts. Each
/// nesting level walks the full precedence chain (~10 frames), so this stays
/// well below what a thread stack can hold while remaining far above any
/// hand-written CFML expression.
/// Variable a script-form `procresult name="x"` parks its name in, for the
/// enclosing `storedproc { }` lowering to lift out and delete (GH #485). Never
/// reaches generated code: the parent removes the marker statement.
const PROC_RESULT_MARKER: &str = "__cfproc_result_name";

const MAX_EXPR_DEPTH: usize = 64;

/// Maximum number of operands one run of the same precedence level may chain
/// (`a & b & c & …`, `1 + 1 + …`). Such a chain parses iteratively but builds
/// a LEFT-DEEP tree whose every later walker — the bytecode compiler, the
/// static scans, the AST's own `Drop` — descends one native frame per
/// operand, so `MAX_EXPR_DEPTH` (which only bounds explicit nesting) never
/// saw it: a 50,000-term `evaluate()` string aborted the process. Generated
/// SQL/text builders reach a few hundred terms; 20,000 is far above that and
/// measured to walk cleanly on both debug and release builds.
const MAX_CHAIN_TERMS: usize = 20_000;

/// Maximum length of one postfix chain (`a.b.c.d`, `a[1][2]`, `a().b().c()`).
/// The chain parses in a loop but builds a LEFT-deep tree that the bytecode
/// compiler walks by recursion, one (large) frame per link, so it is bounded
/// like `MAX_CHAIN_TERMS`, but lower: a debug build's frame for that walk is
/// ~16 KB. Fluent builders reach a few dozen links.
const MAX_POSTFIX_TERMS: usize = 2_000;

/// Maximum statement nesting depth (nested blocks / function declarations).
///
/// A `parse_statement` frame is far larger than an expression frame, so this
/// bound is set from stack capacity rather than taste. On the 8 MiB main
/// thread a release build overflows at ~3200 levels and a debug build (frames
/// ~20x larger, nothing inlined) at ~100. Measured against 2985 real files
/// (Preside + `tests/`) the deepest statement nesting anywhere is 11, so 64
/// leaves ~6x headroom over real code and ~12x margin on the shipped release
/// binary. Note a debug build on a *small* stack (libtest's default worker
/// thread) can still overflow below this limit — the bound is calibrated for
/// the release binary, which is what runs untrusted templates.
const MAX_STMT_DEPTH: usize = 64;

#[derive(Debug)]
pub struct ParseError {
    pub message: String,
    pub line: usize,
    pub column: usize,
}

/// CFML tags RustCFML does not implement, whose CFScript STATEMENT form
/// (`tag attr="v";` — valid Lucee syntax for any tag) must therefore refuse
/// exactly as the `<cftag …>` form already does.
///
/// Measured, not guessed: every name here throws "Tag <cfX> is not implemented"
/// in tag form today. **Implementing one means deleting it from this list** —
/// `tests/core/test_script_tag_statement_refusals.cfm` asserts the two agree, so
/// a stale entry here (a tag that now works in tag form but refuses in script)
/// fails the suite rather than quietly disabling the new support.
///
/// Names are stored WITHOUT the `cf` prefix; the statement form accepts either
/// spelling. `admin` is deliberately absent — see `intercepts_admin.rs`.
const UNSUPPORTED_TAG_STATEMENTS: &[&str] = &[
    "ajaximport", "ajaxproxy", "applet", "associate", "calendar", "chart", "chartdata",
    "chartseries", "client", "clientsettings", "col", "collection", "div", "document",
    "documentitem", "documentsection", "exchangecalendar", "exchangeconnection",
    "exchangecontact", "exchangefilter", "exchangemail", "exchangetask", "feed", "fileupload",
    "form", "formgroup", "formitem", "ftp", "grid", "gridcolumn", "gridrow", "gridupdate",
    "imap", "imapfilter", "index", "input", "insert", "layout", "layoutarea", "ldap", "login",
    "map", "mapitem", "mediaplayer", "menu", "menuitem", "messagebox", "ntauthenticate",
    "object", "objectcache", "pdf", "pdfform", "pdfformparam", "pdfparam", "pdfsubsection",
    "pod", "pop", "presentation", "presentationslide", "presenter", "print", "progressbar",
    "registry", "report", "reportparam", "schedule", "search", "select", "sharepoint",
    "slider", "sprydataset", "table", "textarea", "tooltip", "trace", "tree", "treeitem",
    "update", "wddx", "websocket", "window", "xml",
];

/// Does `bare` (a tag name without `cf`) take the tag-statement forms? The tags
/// the engine knows it does not implement, and the tags a loaded extension declares.
fn is_tag_statement_name(bare: &str) -> bool {
    UNSUPPORTED_TAG_STATEMENTS.contains(&bare) || cfml_source::ext_tags::is_declared(bare)
}

/// Is `bare` a CFML tag the engine knows it does not implement (so an extension
/// is the expected way to get it)?
pub fn is_known_extension_tag(bare: &str) -> bool {
    UNSUPPORTED_TAG_STATEMENTS.contains(&bare.to_ascii_lowercase().as_str())
}

impl Parser {
    /// Parser over plain script. A tag island (a ``` fence) is not this
    /// parser's: a script that holds one is read by the tag front end
    /// (`cfml_tags::tag_ast::parse_script`), which parses the script around the
    /// island with this parser and builds the island itself.
    pub fn new(source: String) -> Self {
        // Tag islands (```` ```<cfset …>``` ````) are not this parser's: a script
        // that holds one is read by `tag_ast::parse_script`. Handed one anyway,
        // fail loudly where it stands; never skip it or read it as script text.
        let island = cfml_source::scan::find_tag_island(&source).map(|at| {
            let before = &source[..at];
            let line = before.bytes().filter(|b| *b == b'\n').count() as u32 + 1;
            let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) as u32 + 1;
            let offset = before.chars().count() as u32;
            let start = Position { line, column, offset };
            SourceLocation::new(start, Position { line, column: column + 3, offset: offset + 3 })
        });
        let mut lexer = Lexer::new(source);
        let mut tokens = lexer.tokenize();
        if let Some(location) = island {
            let message = "tag island (```) in script read without the tag front end: \
                           parse it with cfml_tags::tag_ast::parse_script";
            tokens.insert(0, TokenWithLoc { token: Token::Error(message.to_string()), location });
        }
        let doc_comments = lexer.doc_comments().iter().cloned().collect();
        let raw_spellings = lexer.take_raw_spellings();
        Self {
            tokens,
            raw_spellings,
            current: 0,
            doc_comments,
            expr_depth: 0,
            stmt_lhs: false,
            stmt_depth: 0,
            stmt_start: SourceLocation::default(),
            stmt_start_tok: 0,
            pending_tag: None,
            stmt_ends_before_semicolon: false,
            fn_body_depth: 0,
            group_ctx: Vec::new(),
        }
    }

    /// Start with the grouped loops of an enclosing template tag already open
    /// (`(query, suffix)` per level, `None` for a block with no group to walk), so a
    /// bare `loop { }` in a `<cfscript>` inside `<cfloop group=>` walks the group.
    pub fn with_group_ctx(mut self, ctx: Vec<Option<(String, String)>>) -> Self {
        self.group_ctx = ctx.into_iter().map(|l| l.map(|(q, sfx)| GroupLevel { q, sfx })).collect();
        self
    }

    /// Parse `source` as one expression (the condition of an `<cfif>`, say).
    /// Anything left over after the expression is an error.
    pub fn parse_expression_source(source: String) -> Result<Expression, ParseError> {
        let mut p = Self::new(source);
        for tok in &p.tokens {
            if let Token::Error(msg) = &tok.token {
                return Err(ParseError {
                    message: msg.clone(),
                    line: tok.location.start.line as usize,
                    column: tok.location.start.column as usize,
                });
            }
        }
        if p.is_at_end() {
            return Err(ParseError { message: "Expected an expression".to_string(), line: 1, column: 1 });
        }
        let expr = p.parse_expression()?;
        if !p.is_at_end() {
            let loc = p.current_location();
            return Err(ParseError {
                message: format!("Unexpected {:?} after expression", p.peek(0)),
                line: loc.start.line as usize,
                column: loc.start.column as usize,
            });
        }
        Ok(expr)
    }

    pub fn parse(&mut self) -> Result<Program, ParseError> {
        let mut program = self.parse_unresolved()?;
        Self::resolve_template_classes(&mut program.statements)?;
        Ok(program)
    }

    /// Parse without deciding which top-level components are template classes
    /// ([`Self::resolve_template_classes`]). That decision needs the whole file's
    /// top-level statements, so the tag front-end, which reads a template in
    /// pieces, parses each piece with this and resolves once over the result.
    pub fn parse_unresolved(&mut self) -> Result<Program, ParseError> {
        // Surface any lexer error token at its own (correct) location before
        // the grammar trips over it and reports a misleading downstream error
        // (e.g. an unterminated '#' interpolation that ran to EOF — GitHub #181).
        for tok in &self.tokens {
            if let Token::Error(msg) = &tok.token {
                return Err(ParseError {
                    message: msg.clone(),
                    line: tok.location.start.line as usize,
                    column: tok.location.start.column as usize,
                });
            }
        }

        let mut statements = Vec::new();

        while !self.is_at_end() {
            statements.push(self.parse_statement()?);
        }

        // The whole source: from its first character to its end (the EOF token).
        let end = self.tokens.last().map(|t| t.location.end).unwrap_or_default();
        Ok(Program {
            statements,
            location: SourceLocation::new(Position::start(), end),
        })
    }

    /// Decide, now that the whole file is known, which top-level component
    /// declarations are BoxLang-style template classes.
    ///
    /// A file whose only code is one component (plus imports and the whitespace
    /// a tag-based CFC leaves around `<cfcomponent>`) is a CFC: a bare word after
    /// `component` there is a boolean attribute, so `component singleton {`
    /// keeps meaning `singleton="true"` (a6ee6325). Anywhere else the component
    /// sits among other code, so it is a template class and that bare word is
    /// its NAME — `component Dog { … }  new Dog()` — as it was before that
    /// change and as BoxLang has it. Two template classes may not share a name
    /// (case-insensitively).
    pub fn resolve_template_classes(statements: &mut [CfmlNode]) -> Result<(), ParseError> {
        let is_ws_text = |st: &Statement| {
            let Statement::Expression(es) = st else { return false };
            let Expression::FunctionCall(fc) = &es.expr else { return false };
            matches!(fc.name.as_ref(), Expression::Identifier(id) if id.name.eq_ignore_ascii_case("__writeText"))
                && fc.arguments.len() == 1
                && matches!(&fc.arguments[0], Expression::Literal(Literal { value: LiteralValue::String(s), .. }) if s.trim().is_empty())
        };
        let mut components = 0;
        let mut other_code = false;
        for node in statements.iter() {
            match node {
                CfmlNode::Statement(Statement::ComponentDecl(_)) => components += 1,
                CfmlNode::Statement(Statement::InterfaceDecl(_) | Statement::Import(_)) => {}
                CfmlNode::Statement(st) if is_ws_text(st) => {}
                _ => other_code = true,
            }
        }
        if components == 0 || (components == 1 && !other_code) {
            return Ok(());
        }
        let mut seen: Vec<String> = Vec::new();
        for node in statements.iter_mut() {
            let CfmlNode::Statement(Statement::ComponentDecl(cd)) = node else { continue };
            let c = &mut cd.component;
            if c.name == "Anonymous" {
                if let Some(bare) = c.leading_bare_name.take() {
                    if let Some(i) = c.metadata.iter().position(|(k, v)| k == &bare && v == "true") {
                        c.metadata.remove(i);
                    }
                    c.name = bare;
                }
            }
            c.is_template_class = true;
            if c.name == "Anonymous" {
                continue;
            }
            let lower = c.name.to_lowercase();
            if seen.contains(&lower) {
                return Err(ParseError {
                    message: format!("Duplicate class name [{}]: a class of that name is already declared in this file", c.name),
                    line: c.location.start.line as usize,
                    column: c.location.start.column as usize,
                });
            }
            seen.push(lower);
        }
        Ok(())
    }

    fn is_at_end(&self) -> bool {
        matches!(&self.tokens[self.current].token, Token::Eof)
    }

    fn peek(&self, offset: usize) -> &Token {
        let idx = self.current + offset;
        if idx >= self.tokens.len() {
            return &Token::Eof;
        }
        &self.tokens[idx].token
    }

    /// The source spelling of the keyword just consumed by `advance()`, falling
    /// back to its canonical lowercase form when the word was already lowercase
    /// (the common case, which stores no text). Keyword tokens carry no text of
    /// their own, so without this every keyword used as a name — a struct key, a
    /// method name, a segment of a dotted component path — came back lowercased.
    /// See `Lexer::raw_spellings` (GH #381).
    fn consumed_keyword_name(&self, canonical: &str) -> String {
        if self.current > 0 {
            let idx = (self.current - 1) as u32;
            if let Ok(i) = self.raw_spellings.binary_search_by_key(&idx, |(k, _)| *k) {
                return self.raw_spellings[i].1.to_string();
            }
        }
        canonical.to_string()
    }

    fn current_location(&self) -> SourceLocation {
        if self.current < self.tokens.len() {
            self.tokens[self.current].location
        } else {
            SourceLocation::default()
        }
    }

    /// The extent from `start`'s first character to the end of the last token
    /// consumed: what a node that began at `start` and has just been fully parsed
    /// covers. Capture `start` with [`Self::current_location`] BEFORE consuming
    /// the node's first token.
    fn span_from(&self, start: SourceLocation) -> SourceLocation {
        if self.current == 0 {
            return start;
        }
        let end = self.tokens[self.current - 1].location.end;
        // Never end before the start (a rewound or synthetic position).
        let end = if end.offset < start.start.offset { start.end } else { end };
        SourceLocation { start: start.start, end }
    }

    /// [`Self::span_from`] for a whole statement. Whether the extent includes the
    /// trailing `;` is a per-kind rule, matching Lucee 7.1's AST (probed with
    /// `astFromString`, see known-issues section 134):
    ///
    /// * an EXPRESSION statement (`save( a );`, `x = 1;`, `x += 2;`, `x++;`, `var x = 1;`)
    ///   ends BEFORE the `;`, so it has the extent of the expression it holds;
    ///   `before_semicolon` is true for these (the parse sets
    ///   `stmt_ends_before_semicolon`);
    /// * every other statement that takes a `;` (`return`, `break`, `continue`,
    ///   `throw`, `include`, `import`, `param`, `abort`, `exit`, a script tag such as
    ///   `location url="x";`, `var x;`, `property …;`, `do … while (x);`) INCLUDES it;
    /// * a block statement ends at its `}` (a `;` after it is a statement of its own).
    fn statement_span(&self, start: SourceLocation, before_semicolon: bool) -> SourceLocation {
        let mut loc = self.span_from(start);
        if before_semicolon
            && self.current >= 2
            && matches!(self.tokens[self.current - 1].token, Token::Semicolon)
        {
            loc.end = self.tokens[self.current - 2].location.end;
        }
        loc
    }

    // Both return a REFERENCE. They used to clone the token — its String
    // payload and `raw` spelling — on every call, and 163 of the 168 call sites
    // discard the result: ~40% of a large CFC's parse allocations.
    fn advance(&mut self) -> &TokenWithLoc {
        if !self.is_at_end() {
            self.current += 1;
        }
        self.previous()
    }

    fn previous(&self) -> &TokenWithLoc {
        &self.tokens[self.current - 1]
    }

    fn check(&self, token: &Token) -> bool {
        if self.is_at_end() {
            return false;
        }
        std::mem::discriminant(self.peek(0)) == std::mem::discriminant(token)
    }

    /// True when the statement keyword at the cursor is really a VARIABLE of that
    /// name: Lucee/ACF accept `throw = {}`, `include.a = 1`, `lock.x`, `var.y`,
    /// `try = 1` ... as plain identifiers. A keyword opens a statement only when
    /// the next token can continue that statement, and `=`, a compound
    /// assignment or `.name` cannot (no statement keyword is followed by them).
    /// `.5` (a leading-dot number) is not a member access, so `return .5;` stays
    /// a return.
    fn keyword_is_identifier_use(&self) -> bool {
        match self.peek(1) {
            Token::Equal
            | Token::PlusEqual
            | Token::MinusEqual
            | Token::StarEqual
            | Token::SlashEqual
            | Token::AmpEqual
            | Token::PercentEqual => true,
            Token::Dot | Token::QuestionDot => self.is_property_name_at(2),
            _ => false,
        }
    }

    /// `match_token` for a token that opens a STATEMENT (`if`, `return`, `lock`,
    /// ...): does not match when the keyword is being used as a variable name.
    fn match_stmt_keyword(&mut self, token: &Token) -> bool {
        if self.check(token) && !self.keyword_is_identifier_use() {
            self.advance();
            return true;
        }
        false
    }

    fn match_token(&mut self, token: &Token) -> bool {
        if self.check(token) {
            self.advance();
            return true;
        }
        false
    }

    /// True if the token at `offset` is an identifier equal (case-insensitive)
    /// to `word`. Used to recognise the verbose, multi-word comparison operators
    /// (GREATER THAN, DOES NOT CONTAIN, EQUAL, ...) whose words are NOT reserved
    /// keywords — they lex as identifiers so they remain usable as variable names.
    fn peek_word(&self, offset: usize, word: &str) -> bool {
        matches!(self.peek(offset), Token::Identifier(s) if s.eq_ignore_ascii_case(word))
    }

    /// Consume an identifier matching `word` (case-insensitive); returns whether
    /// it was consumed.
    fn match_word(&mut self, word: &str) -> bool {
        if self.peek_word(0, word) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn parse_error(&self, message: &str) -> ParseError {
        let loc = self.current_location();
        ParseError {
            message: format!("{} (found {:?})", message, self.peek(0)),
            line: loc.start.line as usize,
            column: loc.start.column as usize,
        }
    }

    // ---- Statement Parsing ----

    fn parse_statement(&mut self) -> Result<CfmlNode, ParseError> {
        // Bound statement recursion so deeply nested blocks / function
        // declarations (and the tags that lower to them) return a parse error
        // instead of overflowing the stack. `parse_statement` is the single
        // funnel: `parse_block` and `parse_block_or_statement` both come
        // through here.
        self.stmt_depth += 1;
        if self.stmt_depth > MAX_STMT_DEPTH {
            self.stmt_depth -= 1;
            return Err(self.parse_error("statement nesting too deep"));
        }
        // `name: for (…)`, `name: while (…)`, `name: do { … }`. The label is
        // read before the statement starts, so the loop's extent is its own.
        let mut label = None;
        if matches!(self.peek(0), Token::Identifier(_))
            && matches!(self.peek(1), Token::Colon)
            && matches!(self.peek(2), Token::For | Token::While | Token::Do)
        {
            label = self.extract_identifier().ok();
            self.advance(); // the colon
        }
        let start = self.current_location();
        let depth = self.stmt_depth;
        let outer_start = std::mem::replace(&mut self.stmt_start, start);
        let outer_tok = std::mem::replace(&mut self.stmt_start_tok, self.current);
        let outer_flag = std::mem::replace(&mut self.stmt_ends_before_semicolon, false);
        let mut result = self.parse_statement_body();
        let before_semicolon = std::mem::replace(&mut self.stmt_ends_before_semicolon, outer_flag);
        self.stmt_start = outer_start;
        self.stmt_start_tok = outer_tok;
        self.stmt_depth -= 1;
        if let (Some(label), Ok(node)) = (label, &mut result) {
            match node {
                CfmlNode::Statement(Statement::For(s)) => s.label = Some(label),
                CfmlNode::Statement(Statement::ForIn(s)) => s.label = Some(label),
                CfmlNode::Statement(Statement::While(s)) => s.label = Some(label),
                CfmlNode::Statement(Statement::Do(s)) => s.label = Some(label),
                _ => result = Err(self.parse_error(&format!("Only a loop can carry the label `{label}`"))),
            }
        }
        // The statement's extent: from its first token through its last (and its
        // `;`). The parse stamped the nodes it made from the statement's own
        // location (`pending_location`) with an end it could not know yet; the
        // lowering of a script-form tag makes several, and all of them span the
        // whole statement. Scaffolding keeps its `generated` mark.
        if let Ok(CfmlNode::Statement(st)) = &mut result {
            let span = self.statement_span(start, before_semicolon);
            let pending = Self::pending_end(depth);
            st.visit_locations_mut(&mut |l| {
                if l.end == pending {
                    l.end = span.end;
                }
            });
            if !st.location().is_uncounted() {
                st.set_location(span);
            }
            if let Some(tag) = self.pending_tag.take() {
                if tag.stmt_offset == start.start.offset {
                    script_tag::record(ScriptTag {
                        name: tag.name,
                        statement: (span.start.offset, span.end.offset),
                        extent: SourceLocation::new(tag.extent_start, span.end),
                        attributes: tag.attributes,
                        lowering: tag.lowering,
                    });
                }
            }
        }
        self.pending_tag = None;
        result
    }

    /// The tag keyword the statement being parsed starts with, lower-case, without `cf`.
    fn stmt_keyword(&self) -> String {
        match self.tokens.get(self.stmt_start_tok).map(|t| &t.token) {
            Some(Token::Identifier(s)) => {
                let l = s.to_lowercase();
                l.strip_prefix("cf").map(str::to_string).unwrap_or(l)
            }
            Some(Token::Param) => "param".to_string(),
            Some(Token::Lock) => "lock".to_string(),
            _ => String::new(),
        }
    }

    /// Notes that the statement being parsed is the script-form tag `name`, written with
    /// `attrs` (a no-op unless the value layer is recording). The tag's extent starts at the
    /// first attribute when `from_attrs` (and there is one), else at the statement's keyword.
    /// `attrs` are in source order, starting at token `first_tok`.
    fn note_tag(&mut self, name: &str, lowering: Lowering, first_tok: usize, attrs: &[(String, Expression)], from_attrs: bool) {
        if !script_tag::recording() {
            return;
        }
        let attributes = self.source_attrs_from(first_tok, attrs);
        let extent_start = match attributes.first() {
            Some(a) if from_attrs && !a.location.is_synthetic() => a.location.start,
            _ => self.stmt_start.start,
        };
        self.pending_tag = Some(PendingTag { name: name.to_string(), stmt_offset: self.stmt_start.start.offset, extent_start, attributes, lowering });
    }

    /// [`Self::note_tag`] with the attributes and the extent's start given by the caller
    /// (`abort;` is its `;`, `param x = 1;` has its own attribute shape).
    fn note_tag_at(&mut self, name: &str, lowering: Lowering, extent_start: Position, attributes: Vec<SourceAttribute>) {
        if !script_tag::recording() {
            return;
        }
        self.pending_tag = Some(PendingTag { name: name.to_string(), stmt_offset: self.stmt_start.start.offset, extent_start, attributes, lowering });
    }

    /// The `key = value` attributes parsed from token `first_tok` on, as written: each
    /// from its key through its value (and the parentheses around it). `attrs` are in
    /// source order; commas and the opening `(` of a call form between them are skipped.
    fn source_attrs_from(&self, first_tok: usize, attrs: &[(String, Expression)]) -> Vec<SourceAttribute> {
        let mut out = Vec::with_capacity(attrs.len());
        let mut i = first_tok;
        let n = self.tokens.len();
        for (name, value) in attrs {
            while i < n && matches!(self.tokens[i].token, Token::Comma | Token::LParen) {
                i += 1;
            }
            let vloc = value.location();
            if i >= n || vloc.is_synthetic() {
                out.push(SourceAttribute { name: name.to_lowercase(), location: SourceLocation::SYNTHETIC, value: Some(value.clone()) });
                continue;
            }
            let key_start = self.tokens[i].location.start;
            // `(`s between the key and the value open parentheses the value's extent leaves out.
            let mut opens = 0;
            let mut j = i;
            while j < n && self.tokens[j].location.start.offset < vloc.start.offset {
                if matches!(self.tokens[j].token, Token::LParen) {
                    opens += 1;
                }
                j += 1;
            }
            while j < n && self.tokens[j].location.start.offset < vloc.end.offset {
                j += 1;
            }
            let mut end = if j > i { self.tokens[j - 1].location.end } else { vloc.end };
            while opens > 0 && j < n && matches!(self.tokens[j].token, Token::RParen) {
                end = self.tokens[j].location.end;
                j += 1;
                opens -= 1;
            }
            out.push(SourceAttribute { name: name.to_lowercase(), location: SourceLocation::new(key_start, end), value: Some(value.clone()) });
            i = j;
        }
        out
    }

    /// The end a statement's location carries while the statement is parsed. No
    /// real position has it, and `depth` tells nested statements apart.
    fn pending_end(depth: usize) -> Position {
        Position { line: u32::MAX, column: u32::MAX, offset: u32::MAX - depth as u32 }
    }

    /// The location a statement stamps on the nodes it makes from its own text: its
    /// first token, with an end [`Self::parse_statement`] fills in once the
    /// statement has been read.
    fn pending_location(&self) -> SourceLocation {
        SourceLocation { start: self.stmt_start.start, end: Self::pending_end(self.stmt_depth) }
    }

    fn parse_statement_body(&mut self) -> Result<CfmlNode, ParseError> {
        let stmt_loc = self.pending_location();

        // Check for access modifiers before function — but only if followed by
        // function, static, or a return type + function.  Otherwise "private" etc.
        // are valid as variable names in CFML.
        if matches!(
            self.peek(0),
            Token::Public | Token::Private | Token::Remote | Token::Package
        ) && self.is_access_modifier_for_function()
        {
            let access = self.parse_access_modifier();
            // Capture optional return type annotation (e.g. "private array function ..."
            // or "public MachII.framework.AppManager function ..." or
            // "public component function init()") so it is not dropped — the
            // declared return type must surface in getMetadata().
            let captured_rt = self.capture_dotted_return_type_before_function();
            if self.match_stmt_keyword(&Token::Function) {
                let mut spec = self.parse_function()?;
                spec.declared(access, false, captured_rt);
                return Ok(CfmlNode::Statement(Statement::FunctionDecl(Box::new(FunctionDecl {
                    func: spec.build(),
                }))));
            }
            if self.match_token(&Token::Static) {
                // Capture optional return type after static (including dotted names)
                let captured_rt = self.capture_dotted_return_type_before_function();
                if self.match_stmt_keyword(&Token::Function) {
                    let mut spec = self.parse_function()?;
                    spec.declared(access, true, captured_rt);
                    return Ok(CfmlNode::Statement(Statement::FunctionDecl(Box::new(FunctionDecl {
                        func: spec.build(),
                    }))));
                }
            }
        }

        if self.match_stmt_keyword(&Token::Var) {
            let var = self.parse_var()?;
            self.stmt_ends_before_semicolon = Self::var_ends_before_semicolon(&var);
            return Ok(CfmlNode::Statement(var));
        }

        if self.match_stmt_keyword(&Token::If) {
            return Ok(CfmlNode::Statement(Statement::If(Box::new(self.parse_if()?))));
        }

        if self.match_stmt_keyword(&Token::For) {
            return self.parse_for_statement();
        }

        if self.match_stmt_keyword(&Token::While) {
            return Ok(CfmlNode::Statement(Statement::While(self.parse_while()?)));
        }

        if self.match_stmt_keyword(&Token::Do) {
            return Ok(CfmlNode::Statement(Statement::Do(self.parse_do()?)));
        }

        if self.match_stmt_keyword(&Token::Switch) {
            return Ok(CfmlNode::Statement(Statement::Switch(Box::new(self.parse_switch()?))));
        }

        if self.match_stmt_keyword(&Token::Try) {
            return Ok(CfmlNode::Statement(Statement::Try(self.parse_try()?)));
        }

        if self.match_stmt_keyword(&Token::Throw) {
            // throw(...) with parens = function call form (VM-intercepted)
            if self.check(&Token::LParen) {
                self.consume(&Token::LParen)?;

                let arguments = self.parse_throw_call_arguments()?;

                self.consume(&Token::RParen)?;
                self.match_token(&Token::Semicolon);
                self.stmt_ends_before_semicolon = true; // Lucee: the call ends at `)`

                return Ok(self.build_throw_call(arguments, stmt_loc));
            }

            // Single bare-attribute statement form `throw object=expr;` /
            // `throw message="…";`. Lucee compiles the SINGLE-attribute tag
            // statement (its `_singleAttrStatement` path) — Preside's
            // `Bootstrap.onError` relies on `throw object=arguments.exception;`.
            // (Lucee rejects the MULTI-attribute form `throw message=… type=…;`,
            // but accepting it here is a harmless superset.) Gated on a known
            // throw attribute name so a stray `throw x=…` isn't mis-routed.
            let is_attr_form = matches!(self.peek(0), Token::Identifier(n)
                if matches!(n.to_lowercase().as_str(),
                    "message" | "type" | "detail" | "errorcode" | "extendedinfo" | "object"))
                && matches!(self.peek(1), Token::Equal | Token::Colon);
            if is_attr_form {
                let named = self.parse_throw_named_attrs(false)?;
                let arguments = self.throw_named_arguments(named);
                self.match_token(&Token::Semicolon);
                return Ok(self.build_throw_call(arguments, stmt_loc));
            }

            // Bare expression form `throw "msg";` / `throw structVar;` — the VM
            // wraps a non-struct value into a proper cfcatch struct so
            // `.message`/`.type` resolve. (`throw(message=…)` / `cfthrow(…)`
            // are handled above.)
            return Ok(CfmlNode::Statement(Statement::Throw(self.parse_throw()?)));
        }

        // `cfthrow(...)` — the cfXXX() script alias for the <cfthrow> tag (Lucee
        // exposes every tag as a `cfName()` function). Route it through the very
        // same lowering as `throw(...)` above so named attrs AND
        // `attributeCollection=` both work. Taffy's Factory throws bean-not-found
        // via `cfthrow(attributecollection=arguments)`; without this `cfthrow`
        // resolved as an undefined variable.
        if matches!(self.peek(0), Token::Identifier(n) if n.eq_ignore_ascii_case("cfthrow"))
            && matches!(self.peek(1), Token::LParen)
        {
            self.advance(); // consume `cfthrow`
            self.consume(&Token::LParen)?;
            let arguments = self.parse_throw_call_arguments()?;
            self.consume(&Token::RParen)?;
            self.match_token(&Token::Semicolon);
            self.stmt_ends_before_semicolon = true; // Lucee: the call ends at `)`
            return Ok(self.build_throw_call(arguments, stmt_loc));
        }

        // `rethrow;` — the keyword statement. NOT `rethrow()`: Lucee rejects that
        // ("No matching function [RETHROW] found"), so `rethrow` followed by `(`
        // is deliberately left to the expression path, where it reports an
        // undefined function the same way.
        if self.check(&Token::Rethrow) && !matches!(self.peek(1), Token::LParen) && !self.keyword_is_identifier_use() {
            self.advance();
            self.match_token(&Token::Semicolon);
            return Ok(CfmlNode::Statement(Statement::Rethrow(stmt_loc)));
        }

        // `cfrethrow();` / `cfrethrow;` — the spellings Lucee DOES accept.
        // `rethrow` is a keyword here, so neither could resolve to anything and
        // both threw "Variable 'cfrethrow' is undefined", which reads like a
        // typo in user code rather than a missing script form (GH #357).
        if matches!(self.peek(0), Token::Identifier(ref s) if s.eq_ignore_ascii_case("cfrethrow"))
            && matches!(self.peek(1), Token::LParen | Token::Semicolon)
        {
            self.advance(); // cfrethrow
            if self.check(&Token::LParen) && matches!(self.peek(1), Token::RParen) {
                self.advance(); // (
                self.advance(); // )
            }
            self.match_token(&Token::Semicolon);
            return Ok(CfmlNode::Statement(Statement::Rethrow(stmt_loc)));
        }

        if self.match_stmt_keyword(&Token::Return) {
            return Ok(CfmlNode::Statement(Statement::Return(self.parse_return()?)));
        }

        if self.match_stmt_keyword(&Token::Break) {
            let label = self.parse_jump_label(stmt_loc)?;
            self.match_token(&Token::Semicolon);
            return Ok(CfmlNode::Statement(Statement::Break(Break {
                label,
                location: stmt_loc,
            })));
        }

        if self.match_stmt_keyword(&Token::Continue) {
            let label = self.parse_jump_label(stmt_loc)?;
            self.match_token(&Token::Semicolon);
            return Ok(CfmlNode::Statement(Statement::Continue(Continue {
                label,
                location: stmt_loc,
            })));
        }

        if self.match_stmt_keyword(&Token::Function) {
            return Ok(CfmlNode::Statement(Statement::FunctionDecl(Box::new(FunctionDecl {
                func: self.parse_function()?.build(),
            }))));
        }

        // Bare-typed top-level function: `struct function f() {...}` (no access
        // modifier). Lucee/ACF/BoxLang accept return-type annotations on
        // top-level cfscript functions exactly like component methods. Restrict
        // to plain Identifier so `component`/`interface` declaration branches
        // below still fire.
        if matches!(self.peek(0), Token::Identifier(_)) {
            let mut lookahead = 1;
            while matches!(self.peek(lookahead), Token::Dot) && matches!(self.peek(lookahead + 1), Token::Identifier(_)) {
                lookahead += 2;
            }
            if matches!(self.peek(lookahead), Token::Function) {
                // Keep the annotation: it was consumed and thrown away here, so
                // `numeric function f()` at page scope reported no returnType in
                // getMetadata() and had its return type unenforced — while the
                // same declaration inside a component, and the `public numeric
                // function f()` form, both carried it. (§29)
                let mut captured_rt = String::new();
                for _ in 0..lookahead {
                    // peek(0) each time — see the note in
                    // capture_dotted_return_type_before_function.
                    match self.peek(0).clone() {
                        Token::Dot => captured_rt.push('.'),
                        Token::Identifier(s) => captured_rt.push_str(&s),
                        _ => {}
                    }
                    self.advance();
                }
                self.advance(); // consume `function`
                let mut spec = self.parse_function()?;
                if spec.return_type.is_none() && !captured_rt.is_empty() {
                    spec.return_type = Some(captured_rt);
                }
                return Ok(CfmlNode::Statement(Statement::FunctionDecl(Box::new(FunctionDecl {
                    func: spec.build(),
                }))));
            }
        }

        // `component` is a SOFT keyword: it introduces a CFC only when it actually
        // begins a declaration (`component {`, `component Name ...`, `component
        // extends=...`, `component output="false" ...`). Used anywhere else — a
        // bare `component = x` assignment, `component.foo`, `component[1]`, or as
        // the `component` attribute of a script-statement cfinvoke — it is an
        // ordinary identifier and must fall through to expression parsing. This
        // matches Lucee/ACF/BoxLang, which all treat `component` as soft.
        //
        // `class` (BoxLang) is a synonym, and just as soft: `class = "x"` and
        // `class.foo` stay ordinary code. Either keyword may be preceded by the
        // modifiers `abstract` and `final` — `@abstract class Shape` reaches here
        // as `abstract class Shape`, because the lexer drops the `@`. They used
        // to parse as a separate expression statement and be thrown away, so
        // neither was ever enforced.
        let mut modifier_count = 0;
        while matches!(self.peek(modifier_count), Token::Abstract | Token::Final) {
            modifier_count += 1;
        }
        if self.is_class_keyword_at(modifier_count)
            && self.is_component_declaration_at(modifier_count)
        {
            let comp_doc_idx = self.current;
            if self.fn_body_depth > 0 {
                let at = self.current_location();
                return Err(ParseError {
                    message: "A class cannot be declared inside a function".to_string(),
                    line: at.start.line as usize,
                    column: at.start.column as usize,
                });
            }
            let mut modifiers: Vec<&'static str> = Vec::new();
            for _ in 0..modifier_count {
                modifiers.push(if matches!(self.peek(0), Token::Abstract) { "abstract" } else { "final" });
                self.advance();
            }
            self.advance(); // consume `component` / `class`
            let mut component = self.parse_component()?;
            for m in modifiers {
                if !component.metadata.iter().any(|(k, _)| k.eq_ignore_ascii_case(m)) {
                    component.metadata.push((m.to_string(), "true".to_string()));
                }
            }
            self.apply_doc_to_metadata(comp_doc_idx, &mut component.metadata);
            return Ok(CfmlNode::Statement(Statement::ComponentDecl(
                Box::new(ComponentDecl { component }),
            )));
        }

        if self.match_stmt_keyword(&Token::Interface) {
            return Ok(CfmlNode::Statement(Statement::InterfaceDecl(
                Box::new(InterfaceDecl {
                    interface: self.parse_interface()?,
                }),
            )));
        }

        // cfscript param statement: param name="varName" default="value";
        // or shorthand: param varName = defaultValue;  /  param type varName = defaultValue;
        // `param` is a SOFT keyword on Lucee/ACF/BoxLang: it only opens cfparam
        // when followed by another identifier-like token (the var name, a type,
        // or an attribute name like `name=`). Followed by `=`, `[`, `.`, `(`,
        // etc., it is an ordinary identifier — fall through to the expression
        // statement path. Wheels' vendor/wheels/public/helpers.cfm uses
        // `param` as a for-in loop var with `param['default'] = ...` in the body.
        if matches!(self.peek(0), Token::Param) && self.is_identifier_like_at(1) {
            self.advance(); // consume `param`
            return self.parse_param_statement(stmt_loc, false);
        }

        // `cfparam(name="x", default="y", type="…")` — the cf-prefixed function
        // call form of <cfparam>/`param name=…`. Lowers through the identical
        // param machinery (default-assign + type validation) so all three forms
        // stay in sync. Only the unambiguous `cf`-prefixed name is matched here;
        // bare `param(` stays an ordinary identifier (Wheels uses `param` as a
        // variable name).
        if matches!(self.peek(0), Token::Identifier(ref s) if s.eq_ignore_ascii_case("cfparam"))
            && matches!(self.peek(1), Token::LParen)
        {
            self.advance(); // consume `cfparam`
            self.consume(&Token::LParen)?;
            return self.parse_param_statement(stmt_loc, true);
        }

        // cfscript lock block: lock name="x" type="exclusive" timeout="5" { body }
        if self.match_stmt_keyword(&Token::Lock) {
            return self.parse_lock(stmt_loc);
        }

        // cfscript-statement `loop` form (the script equivalent of <cfloop> with
        // attributes): `loop query=q { … }`, `loop list="a,b" item="x" { … }`,
        // `loop array=[…] item="x" { … }`, `loop from=1 to=3 index="i" { … }`,
        // `loop times=3 { … }`, `loop condition="…" { … }`, `loop collection=…`.
        // Only fires when `loop` leads either a `{` body (infinite loop) or an
        // `attr=` pair, so `loop = 5;` (assignment) and `loop(…)` (call) are
        // untouched. (Issue #183 — blocks Preside SqlSchemaSynchronizer.)
        if matches!(self.peek(0), Token::Identifier(ref s) if s.eq_ignore_ascii_case("loop"))
            && (matches!(self.peek(1), Token::LBrace)
                || (self.is_identifier_like_at(1) && matches!(self.peek(2), Token::Equal)))
        {
            self.advance(); // consume `loop`
            return self.parse_script_loop(stmt_loc);
        }

        // `cfloop( … ){ … }` — the cf-prefixed paren-call body form (equivalent to
        // the `loop …` script statement above). `cfloop` is never a user function,
        // so the `(`/`{`/`attr=` lookahead is unambiguous. The lucee-spreadsheet
        // library (Preside asset manager) writes `cfloop( array=…, item=… ){ … }`.
        if matches!(self.peek(0), Token::Identifier(ref s) if s.eq_ignore_ascii_case("cfloop"))
            && (matches!(self.peek(1), Token::LParen | Token::LBrace)
                || (self.is_identifier_like_at(1) && matches!(self.peek(2), Token::Equal)))
        {
            self.advance(); // consume `cfloop`
            return self.parse_script_loop(stmt_loc);
        }

        if self.match_stmt_keyword(&Token::Include) {
            // Script include has two forms:
            //   include "path";                          (bare expression)
            //   include template="path" [attr=val ...];  (attribute form)
            // The attribute form must NOT be parsed as a plain expression, or
            // `template = <expr>` is read as an assignment to a variable named
            // `template` whose value never reaches the include — yielding an
            // empty path (Preside Router.cfc does `include template=ext.dir & "/x"`).
            let path = if self.is_identifier_like() && matches!(self.peek(1), Token::Equal) {
                let mut template_expr = None;
                while self.is_identifier_like() && matches!(self.peek(1), Token::Equal) {
                    let attr = self.extract_identifier()?.to_lowercase();
                    self.advance(); // consume '='
                    let val = self.parse_expression()?;
                    self.skip_attr_comma();
                    if attr == "template" {
                        template_expr = Some(val);
                    }
                    // Other attributes (e.g. runOnce) are accepted and ignored.
                }
                match template_expr {
                    Some(p) => p,
                    None => {
                        return Err(self.parse_error(
                            "cfinclude requires a 'template' attribute",
                        ))
                    }
                }
            } else {
                self.parse_expression()?
            };
            self.match_token(&Token::Semicolon);
            return Ok(CfmlNode::Statement(Statement::Include(Include {
                path,
                location: stmt_loc,
            })));
        }

        // `import` is a statement only when a path follows it; `import = 5`,
        // `import.x` and `import(...)` use it as an ordinary identifier, which
        // Lucee accepts (a soft keyword, like `include` above).
        if matches!(self.peek(0), Token::Import)
            && (matches!(self.peek(1), Token::String(_)) || self.is_identifier_like_at(1))
            && self.match_stmt_keyword(&Token::Import)
        {
            // `import "java.lang.String";` (quoted) and the bare dotted form
            // `import java.lang.String;` / `import com.foo.*;` / `import java:java.util.List;`
            // are the same statement on Lucee (GH #357).
            let path = if let Token::String(ref lit) = self.peek(0).clone() {
                self.advance();
                lit.clone()
            } else {
                self.parse_import_path()?
            };
            // `check` compares the variant only, so `match_token(Identifier("as"))`
            // swallowed ANY next identifier — fatal for a semicolon-less import
            // (Lucee ends the statement at the line feed).
            let alias = if self.peek_word(0, "as") && self.is_identifier_like_at(1) {
                self.advance();
                Some(self.extract_identifier()?)
            } else {
                None
            };
            self.match_token(&Token::Semicolon);
            return Ok(CfmlNode::Statement(Statement::Import(Import {
                path,
                alias,
                location: stmt_loc,
            })));
        }

        // `cfinclude( template=… )` / `include( template=… )` — the function-call
        // form of <cfinclude>. The statement form `include "x.cfm";` has always
        // worked, but the call form resolved to nothing and threw "Variable
        // 'cfinclude' is undefined" (GH #357). Lower it to the same
        // Statement::Include the statement form produces.
        if matches!(self.peek(0), Token::Identifier(ref s) if s.eq_ignore_ascii_case("cfinclude"))
            && matches!(self.peek(1), Token::LParen)
        {
            let saved = self.current;
            self.advance(); // cfinclude
            self.advance(); // (
            // Attributes only. The positional `cfinclude( "x.cfm" )` spelling is
            // deliberately NOT accepted: Lucee rejects it at PARSE time
            // ("Invalid Identifier … cannot be part of an identifier"), so
            // supporting it here would be the harmful direction of divergence —
            // code written against this engine failing only once deployed.
            let template = match self.parse_tag_call_attrs() {
                Ok(attrs) => attrs
                    .into_iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("template"))
                    .map(|(_, v)| v),
                Err(_) => None,
            };
            match template {
                Some(path) if self.match_token(&Token::RParen) => {
                    self.match_token(&Token::Semicolon);
                    return Ok(CfmlNode::Statement(Statement::Include(Include {
                        path,
                        location: stmt_loc,
                    })));
                }
                _ => {
                    self.current = saved;
                    return Err(self.parse_error("cfinclude requires a 'template' attribute"));
                }
            }
        }

        // `cfprocessingdirective( pageEncoding=… )` / `processingdirective … ;`
        // / `processingdirective suppressWhiteSpace=true { … }`. The call form
        // threw "Variable 'cfprocessingdirective' is undefined", and the bare
        // statement form parsed as an identifier plus an assignment — creating a
        // stray `pageencoding` variable and doing nothing (GH #357).
        //
        // Behaviour mirrors the angle-bracket tag exactly: `suppressWhiteSpace`
        // collapses the block's output; `pageEncoding` is accepted and ignored
        // (see docs/known-issues.md — the engine reads source as UTF-8).
        if matches!(self.peek(0), Token::Identifier(ref s)
            if s.eq_ignore_ascii_case("processingdirective")
                || s.eq_ignore_ascii_case("cfprocessingdirective"))
        {
            let paren_form = matches!(self.peek(1), Token::LParen);
            let bare_form = self.is_identifier_like_at(1) && matches!(self.peek(2), Token::Equal);
            if paren_form || bare_form {
                let saved = self.current;
                self.advance(); // tag name
                let mut attrs: Vec<(String, Expression)> = Vec::new();
                if paren_form {
                    self.advance(); // (
                    match self.parse_tag_call_attrs() {
                        Ok(a) => attrs = a,
                        Err(_) => self.current = saved,
                    }
                    if self.current != saved && !self.match_token(&Token::RParen) {
                        self.current = saved;
                    }
                } else {
                    while !self.check(&Token::LBrace)
                        && !self.check(&Token::Semicolon)
                        && !self.is_at_end()
                    {
                        if self.is_identifier_like() && matches!(self.peek(1), Token::Equal) {
                            let key = self.extract_identifier()?;
                            self.advance(); // consume '='
                            match self.parse_expression() {
                                Ok(v) => {
                                    attrs.push((key, v));
                                    self.skip_attr_comma();
                                }
                                Err(_) => break,
                            }
                        } else {
                            break;
                        }
                    }
                }
                if self.current != saved {
                    let suppress = attrs
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case("suppresswhitespace"))
                        .map(|(_, v)| match v {
                            Expression::Literal(Literal { value: LiteralValue::String(s), .. }) => {
                                matches!(s.to_lowercase().as_str(), "true" | "yes")
                            }
                            Expression::Literal(Literal { value: LiteralValue::Bool(b), .. }) => *b,
                            _ => false,
                        })
                        .unwrap_or(false);
                    let body = if self.check(&Token::LBrace) {
                        self.parse_block()?
                    } else {
                        self.match_token(&Token::Semicolon);
                        Vec::new()
                    };
                    if !suppress {
                        // No body, or a body to run verbatim.
                        return Ok(CfmlNode::Statement(Statement::Output(Output {
                            body,
                            location: stmt_loc,
                        })));
                    }
                    let call_with = |name: &str, arguments: Vec<Expression>| {
                        Expression::FunctionCall(Box::new(FunctionCall {
                            name: Box::new(Expression::Identifier(Identifier {
                                name: name.to_string(),
                                location: stmt_loc,
                            })),
                            arguments,
                            location: stmt_loc,
                        }))
                    };
                    let call = |name: &str| call_with(name, vec![]);
                    // The second argument, `true`, marks page output being rewritten, as in the tag
                    // form: a break/continue out of the body still writes it.
                    let keep = Expression::Literal(Literal { value: LiteralValue::Bool(true), location: stmt_loc });
                    let mut stmts = vec![Statement::Expression(ExpressionStatement {
                        expr: call_with("__cfsavecontent_start", vec![capture_key("cfprocessingdirective", stmt_loc), keep]),
                        location: stmt_loc,
                    })];
                    stmts.extend(body);
                    stmts.push(Statement::Expression(ExpressionStatement {
                        expr: Expression::FunctionCall(Box::new(FunctionCall {
                            name: Box::new(Expression::Identifier(Identifier {
                                name: "writeOutput".to_string(),
                                location: stmt_loc,
                            })),
                            arguments: vec![Expression::FunctionCall(Box::new(FunctionCall {
                                name: Box::new(Expression::Identifier(Identifier {
                                    name: "__cfprocessingdirective_collapse".to_string(),
                                    location: stmt_loc,
                                })),
                                arguments: vec![call("__cfsavecontent_end")],
                                location: stmt_loc,
                            }))],
                            location: stmt_loc,
                        })),
                        location: stmt_loc,
                    }));
                    return Ok(CfmlNode::Statement(Statement::Output(Output {
                        body: stmts,
                        location: stmt_loc,
                    })));
                }
            }
        }

        // Handle 'http url="..." method="..." result="..." { httpparam...; }' in CFScript
        if matches!(self.peek(0), Token::Identifier(ref s) if s.to_lowercase() == "http")
            && self.is_identifier_like_at(1)
            && matches!(self.peek(2), Token::Equal)
        {
            let http_start = self.current;
            self.advance(); // consume 'http'

            // Parse attributes: key=value pairs
            let mut attrs: Vec<(String, Expression)> = Vec::new();
            while !self.check(&Token::LBrace) && !self.check(&Token::Semicolon) && !self.is_at_end() {
                if self.is_identifier_like() && matches!(self.peek(1), Token::Equal) {
                    let attr_name = self.extract_identifier()?;
                    self.advance(); // consume =
                    let attr_value = self.parse_expression()?;
                    self.skip_attr_comma();
                    attrs.push((attr_name.to_lowercase(), attr_value));
                } else {
                    break;
                }
            }

            // A body block goes to the generic body-tag path further down
            // (`lower_script_body_tag("cfhttp", …)`), which parses it as ordinary
            // statements and collects each `httpparam` at RUNTIME. Scanning the
            // body here kept only the httpparam statements and skipped every other
            // token, so a `var`, loop or `if` around them never ran and a param
            // built from a loop variable threw "variable [KEY] doesn't exist"
            // (issue #55). Only the bodiless `http url=…;` form is handled here.
            if !self.check(&Token::LBrace) {
                self.match_token(&Token::Semicolon);

                // Build the struct argument for cfhttp({ url: ..., method: ... })
                let mut struct_pairs: Vec<(Expression, Expression)> = Vec::new();

                // Extract result var (default "cfhttp") and add remaining attrs
                let mut result_var = "cfhttp".to_string();
                for (name, value) in &attrs {
                    if name == "result" {
                        // Extract the string value for the result variable name
                        if let Expression::Literal(ref lit) = value {
                            if let LiteralValue::String(ref s) = lit.value {
                                result_var = s.clone();
                            }
                        } else if let Expression::Identifier(ref id) = value {
                            result_var = id.name.clone();
                        }
                    } else {
                        struct_pairs.push((
                            Expression::Literal(Literal {
                                value: LiteralValue::String(name.clone()),
                                location: stmt_loc.clone(),
                            }),
                            value.clone(),
                        ));
                    }
                }

                // Add default method if not specified
                let has_method = attrs.iter().any(|(n, _)| n == "method");
                if !has_method {
                    struct_pairs.push((
                        Expression::Literal(Literal {
                            value: LiteralValue::String("method".to_string()),
                            location: stmt_loc.clone(),
                        }),
                        Expression::Literal(Literal {
                            value: LiteralValue::String("GET".to_string()),
                            location: stmt_loc.clone(),
                        }),
                    ));
                }


                // Build: result_var = cfhttp({ ... });
                let cfhttp_call = Expression::FunctionCall(Box::new(FunctionCall {
                    name: Box::new(Expression::Identifier(Identifier {
                        name: "cfhttp".to_string(),
                        location: stmt_loc.clone(),
                    })),
                    arguments: vec![Expression::Struct(Struct {
                        pairs: struct_pairs,
                        ordered: false,
                        location: stmt_loc.clone(),
                    })],
                    location: stmt_loc.clone(),
                }));

                // `result="local.r"` names a SCOPED target. As a bare
                // AssignTarget::Variable the whole dotted string became one
                // identifier, so the struct was written to a variable literally
                // called "local.r" and `local.r` read back undefined — while the
                // function form `cfhttp(result="local.r")`, which resolves the
                // target at runtime, worked. Split it into struct accesses so both
                // spellings land in the same place (GH #341 census).
                let mut target = AssignTarget::Variable(result_var.clone());
                if result_var.contains('.') {
                    let mut parts = result_var.split('.');
                    let root = parts.next().unwrap_or_default().to_string();
                    let mut expr = Expression::Identifier(Identifier {
                        name: root,
                        location: stmt_loc.clone(),
                    });
                    let rest: Vec<&str> = parts.collect();
                    for (i, part) in rest.iter().enumerate() {
                        if i + 1 == rest.len() {
                            target = AssignTarget::StructAccess(
                                Box::new(expr.clone()),
                                part.to_string(),
                            );
                        } else {
                            expr = Expression::MemberAccess(Box::new(MemberAccess {
                                object: Box::new(expr),
                                member: part.to_string(),
                                null_safe: false,
                                location: stmt_loc.clone(),
                            }));
                        }
                    }
                }
                return Ok(CfmlNode::Statement(Statement::Assignment(Box::new(Assignment {
                    target,
                    value: cfhttp_call,
                    operator: AssignOp::Equal,
                    location: stmt_loc,
                    target_location: SourceLocation::SYNTHETIC,
                }))));
            }
            self.current = http_start;
        }

        // Handle 'cfinvoke'/'invoke' as a CFScript STATEMENT (the tag-in-script
        // form), e.g.
        //     cfinvoke component="Svc" method="m" returnvariable="r" arg=1;
        //     cfinvoke component=obj method="m" { invokeargument name="a" value=1; }
        // -> [<r> =] __cfinvoke(<component>, "<method>", <argStruct-or-collection>)
        // The function-CALL form `cfinvoke(component=...)` (peek(1) == LParen) is
        // NOT matched here and keeps parsing as an ordinary call. `component`,
        // `method`, etc. lex as keyword tokens, hence is_identifier_like_at.
        if matches!(self.peek(0), Token::Identifier(ref s)
                if s.eq_ignore_ascii_case("cfinvoke") || s.eq_ignore_ascii_case("invoke"))
            && self.is_identifier_like_at(1)
            && matches!(self.peek(2), Token::Equal)
        {
            self.advance(); // consume 'cfinvoke' / 'invoke'

            let mut component_expr: Option<Expression> = None;
            let mut method_expr: Option<Expression> = None;
            let mut return_var_expr: Option<Expression> = None;
            let mut arg_collection: Option<Expression> = None;
            let mut extra_pairs: Vec<(Expression, Expression)> = Vec::new();

            while !self.check(&Token::LBrace) && !self.check(&Token::Semicolon) && !self.is_at_end() {
                if self.is_identifier_like() && matches!(self.peek(1), Token::Equal) {
                    let key = self.extract_identifier()?.to_lowercase();
                    self.advance(); // consume =
                    let value = self.parse_expression()?;
                    self.skip_attr_comma();
                    match key.as_str() {
                        "component" => component_expr = Some(value),
                        "method" => method_expr = Some(value),
                        "returnvariable" => return_var_expr = Some(value),
                        "argumentcollection" => arg_collection = Some(value),
                        _ => extra_pairs.push((
                            Expression::Literal(Literal {
                                value: LiteralValue::String(key),
                                location: stmt_loc.clone(),
                            }),
                            value,
                        )),
                    }
                } else {
                    break;
                }
            }

            // Optional body of `invokeargument`/`cfinvokeargument name=.. value=..;`
            if self.check(&Token::LBrace) {
                self.advance(); // consume {
                while !self.check(&Token::RBrace) && !self.is_at_end() {
                    if matches!(self.peek(0), Token::Identifier(ref s)
                            if s.eq_ignore_ascii_case("invokeargument")
                                || s.eq_ignore_ascii_case("cfinvokeargument"))
                    {
                        self.advance(); // consume keyword
                        let mut arg_name: Option<Expression> = None;
                        let mut arg_value: Option<Expression> = None;
                        while !self.check(&Token::Semicolon) && !self.check(&Token::RBrace) && !self.is_at_end() {
                            if self.is_identifier_like() && matches!(self.peek(1), Token::Equal) {
                                let k = self.extract_identifier()?.to_lowercase();
                                self.advance(); // consume =
                                let v = self.parse_expression()?;
                                self.skip_attr_comma();
                                if k == "name" {
                                    arg_name = Some(v);
                                } else if k == "value" {
                                    arg_value = Some(v);
                                }
                            } else {
                                break;
                            }
                        }
                        self.match_token(&Token::Semicolon);
                        if let (Some(n), Some(v)) = (arg_name, arg_value) {
                            extra_pairs.push((n, v));
                        }
                    } else {
                        self.advance(); // skip unknown tokens inside the block
                    }
                }
                self.consume(&Token::RBrace)?;
            } else {
                self.match_token(&Token::Semicolon);
            }

            let str_lit = |s: &str| Expression::Literal(Literal {
                value: LiteralValue::String(s.to_string()),
                location: stmt_loc.clone(),
            });

            // Third arg: an explicit argumentcollection wins; otherwise a struct
            // of the remaining attributes + any invokeargument entries.
            let third_arg = arg_collection.unwrap_or_else(|| Expression::Struct(Struct {
                pairs: extra_pairs,
                ordered: false,
                location: stmt_loc.clone(),
            }));

            let call = Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(Expression::Identifier(Identifier {
                    name: "__cfinvoke".to_string(),
                    location: stmt_loc.clone(),
                })),
                arguments: vec![
                    component_expr.unwrap_or_else(|| str_lit("")),
                    method_expr.unwrap_or_else(|| str_lit("")),
                    third_arg,
                ],
                location: stmt_loc.clone(),
            }));

            // Bind the result if a returnVariable was given.
            return Ok(self.bind_invoke_result(call, return_var_expr, stmt_loc));
        }

        // Handle CFScript tag-as-statement syntax: keyword attr=value attr=value;
        // content type="..."; → __cfcontent({...})
        // header name="..." value="..."; → __cfheader({...})
        // location url="..."; → __cflocation({...})
        // setting requesttimeout="..."; → __cfsetting({...})
        // cookie name="..." value="..."; → __cfcookie({...})
        // log text="..." type="..."; → __cflog({...})
        // dbinfo type="version" name="info" datasource="..."; → cfdbinfo({...})
        //   (the VM intercept binds the result query to the `name` variable via
        //    pending_result_writeback, exactly like the cfdbinfo(...)/<cfdbinfo>
        //    forms — issue #172).
        // Function form of a tag the engine does not implement:
        // `cfpdf( action="merge", destination=out ) { pdfparam source=f; }` or
        // without the block. Only the `cf`-prefixed spelling — a bare `pdf(…)`
        // is an ordinary function call — and only for names on the
        // unsupported list, with every argument named, so a user function that
        // happens to share the name is never hijacked by a positional call.
        if let Token::Identifier(ref s) = self.peek(0) {
            let lower = s.to_lowercase();
            if let Some(bare) = lower.strip_prefix("cf") {
                if is_tag_statement_name(bare)
                    && matches!(self.peek(1), Token::LParen)
                    && (matches!(self.peek(2), Token::RParen)
                        || (self.is_identifier_like_at(2) && matches!(self.peek(3), Token::Equal)))
                {
                    let bare = bare.to_string();
                    let saved = self.current;
                    self.advance(); // cfX
                    self.advance(); // (
                    match self.parse_tag_call_attrs() {
                        Ok(attrs) if self.match_token(&Token::RParen) => {
                            let attrs: Vec<(String, Expression)> = attrs.into_iter().map(|(k, v)| (k.to_lowercase(), v)).collect();
                            let body = if self.check(&Token::LBrace) {
                                Some(self.parse_block()?)
                            } else {
                                self.match_token(&Token::Semicolon);
                                None
                            };
                            self.note_tag(&bare, Lowering::Extension { has_body: body.is_some() }, self.stmt_start_tok + 1, &attrs, true);
                            return Ok(Self::ext_tag_statement(&bare, attrs, body, stmt_loc));
                        }
                        _ => self.current = saved,
                    }
                }
            }
        }

        // Statement ("migration") form of tags in cfscript — `tag attr="v" …;`.
        // Recognized for any supported tag with OR without the `cf` prefix, and
        // only when the tag keyword is immediately followed by `attr=` so it can
        // never shadow a normal expression or assignment. All forms lower to the
        // SAME call the function form `cfTag(attr=…)` produces, so both share one
        // tested code path (struct-bundling + result write-back) in the VM —
        // this is what keeps the two syntaxes from drifting out of sync.
        {
            // How each tag lowers:
            //   StructArg(fn) → fn({ attrs })          (VM intercept takes one struct)
            //   NamedCall(fn) → fn(attr=…, …)          (flows through is_tag_call_builtin)
            //   Dump          → writeDump(attr=…, …)
            //   Extension     → __cftag_start("x", { attrs }, hasBody) [body] __cftag_end()
            enum TagStmt {
                StructArg(&'static str),
                NamedCall(&'static str),
                Dump,
                /// A tag the engine does not implement, resolved at run time
                /// against the tags extensions provide (GH #560). Carries the
                /// bare (un-prefixed) tag name.
                Extension(String),
            }
            let strategy = if let Token::Identifier(ref s) = self.peek(0) {
                let lower = s.to_lowercase();
                // Accept the tag name with or without the `cf` prefix.
                let bare = lower.strip_prefix("cf").unwrap_or(lower.as_str());
                match bare {
                    "content" => Some(TagStmt::StructArg("__cfcontent")),
                    "application" => Some(TagStmt::StructArg("__cfapplication")),
                    "header" => Some(TagStmt::StructArg("__cfheader")),
                    "flush" => Some(TagStmt::StructArg("__cfflush")),
                    "location" => Some(TagStmt::StructArg("__cflocation")),
                    "setting" => Some(TagStmt::StructArg("__cfsetting")),
                    "cookie" => Some(TagStmt::StructArg("__cfcookie")),
                    "log" => Some(TagStmt::StructArg("__cflog")),
                    "htmlhead" => Some(TagStmt::StructArg("__cfhtmlhead")),
                    "htmlbody" => Some(TagStmt::StructArg("__cfhtmlbody")),
                    "dbinfo" => Some(TagStmt::StructArg("cfdbinfo")),
                    // Script-form `module template="x" …;` / `module
                    // attributeCollection=args;` — the CFScript equivalent of
                    // <cfmodule>. Lowers to __cfmodule({attrs}); the VM extracts
                    // template/name (possibly from attributeCollection) at runtime
                    // and runs it through the same custom-tag machinery as the tag
                    // form. Without this the statement silently parsed as a bare
                    // `module` identifier + `template=…` assignment and rendered
                    // nothing — Preside renders every view via
                    // `module attributeCollection=…`, so every view came out empty.
                    "module" => Some(TagStmt::StructArg("__cfmodule")),
                    // Script-form `execute name=… arguments=… variable=…;`.
                    // Preside's VipsImageSizingService._exec() is written this
                    // way; without it the statement parsed as a bare `execute`
                    // identifier plus an `name=…` assignment, so nothing was
                    // ever spawned, nothing was written to `variable`, and
                    // nothing was raised (GH #355). The intercept resolves a
                    // STRING `variable` to a caller-scope write-back target,
                    // which is what tells it apart from the tag lowering's
                    // `variable: true` capture flag.
                    "execute" => Some(TagStmt::StructArg("__cfexecute")),
                    // `exit method="exittemplate";` was parsed as a bare `exit`
                    // identifier plus an assignment, so the template ran on —
                    // a silent no-op of a CONTROL-FLOW tag, the worst shape of
                    // the GH #355 class.
                    "exit" => Some(TagStmt::StructArg("__cfexit")),
                    // `image action="info" source=… structname="rv";` silently
                    // set nothing. It routes to the same `cfimage` intercept the
                    // function form already used, so the write-back target
                    // (structname/name) comes from tag_call_writeback_attr.
                    // NB `http` is NOT here: it has its own dedicated statement
                    // path further up (it has to collect `httpparam` children),
                    // and that path runs first, so an entry here would be dead.
                    "image" => Some(TagStmt::NamedCall("cfimage")),
                    "directory" => Some(TagStmt::NamedCall("cfdirectory")),
                    "file" => Some(TagStmt::NamedCall("cffile")),
                    "zip" => Some(TagStmt::NamedCall("cfzip")),
                    "dump" => Some(TagStmt::Dump),
                    // `admin action="…" returnVariable="x";` — Lucee's
                    // Administrator API tag in statement form. Shimmed onto the
                    // engine's own configuration (see `intercepts_admin.rs`);
                    // before that it parsed as a bare `admin` identifier plus a
                    // run of assignments, so Preside's env-injected datasource
                    // registration did nothing and said nothing.
                    "admin" => Some(TagStmt::NamedCall("cfadmin")),
                    // Every CFML tag we do NOT implement, so its statement form
                    // REFUSES exactly as its tag form already does. Lucee accepts
                    // `tag attr=…;` in script for any tag, so this shape is real
                    // code, not a typo — and without an arm here it parsed as a
                    // bare identifier plus a run of assignments: no error, no
                    // effect, and the attribute names left behind as variables in
                    // the caller's scope. That is the GH #355 class, and it is
                    // how `admin action="updateDatasource" …;` (Preside's
                    // env-injected datasource setup) did nothing at all while
                    // reporting success.
                    //
                    // The list is measured, not guessed: every name here throws
                    // "Tag <cfX> is not implemented" in TAG form today. Implement
                    // one and you must delete it from here — the two lists are
                    // asserted disjoint by
                    // `tests/core/test_script_tag_statement_refusals.cfm`.
                    _ if is_tag_statement_name(bare) => {
                        Some(TagStmt::Extension(bare.to_string()))
                    }
                    _ => None,
                }
            } else {
                None
            };
            if let Some(strategy) = strategy {
                if let TagStmt::Extension(ref bare) = strategy {
                    // `documentsection { … }`: a body and no attributes, valid
                    // on Lucee. An identifier followed by `{` is not otherwise a
                    // statement, so no expression is shadowed.
                    if matches!(self.peek(1), Token::LBrace) {
                        self.advance(); // consume the tag keyword
                        let body = self.parse_block()?;
                        // Recorded like the forms with attributes, so astFromString reports the tag
                        // the source wrote and not the lowering.
                        self.note_tag(bare, Lowering::Extension { has_body: true }, self.stmt_start_tok + 1, &[], false);
                        return Ok(Self::ext_tag_statement(bare, Vec::new(), Some(body), stmt_loc));
                    }
                    // `cfdocument( format="pdf" ) { … }`: the function form with
                    // a body. Without a body the call stays on the expression
                    // path, as before.
                    let prefixed = matches!(self.peek(0), Token::Identifier(ref s)
                        if s.len() > 2 && s[..2].eq_ignore_ascii_case("cf"));
                    if prefixed && matches!(self.peek(1), Token::LParen) {
                        let saved = self.current;
                        self.advance(); // consume the tag keyword
                        self.advance(); // consume `(`
                        if let Ok(attrs) = self.parse_tag_call_attrs() {
                            if self.match_token(&Token::RParen) && self.check(&Token::LBrace) {
                                let body = self.parse_block()?;
                                let attrs =
                                    attrs.into_iter().map(|(k, v)| (k.to_lowercase(), v)).collect();
                                return Ok(Self::ext_tag_statement(bare, attrs, Some(body), stmt_loc));
                            }
                        }
                        self.current = saved;
                    }
                }
                if self.is_identifier_like_at(1) && matches!(self.peek(2), Token::Equal) {
                    self.advance(); // consume the tag keyword
                    let mut attrs: Vec<(String, Expression)> = Vec::new();
                    while !self.check(&Token::Semicolon) && !self.is_at_end() {
                        if self.is_identifier_like() && matches!(self.peek(1), Token::Equal) {
                            let attr_name = self.extract_identifier()?.to_lowercase();
                            self.advance(); // consume =
                            let attr_value = self.parse_expression()?;
                            self.skip_attr_comma();
                            attrs.push((attr_name, attr_value));
                        } else {
                            break;
                        }
                    }
                    if let TagStmt::Extension(bare) = strategy {
                        // The block form, `document format="pdf" { … }`, takes
                        // a body; the statement form ends at the `;`.
                        let body = if self.check(&Token::LBrace) {
                            Some(self.parse_block()?)
                        } else {
                            self.match_token(&Token::Semicolon);
                            None
                        };
                        self.note_tag(&bare, Lowering::Extension { has_body: body.is_some() }, self.stmt_start_tok + 1, &attrs, false);
                        return Ok(Self::ext_tag_statement(&bare, attrs, body, stmt_loc));
                    }
                    self.match_token(&Token::Semicolon);
                    if script_tag::recording() {
                        let tag = self.stmt_keyword();
                        self.note_tag(&tag, Lowering::Bodyless, self.stmt_start_tok + 1, &attrs, false);
                    }

                    let (func_name, arguments) = match strategy {
                        TagStmt::Extension(_) => unreachable!("handled above"),
                        TagStmt::StructArg(func) => {
                            let pairs = attrs
                                .into_iter()
                                .map(|(k, v)| {
                                    (
                                        Expression::Literal(Literal {
                                            value: LiteralValue::String(k),
                                            location: stmt_loc.clone(),
                                        }),
                                        v,
                                    )
                                })
                                .collect();
                            (
                                func,
                                vec![Expression::Struct(Struct {
                                    pairs,
                                    ordered: false,
                                    location: stmt_loc.clone(),
                                })],
                            )
                        }
                        TagStmt::NamedCall(_) | TagStmt::Dump => {
                            let func = match strategy {
                                TagStmt::NamedCall(f) => f,
                                _ => "writeDump",
                            };
                            let args = attrs
                                .into_iter()
                                .map(|(k, v)| {
                                    Expression::NamedArgument(Box::new(NamedArgument {
                                        name: k,
                                        value: Box::new(v),
                                        location: stmt_loc.clone(),
                                    }))
                                })
                                .collect();
                            (func, args)
                        }
                    };

                    let call = Expression::FunctionCall(Box::new(FunctionCall {
                        name: Box::new(Expression::Identifier(Identifier {
                            name: func_name.to_string(),
                            location: stmt_loc.clone(),
                        })),
                        arguments,
                        location: stmt_loc.clone(),
                    }));
                    return Ok(CfmlNode::Statement(Statement::Expression(ExpressionStatement {
                        expr: call,
                        location: stmt_loc,
                    })));
                }
            }
        }

        // Handle 'thread name="..." action="run" { body }' in CFScript, in all
        // four spellings Lucee accepts: with or without the `cf` prefix, and
        // with the attributes either space-separated or parenthesised —
        // `cfthread( name="t" ) { … }` used to be a parse error (GH #357).
        let thread_name_here = matches!(self.peek(0), Token::Identifier(ref s)
            if s.eq_ignore_ascii_case("thread") || s.eq_ignore_ascii_case("cfthread"));
        let thread_paren_form = thread_name_here && matches!(self.peek(1), Token::LParen);
        // `thread { … }` with no attributes at all (GH #572) is valid on Lucee.
        // It used to fall through to the expression path, which read the body
        // as a struct literal and failed at the first `;`. A variable named
        // `thread` followed by `{` is not a valid statement, so nothing is lost.
        let thread_bare_body = thread_name_here && matches!(self.peek(1), Token::LBrace);
        if thread_name_here
            && (thread_paren_form
                || thread_bare_body
                || (self.is_identifier_like_at(1) && matches!(self.peek(2), Token::Equal)))
        {
            let thread_saved = self.current;
            self.advance(); // consume 'thread' / 'cfthread'
            let mut attrs: Vec<(String, Expression)> = Vec::new();
            if thread_paren_form {
                self.advance(); // consume '('
                match self.parse_tag_call_attrs() {
                    Ok(a) => attrs = a.into_iter().map(|(k, v)| (k.to_lowercase(), v)).collect(),
                    // Not a tag call after all (e.g. a variable holding a
                    // closure, called as `thread( x )`) — rewind and let the
                    // ordinary expression path have it.
                    Err(_) => { self.current = thread_saved; attrs.clear(); }
                }
                if self.current != thread_saved && !self.match_token(&Token::RParen) {
                    self.current = thread_saved;
                    attrs.clear();
                }
            } else {
                while !self.check(&Token::LBrace) && !self.check(&Token::Semicolon) && !self.is_at_end() {
                    if self.is_identifier_like() && matches!(self.peek(1), Token::Equal) {
                        let attr_name = self.extract_identifier()?;
                        self.advance(); // consume =
                        let attr_value = self.parse_expression()?;
                        self.skip_attr_comma();
                        attrs.push((attr_name.to_lowercase(), attr_value));
                    } else {
                        break;
                    }
                }
            }
            if self.current == thread_saved {
                // Rewound above — fall through to the generic statement paths.
            } else {

            // Extract name and action
            let thread_name = attrs.iter()
                .find(|(k, _)| k == "name")
                .map(|(_, v)| v.clone())
                // "" = unnamed: __cfthread_run generates a unique name (GH #572).
                .unwrap_or(Expression::Literal(Literal {
                    value: LiteralValue::String(String::new()),
                    location: stmt_loc.clone(),
                }));
            let action = attrs.iter()
                .find(|(k, _)| k == "action")
                .and_then(|(_, v)| if let Expression::Literal(ref lit) = v {
                    if let LiteralValue::String(ref s) = lit.value { Some(s.to_lowercase()) } else { None }
                } else { None })
                .unwrap_or_else(|| "run".to_string());
            
            // For join action without an explicit name, use "" (join all)
            let thread_name_for_join = if action == "join" && !attrs.iter().any(|(k, _)| k == "name") {
                Expression::Literal(Literal {
                    value: LiteralValue::String("".to_string()),
                    location: stmt_loc.clone(),
                })
            } else {
                thread_name.clone()
            };

            match action.as_str() {
                "run" => {
                    // Parse body block
                    let body = self.parse_block()?;
                    self.note_tag("thread", Lowering::ThreadRun, self.stmt_start_tok + 1, &attrs, thread_paren_form);
                    // → __cfthread_run(name, function() { body } [, {custom attrs}])
                    let closure = Expression::Closure(Box::new(Closure {
                        params: vec![],
                        body,
                        location: stmt_loc.clone(),
                        metadata: Vec::new(),
                        arrow: false,
                    }));
                    // Every attribute except the reserved control ones becomes the
                    // thread's `attributes` scope, bound from the parent at spawn —
                    // matching the tag form (tag_parser.rs). Without this, a
                    // script-form `thread ... svc="#obj#" { attributes.svc.foo() }`
                    // saw `attributes` undefined inside the body (GH #234).
                    let attr_pairs: Vec<(Expression, Expression)> = attrs
                        .iter()
                        .filter(|(k, _)| {
                            !matches!(k.as_str(), "action" | "name" | "priority" | "timeout")
                        })
                        .map(|(k, v)| {
                            (
                                Expression::Literal(Literal {
                                    value: LiteralValue::String(k.clone()),
                                    location: stmt_loc.clone(),
                                }),
                                v.clone(),
                            )
                        })
                        .collect();
                    let priority = attrs
                        .iter()
                        .find(|(k, _)| k == "priority")
                        .map(|(_, v)| v.clone());
                    let mut arguments = vec![thread_name, closure];
                    // `priority` is the 4th argument; an empty struct holds the
                    // attributes slot (the VM reads it as "no attributes").
                    if !attr_pairs.is_empty() || priority.is_some() {
                        arguments.push(Expression::Struct(Struct {
                            pairs: attr_pairs,
                            ordered: false,
                            location: stmt_loc.clone(),
                        }));
                    }
                    if let Some(p) = priority {
                        arguments.push(p);
                    }
                    let call = Expression::FunctionCall(Box::new(FunctionCall {
                        name: Box::new(Expression::Identifier(Identifier {
                            name: "__cfthread_run".to_string(),
                            location: stmt_loc.clone(),
                        })),
                        arguments,
                        location: stmt_loc.clone(),
                    }));
                    return Ok(CfmlNode::Statement(Statement::Expression(ExpressionStatement {
                        expr: call,
                        location: stmt_loc,
                    })));
                }
                "join" => {
                    self.match_token(&Token::Semicolon);
                    self.note_tag("thread", Lowering::Bodyless, self.stmt_start_tok + 1, &attrs, thread_paren_form);
                    let timeout = attrs.iter()
                        .find(|(k, _)| k == "timeout")
                        .map(|(_, v)| v.clone())
                        .unwrap_or(Expression::Literal(Literal {
                            value: LiteralValue::Int(0),
                            location: stmt_loc.clone(),
                        }));
                    let call = Expression::FunctionCall(Box::new(FunctionCall {
                        name: Box::new(Expression::Identifier(Identifier {
                            name: "__cfthread_join".to_string(),
                            location: stmt_loc.clone(),
                        })),
                        arguments: vec![thread_name_for_join, timeout],
                        location: stmt_loc.clone(),
                    }));
                    return Ok(CfmlNode::Statement(Statement::Expression(ExpressionStatement {
                        expr: call,
                        location: stmt_loc,
                    })));
                }
                "terminate" => {
                    self.match_token(&Token::Semicolon);
                    self.note_tag("thread", Lowering::Bodyless, self.stmt_start_tok + 1, &attrs, thread_paren_form);
                    let call = Expression::FunctionCall(Box::new(FunctionCall {
                        name: Box::new(Expression::Identifier(Identifier {
                            name: "__cfthread_terminate".to_string(),
                            location: stmt_loc.clone(),
                        })),
                        arguments: vec![thread_name],
                        location: stmt_loc.clone(),
                    }));
                    return Ok(CfmlNode::Statement(Statement::Expression(ExpressionStatement {
                        expr: call,
                        location: stmt_loc,
                    })));
                }
                _ => {
                    self.match_token(&Token::Semicolon);
                }
            }
            }
        }

        // Handle 'savecontent variable="varname" { body }' in CFScript
        if matches!(self.peek(0), Token::Identifier(ref s) if s.to_lowercase() == "savecontent") && !self.keyword_is_identifier_use() {
            self.advance(); // consume 'savecontent'
            // Parse attributes: variable = "name"
            let mut var_target =
                AssignTarget::Variable("__savecontent_result".to_string());
            // Without `variable=` the capture goes to a frame-local temp
            // (`Statement::Var`), never an unscoped name that lands in a shared
            // component's `variables` (GH #493 audit).
            let mut explicit_target = false;
            let mut written: Vec<(String, Expression)> = Vec::new();
            while !self.check(&Token::LBrace) && !self.is_at_end() {
                if self.is_identifier_like() && matches!(self.peek(1), Token::Equal) {
                    let attr_name = self.extract_identifier()?;
                    self.advance(); // consume =
                    let attr_value = self.parse_expression()?;
                    self.skip_attr_comma();
                    if script_tag::recording() {
                        written.push((attr_name.clone(), attr_value.clone()));
                    }
                    if attr_name.to_lowercase() == "variable" {
                        explicit_target = true;
                        // The variable= target may be unqualified ("cap"), scope-
                        // qualified ("local.cap" → a MemberAccess expr), or a string
                        // literal ("variables.cap"). Lower each to a proper
                        // AssignTarget so the capture lands in the right scope.
                        var_target = match attr_value {
                            Expression::Literal(ref lit) => {
                                if let LiteralValue::String(ref s) = lit.value {
                                    self.assign_target_from_dotted(s, stmt_loc.clone())
                                } else {
                                    self.expression_to_assign_target(&attr_value)?
                                }
                            }
                            _ => self.expression_to_assign_target(&attr_value)?,
                        };
                    }
                } else {
                    break;
                }
            }
            // Parse body block
            let body = self.parse_block()?;
            self.note_tag("savecontent", Lowering::Savecontent, self.stmt_start_tok + 1, &written, false);
            // Convert to: __cfsavecontent_start(); body; varname = __cfsavecontent_end();
            let mut stmts = Vec::new();
            stmts.push(Statement::Expression(ExpressionStatement {
                expr: Expression::FunctionCall(Box::new(FunctionCall {
                    name: Box::new(Expression::Identifier(Identifier {
                        name: "__cfsavecontent_start".to_string(),
                        location: stmt_loc.clone(),
                    })),
                    arguments: vec![capture_key("cfsavecontent", stmt_loc.clone())],
                    location: stmt_loc.clone(),
                })),
                location: stmt_loc.clone(),
            }));
            stmts.extend(body);
            let end_call = Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(Expression::Identifier(Identifier {
                    name: "__cfsavecontent_end".to_string(),
                    location: stmt_loc.clone(),
                })),
                arguments: vec![],
                location: stmt_loc.clone(),
            }));
            stmts.push(if explicit_target {
                Statement::Assignment(Box::new(Assignment {
                    target: var_target,
                    value: end_call,
                    operator: AssignOp::Equal,
                    location: stmt_loc.clone(),
                    target_location: SourceLocation::SYNTHETIC,
                }))
            } else {
                Statement::Var(Var {
                    name: "__savecontent_result".to_string(),
                    value: Some(end_call),
                    location: stmt_loc.clone(),
                })
            });
            return Ok(CfmlNode::Statement(Statement::Output(Output {
                body: stmts,
                location: stmt_loc,
            })));
        }

        // Handle bare `silent { body }` keyword form in CFScript (script
        // equivalent of <cfsilent>). Lower to a savecontent capture whose
        // result is discarded — suppressing the body's output. Only treat as a
        // block when an LBrace immediately follows, so `silent = x;`,
        // `silent.foo`, `silent()` etc. stay ordinary identifiers.
        if matches!(self.peek(0), Token::Identifier(ref s) if s.eq_ignore_ascii_case("silent"))
            && matches!(self.peek(1), Token::LBrace)
        {
            self.advance(); // consume 'silent'
            let body = self.parse_block()?;
            let mut stmts = Vec::new();
            stmts.push(Statement::Expression(ExpressionStatement {
                expr: Expression::FunctionCall(Box::new(FunctionCall {
                    name: Box::new(Expression::Identifier(Identifier {
                        name: "__cfsavecontent_start".to_string(),
                        location: stmt_loc.clone(),
                    })),
                    arguments: vec![capture_key("cfsilent", stmt_loc.clone())],
                    location: stmt_loc.clone(),
                })),
                location: stmt_loc.clone(),
            }));
            stmts.extend(body);
            // Discard the captured output (no assignment).
            stmts.push(Statement::Expression(ExpressionStatement {
                expr: Expression::FunctionCall(Box::new(FunctionCall {
                    name: Box::new(Expression::Identifier(Identifier {
                        name: "__cfsavecontent_end".to_string(),
                        location: stmt_loc.clone(),
                    })),
                    arguments: vec![],
                    location: stmt_loc.clone(),
                })),
                location: stmt_loc.clone(),
            }));
            return Ok(CfmlNode::Statement(Statement::Output(Output {
                body: stmts,
                location: stmt_loc,
            })));
        }

        // Handle script-call-with-body forms for body-block tags:
        //   cfsavecontent(variable="x") { body }
        //   cflock(name="x", type="exclusive", timeout=10) { body }
        //   cftransaction(...) { body }
        //   cfmail(to="...", from="...", subject="...") { body }
        // Plus the bare `transaction { body }` keyword form.
        // These lower to the same bytecode as the angle-bracket tag forms.
        if let Token::Identifier(ref nm) = self.peek(0).clone() {
            let nlow = nm.to_lowercase();
            // Lucee's rule is that the `cf` prefix is optional in script and the
            // attributes may be parenthesised OR space-separated. Only the
            // cf-prefixed parenthesised spelling was accepted here, so
            // `mail to="a@b.c" … { … }` was a parse error (GH #357).
            let body_tag = match nlow.strip_prefix("cf").unwrap_or(nlow.as_str()) {
                "savecontent" => Some("cfsavecontent"),
                "lock" => Some("cflock"),
                "transaction" => Some("cftransaction"),
                "mail" => Some("cfmail"),
                "query" => Some("cfquery"),
                "http" => Some("cfhttp"),
                // Body forms whose bodies carry CHILD TAGS:
                //   cfzip( file=… ) { cfzipparam( source=… ); }
                //   cfinvoke( component=…, method=… ) { cfinvokeArgument( name=…, value=… ); }
                // Both are ordinary calls without a `{ … }` block, and the
                // recogniser below rewinds when there is none, so the plain
                // `cfzip(…)` / `invoke(obj,"m",args)` call forms are untouched.
                "zip" => Some("cfzip"),
                "invoke" => Some("cfinvoke"),
                //   storedproc procedure=… datasource=… { procparam cfsqltype=… value=…; }
                // Same child-tag shape; `procparam`/`procresult` below append to
                // the array this seeds (GH #485).
                "storedproc" => Some("cfstoredproc"),
                _ => None,
            };
            if let Some(canonical) = body_tag {
                let paren_form = matches!(self.peek(1), Token::LParen);
                let bare_form =
                    self.is_identifier_like_at(1) && matches!(self.peek(2), Token::Equal);
                if paren_form || bare_form {
                    let saved = self.current;
                    self.advance(); // tag name
                    let mut attrs: Vec<(String, Expression)> = Vec::new();
                    if paren_form {
                        self.advance(); // (
                        match self.parse_tag_call_attrs() {
                            Ok(a) => attrs = a,
                            Err(_) => self.current = saved,
                        }
                        if self.current != saved && !self.match_token(&Token::RParen) {
                            self.current = saved;
                        }
                    } else {
                        while !self.check(&Token::LBrace)
                            && !self.check(&Token::Semicolon)
                            && !self.is_at_end()
                        {
                            if self.is_tag_attr_key_at(0) && matches!(self.peek(1), Token::Equal) {
                                let key = self.extract_tag_attr_key()?;
                                self.advance(); // consume '='
                                match self.parse_expression() {
                                    Ok(v) => {
                                        attrs.push((key, v));
                                        self.skip_attr_comma();
                                    }
                                    Err(_) => break,
                                }
                            } else {
                                break;
                            }
                        }
                    }
                    // A body block is what makes this a tag rather than an
                    // ordinary call or assignment; without one, rewind so the
                    // generic statement paths see exactly what they saw before.
                    if self.current != saved && self.check(&Token::LBrace) {
                        let body = self.parse_block()?;
                        match canonical {
                            "cflock" => self.note_tag("lock", Lowering::Lock, self.stmt_start_tok + 1, &attrs, paren_form),
                            "cfsavecontent" => self.note_tag("savecontent", Lowering::Savecontent, self.stmt_start_tok + 1, &attrs, paren_form),
                            _ => {}
                        }
                        return Ok(self.lower_script_body_tag(canonical, attrs, body, stmt_loc));
                    }
                    self.current = saved;
                }
            }
            // `transaction { body }` (bare) or `transaction action="begin" { body }`
            // (with space-separated tag attributes). Lucee/Adobe CF/BoxLang accept
            // both. The attribute form mirrors the angle-bracket `<cftransaction
            // action="...">` tag and lowers to the same start/commit/rollback shape.
            if nlow == "transaction"
                && (matches!(self.peek(1), Token::LBrace)
                    || (self.is_identifier_like_at(1) && matches!(self.peek(2), Token::Equal)))
            {
                let saved = self.current;
                self.advance(); // consume 'transaction'
                let mut attrs: Vec<(String, Expression)> = Vec::new();
                while self.is_identifier_like() && matches!(self.peek(1), Token::Equal) {
                    let key = self.extract_identifier()?;
                    self.advance(); // consume =
                    match self.parse_expression() {
                        Ok(v) => {
                            attrs.push((key, v));
                            self.skip_attr_comma();
                        }
                        Err(_) => break,
                    }
                }
                if self.check(&Token::LBrace) {
                    let body = self.parse_block()?;
                    return Ok(self.lower_script_body_tag("cftransaction", attrs, body, stmt_loc));
                }
                // Body-less statement form (no `{`):
                //   transaction action="commit" | "rollback" | "setsavepoint" [savepoint="x"];
                //                                   → __cftransaction_action(action, savepoint)
                //   transaction action="begin";  /  transaction isolation="…";
                //                                   → __cftransaction_action("begin", "")
                // A non-literal action is dispatched at run time by the same call.
                // A bodyless BEGIN is an empty block on Lucee 7.1.2 — it opens no
                // transaction (probed: isWithinTransaction() stays false and the
                // statements after it autocommit), as `<cftransaction action="begin" />`
                // already was here. Until v0.751 it opened a real transaction
                // that nothing paired with a commit. Wheels migration templates
                // emit the commit/rollback forms, so without this they failed with
                // `transaction is undefined`.
                if !attrs.is_empty() {
                    self.match_token(&Token::Semicolon); // optional trailing ;
                    let action_call = Self::transaction_action_call(&attrs, stmt_loc).unwrap_or_else(|| {
                        let begin_attrs = [(
                            "action".to_string(),
                            Expression::Literal(Literal {
                                value: LiteralValue::String("begin".to_string()),
                                location: stmt_loc,
                            }),
                        )];
                        Self::transaction_action_call_unchecked(&begin_attrs, stmt_loc)
                    });
                    return Ok(CfmlNode::Statement(action_call));
                }
                // No attributes and no body — restore and fall through.
                self.current = saved;
            }
            // cfhttpparam(name=…, value=…, type=…) statement → appends to the
            // runtime params array a surrounding script cfhttp(){ } block set up.
            // Mirrors the tag preprocessor's <cfhttpparam> → arrayAppend lowering,
            // so params declared inside control flow (for/if) in a cfhttp body are
            // collected at runtime (issue #55). Outside a cfhttp block,
            // __cfhttp_params is undefined — exactly as the tag form behaves.
            if nlow == "cfhttpparam" && matches!(self.peek(1), Token::LParen) {
                let saved = self.current;
                self.advance(); // cfhttpparam
                self.advance(); // (
                let attrs = match self.parse_tag_call_attrs() {
                    Ok(a) => a,
                    Err(_) => { self.current = saved; Vec::new() }
                };
                if self.current != saved && self.check(&Token::RParen) {
                    self.advance(); // )
                    self.match_token(&Token::Semicolon); // optional trailing ;
                    let param_struct = Expression::Struct(Struct {
                        pairs: attrs.iter().map(|(k, v)| (
                            Expression::Literal(Literal {
                                value: LiteralValue::String(k.clone()),
                                location: stmt_loc,
                            }),
                            v.clone(),
                        )).collect(),
                        ordered: false,
                        location: stmt_loc,
                    });
                    return Ok(CfmlNode::Statement(Statement::Expression(ExpressionStatement {
                        expr: Expression::FunctionCall(Box::new(FunctionCall {
                            name: Box::new(Expression::Identifier(Identifier {
                                name: "arrayAppend".to_string(),
                                location: stmt_loc,
                            })),
                            arguments: vec![
                                Expression::Identifier(Identifier {
                                    name: "__cfhttp_params".to_string(),
                                    location: stmt_loc,
                                }),
                                param_struct,
                            ],
                            location: stmt_loc,
                        })),
                        location: stmt_loc,
                    })));
                }
                self.current = saved;
            }
            // Bare-attribute `httpparam type="header" name=… value=…;` (or
            // `cfhttpparam …;`) in a script `http … { }` body: the same runtime
            // append as the parenthesised form above, so it runs in statement
            // order, inside for/if, and sees the body's own `var`s.
            if (nlow == "httpparam" || nlow == "cfhttpparam")
                && self.is_identifier_like_at(1)
                && matches!(self.peek(2), Token::Equal)
            {
                self.advance(); // httpparam
                let mut pairs: Vec<(Expression, Expression)> = Vec::new();
                while !self.check(&Token::Semicolon) && !self.check(&Token::RBrace) && !self.is_at_end() {
                    if self.is_identifier_like() && matches!(self.peek(1), Token::Equal) {
                        let pname = self.extract_identifier()?;
                        self.advance(); // =
                        let pvalue = self.parse_expression()?;
                        self.skip_attr_comma();
                        pairs.push((
                            Expression::Literal(Literal {
                                value: LiteralValue::String(pname.to_lowercase()),
                                location: stmt_loc,
                            }),
                            pvalue,
                        ));
                    } else {
                        break;
                    }
                }
                self.match_token(&Token::Semicolon);
                return Ok(CfmlNode::Statement(Statement::Expression(ExpressionStatement {
                    expr: Expression::FunctionCall(Box::new(FunctionCall {
                        name: Box::new(Expression::Identifier(Identifier {
                            name: "arrayAppend".to_string(),
                            location: stmt_loc,
                        })),
                        arguments: vec![
                            Expression::Identifier(Identifier {
                                name: "__cfhttp_params".to_string(),
                                location: stmt_loc,
                            }),
                            Expression::Struct(Struct { pairs, ordered: false, location: stmt_loc }),
                        ],
                        location: stmt_loc,
                    })),
                    location: stmt_loc,
                })));
            }
            // `procparam cfsqltype="char" value=x null=false;` (or the
            // parenthesised / cf-prefixed spellings) inside a script
            // `storedproc … { }` body: appends to the array the parent seeds, at
            // RUNTIME, so a param inside `if`/`for` is seen (GH #485). Mirrors
            // `httpparam` above; `null` is a legal attribute name here, hence
            // `extract_tag_attr_key`.
            if (nlow == "procparam" || nlow == "cfprocparam")
                && ((self.is_tag_attr_key_at(1) && matches!(self.peek(2), Token::Equal))
                    || matches!(self.peek(1), Token::LParen))
            {
                let paren = matches!(self.peek(1), Token::LParen);
                self.advance(); // procparam
                if paren {
                    self.advance(); // (
                }
                let mut pairs: Vec<(Expression, Expression)> = Vec::new();
                while !self.check(&Token::Semicolon)
                    && !self.check(&Token::RBrace)
                    && !self.check(&Token::RParen)
                    && !self.is_at_end()
                {
                    if self.is_tag_attr_key_at(0) && matches!(self.peek(1), Token::Equal) {
                        let pname = self.extract_tag_attr_key()?;
                        self.advance(); // =
                        let pvalue = self.parse_expression()?;
                        self.skip_attr_comma();
                        pairs.push((
                            Expression::Literal(Literal {
                                value: LiteralValue::String(pname.to_lowercase()),
                                location: stmt_loc,
                            }),
                            pvalue,
                        ));
                        if paren {
                            self.match_token(&Token::Comma);
                        }
                    } else {
                        break;
                    }
                }
                if paren {
                    self.match_token(&Token::RParen);
                }
                self.match_token(&Token::Semicolon);
                // Always carry a `value`, so `procparam null=true;` with none is
                // still read as a parameter struct (and bound as NULL).
                if !pairs.iter().any(|(k, _)| matches!(k, Expression::Literal(Literal { value: LiteralValue::String(n), .. }) if n == "value")) {
                    pairs.push((
                        Expression::Literal(Literal { value: LiteralValue::String("value".into()), location: stmt_loc }),
                        Expression::Literal(Literal { value: LiteralValue::String(String::new()), location: stmt_loc }),
                    ));
                }
                return Ok(CfmlNode::Statement(Statement::Expression(ExpressionStatement {
                    expr: Expression::FunctionCall(Box::new(FunctionCall {
                        name: Box::new(Expression::Identifier(Identifier {
                            name: "arrayAppend".to_string(),
                            location: stmt_loc,
                        })),
                        arguments: vec![
                            Expression::Identifier(Identifier {
                                name: "__cfproc_params".to_string(),
                                location: stmt_loc,
                            }),
                            Expression::Struct(Struct { pairs, ordered: false, location: stmt_loc }),
                        ],
                        location: stmt_loc,
                    })),
                    location: stmt_loc,
                })));
            }
            // `procresult name="rs";` names the variable the result lands in. It
            // carries that name to the enclosing `storedproc` lowering as a
            // marker assignment, which the parent lifts out and removes — the
            // name has to be known at COMPILE time to be an assignment target.
            if (nlow == "procresult" || nlow == "cfprocresult")
                && ((self.is_tag_attr_key_at(1) && matches!(self.peek(2), Token::Equal))
                    || matches!(self.peek(1), Token::LParen))
            {
                let paren = matches!(self.peek(1), Token::LParen);
                self.advance(); // procresult
                if paren {
                    self.advance(); // (
                }
                let mut name_expr: Option<Expression> = None;
                let mut set_expr: Option<Expression> = None;
                let mut maxrows_expr: Option<Expression> = None;
                while !self.check(&Token::Semicolon)
                    && !self.check(&Token::RBrace)
                    && !self.check(&Token::RParen)
                    && !self.is_at_end()
                {
                    if self.is_tag_attr_key_at(0) && matches!(self.peek(1), Token::Equal) {
                        let pname = self.extract_tag_attr_key()?;
                        self.advance(); // =
                        let pvalue = self.parse_expression()?;
                        self.skip_attr_comma();
                        if pname.eq_ignore_ascii_case("name") {
                            name_expr = Some(pvalue);
                        } else if pname.eq_ignore_ascii_case("resultset") {
                            set_expr = Some(pvalue);
                        } else if pname.eq_ignore_ascii_case("maxrows") {
                            maxrows_expr = Some(pvalue);
                        }
                        if paren {
                            self.match_token(&Token::Comma);
                        }
                    } else {
                        break;
                    }
                }
                if paren {
                    self.match_token(&Token::RParen);
                }
                self.match_token(&Token::Semicolon);
                // The marker carries [name, resultSet, maxRows]; resultSet
                // defaults to 1, maxRows to -1 (no limit).
                let marker = Expression::Array(Array {
                    elements: vec![
                        name_expr.unwrap_or(Expression::Literal(Literal {
                            value: LiteralValue::String(String::new()),
                            location: stmt_loc,
                        })),
                        set_expr.unwrap_or(Expression::Literal(Literal {
                            value: LiteralValue::Int(1),
                            location: stmt_loc,
                        })),
                        maxrows_expr.unwrap_or(Expression::Literal(Literal {
                            value: LiteralValue::Int(-1),
                            location: stmt_loc,
                        })),
                    ],
                    location: stmt_loc,
                });
                return Ok(CfmlNode::Statement(Statement::Assignment(Box::new(Assignment {
                    target: AssignTarget::Variable(PROC_RESULT_MARKER.to_string()),
                    value: marker,
                    operator: AssignOp::Equal,
                    location: stmt_loc,
                    target_location: SourceLocation::SYNTHETIC,
                }))));
            }
            // cfzipparam(source=…, prefix=…, …) → appends to the runtime array
            // that the surrounding script `cfzip(){ }` (or the <cfzip> tag body)
            // seeds, exactly like cfhttpparam. Collecting at RUNTIME rather than
            // at parse time is what lets params sit inside `if`/`for` in the body.
            if nlow == "cfzipparam" && matches!(self.peek(1), Token::LParen) {
                let saved = self.current;
                self.advance(); // cfzipparam
                self.advance(); // (
                let attrs = match self.parse_tag_call_attrs() {
                    Ok(a) => a,
                    Err(_) => { self.current = saved; Vec::new() }
                };
                if self.current != saved && self.check(&Token::RParen) {
                    self.advance(); // )
                    self.match_token(&Token::Semicolon);
                    let param_struct = Expression::Struct(Struct {
                        pairs: attrs.iter().map(|(k, v)| (
                            Expression::Literal(Literal {
                                value: LiteralValue::String(k.to_lowercase()),
                                location: stmt_loc,
                            }),
                            v.clone(),
                        )).collect(),
                        ordered: false,
                        location: stmt_loc,
                    });
                    return Ok(CfmlNode::Statement(Statement::Expression(ExpressionStatement {
                        expr: Expression::FunctionCall(Box::new(FunctionCall {
                            name: Box::new(Expression::Identifier(Identifier {
                                name: "arrayAppend".to_string(),
                                location: stmt_loc,
                            })),
                            arguments: vec![
                                Expression::Identifier(Identifier {
                                    name: "__cfzip_params".to_string(),
                                    location: stmt_loc,
                                }),
                                param_struct,
                            ],
                            location: stmt_loc,
                        })),
                        location: stmt_loc,
                    })));
                }
                self.current = saved;
            }
            // cfinvokeArgument(name=…, value=…) → adds one entry to the runtime
            // argument struct the surrounding script `cfinvoke(){ }` seeds. (The
            // BARE-attribute spelling inside a bare-attribute cfinvoke body is
            // collected at parse time further up; this is the parenthesised child
            // tag, which is what Lucee compiles inside a cfscript block.)
            if (nlow == "cfinvokeargument" || nlow == "invokeargument")
                && matches!(self.peek(1), Token::LParen)
            {
                let saved = self.current;
                self.advance(); // cfinvokeargument
                self.advance(); // (
                let attrs = match self.parse_tag_call_attrs() {
                    Ok(a) => a,
                    Err(_) => { self.current = saved; Vec::new() }
                };
                if self.current != saved && self.check(&Token::RParen) {
                    self.advance(); // )
                    self.match_token(&Token::Semicolon);
                    let pick = |want: &str| attrs.iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(want))
                        .map(|(_, v)| v.clone());
                    if let (Some(n), Some(v)) = (pick("name"), pick("value")) {
                        return Ok(CfmlNode::Statement(Statement::Expression(ExpressionStatement {
                            expr: Expression::FunctionCall(Box::new(FunctionCall {
                                name: Box::new(Expression::Identifier(Identifier {
                                    name: "structInsert".to_string(),
                                    location: stmt_loc,
                                })),
                                arguments: vec![
                                    Expression::Identifier(Identifier {
                                        name: "__cfinvoke_args".to_string(),
                                        location: stmt_loc,
                                    }),
                                    n,
                                    v,
                                    Expression::Literal(Literal {
                                        value: LiteralValue::Bool(true),
                                        location: stmt_loc,
                                    }),
                                ],
                                location: stmt_loc,
                            })),
                            location: stmt_loc,
                        })));
                    }
                }
                self.current = saved;
            }
            // cfmailpart(type="text") { body } / cfmailparam(name=…, value=…)
            // statement forms inside a script cfmail(){ } block. They mirror the
            // <cfmailpart>/<cfmailparam> child tags: cfmailpart captures its own
            // body via a nested savecontent and appends {attrs, body} to the
            // runtime __cfmail_parts array; cfmailparam appends {attrs} to
            // __cfmail_params. The surrounding script cfmail(){ } lowering seeds
            // both arrays and forwards them to __cfmail. Wheels' Global.cfc
            // $mail() emits these in script form for every multipart email, so
            // without this the whole file fails to PARSE (issue: PR #138).
            if nlow == "cfmailpart" && matches!(self.peek(1), Token::LParen) {
                let saved = self.current;
                self.advance(); // cfmailpart
                self.advance(); // (
                let attrs = match self.parse_tag_call_attrs() {
                    Ok(a) => a,
                    Err(_) => { self.current = saved; Vec::new() }
                };
                if self.current != saved && self.check(&Token::RParen) {
                    self.advance(); // )
                    if self.check(&Token::LBrace) {
                        let body = self.parse_block()?;
                        return Ok(self.lower_script_mailpart(attrs, body, stmt_loc));
                    } else {
                        self.match_token(&Token::Semicolon);
                        return Ok(self.lower_script_mailpart(attrs, Vec::new(), stmt_loc));
                    }
                }
                self.current = saved;
            }
            if nlow == "cfmailparam" && matches!(self.peek(1), Token::LParen) {
                let saved = self.current;
                self.advance(); // cfmailparam
                self.advance(); // (
                let attrs = match self.parse_tag_call_attrs() {
                    Ok(a) => a,
                    Err(_) => { self.current = saved; Vec::new() }
                };
                if self.current != saved && self.check(&Token::RParen) {
                    self.advance(); // )
                    self.match_token(&Token::Semicolon); // optional trailing ;
                    let param_struct = self.attrs_to_struct_literal(&attrs, stmt_loc);
                    return Ok(self.array_append_stmt("__cfmail_params", param_struct, stmt_loc));
                }
                self.current = saved;
            }
        }

        // Handle 'abort' keyword as __cfabort() call.
        // `abort` is a SOFT keyword: it may also be used as an ordinary
        // identifier (variable name, member/index target, or function call).
        // Only treat it as the abort statement when the following token does
        // NOT make it an identifier usage — otherwise `abort = "x"`,
        // `abort.y`, `abort[1]`, `abort(...)` would be silently swallowed as
        // an abort. (Masa CMS's setup cleanIni() uses a local `var abort`.)
        if matches!(self.peek(0), Token::Identifier(ref s) if s.to_lowercase() == "abort")
            && !matches!(
                self.peek(1),
                Token::Equal
                    | Token::PlusEqual
                    | Token::MinusEqual
                    | Token::StarEqual
                    | Token::SlashEqual
                    | Token::AmpEqual
                    | Token::PercentEqual
                    | Token::Dot
                    | Token::QuestionDot
                    | Token::LBracket
                    | Token::LParen
            )
        {
            self.advance(); // consume 'abort'
            let semi = self.match_token(&Token::Semicolon);
            // Lucee's extent for `abort;` is the `;` alone (no attributes to start at).
            let at = if semi { self.previous().location.start } else { self.stmt_start.start };
            self.note_tag_at("abort", Lowering::Bodyless, at, Vec::new());
            // Build a function call expression to __cfabort()
            let abort_call = Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(Expression::Identifier(Identifier {
                    name: "__cfabort".to_string(),
                    location: stmt_loc.clone(),
                })),
                arguments: vec![],
                location: stmt_loc.clone(),
            }));
            return Ok(CfmlNode::Statement(Statement::Expression(ExpressionStatement {
                expr: abort_call,
                location: stmt_loc,
            })));
        }

        // A bare `exit;` is <cfexit> with the default method (exittag). The
        // `exit method=…;` form is handled with the other tag statements above;
        // without this arm the bare form parsed as a lone `exit` identifier and
        // the template ran on. Like `abort`, `exit` is a soft keyword, so it is
        // only the statement when nothing follows it but the end of the
        // statement or block.
        if matches!(self.peek(0), Token::Identifier(ref s) if s.eq_ignore_ascii_case("exit"))
            && matches!(self.peek(1), Token::Semicolon | Token::RBrace | Token::Eof)
        {
            self.advance(); // consume 'exit'
            let semi = self.match_token(&Token::Semicolon);
            let at = if semi { self.previous().location.start } else { self.stmt_start.start };
            self.note_tag_at("exit", Lowering::Bodyless, at, Vec::new());
            let exit_call = Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(Expression::Identifier(Identifier {
                    name: "__cfexit".to_string(),
                    location: stmt_loc.clone(),
                })),
                arguments: vec![],
                location: stmt_loc.clone(),
            }));
            return Ok(CfmlNode::Statement(Statement::Expression(ExpressionStatement {
                expr: exit_call,
                location: stmt_loc,
            })));
        }

        // The empty statement: `;` where a statement is due (`abstract function f();`,
        // `if (x) ;`) is not an expression with a missing operand.
        if self.match_token(&Token::Semicolon) {
            return Ok(CfmlNode::Statement(Statement::Expression(ExpressionStatement {
                expr: Expression::Empty,
                location: stmt_loc,
            })));
        }

        // Expression statement (may be assignment)
        self.stmt_lhs = true;
        let expr = self.parse_expression()?;

        // Check for compound assignment on expressions
        if let Some(assign_op) = self.check_assignment_op() {
            self.advance(); // consume the operator
            let value = self.parse_expression()?;
            self.match_token(&Token::Semicolon);
            self.stmt_ends_before_semicolon = true;

            let target = self.expression_to_assign_target(&expr)?;
            return Ok(CfmlNode::Statement(Statement::Assignment(Box::new(Assignment {
                target,
                value,
                operator: assign_op,
                location: stmt_loc,
                target_location: expr.location(),
            }))));
        }

        // Check for postfix ++ / --
        if self.match_token(&Token::PlusPlus) || self.match_token(&Token::MinusMinus) {
            let op = match self.previous().token {
                Token::PlusPlus => PostfixOpType::Increment,
                _ => PostfixOpType::Decrement,
            };
            let postfix_loc = self.span_from(stmt_loc);
            self.match_token(&Token::Semicolon);
            self.stmt_ends_before_semicolon = true;
            return Ok(CfmlNode::Statement(Statement::Expression(
                ExpressionStatement {
                    expr: Expression::PostfixOp(Box::new(PostfixOp {
                        operand: Box::new(expr),
                        operator: op,
                        location: postfix_loc,
                    })),
                    location: stmt_loc,
                },
            )));
        }

        self.match_token(&Token::Semicolon);
        self.stmt_ends_before_semicolon = true;

        Ok(CfmlNode::Statement(Statement::Expression(
            ExpressionStatement {
                expr,
                location: stmt_loc,
            },
        )))
    }

    /// `var x = 1;` is an expression statement (it ends before its `;`); `var x;`
    /// has no expression, and Lucee's extent keeps the `;`.
    fn var_ends_before_semicolon(st: &Statement) -> bool {
        matches!(st, Statement::Var(v) if v.value.is_some())
    }

    fn check_assignment_op(&self) -> Option<AssignOp> {
        match self.peek(0) {
            Token::PlusEqual => Some(AssignOp::PlusEqual),
            Token::MinusEqual => Some(AssignOp::MinusEqual),
            Token::StarEqual => Some(AssignOp::StarEqual),
            Token::SlashEqual => Some(AssignOp::SlashEqual),
            Token::AmpEqual => Some(AssignOp::ConcatEqual),
            Token::PercentEqual => Some(AssignOp::PercentEqual),
            _ => None,
        }
    }

    /// Map a compound-assignment operator token to the binary op it applies, for
    /// desugaring `lhs OP= rhs` into `lhs = (lhs OP rhs)` (used in the
    /// for-increment clause, which is parsed as an expression).
    fn compound_assign_binop(&self) -> Option<BinaryOpType> {
        match self.peek(0) {
            Token::PlusEqual => Some(BinaryOpType::Add),
            Token::MinusEqual => Some(BinaryOpType::Sub),
            Token::StarEqual => Some(BinaryOpType::Mul),
            Token::SlashEqual => Some(BinaryOpType::Div),
            Token::PercentEqual => Some(BinaryOpType::Mod),
            Token::AmpEqual => Some(BinaryOpType::Concat),
            _ => None,
        }
    }

    /// Turn a STATIC cfinvoke `returnVariable` name ("msg", "local.rv",
    /// "variables.x") into an assignable lvalue expression by sub-parsing it, so
    /// the normal assignment path handles scope prefixes and dotted paths. Returns
    /// None if the name doesn't parse to a simple lvalue (Identifier / member /
    /// index access), in which case the caller falls back to setVariable.
    fn returnvar_lvalue(&self, name: &str, at: SourceLocation) -> Option<Expression> {
        let mut sub = Parser::new(format!("{}{};", Self::mark_at(&at, Self::inside_quotes(&at, name)), name));
        let program = sub.parse().ok()?;
        let expr = program.statements.into_iter().find_map(|node| match node {
            CfmlNode::Statement(Statement::Expression(es)) => Some(es.expr),
            CfmlNode::Expression(e) => Some(e),
            _ => None,
        })?;
        match expr {
            Expression::Identifier(_)
            | Expression::MemberAccess(_)
            | Expression::ArrayAccess(_) => Some(expr),
            _ => None,
        }
    }

    /// A source mark that makes the positions of the text it precedes the ones it
    /// has in the file: counting resumes `shift` characters into `at` (frozen
    /// where the lexer was frozen, as in generated code).
    fn mark_at(at: &SourceLocation, shift: usize) -> String {
        let mode = if at.start.offset == at.end.offset { 'F' } else { 'R' };
        format!(
            "{}{}{}:{}:{}{}",
            cfml_source::marks::MARK_START,
            mode,
            at.start.line.max(1),
            at.start.column.max(1) as usize + shift,
            at.start.offset as usize + shift,
            cfml_source::marks::MARK_END
        )
    }

    /// 1 when `at` is a quoted string holding `text` (the text starts after the
    /// quote), 0 when it is the text itself (an identifier).
    fn inside_quotes(at: &SourceLocation, text: &str) -> usize {
        let width = (at.end.offset - at.start.offset.min(at.end.offset)) as usize;
        usize::from(width > text.chars().count())
    }

    /// The assignment target `expr` names, when it names one.
    pub fn assign_target_of(expr: &Expression) -> Option<AssignTarget> {
        match expr {
            Expression::Identifier(id) => Some(AssignTarget::Variable(id.name.clone())),
            Expression::ArrayAccess(acc) => Some(AssignTarget::ArrayAccess(acc.array.clone(), acc.index.clone())),
            Expression::MemberAccess(acc) => Some(AssignTarget::StructAccess(acc.object.clone(), acc.member.clone())),
            _ => None,
        }
    }

    fn expression_to_assign_target(&self, expr: &Expression) -> Result<AssignTarget, ParseError> {
        match expr {
            Expression::Identifier(id) => Ok(AssignTarget::Variable(id.name.clone())),
            Expression::ArrayAccess(acc) => Ok(AssignTarget::ArrayAccess(
                acc.array.clone(),
                acc.index.clone(),
            )),
            Expression::MemberAccess(acc) => {
                Ok(AssignTarget::StructAccess(acc.object.clone(), acc.member.clone()))
            }
            _ => Err(self.parse_error("Invalid assignment target")),
        }
    }

    fn parse_access_modifier(&mut self) -> AccessModifier {
        let tok = self.advance().token.clone();
        match tok {
            Token::Public => AccessModifier::Public,
            Token::Private => AccessModifier::Private,
            Token::Remote => AccessModifier::Remote,
            Token::Package => AccessModifier::Package,
            _ => AccessModifier::Public,
        }
    }

    fn parse_var(&mut self) -> Result<Statement, ParseError> {
        let loc = self.current_location();
        // `var` was already consumed, so the next token is unambiguously the
        // variable name. Lucee/ACF/BoxLang accept ANY keyword there (`var catch`,
        // `var type`, `var switch`, …); Preside's ErrorLogService uses
        // `var catch = arguments.error`. Use the permissive property-name
        // extractor (identifiers + soft keywords + all reserved words).
        let mut name = self.extract_property_name()?;
        // CFML allows dotted var declarations like: var local.x = 1
        while self.match_token(&Token::Dot) {
            let part = self.extract_property_name()?;
            name.push('.');
            name.push_str(&part);
        }

        // `var m[ key ] = value` — a subscripted (or further member-chained)
        // target, NOT a bare declaration. Preside's Renderer builds its
        // view-mapping struct with exactly this idiom (`var mappings[ mapping ] =
        // …` inside a loop). It must write into the EXISTING local struct via an
        // indexed assignment; treating it as `var m` (declaration) re-declared and
        // wiped `m` every iteration, leaving the map empty — the cause of every
        // Preside front-end view resolving to /app/views and 404ing. Lower to an
        // indexed assignment on `local.<name>` (var semantics: force local, don't
        // clobber). Lucee accepts and honours this form.
        if self.check(&Token::LBracket) {
            return self.parse_var_indexed_assignment(name, loc);
        }

        let value = if self.match_token(&Token::Equal) {
            Some(self.parse_expression()?)
        } else {
            None
        };

        self.match_token(&Token::Semicolon);

        Ok(Statement::Var(Var {
            name,
            value,
            location: loc,
        }))
    }

    /// Lower `var <name>[ idx ]… = value` to an indexed assignment on
    /// `local.<name>` (a bare name is scoped local per `var` semantics; an
    /// explicitly-scoped/dotted name keeps its own path). See `parse_var`.
    fn parse_var_indexed_assignment(
        &mut self,
        name: String,
        loc: SourceLocation,
    ) -> Result<Statement, ParseError> {
        let full = if name.contains('.') { name } else { format!("local.{}", name) };
        let mut parts = full.split('.');
        let root = parts.next().unwrap_or("").to_string();
        let mut expr = Expression::Identifier(Identifier { name: root, location: loc.clone() });
        for part in parts {
            expr = Expression::MemberAccess(Box::new(MemberAccess {
                object: Box::new(expr),
                member: part.to_string(),
                null_safe: false,
                location: loc.clone(),
            }));
        }
        // Consume the postfix subscript / member chain: `[ expr ]` and `.member`.
        loop {
            if self.match_token(&Token::LBracket) {
                let index = self.parse_expression()?;
                self.consume(&Token::RBracket)?;
                expr = Expression::ArrayAccess(Box::new(ArrayAccess {
                    array: Box::new(expr),
                    index: Box::new(index),
                    location: loc.clone(),
                }));
            } else if self.match_token(&Token::Dot) {
                let member = self.extract_property_name()?;
                expr = Expression::MemberAccess(Box::new(MemberAccess {
                    object: Box::new(expr),
                    member,
                    null_safe: false,
                    location: loc.clone(),
                }));
            } else {
                break;
            }
        }
        // Assignment: plain `=` or a compound op. A bare `var m[k];` (no `=`) is
        // degenerate — emit the access as an expression statement so it doesn't error.
        let op = if self.check(&Token::Equal) {
            self.advance();
            Some(AssignOp::Equal)
        } else if let Some(o) = self.check_assignment_op() {
            self.advance();
            Some(o)
        } else {
            None
        };
        if let Some(operator) = op {
            let value = self.parse_expression()?;
            self.match_token(&Token::Semicolon);
            let target = self.expression_to_assign_target(&expr)?;
            return Ok(Statement::Assignment(Box::new(Assignment {
                target,
                value,
                operator,
                location: loc,
                target_location: SourceLocation::SYNTHETIC,
            })));
        }
        self.match_token(&Token::Semicolon);
        Ok(Statement::Expression(ExpressionStatement { expr, location: loc }))
    }

    fn parse_if(&mut self) -> Result<If, ParseError> {
        // The `if` keyword was just consumed; the statement starts there.
        let loc = if self.current > 0 { self.tokens[self.current - 1].location } else { self.current_location() };
        self.consume(&Token::LParen)?;
        let condition = self.parse_expression()?;
        self.consume(&Token::RParen)?;

        let then_branch = if self.check(&Token::LBrace) {
            self.parse_block()?
        } else {
            // Single statement without braces
            let stmt = self.parse_statement()?;
            if let CfmlNode::Statement(s) = stmt {
                vec![s]
            } else {
                Vec::new()
            }
        };

        let mut else_if = Vec::new();
        let mut else_branch = None;
        let mut else_location = None;

        // Handle any interleaving of `else if`, `else elseif`, standalone
        // `elseif` (one keyword, no leading `else`), and a terminal `else`.
        // A single unified loop is needed because a standalone `elseif` may be
        // FOLLOWED by an `else` (Lucee accepts `if{} elseif{} else{}`); two
        // separate loops (one for `else…`, one for `elseif`) stranded that
        // trailing `else` → "Expected RBrace" (Preside emailCenter/Layouts.cfc).
        let parse_branch_body = |p: &mut Self| -> Result<Vec<Statement>, ParseError> {
            if p.check(&Token::LBrace) {
                p.parse_block()
            } else {
                let stmt = p.parse_statement()?;
                Ok(if let CfmlNode::Statement(s) = stmt { vec![s] } else { Vec::new() })
            }
        };
        loop {
            let arm_loc = self.current_location();
            if self.match_token(&Token::ElseIf) {
                // standalone `elseif (…) {…}`
                self.consume(&Token::LParen)?;
                let cond = self.parse_expression()?;
                self.consume(&Token::RParen)?;
                let body = parse_branch_body(self)?;
                let location = self.span_from(arm_loc);
                else_if.push(ElseIf { condition: cond, body, location, if_location: arm_loc });
            } else if self.match_token(&Token::Else) {
                // The condition belongs to the `if` keyword, whatever sits between it and
                // the `else` (a comment, a line break): that is the line it is reported at.
                let if_loc = self.current_location();
                if self.match_token(&Token::If) || self.match_token(&Token::ElseIf) {
                    // `else if (…)` / `else elseif (…)`
                    self.consume(&Token::LParen)?;
                    let cond = self.parse_expression()?;
                    self.consume(&Token::RParen)?;
                    let body = parse_branch_body(self)?;
                    let location = self.span_from(arm_loc);
                    else_if.push(ElseIf { condition: cond, body, location, if_location: if_loc });
                } else {
                    // terminal `else`
                    else_branch = Some(parse_branch_body(self)?);
                    else_location = Some(self.span_from(arm_loc));
                    break;
                }
            } else {
                break;
            }
        }

        Ok(If {
            condition,
            then_branch,
            else_if,
            else_branch,
            else_location,
            generated: false,
            location: loc,
        })
    }

    /// True when the tokens ahead are `ident (.name | [expr])* in` with at
    /// least one `[...]` segment — the bracket form of a for-in loop variable.
    fn for_in_bracket_target_ahead(&self) -> bool {
        let mut la = 0;
        if !(self.is_property_name_at(la) || matches!(self.peek(la), Token::This)) {
            return false;
        }
        la += 1;
        let mut saw_bracket = false;
        loop {
            if matches!(self.peek(la), Token::Dot) && self.is_property_name_at(la + 1) {
                la += 2;
            } else if matches!(self.peek(la), Token::LBracket) {
                let mut depth = 0usize;
                loop {
                    match self.peek(la) {
                        Token::LBracket => depth += 1,
                        Token::RBracket => {
                            depth -= 1;
                            if depth == 0 {
                                la += 1;
                                break;
                            }
                        }
                        Token::Eof => return false,
                        _ => {}
                    }
                    la += 1;
                }
                saw_bracket = true;
            } else {
                break;
            }
        }
        saw_bracket && matches!(self.peek(la), Token::In)
    }

    fn parse_for_statement(&mut self) -> Result<CfmlNode, ParseError> {
        let loc = self.pending_location();
        self.consume(&Token::LParen)?;
        let init_start = self.current_location();

        // Check for for-in: for (var x in collection) or for (x in collection)
        let has_var = self.match_token(&Token::Var);

        // Lookahead to detect for-in: scan past a (possibly dotted) identifier to find 'in'
        {
            let mut la = 0;
            // First token must be an identifier, keyword or `this`
            // (Wheels-style `for (this.x.y in arr)` writes through the
            // component instance — Lucee/ACF/BoxLang all accept it.)
            //
            // The loop variable accepts the FULL keyword set (`is_property_name_at`,
            // not `is_identifier_like_at`): Lucee lets any reserved word name a
            // loop variable, and real code does it — Preside app services iterate
            // `for( var case in caseQuery )`. The position is unambiguous because
            // the lookahead only commits once it sees `in`, so a classic
            // `for( var i = 0; ... )` is unaffected. Rejecting `case` here did not
            // report a syntax error: it fell through to the classic-for parse,
            // which failed on the `in`, and the resulting parse error was then
            // swallowed by `getComponentMetaData` (returning `{}`), surfacing much
            // later as ColdBox throwing "Variable 'name' is undefined".
            let is_ident_start =
                self.is_property_name_at(la) || matches!(self.peek(la), Token::This);
            if is_ident_start {
                la += 1;
                // Skip dotted parts: .ident .ident ... — keyword-like member
                // names (package, default, ...) are valid here, so reuse the
                // canonical member-name check.
                while matches!(self.peek(la), Token::Dot)
                    && self.is_property_name_at(la + 1)
                {
                    la += 2;
                }
                if matches!(self.peek(la), Token::In) {
                    // It's a for-in loop — consume the dotted name
                    let mut name = if matches!(self.peek(0), Token::This) {
                        self.advance();
                        "this".to_string()
                    } else {
                        self.extract_property_name()?
                    };
                    while self.match_token(&Token::Dot) {
                        let part = self.extract_property_name()?;
                        name.push('.');
                        name.push_str(&part);
                    }
                    self.advance(); // consume 'in'
                    let iterable = self.parse_expression()?;
                    self.consume(&Token::RParen)?;
                    let body = self.parse_block_or_statement()?;
                    return Ok(CfmlNode::Statement(Statement::ForIn(Box::new(ForIn { label: None,
                        var_declared: has_var,
                        variable: name,
                        iterable,
                        body,
                        location: loc,
                    }))));
                }
            }
        }

        // for-in over an indexed target: `for (var local["key"] in s)`,
        // `for (x[i].y in s)`. Lucee accepts any assignable expression as the
        // loop variable. Lowered to a function-local temp plus an assignment at
        // the top of the body, so the target is written exactly as `t = tmp`
        // would be.
        if self.for_in_bracket_target_ahead() {
            let uniq = self.current;
            let target = self.parse_expression()?;
            self.consume(&Token::In)?;
            let iterable = self.parse_expression()?;
            self.consume(&Token::RParen)?;
            let mut body = self.parse_block_or_statement()?;
            let tmp = format!("__forin_target_{}", uniq);
            body.insert(
                0,
                Statement::Expression(ExpressionStatement {
                    expr: Expression::BinaryOp(Box::new(BinaryOp {
                        left: Box::new(target),
                        operator: BinaryOpType::Assign,
                        right: Box::new(Expression::Identifier(Identifier {
                            name: tmp.clone(),
                            location: loc,
                        })),
                        location: loc,
                    })),
                    location: loc,
                }),
            );
            return Ok(CfmlNode::Statement(Statement::ForIn(Box::new(ForIn { label: None,
                var_declared: true,
                variable: tmp,
                iterable,
                body,
                location: loc,
            }))));
        }

        // Standard C-style for loop: for (init; condition; increment)
        let init = if has_var {
            let mut var = self.parse_var_no_semicolon()?;
            var.location = self.span_from(init_start);
            Some(Box::new(Statement::Var(var)))
        } else if !self.check(&Token::Semicolon) {
            let expr = self.parse_expression()?;
            // Check if it's an assignment
            if self.match_token(&Token::Equal) {
                let value = self.parse_expression()?;
                if let Expression::Identifier(ident) = &expr {
                    Some(Box::new(Statement::Var(Var {
                        name: ident.name.clone(),
                        value: Some(value),
                        location: self.span_from(init_start),
                    })))
                } else {
                    Some(Box::new(Statement::Expression(ExpressionStatement {
                        expr,
                        location: self.span_from(init_start),
                    })))
                }
            } else {
                Some(Box::new(Statement::Expression(ExpressionStatement {
                    expr,
                    location: self.span_from(init_start),
                })))
            }
        } else {
            None
        };

        self.consume(&Token::Semicolon)?;

        let condition = if !self.check(&Token::Semicolon) {
            Some(self.parse_expression()?)
        } else {
            None
        };

        self.consume(&Token::Semicolon)?;

        let increment = if !self.check(&Token::RParen) {
            let inc_start = self.current_location();
            let expr = self.parse_expression()?;
            // Support compound assignment in the increment clause (`i += 2`).
            // Statement-level compound assignment is handled in the statement
            // parser, but the for-increment is parsed as an expression, so
            // desugar `lhs OP= rhs` to `lhs = (lhs OP rhs)` here for assignable
            // targets — reusing the existing Assign binary op.
            let expr = if let Some(bin_op) = self.compound_assign_binop() {
                if matches!(
                    expr,
                    Expression::Identifier(_)
                        | Expression::MemberAccess(_)
                        | Expression::ArrayAccess(_)
                ) {
                    self.advance(); // consume the compound operator
                    let value = self.parse_expression()?;
                    let combined = Expression::BinaryOp(Box::new(BinaryOp {
                        left: Box::new(expr.clone()),
                        operator: bin_op,
                        right: Box::new(value),
                        location: self.span_from(inc_start),
                    }));
                    Expression::BinaryOp(Box::new(BinaryOp {
                        left: Box::new(expr),
                        operator: BinaryOpType::Assign,
                        right: Box::new(combined),
                        location: self.span_from(inc_start),
                    }))
                } else {
                    expr
                }
            } else {
                expr
            };
            Some(Box::new(expr))
        } else {
            None
        };

        self.consume(&Token::RParen)?;

        let body = if self.check(&Token::LBrace) {
            self.parse_block()?
        } else {
            let stmt = self.parse_statement()?;
            if let CfmlNode::Statement(s) = stmt {
                vec![s]
            } else {
                Vec::new()
            }
        };

        Ok(CfmlNode::Statement(Statement::For(Box::new(For { label: None,
            init,
            condition,
            increment,
            body,
            location: loc,
        }))))
    }

    fn parse_var_no_semicolon(&mut self) -> Result<Var, ParseError> {
        let loc = self.current_location();
        // See parse_var: the name after `var` may be any keyword (Lucee parity).
        let mut name = self.extract_property_name()?;
        // CFML allows dotted var declarations like: var local.i = 1
        while self.match_token(&Token::Dot) {
            let part = self.extract_property_name()?;
            name.push('.');
            name.push_str(&part);
        }
        let value = if self.match_token(&Token::Equal) {
            Some(self.parse_expression()?)
        } else {
            None
        };

        Ok(Var {
            name,
            value,
            location: loc,
        })
    }

    /// Parse the cfscript-statement `loop` form (`loop`-keyword already
    /// consumed). Collects the `attr=value` pairs, parses the `{ … }` body, and
    /// lowers to the equivalent `for`/`for-in`/`while` AST — mirroring the
    /// `<cfloop>` tag preprocessor in tag_parser.rs. (Issue #183.)
    fn parse_script_loop(&mut self, loc: SourceLocation) -> Result<CfmlNode, ParseError> {
        // Collect attributes until the body block (or a stray `;`). Two syntaxes:
        //   loop array=x item="i" { … }          (space-separated attrs)
        //   cfloop( array=x, item="i" ) { … }    (paren-wrapped, comma-separated)
        // The lucee-spreadsheet lib (Preside asset manager) uses the paren form.
        let mut attrs: Vec<(String, Expression)> = Vec::new();
        if self.check(&Token::LParen) {
            self.advance(); // consume `(`
            for (k, v) in self.parse_tag_call_attrs()? {
                attrs.push((k.to_lowercase(), v));
            }
            self.consume(&Token::RParen)?;
        } else {
            while !self.check(&Token::LBrace) && !self.check(&Token::Semicolon) && !self.is_at_end() {
                if self.is_identifier_like() && matches!(self.peek(1), Token::Equal) {
                    let key = self.extract_identifier()?;
                    self.advance(); // consume =
                    let value = self.parse_expression()?;
                    self.skip_attr_comma();
                    attrs.push((key.to_lowercase(), value));
                } else {
                    break;
                }
            }
        }

        // Grouped query loops. `loop query=q group="g" { … }` breaks the rows of q on
        // `g`; the bare `loop { }` (or `loop group="h" { }`, one break deeper) inside
        // it is the detail block that walks the group. Lucee finds that block when
        // it runs, through the nearest enclosing grouped loop, so an `if`, a `for`
        // or a loop of another kind between the two does not hide it; here the
        // enclosing loop is known while the body is parsed, so the block is lowered
        // as it is met. A bare loop with no group to walk runs once (Lucee 7.1.2).
        let has = |name: &str| attrs.iter().any(|(k, _)| k == name);
        let attr = |name: &str| attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
        let grouped_root = has("query") && has("group") && !has("index") && !has("item");
        let group_only = !has("query") && attrs.iter().all(|(k, _)| k == "group" || k == "groupcasesensitive");
        let uniq_at_start = self.current;
        let case_sensitive = match attr("groupcasesensitive") {
            None => false,
            Some(e) => match &e {
                Expression::Literal(Literal { value: LiteralValue::Bool(b), .. }) => *b,
                Expression::Literal(Literal { value: LiteralValue::Int(n), .. }) => *n != 0,
                Expression::Literal(Literal { value: LiteralValue::String(s), .. }) => {
                    !matches!(s.trim().to_lowercase().as_str(), "false" | "no" | "0")
                }
                _ => {
                    return Err(ParseError {
                        message: "loop groupCaseSensitive must be a literal (true or false)".to_string(),
                        line: loc.start.line as usize,
                        column: loc.start.column as usize,
                    })
                }
            },
        };
        let compare = if case_sensitive { "compare" } else { "compareNoCase" };
        let parent = if group_only { self.group_ctx.last().cloned().flatten() } else { None };
        let level_sfx = format!("{uniq_at_start}_0");
        let sub_sfx = format!("{uniq_at_start}_1");
        let qnames = build::QueryNames::new("cfloopq", uniq_at_start);
        if grouped_root {
            self.group_ctx.push(Some(GroupLevel { q: qnames.q.clone(), sfx: level_sfx.clone() }));
        } else if group_only && parent.is_some() {
            if has("group") {
                self.group_ctx.push(Some(GroupLevel { q: parent.as_ref().unwrap().q.clone(), sfx: sub_sfx.clone() }));
            } else {
                // The detail block: a loop inside it has no further group to walk.
                self.group_ctx.push(None);
            }
        }
        let body = self.parse_block();
        if grouped_root || (group_only && parent.is_some()) {
            self.group_ctx.pop();
        }
        let body = body?;

        if group_only {
            return Ok(match parent {
                // One level deeper: a control break of the parent's group rows.
                Some(parent) if has("group") => {
                    let rows = format!("__cfg_sub_{}", parent.sfx);
                    let brk = build::ControlBreak {
                        rows: &rows,
                        q: &parent.q,
                        column: attr("group").expect("checked above"),
                        compare,
                        sfx: &sub_sfx,
                    };
                    self.once_block(brk.build(body, vec![], vec![], loc), loc)
                }
                // The detail block: every row of the parent's group.
                Some(parent) => {
                    let mut walk = build::rows_of_group(&parent.q, &parent.sfx, body, loc);
                    CfmlNode::Statement(walk.pop().expect("one statement"))
                }
                // No grouped loop to walk: the body runs once.
                None => self.once_block(body, loc),
            });
        }

        // --- attribute helpers ----------------------------------------------
        let get = |name: &str| -> Option<Expression> {
            attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
        };
        // `index`/`item`/`key` name a variable; the value is a string literal
        // (`index="i"`) or a bare identifier (`index=i`). Extract the name.
        let var_name = |e: &Expression| -> Option<String> {
            match e {
                Expression::Literal(Literal { value: LiteralValue::String(s), .. }) => {
                    Some(s.clone())
                }
                Expression::Identifier(id) => Some(id.name.clone()),
                _ => None,
            }
        };

        // --- expression constructors ----------------------------------------
        // A loop variable named with an explicit scope (`item="local.v"`,
        // `index="local.i"` — the lucee-spreadsheet lib does this) must lower to
        // a scoped MemberAccess READ, not an `Identifier` whose name literally
        // contains a dot (codegen can't resolve `local.i` as one opaque name and
        // throws "Variable 'local.i' is undefined"). A dot-free name stays a
        // plain identifier (temps like `__cfloop_array_N`, bare `i`).
        let ident = |name: &str| -> Expression {
            match name.find('.') {
                None => Expression::Identifier(Identifier { name: name.to_string(), location: loc }),
                Some(pos) => {
                    let root = &name[..pos];
                    let mut expr = Expression::Identifier(Identifier {
                        name: root.to_string(),
                        location: loc,
                    });
                    for part in name[pos + 1..].split('.') {
                        expr = Expression::MemberAccess(Box::new(MemberAccess {
                            object: Box::new(expr),
                            member: part.to_string(),
                            null_safe: false,
                            location: loc,
                        }));
                    }
                    expr
                }
            }
        };
        let int = |n: i64| Expression::Literal(Literal { value: LiteralValue::Int(n), location: loc });
        let bin = |l: Expression, op: BinaryOpType, r: Expression| {
            Expression::BinaryOp(Box::new(BinaryOp {
                left: Box::new(l),
                operator: op,
                right: Box::new(r),
                location: loc,
            }))
        };
        let call = |name: &str, args: Vec<Expression>| {
            Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(Expression::Identifier(Identifier { name: name.to_string(), location: loc })),
                arguments: args,
                location: loc,
            }))
        };
        // `name = value;` as an assignment statement. A scoped/dotted name
        // (`local.v`) becomes a StructAccess target, not a Variable named
        // "local.v" — see `ident` above and `assign_target_from_dotted`.
        let assign = |name: String, value: Expression| {
            Statement::Assignment(Box::new(Assignment {
                target: self.assign_target_from_dotted(&name, loc),
                value,
                operator: AssignOp::Equal,
                location: loc,
                target_location: SourceLocation::SYNTHETIC,
            }))
        };
        // `var name = value;` for the SYNTHESISED temporaries below. A plain
        // `assign` of an undeclared name inside a method lands in the component
        // `variables` scope, so on an instance shared between requests every
        // concurrent loop read and wrote one temp (GH #493 audit). User-named
        // targets keep `assign` (Lucee writes them to `variables` too).
        let var_tmp = |name: String, value: Expression| {
            Statement::Var(Var { name, value: Some(value), location: loc })
        };
        // Unique temp suffix for synthesized loop variables.
        let uniq = self.current;

        let from = get("from");
        let to = get("to");
        let index = get("index");
        let item = get("item");

        // 1) Index loop: from / to / index (+ optional step).
        //
        // `file=` wins over this shape: on a file loop `from`/`to` are LINE
        // BOUNDS, not a counter (Lucee accepts them as aliases of
        // `startLine`/`endLine` — GH #367). Without this guard
        // `loop file=p index="line" from=1 to=1 {}` compiled to a numeric
        // count from 1 to 1 with the file never opened, so the body ran once
        // with `line` bound to `1`.
        if let (Some(from), Some(to), Some(index), None) =
            (from.clone(), to.clone(), index.clone().or_else(|| item.clone()), get("file"))
        {
            let idx = var_name(&index).unwrap_or_else(|| "i".to_string());
            let step = get("step").unwrap_or_else(|| int(1));
            // Direction chosen from the sign of step (Lucee): when step < 0 the
            // terminating test flips to `idx >= to`.
            let cond = Expression::Ternary(Box::new(Ternary {
                condition: Box::new(bin(step.clone(), BinaryOpType::Less, int(0))),
                then_expr: Box::new(bin(ident(&idx), BinaryOpType::GreaterEqual, to.clone())),
                else_expr: Box::new(bin(ident(&idx), BinaryOpType::LessEqual, to.clone())),
                location: loc,
            }));
            let init = Statement::Var(Var { name: idx.clone(), value: Some(from), location: loc });
            let increment = bin(ident(&idx), BinaryOpType::Add, step);
            return Ok(CfmlNode::Statement(Statement::For(Box::new(For { label: None,
                init: Some(Box::new(init)),
                condition: Some(cond),
                increment: Some(Box::new(bin(ident(&idx), BinaryOpType::Assign, increment))),
                body,
                location: loc,
            }))));
        }

        // 2) times=N — repeat the body N times.
        if let Some(times) = get("times") {
            let counter = format!("__cfloop_times_{}", uniq);
            let init = Statement::Var(Var { name: counter.clone(), value: Some(int(1)), location: loc });
            let cond = bin(ident(&counter), BinaryOpType::LessEqual, times);
            let increment = bin(ident(&counter), BinaryOpType::Assign, bin(ident(&counter), BinaryOpType::Add, int(1)));
            return Ok(CfmlNode::Statement(Statement::For(Box::new(For { label: None,
                init: Some(Box::new(init)),
                condition: Some(cond),
                increment: Some(Box::new(increment)),
                body,
                location: loc,
            }))));
        }

        // 3) condition="…" — while loop. The condition attribute is an
        //    *expression written as a string* (`condition="n LT 3"`), so its
        //    contents must be reparsed as code rather than used as a literal
        //    string value (which would be permanently truthy → infinite loop).
        if let Some(cond) = get("condition") {
            let condition = match &cond {
                Expression::Literal(Literal { value: LiteralValue::String(s), .. }) => {
                    let at = cond.location();
                    Self::reparse_expr_string(s, &at).unwrap_or(cond)
                }
                _ => cond,
            };
            return Ok(CfmlNode::Statement(Statement::While(While { label: None,
                condition,
                body,
                location: loc,
            })));
        }

        // 4) array=… — iterate elements (with optional 1-based index).
        if let Some(array) = get("array") {
            // item + index: bind item=element, index=1-based position.
            if let (Some(item), Some(index)) = (item.clone(), index.clone()) {
                let item_n = var_name(&item).unwrap_or_else(|| "item".to_string());
                let idx_n = var_name(&index).unwrap_or_else(|| "index".to_string());
                let arr_tmp = format!("__cfloop_array_{}", uniq);
                let mut for_body = vec![assign(item_n, Expression::ArrayAccess(Box::new(ArrayAccess {
                    array: Box::new(ident(&arr_tmp)),
                    index: Box::new(ident(&idx_n)),
                    location: loc,
                })))];
                for_body.extend(body);
                let init = Statement::Var(Var { name: idx_n.clone(), value: Some(int(1)), location: loc });
                // Lucee bound: min(length at entry, live length) — see the
                // `__cfloop_array_iter` marker for the item-only form.
                let cap_tmp = format!("{}_cap", arr_tmp);
                let cond = bin(
                    bin(ident(&idx_n), BinaryOpType::LessEqual, ident(&cap_tmp)),
                    BinaryOpType::And,
                    bin(ident(&idx_n), BinaryOpType::LessEqual, call("arrayLen", vec![ident(&arr_tmp)])),
                );
                let increment = bin(ident(&idx_n), BinaryOpType::Assign, bin(ident(&idx_n), BinaryOpType::Add, int(1)));
                // Hoist the array into a temp so it is evaluated once.
                return Ok(self.wrap_with_preamble(
                    vec![
                        var_tmp(arr_tmp.clone(), array),
                        var_tmp(cap_tmp.clone(), call("arrayLen", vec![ident(&arr_tmp)])),
                    ],
                    Statement::For(Box::new(For { label: None,
                        init: Some(Box::new(init)),
                        condition: Some(cond),
                        increment: Some(Box::new(increment)),
                        body: for_body,
                        location: loc,
                    })),
                    loc,
                ));
            }
            // item (or index) alone names the element binding.
            if let Some(binding) = item.clone().or(index.clone()) {
                let name = var_name(&binding).unwrap_or_else(|| "item".to_string());
                return Ok(CfmlNode::Statement(Statement::ForIn(Box::new(ForIn { label: None,
                    var_declared: false,
                    variable: name,
                    // Codegen marker: cfloop-array bound is min(entry, live) on Lucee.
                    iterable: call("__cfloop_array_iter", vec![array]),
                    body,
                    location: loc,
                }))));
            }
        }

        // 5) list="a,b,c" item|index="x" (+ optional delimiters).
        if let Some(list) = get("list") {
            let delims_expr = || {
                get("delimiters").unwrap_or_else(|| {
                    Expression::Literal(Literal { value: LiteralValue::String(",".to_string()), location: loc })
                })
            };
            // item + index together: item = element, index = 1-based position
            // (Lucee). A single attribute — either spelling — names the element.
            if let (Some(item), Some(index)) = (item.clone(), index.clone()) {
                let item_n = var_name(&item).unwrap_or_else(|| "item".to_string());
                let idx_n = var_name(&index).unwrap_or_else(|| "index".to_string());
                let list_tmp = format!("__cfloop_list_{}", uniq);
                let mut for_body = vec![assign(item_n, Expression::ArrayAccess(Box::new(ArrayAccess {
                    array: Box::new(ident(&list_tmp)),
                    index: Box::new(ident(&idx_n)),
                    location: loc,
                })))];
                for_body.extend(body);
                let init = Statement::Var(Var { name: idx_n.clone(), value: Some(int(1)), location: loc });
                let cond = bin(ident(&idx_n), BinaryOpType::LessEqual, call("arrayLen", vec![ident(&list_tmp)]));
                let increment = bin(ident(&idx_n), BinaryOpType::Assign, bin(ident(&idx_n), BinaryOpType::Add, int(1)));
                // Hoist the split list into a temp so it is built once.
                return Ok(self.wrap_with_preamble(
                    vec![var_tmp(list_tmp.clone(), call("listToArray", vec![list, delims_expr()]))],
                    Statement::For(Box::new(For { label: None,
                        init: Some(Box::new(init)),
                        condition: Some(cond),
                        increment: Some(Box::new(increment)),
                        body: for_body,
                        location: loc,
                    })),
                    loc,
                ));
            }
            if let Some(binding) = index.clone().or(item.clone()) {
                let name = var_name(&binding).unwrap_or_else(|| "item".to_string());
                return Ok(CfmlNode::Statement(Statement::ForIn(Box::new(ForIn { label: None,
                    var_declared: false,
                    variable: name,
                    iterable: call("listToArray", vec![list, delims_expr()]),
                    body,
                    location: loc,
                }))));
            }
        }

        // 6) collection=… / struct=… (struct iteration). item (alias value) names
        //    the value and key (alias index) the key; a variable on its own takes
        //    the keys.
        if let Some(only) = get("struct") {
            let bound = (get("key").or(index.clone()), item.clone().or_else(|| get("value")));
            // With one variable the loop is over the keys, and `structKeyArray`
            // refuses what is not a struct, as Lucee's `struct=` does.
            if let (Some(one), None) | (None, Some(one)) = &bound {
                return Ok(CfmlNode::Statement(Statement::ForIn(Box::new(ForIn { label: None,
                    var_declared: false,
                    variable: var_name(one).unwrap_or_else(|| "key".to_string()),
                    iterable: call("structKeyArray", vec![only]),
                    body,
                    location: loc,
                }))));
            }
            if bound.0.is_none() {
                return Err(ParseError {
                    message: "loop struct requires a key (index) and/or an item (value) attribute".to_string(),
                    line: loc.start.line as usize,
                    column: loc.start.column as usize,
                });
            }
        }
        if let Some(collection) = get("collection").or_else(|| get("struct")) {
            let item = item.clone().or_else(|| get("value"));
            let item_n = item.as_ref().and_then(|e| var_name(e)).unwrap_or_else(|| "item".to_string());
            let key = get("key").or(index.clone());
            if let Some(key) = key {
                let key_n = var_name(&key).unwrap_or_else(|| "key".to_string());
                let coll_tmp = format!("__cfloop_coll_{}", uniq);
                let mut for_body = vec![assign(item_n, Expression::ArrayAccess(Box::new(ArrayAccess {
                    array: Box::new(ident(&coll_tmp)),
                    index: Box::new(ident(&key_n)),
                    location: loc,
                })))];
                for_body.extend(body);
                return Ok(self.wrap_with_preamble(
                    vec![var_tmp(coll_tmp.clone(), collection.clone())],
                    Statement::ForIn(Box::new(ForIn { label: None,
                        var_declared: false,
                        variable: key_n,
                        iterable: call("structKeyArray", vec![ident(&coll_tmp)]),
                        body: for_body,
                        location: loc,
                    })),
                    loc,
                ));
            }
            return Ok(CfmlNode::Statement(Statement::ForIn(Box::new(ForIn { label: None,
                var_declared: false,
                variable: item_n,
                iterable: collection,
                body,
                location: loc,
            }))));
        }

        // 7) query=q (+ optional index|item). Without a binding, reassign the
        //    query variable to the current row each iteration so `q.col` works.
        if let Some(query) = get("query") {
            // `loop query="q"` names the query as a STRING, exactly like the tag
            // form (Lucee 7 runs it). Resolve a plain or dotted name to the
            // variable; otherwise the string itself was hoisted into the temp and
            // the loop threw `variable [__CFLOOP_QRC_N] doesn't exist`.
            let query = match &query {
                Expression::Literal(Literal { value: LiteralValue::String(s), .. })
                    if !s.is_empty()
                        && s.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == '$') =>
                {
                    ident(s)
                }
                _ => query,
            };
            if grouped_root {
                // The tag's walk (`tag_ast::loops::grouped_loop`): the row window, the
                // row numbers in it, then the control break over them. Grouping applies
                // after the window, and `endrow` / `maxrows` finish the group they end in.
                let opt = |name: &str, default: Expression| attr(name).unwrap_or(default);
                let window = build::row_window(
                    &qnames,
                    query,
                    opt("startrow", build::int(1, loc)),
                    Some(opt("endrow", build::minus_one(loc))),
                    opt("maxrows", build::minus_one(loc)),
                    loc,
                );
                let group = attr("group").expect("a grouped loop has its group");
                let rows = format!("__cfloopq_rows_{}", uniq_at_start);
                let mut prelude = window;
                if has("endrow") || has("maxrows") {
                    prelude.extend(build::finish_group(&qnames, &qnames.q, group.clone(), compare, loc));
                }
                prelude.extend(build::collect_rows(
                    &rows,
                    &qnames.i,
                    build::ident(&qnames.sr, loc),
                    build::ident(&qnames.er, loc),
                    vec![],
                    loc,
                ));
                let brk = build::ControlBreak { rows: &rows, q: &qnames.q, column: group, compare, sfx: &level_sfx };
                let level = brk.build(body, vec![], vec![], loc);
                let stmts = build::grouped_query(prelude, &qnames.cur, &qnames.q, &qnames.depth, level, loc);
                return Ok(self.once_block(stmts, loc));
            }
            // A row window (`startrow`, `endrow`, `maxrows`) on the cursor loop is the
            // tag's own walk (`<cfloop query= startrow=>`): the window, then each row in it.
            if (has("startrow") || has("endrow") || has("maxrows")) && index.is_none() && item.is_none() {
                let opt = |name: &str, default: Expression| attr(name).unwrap_or(default);
                let window = build::row_window(
                    &qnames,
                    query,
                    opt("startrow", build::int(1, loc)),
                    Some(opt("endrow", build::minus_one(loc))),
                    opt("maxrows", build::minus_one(loc)),
                    loc,
                );
                return Ok(self.once_block(build::query_loop(&qnames, window, body, loc), loc));
            }
            if let Some(binding) = index.clone().or(item.clone()) {
                let name = var_name(&binding).unwrap_or_else(|| "row".to_string());
                return Ok(CfmlNode::Statement(Statement::ForIn(Box::new(ForIn { label: None,
                    var_declared: false,
                    variable: name,
                    iterable: query,
                    body,
                    location: loc,
                }))));
            }
            // No binding — cursor model (Lucee/ACF): the query variable STAYS the
            // query; each iteration moves the query's current-row cursor via the
            // internal __querySetRow helper, so `q.col` reads the current row and
            // `q.currentRow` reports the position.
            //
            // Queries are shared by reference, so the cursor is too: an inner
            // loop over the same query (here, or in a function the body calls)
            // moves it. Each loop therefore saves the cursor on entry and puts
            // it back on exit, which hands an outer loop its own row again
            // (Lucee 7.1.2.191 behaves the same). The query variable itself is
            // never written: a body that reassigns it keeps its new value, and
            // the loop runs on over the query it started with, as on Lucee.
            //
            // GH #544: while the loop runs the query is on the VM's query scope
            // stack, so a bare column, `currentRow`, `recordCount` or
            // `columnList` reads the current row, after locals and arguments
            // and before `variables`. Pop and cursor restore sit in a
            // `finally`, so `return`, `break` and an error leave both as found.
            let q_tmp = format!("__cfloop_q_{}", uniq);
            let rc_tmp = format!("__cfloop_qrc_{}", uniq);
            let i_tmp = format!("__cfloop_qi_{}", uniq);
            let cur_tmp = format!("__cfloop_qcur_{}", uniq);
            let depth_tmp = format!("__cfloop_qd_{}", uniq);
            let set_row = |row: Expression| {
                Statement::Expression(ExpressionStatement {
                    expr: call("__querySetRow", vec![ident(&q_tmp), row]),
                    location: loc,
                })
            };
            let mut for_body = vec![set_row(ident(&i_tmp))];
            for_body.extend(body);
            let for_loop = Statement::For(Box::new(For { label: None,
                init: Some(Box::new(Statement::Var(Var {
                    name: i_tmp.clone(),
                    value: Some(int(1)),
                    location: loc,
                }))),
                condition: Some(bin(ident(&i_tmp), BinaryOpType::LessEqual, ident(&rc_tmp))),
                increment: Some(Box::new(bin(
                    ident(&i_tmp),
                    BinaryOpType::Assign,
                    bin(ident(&i_tmp), BinaryOpType::Add, int(1)),
                ))),
                body: for_body,
                location: loc,
            }));
            let scoped_loop = Statement::Try(Try {
                body: vec![for_loop],
                catches: Vec::new(),
                finally_body: Some(vec![
                    Statement::Expression(ExpressionStatement {
                        expr: call("__queryScopePop", vec![ident(&depth_tmp)]),
                        location: loc,
                    }),
                    set_row(ident(&cur_tmp)),
                ]),
                finally_location: Some(SourceLocation::SYNTHETIC),
                generated: false,
                location: loc,
            });
            // Run [hoist…, loop] exactly once via a one-shot `for`.
            let once_body = vec![
                var_tmp(q_tmp.clone(), query),
                var_tmp(rc_tmp.clone(), ident(&format!("{}.recordcount", q_tmp))),
                var_tmp(cur_tmp.clone(), ident(&format!("{}.currentrow", q_tmp))),
                var_tmp(depth_tmp.clone(), call("__queryScopePush", vec![ident(&q_tmp)])),
                scoped_loop,
            ];
            let once = format!("__cfloop_qonce_{}", uniq);
            let init = Statement::Var(Var { name: once.clone(), value: Some(int(0)), location: loc });
            let cond = bin(ident(&once), BinaryOpType::Less, int(1));
            let inc = bin(ident(&once), BinaryOpType::Assign, bin(ident(&once), BinaryOpType::Add, int(1)));
            return Ok(CfmlNode::Statement(Statement::For(Box::new(For { label: None,
                init: Some(Box::new(init)),
                condition: Some(cond),
                increment: Some(Box::new(inc)),
                body: once_body,
                location: loc,
            }))));
        }

        // 8) file=… (+ index|item) — iterate the file's lines, binding each to
        //    the named variable. The TAG form has had this since GH #158; the
        //    script form fell through to the infinite-loop fallback below, so
        //    the body ran once with the binding never created and threw
        //    "Variable 'line' is undefined" (GH #367). Same lowering as the tag
        //    so the two spellings cannot drift.
        if let Some(file) = get("file") {
            if let Some(binding) = item.clone().or(index.clone()) {
                let name = var_name(&binding).unwrap_or_else(|| "line".to_string());
                // The read options, positional, absent ones as Null (0 could
                // not mean "unset" — `to=0` is a real value meaning "no
                // lines"). `startLine`/`endLine` are the documented Lucee
                // attribute names and win over the `from`/`to` aliases when
                // both are given; `characters` switches from lines to
                // fixed-size chunks and `charset` decodes the bytes. All
                // verified against Lucee 7.1.
                let null_lit =
                    || Expression::Literal(Literal { value: LiteralValue::Null, location: loc });
                let start = get("startline").or(from.clone()).unwrap_or_else(null_lit);
                let end = get("endline").or(to.clone()).unwrap_or_else(null_lit);
                let characters = get("characters").unwrap_or_else(null_lit);
                let charset = get("charset").unwrap_or_else(null_lit);
                return Ok(CfmlNode::Statement(Statement::ForIn(Box::new(ForIn { label: None,
                    var_declared: false,
                    variable: name,
                    iterable: call(
                        "__cfloop_file_lines",
                        vec![file, start, end, characters, charset],
                    ),
                    body,
                    location: loc,
                }))));
            }
            return Err(ParseError {
                message: "loop file requires an item or index attribute".to_string(),
                line: loc.start.line as usize,
                column: loc.start.column as usize,
            });
        }

        // 9) No loop form. With nothing but the attributes that qualify one, Lucee
        //    runs the body once; anything else is an incomplete or unknown form,
        //    which Lucee refuses. (This used to be an endless loop.)
        const QUALIFIERS: [&str; 11] = [
            "label", "index", "item", "key", "value", "step", "delimiters", "charset", "characters", "group",
            "groupcasesensitive",
        ];
        if attrs.iter().all(|(k, _)| QUALIFIERS.contains(&k.as_str())) {
            return Ok(self.once_block(body, loc));
        }
        let mut names: Vec<&str> = attrs.iter().map(|(k, _)| k.as_str()).collect();
        names.sort_unstable();
        Err(ParseError {
            message: format!(
                "loop has no complete loop form for attribute(s): {}. Expected from/to with index or item, times, \
                 condition, array, list or file with index or item, struct, collection or query",
                names.join(", ")
            ),
            line: loc.start.line as usize,
            column: loc.start.column as usize,
        })
    }

    /// Reparse a string's contents as a standalone expression (used for the
    /// `loop condition="…"` attribute, whose value is CFML code written as a
    /// string). Returns None if the string isn't a valid expression.
    fn reparse_expr_string(src: &str, at: &SourceLocation) -> Option<Expression> {
        let mut sub = Parser::new(format!("{}{}", Self::mark_at(at, Self::inside_quotes(at, src)), src));
        sub.parse_expression().ok()
    }

    /// `body` run exactly once, as a one-pass `for` (so `break` and `continue`
    /// leave it as they leave a loop). The `for` is scaffolding: the statements
    /// inside it are the construct's own.
    fn once_block(&self, body: Vec<Statement>, loc: SourceLocation) -> CfmlNode {
        let g = loc.generated();
        let once = format!("__cfloop_once_{}", self.current);
        CfmlNode::Statement(build::counted(
            build::var(&once, build::int(0, loc), g),
            build::bin(build::ident(&once, loc), BinaryOpType::Less, build::int(1, loc), loc),
            build::bump(&once, loc),
            body,
            g,
        ))
    }

    /// Emit a synthesized loop that needs preamble statements (e.g. hoisting an
    /// iterable into a temp) by wrapping the preamble + loop in a zero-iteration
    /// scaffold. We have no `Block` statement node, so the preamble is run once
    /// via a `for(init; once; ){ … }`-free construct: prepend the preamble to a
    /// single-iteration wrapper. Simpler: use a `for` with the preamble folded
    /// into a leading `if(true){}` is not available either — instead we return
    /// the loop wrapped so the preamble executes first.
    fn wrap_with_preamble(
        &self,
        preamble: Vec<Statement>,
        loop_stmt: Statement,
        loc: SourceLocation,
    ) -> CfmlNode {
        // Run the preamble once, then the loop, by nesting both inside a
        // single-pass `for` whose body is [preamble…, loop]. A one-shot
        // `for(var __once=0; __once<1; __once=__once+1)` executes its body
        // exactly once and introduces no observable variable beyond the temp.
        let once = format!("__cfloop_once_{}", self.current);
        let mut body = preamble;
        body.push(loop_stmt);
        let init = Statement::Var(Var {
            name: once.clone(),
            value: Some(Expression::Literal(Literal { value: LiteralValue::Int(0), location: loc })),
            location: loc,
        });
        let cond = Expression::BinaryOp(Box::new(BinaryOp {
            left: Box::new(Expression::Identifier(Identifier { name: once.clone(), location: loc })),
            operator: BinaryOpType::Less,
            right: Box::new(Expression::Literal(Literal { value: LiteralValue::Int(1), location: loc })),
            location: loc,
        }));
        let inc = Expression::BinaryOp(Box::new(BinaryOp {
            left: Box::new(Expression::Identifier(Identifier { name: once.clone(), location: loc })),
            operator: BinaryOpType::Assign,
            right: Box::new(Expression::BinaryOp(Box::new(BinaryOp {
                left: Box::new(Expression::Identifier(Identifier { name: once.clone(), location: loc })),
                operator: BinaryOpType::Add,
                right: Box::new(Expression::Literal(Literal { value: LiteralValue::Int(1), location: loc })),
                location: loc,
            }))),
            location: loc,
        }));
        CfmlNode::Statement(Statement::For(Box::new(For { label: None,
            init: Some(Box::new(init)),
            condition: Some(cond),
            increment: Some(Box::new(inc)),
            body,
            location: loc,
        })))
    }

    fn parse_while(&mut self) -> Result<While, ParseError> {
        let loc = self.current_location();
        self.consume(&Token::LParen)?;
        let condition = self.parse_expression()?;
        self.consume(&Token::RParen)?;

        let body = if self.check(&Token::LBrace) {
            self.parse_block()?
        } else {
            let stmt = self.parse_statement()?;
            if let CfmlNode::Statement(s) = stmt {
                vec![s]
            } else {
                Vec::new()
            }
        };

        Ok(While { label: None,
            condition,
            body,
            location: loc,
        })
    }

    fn parse_do(&mut self) -> Result<Do, ParseError> {
        let loc = self.current_location();
        let body = self.parse_block()?;
        self.consume(&Token::While)?;
        self.consume(&Token::LParen)?;
        let condition = self.parse_expression()?;
        self.consume(&Token::RParen)?;
        self.match_token(&Token::Semicolon);

        Ok(Do { label: None,
            body,
            condition,
            location: loc,
        })
    }

    fn parse_switch(&mut self) -> Result<Switch, ParseError> {
        let loc = self.current_location();
        self.consume(&Token::LParen)?;
        let expression = self.parse_expression()?;
        self.consume(&Token::RParen)?;
        self.consume(&Token::LBrace)?;

        let mut cases = Vec::new();
        let mut default_case = None;
        let mut default_location = None;

        while !self.check(&Token::RBrace) && !self.is_at_end() {
            let arm_loc = self.current_location();
            if self.match_token(&Token::Case) {
                let mut values = vec![self.parse_expression()?];
                while self.match_token(&Token::Comma) {
                    values.push(self.parse_expression()?);
                }
                self.consume(&Token::Colon)?;

                let mut body = Vec::new();
                while !self.check(&Token::Case)
                    && !self.check(&Token::Default)
                    && !self.check(&Token::RBrace)
                    && !self.is_at_end()
                {
                    // A case body may be wrapped in braces (`case "x": { … }`).
                    // A bare `{` at statement position would otherwise be misread
                    // as a struct literal, so treat it as a block and flatten its
                    // statements (CFML blocks introduce no scope of their own).
                    if self.check(&Token::LBrace) {
                        body.extend(self.parse_block()?);
                    } else {
                        let node = self.parse_statement()?;
                        if let CfmlNode::Statement(s) = node {
                            body.push(s);
                        }
                    }
                }

                let location = self.span_from(arm_loc);
                cases.push(SwitchCase { values, body, location });
            } else if self.match_token(&Token::Default) {
                self.consume(&Token::Colon)?;

                let mut body = Vec::new();
                while !self.check(&Token::Case)
                    && !self.check(&Token::RBrace)
                    && !self.is_at_end()
                {
                    // See the `case` body above: a braced default body would be
                    // misread as a struct literal, so flatten a leading block.
                    if self.check(&Token::LBrace) {
                        body.extend(self.parse_block()?);
                    } else {
                        let node = self.parse_statement()?;
                        if let CfmlNode::Statement(s) = node {
                            body.push(s);
                        }
                    }
                }

                default_location = Some(self.span_from(arm_loc));
                default_case = Some(body);
            } else {
                self.advance(); // skip unknown token
            }
        }

        self.consume(&Token::RBrace)?;

        Ok(Switch {
            expression,
            cases,
            default_case,
            default_location,
            location: loc,
        })
    }

    fn parse_try(&mut self) -> Result<Try, ParseError> {
        let loc = self.current_location();
        let body = self.parse_block()?;
        let mut catches = Vec::new();
        let mut finally_body = None;
        let mut finally_location = None;

        loop {
            let catch_loc = self.current_location();
            if !self.match_token(&Token::Catch) {
                break;
            }
            self.consume(&Token::LParen)?;

            // catch (type varname) or catch (varname) or catch (any e)
            // The exception type may be a bare (optionally dotted) identifier
            // (`catch (FW1.AbortControllerException e)`) OR a quoted string literal
            // (`catch ("My.Custom.Type" e)`) — the idiomatic way to name a dotted,
            // namespaced custom exception. Lucee/Adobe CF/BoxLang accept both forms.
            let first = if let Token::String(s) = self.peek(0).clone() {
                self.advance();
                s
            } else {
                // A dotted exception type may contain reserved words as segments
                // (`cfflow.workflow.does.not.exist`) — Lucee/ACF/BoxLang allow it.
                // extract_dotted_identifier extracts each `.segment` via
                // extract_property_name, which accepts the full reserved-word set
                // (not/eq/is/…). Within a catch head a `.` always continues the
                // type (the variable name is whitespace-separated, never dotted).
                self.extract_dotted_identifier()?
            };

            let (var_type, var_name) = if self.check(&Token::RParen) {
                (None, first)
            } else {
                // A NAME SLOT: whatever follows the exception type inside
                // `catch ( … )` is the variable, so any keyword is legal there
                // (Lucee accepts `catch ( any le )`, `catch ( any return )`, …).
                let name = self.extract_property_name()?;
                (Some(first), name)
            };

            self.consume(&Token::RParen)?;
            let catch_body = self.parse_block()?;

            catches.push(Catch {
                var_type,
                var_name,
                body: catch_body,
                location: self.span_from(catch_loc),
            });
        }

        let finally_loc = self.current_location();
        if self.match_token(&Token::Finally) {
            finally_body = Some(self.parse_block()?);
            finally_location = Some(self.span_from(finally_loc));
        }

        Ok(Try {
            body,
            catches,
            finally_body,
            finally_location,
            generated: false,
            location: loc,
        })
    }

    /// Parse cfscript lock block: lock name="x" type="exclusive" timeout="5" { body }
    /// Desugars to: __cflock_start({name:"x", type:"exclusive", timeout:5}); try { body } finally { __cflock_end("x"); }
    /// Lower a `param` with a (possibly dotted) variable name + default value into
    ///   if ( !isDefined("var.name") ) { var.name = default; }
    /// Dotted names build a MemberAccess chain with a final StructAccess target so
    /// the mutation flows through the normal struct-assignment codegen (which
    /// propagates Arc mutations back to the caller's locals, exactly like
    /// `arguments.obj.foo = bar`). Shared by both the `name="..."` attribute form
    /// and the `param a.b.c = default` shorthand.
    fn lower_param_default(
        &self,
        var_name: &str,
        default_val: Expression,
        loc: SourceLocation,
    ) -> CfmlNode {
        let condition = Expression::FunctionCall(Box::new(FunctionCall {
            name: Box::new(Expression::Identifier(Identifier {
                name: "isDefined".to_string(),
                location: loc,
            })),
            arguments: vec![Expression::Literal(Literal {
                value: LiteralValue::String(var_name.to_string()),
                location: loc,
            })],
            location: loc,
        }));

        let assign_stmt = if let Some(dot_pos) = var_name.find('.') {
            let root = var_name[..dot_pos].to_string();
            let rest = &var_name[dot_pos + 1..];
            let parts: Vec<&str> = rest.split('.').collect();
            let mut expr = Expression::Identifier(Identifier {
                name: root.clone(),
                location: loc,
            });
            for (i, part) in parts.iter().enumerate() {
                if i < parts.len() - 1 {
                    expr = Expression::MemberAccess(Box::new(MemberAccess {
                        object: Box::new(expr),
                        member: part.to_string(),
                        null_safe: false,
                        location: loc,
                    }));
                }
            }
            let last_part = parts.last().unwrap().to_string();
            Statement::Assignment(Box::new(Assignment {
                target: if parts.len() == 1 {
                    AssignTarget::StructAccess(
                        Box::new(Expression::Identifier(Identifier {
                            name: root,
                            location: loc,
                        })),
                        last_part,
                    )
                } else {
                    AssignTarget::StructAccess(Box::new(expr), last_part)
                },
                value: default_val,
                operator: AssignOp::Equal,
                location: loc,
                target_location: SourceLocation::SYNTHETIC,
            }))
        } else {
            Statement::Assignment(Box::new(Assignment {
                target: AssignTarget::Variable(var_name.to_string()),
                value: default_val,
                operator: AssignOp::Equal,
                location: loc,
                target_location: SourceLocation::SYNTHETIC,
            }))
        };

        CfmlNode::Statement(Statement::If(Box::new(If {
            condition: Expression::UnaryOp(Box::new(UnaryOp {
                operator: UnaryOpType::Not,
                operand: Box::new(condition),
                location: loc,
            })),
            then_branch: vec![assign_stmt],
            else_if: vec![],
            else_branch: None,
            else_location: None,
            generated: false,
            location: loc,
        })))
    }

    /// Parse cfscript `param` statement:
    ///   param name="varName" default="value" type="string";
    ///   param varName = defaultValue;
    ///   param a.b.c = defaultValue;   (dotted lvalue shorthand)
    /// Converts to: if (!isDefined("varName")) varName = defaultValue;
    fn parse_param_statement(&mut self, loc: SourceLocation, in_parens: bool) -> Result<CfmlNode, ParseError> {
        // Check if it's the named-attribute form: param name="..." default="..."
        // The attribute keys may appear in ANY order — Masa/Mura write
        // `param default="" name="arguments.rc.status";` (default-first). Treat
        // the statement as the named form whenever it opens with any of the
        // reserved param attribute keywords followed by `=` (Lucee/ACF/BoxLang
        // treat these as attribute keywords in `param` context, not lvalues).
        // `default` lexes as the keyword Token::Default (not an Identifier); the
        // others are plain identifiers.
        let opens_with_attr_keyword = matches!(self.peek(0), Token::Default)
            || matches!(self.peek(0), Token::Identifier(ref s) if matches!(
                s.to_lowercase().as_str(),
                "name" | "type" | "min" | "max" | "pattern"
            ));
        let is_named_form = opens_with_attr_keyword && matches!(self.peek(1), Token::Equal);

        if is_named_form {
            // Parse name=value attributes and emit __cfparam(name, default) call
            let mut name_expr: Option<Expression> = None;
            let mut default_expr: Option<Expression> = None;
            let mut type_name: Option<String> = None;
            let mut min_expr: Option<Expression> = None;
            let mut max_expr: Option<Expression> = None;
            let mut pattern_expr: Option<Expression> = None;
            let mut written: Vec<(String, Expression)> = Vec::new();
            while (self.is_identifier_like() || matches!(self.peek(0), Token::Identifier(_)))
                && matches!(self.peek(1), Token::Equal) {
                let attr_name = self.extract_identifier()?.to_lowercase();
                self.advance(); // consume =
                let attr_value = self.parse_expression()?;
                self.skip_attr_comma();
                if script_tag::recording() {
                    written.push((attr_name.clone(), attr_value.clone()));
                }
                match attr_name.as_str() {
                    "name" => name_expr = Some(attr_value),
                    "default" => default_expr = Some(attr_value),
                    // A literal `type="numeric"` drives validation; a non-literal
                    // type expression is left unvalidated (rare).
                    "type" => {
                        if let Expression::Literal(Literal {
                            value: LiteralValue::String(s),
                            ..
                        }) = &attr_value
                        {
                            type_name = Some(s.clone());
                        }
                    }
                    "min" => min_expr = Some(attr_value),
                    "max" => max_expr = Some(attr_value),
                    "pattern" => pattern_expr = Some(attr_value),
                    _ => {}
                }
                // Paren call form `cfparam(name=…, default=…)` separates
                // attributes with commas; the statement form does not.
                if in_parens {
                    self.match_token(&Token::Comma);
                }
            }
            if in_parens {
                self.consume(&Token::RParen)?;
            }
            self.match_token(&Token::Semicolon);
            self.note_tag("param", Lowering::Bodyless, self.stmt_start_tok + 1, &written, true);

            let name_val = name_expr.unwrap_or(Expression::Literal(Literal {
                value: LiteralValue::String(String::new()),
                location: loc,
            }));

            // For simple string literal names, try to do compile-time expansion
            if let Expression::Literal(ref lit) = name_val {
                if let LiteralValue::String(ref var_name) = lit.value {
                    if !var_name.is_empty() {
                        let default_val = default_expr.unwrap_or(Expression::Literal(Literal {
                            value: LiteralValue::String(String::new()),
                            location: loc,
                        }));
                        let base = self.lower_param_default(var_name, default_val, loc);
                        return Ok(self.append_param_validation(
                            base,
                            var_name,
                            type_name.as_deref(),
                            min_expr,
                            max_expr,
                            pattern_expr,
                            loc,
                        ));
                    }
                }
            }

            let default_val = default_expr.unwrap_or(Expression::Literal(Literal {
                value: LiteralValue::String(String::new()),
                location: loc,
            }));

            // Narrow lowering: recognise the common pattern
            //   param name="a.b.c['#expr#']" default=...;
            // and emit a structKeyExists guard + bracket assignment so the
            // mutation flows through normal codegen (which propagates Arc
            // mutations back to the caller's locals — same path as
            // `arguments.obj.foo = bar`). Falls through to the generic
            // __cfparam dispatch for anything more exotic.
            if let Expression::StringInterpolation(ref interp) = name_val {
                if let Some(stmt) =
                    try_lower_dynamic_param(interp, &default_val, loc)
                {
                    return Ok(CfmlNode::Statement(stmt));
                }
            }

            // Dynamic name (e.g., string interpolation) — emit __cfparam(nameExpr, defaultExpr)
            let call = Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(Expression::Identifier(Identifier {
                    name: "__cfparam".to_string(),
                    location: loc,
                })),
                arguments: vec![name_val, default_val],
                location: loc,
            }));
            return Ok(CfmlNode::Statement(Statement::Expression(ExpressionStatement {
                expr: call,
                location: loc,
            })));
        }

        // Shorthand form: param varName = defaultValue;
        //   or typed:      param type varName = defaultValue;
        //   or dotted:     param arguments.obj.key = defaultValue;
        //
        // A leading type is present only when TWO identifier-like tokens appear
        // back to back (`param numeric x`). For a dotted lvalue (`param a.b`)
        // peek(1) is a Dot, so the first token is the variable, not a type —
        // this is why the old `peek(1) != Equal|Semicolon` heuristic wrongly
        // consumed `arguments` as a type and then choked on the `.`.
        let mut type_name: Option<String> = None;
        let type_tok = self.current;
        if self.is_identifier_like_at(0) && self.is_identifier_like_at(1) {
            type_name = Some(self.extract_identifier()?); // the declared type
        }
        let var_tok = self.current;

        // Parse the (possibly dotted) lvalue path into a string, e.g.
        // "arguments.target.$wbDelegateMap". Segments after a dot use
        // extract_property_name so keywords / $-prefixed names are accepted.
        let mut var_name = self.extract_identifier()?;
        while self.match_token(&Token::Dot) {
            var_name.push('.');
            var_name.push_str(&self.extract_property_name()?);
        }

        let default_value = if self.match_token(&Token::Equal) {
            self.parse_expression()?
        } else {
            Expression::Literal(Literal {
                value: LiteralValue::String(String::new()),
                location: loc,
            })
        };
        if script_tag::recording() {
            // `param type x = 1;` as attributes: `type` (the word) and `x` (through its default).
            let written_default = self.tokens[var_tok..self.current].iter().any(|t| matches!(t.token, Token::Equal));
            let end = self.previous().location.end;
            let mut attributes = Vec::new();
            if let Some(ty) = &type_name {
                let tl = self.tokens[type_tok].location;
                attributes.push(SourceAttribute {
                    name: "type".to_string(),
                    location: tl,
                    value: Some(Expression::Literal(Literal { value: LiteralValue::String(ty.clone()), location: tl })),
                });
            }
            attributes.push(SourceAttribute {
                name: var_name.clone(),
                location: SourceLocation::new(self.tokens[var_tok].location.start, end),
                value: if written_default { Some(default_value.clone()) } else { None },
            });
            let at = attributes[0].location.start;
            self.note_tag_at("param", Lowering::Bodyless, at, attributes);
        }
        self.match_token(&Token::Semicolon);

        let base = self.lower_param_default(&var_name, default_value, loc);
        Ok(self.append_param_validation(base, &var_name, type_name.as_deref(), None, None, None, loc))
    }

    /// Wrap a lowered `param` default-assignment so the resulting value is
    /// validated against `type` (with optional `min`/`max`/`pattern`). Emits
    /// `if (true) { <default-assignment>; __cfparam_validate(<path>, ...); }`
    /// — there is no block statement, so a `true` If supplies the statement
    /// list. A missing / `any` type is a no-op (returns `base` unchanged).
    #[allow(clippy::too_many_arguments)]
    fn append_param_validation(
        &self,
        base: CfmlNode,
        var_name: &str,
        type_name: Option<&str>,
        min_expr: Option<Expression>,
        max_expr: Option<Expression>,
        pattern_expr: Option<Expression>,
        loc: SourceLocation,
    ) -> CfmlNode {
        let ty = match type_name {
            Some(t) if !t.is_empty() && !t.eq_ignore_ascii_case("any") => t.to_lowercase(),
            _ => return base,
        };
        let base_stmt = match base {
            CfmlNode::Statement(s) => s,
            other => return other,
        };
        // Build a (possibly dotted) lvalue expression for the variable so the
        // validator receives its current value.
        let mut parts = var_name.split('.');
        let mut value_expr = Expression::Identifier(Identifier {
            name: parts.next().unwrap_or("").to_string(),
            location: loc,
        });
        for part in parts {
            value_expr = Expression::MemberAccess(Box::new(MemberAccess {
                object: Box::new(value_expr),
                member: part.to_string(),
                null_safe: false,
                location: loc,
            }));
        }
        let str_lit = |s: &str| {
            Expression::Literal(Literal {
                value: LiteralValue::String(s.to_string()),
                location: loc,
            })
        };
        let empty = || str_lit("");
        let validate_call = Expression::FunctionCall(Box::new(FunctionCall {
            name: Box::new(Expression::Identifier(Identifier {
                name: "__cfparam_validate".to_string(),
                location: loc,
            })),
            arguments: vec![
                value_expr,
                str_lit(&ty),
                str_lit(var_name),
                min_expr.unwrap_or_else(empty),
                max_expr.unwrap_or_else(empty),
                pattern_expr.unwrap_or_else(empty),
            ],
            location: loc,
        }));
        let validate_stmt = Statement::Expression(ExpressionStatement {
            expr: validate_call,
            location: loc,
        });
        CfmlNode::Statement(Statement::If(Box::new(If {
            condition: Expression::Literal(Literal {
                value: LiteralValue::Bool(true),
                location: loc,
            }),
            then_branch: vec![base_stmt, validate_stmt],
            else_if: vec![],
            else_branch: None,
            else_location: None,
            generated: false,
            location: loc,
        })))
    }

    /// Parse a comma-separated `key = expr` list inside the parens of a
    /// script-call-with-body tag invocation, e.g. `variable="x", timeout=10`.
    /// Caller has already consumed the opening `(`; this stops at (but does
    /// not consume) the matching `)`.
    /// Lower a script-form use of a tag the engine does not implement to the
    /// same `__cftag_start(…)` [body] `__cftag_end()` sequence the tag
    /// preprocessor emits for `<cfX>` (GH #560).
    fn ext_tag_statement(
        bare: &str,
        attrs: Vec<(String, Expression)>,
        body: Option<Vec<Statement>>,
        loc: SourceLocation,
    ) -> CfmlNode {
        let call = |name: &str, arguments: Vec<Expression>| {
            Statement::Expression(ExpressionStatement {
                expr: Expression::FunctionCall(Box::new(FunctionCall {
                    name: Box::new(Expression::Identifier(Identifier {
                        name: name.to_string(),
                        location: loc.clone(),
                    })),
                    arguments,
                    location: loc.clone(),
                })),
                location: loc.clone(),
            })
        };
        let lit = |value: LiteralValue| Expression::Literal(Literal { value, location: loc.clone() });
        let pairs = attrs
            .into_iter()
            .map(|(k, v)| (lit(LiteralValue::String(k)), v))
            .collect();
        let mut stmts = vec![call(
            "__cftag_start",
            vec![
                lit(LiteralValue::String(bare.to_string())),
                Expression::Struct(Struct { pairs, ordered: false, location: loc.clone() }),
                lit(LiteralValue::Bool(body.is_some())),
            ],
        )];
        stmts.extend(body.unwrap_or_default());
        stmts.push(call("__cftag_end", Vec::new()));
        CfmlNode::Statement(Statement::Output(Output { body: stmts, location: loc }))
    }

    /// Consume the optional comma after one attribute of a statement-form script
    /// tag: `lock name="l", timeout=5 { … }`. Lucee takes commas, spaces or a mix,
    /// and one trailing comma before the body, but not `,,` or a leading comma.
    fn skip_attr_comma(&mut self) {
        if self.check(&Token::Comma)
            && (matches!(self.peek(1), Token::LBrace)
                || (self.is_tag_attr_key_at(1) && matches!(self.peek(2), Token::Equal)))
        {
            self.advance();
        }
    }

    fn parse_tag_call_attrs(&mut self) -> Result<Vec<(String, Expression)>, ParseError> {
        let mut attrs = Vec::new();
        while !self.check(&Token::RParen) && !self.is_at_end() {
            if !(self.is_identifier_like() && matches!(self.peek(1), Token::Equal)) {
                return Err(ParseError {
                    message: "expected key=value in tag call attributes".to_string(),
                    line: 0, column: 0,
                });
            }
            let key = self.extract_identifier()?;
            self.consume(&Token::Equal)?;
            let value = self.parse_expression()?;
            attrs.push((key, value));
            // Lucee lets a tag call's attributes be separated by whitespace
            // alone, as in tag syntax: `cfloop( from="1" to="2" index="i" )`.
            if !self.match_token(&Token::Comma)
                && !(self.is_identifier_like() && matches!(self.peek(1), Token::Equal))
            {
                break;
            }
        }
        Ok(attrs)
    }

    /// Build an assignment target from a (possibly scoped/dotted) name —
    /// "q" → Variable, "local.q"/"request.data.q" → a StructAccess chain — so
    /// the write flows through normal struct-assignment codegen. Mirrors the
    /// dotted-name handling in `lower_param_default`.
    fn assign_target_from_dotted(&self, var_name: &str, loc: SourceLocation) -> AssignTarget {
        match var_name.find('.') {
            None => AssignTarget::Variable(var_name.to_string()),
            Some(dot_pos) => {
                let root = var_name[..dot_pos].to_string();
                let rest = &var_name[dot_pos + 1..];
                let parts: Vec<&str> = rest.split('.').collect();
                let mut expr = Expression::Identifier(Identifier { name: root.clone(), location: loc });
                for part in parts.iter().take(parts.len() - 1) {
                    expr = Expression::MemberAccess(Box::new(MemberAccess {
                        object: Box::new(expr),
                        member: part.to_string(),
                        null_safe: false,
                        location: loc,
                    }));
                }
                let last_part = parts.last().unwrap().to_string();
                if parts.len() == 1 {
                    AssignTarget::StructAccess(
                        Box::new(Expression::Identifier(Identifier { name: root, location: loc })),
                        last_part,
                    )
                } else {
                    AssignTarget::StructAccess(Box::new(expr), last_part)
                }
            }
        }
    }

    /// If `expr` is a call to `cfqueryparam(...)` (script-statement form),
    /// return the param-struct expression to bind. The attributeCollection
    /// form (`cfqueryparam(attributeCollection = qp)`) yields the struct
    /// itself (it already carries value/cfsqltype/null/list/…); otherwise a
    /// struct is built from the args — named args keep their name, and a bare
    /// positional maps to `value` then `cfsqltype` (cfqueryparam's attribute
    /// order). Returns None for any other expression.
    fn cfqueryparam_call_struct(&self, expr: &Expression) -> Option<Expression> {
        let Expression::FunctionCall(fc) = expr else { return None; };
        let Expression::Identifier(id) = fc.name.as_ref() else { return None; };
        if !id.name.eq_ignore_ascii_case("cfqueryparam") {
            return None;
        }
        let loc = fc.location;
        if fc.arguments.len() == 1 {
            if let Expression::NamedArgument(na) = &fc.arguments[0] {
                if na.name.eq_ignore_ascii_case("attributecollection") {
                    return Some((*na.value).clone());
                }
            }
        }
        let mut pairs: Vec<(Expression, Expression)> = Vec::with_capacity(fc.arguments.len());
        let mut positional = 0;
        for arg in &fc.arguments {
            let (key, value) = match arg {
                Expression::NamedArgument(na) => (na.name.clone(), (*na.value).clone()),
                other => {
                    let k = if positional == 0 { "value" } else { "cfsqltype" };
                    positional += 1;
                    (k.to_string(), other.clone())
                }
            };
            pairs.push((
                Expression::Literal(Literal {
                    value: LiteralValue::String(key),
                    location: loc,
                }),
                value,
            ));
        }
        Some(Expression::Struct(Struct {
            pairs,
            ordered: false,
            location: loc,
        }))
    }

    /// Rewrite `cfqueryparam(...)` script statements appearing anywhere in a
    /// script `cfquery(){}` body into the same
    /// `writeOutput("?"); arrayAppend(__cfquery_params, <param-struct>);`
    /// shape the `<cfqueryparam>` TAG lowers to (see tag_parser.rs). Recurses
    /// through control flow so a cfqueryparam inside a loop/if — the Wheels
    /// databaseAdapters/Base.cfc bind-loop shape — is lowered too. Without
    /// this the call site was an undefined identifier and threw
    /// `Variable 'cfqueryparam' is undefined`.
    fn rewrite_cfqueryparam_stmts(&self, stmts: Vec<Statement>) -> Vec<Statement> {
        let mut out = Vec::with_capacity(stmts.len());
        for stmt in stmts {
            match stmt {
                Statement::Expression(es) => {
                    if let Some(param_expr) = self.cfqueryparam_call_struct(&es.expr) {
                        let loc = es.location;
                        let call = |name: &str, arguments: Vec<Expression>| {
                            Expression::FunctionCall(Box::new(FunctionCall {
                                name: Box::new(Expression::Identifier(Identifier {
                                    name: name.to_string(),
                                    location: loc,
                                })),
                                arguments,
                                location: loc,
                            }))
                        };
                        out.push(Statement::Expression(ExpressionStatement {
                            expr: call(
                                "writeOutput",
                                vec![Expression::Literal(Literal {
                                    value: LiteralValue::String("?".to_string()),
                                    location: loc,
                                })],
                            ),
                            location: loc,
                        }));
                        out.push(Statement::Expression(ExpressionStatement {
                            expr: call(
                                "arrayAppend",
                                vec![
                                    Expression::Identifier(Identifier {
                                        name: "__cfquery_params".to_string(),
                                        location: loc,
                                    }),
                                    param_expr,
                                ],
                            ),
                            location: loc,
                        }));
                    } else {
                        out.push(Statement::Expression(es));
                    }
                }
                Statement::If(mut i) => {
                    i.then_branch = self.rewrite_cfqueryparam_stmts(i.then_branch);
                    i.else_if = i
                        .else_if
                        .into_iter()
                        .map(|mut e| {
                            e.body = self.rewrite_cfqueryparam_stmts(e.body);
                            e
                        })
                        .collect();
                    i.else_branch = i.else_branch.map(|b| self.rewrite_cfqueryparam_stmts(b));
                    out.push(Statement::If(i));
                }
                Statement::For(mut f) => {
                    f.body = self.rewrite_cfqueryparam_stmts(f.body);
                    out.push(Statement::For(f));
                }
                Statement::ForIn(mut f) => {
                    f.body = self.rewrite_cfqueryparam_stmts(f.body);
                    out.push(Statement::ForIn(f));
                }
                Statement::While(mut w) => {
                    w.body = self.rewrite_cfqueryparam_stmts(w.body);
                    out.push(Statement::While(w));
                }
                Statement::Do(mut d) => {
                    d.body = self.rewrite_cfqueryparam_stmts(d.body);
                    out.push(Statement::Do(d));
                }
                Statement::Switch(mut s) => {
                    s.cases = s
                        .cases
                        .into_iter()
                        .map(|mut c| {
                            c.body = self.rewrite_cfqueryparam_stmts(c.body);
                            c
                        })
                        .collect();
                    s.default_case =
                        s.default_case.map(|b| self.rewrite_cfqueryparam_stmts(b));
                    out.push(Statement::Switch(s));
                }
                Statement::Try(mut t) => {
                    t.body = self.rewrite_cfqueryparam_stmts(t.body);
                    t.catches = t
                        .catches
                        .into_iter()
                        .map(|mut c| {
                            c.body = self.rewrite_cfqueryparam_stmts(c.body);
                            c
                        })
                        .collect();
                    t.finally_body =
                        t.finally_body.map(|b| self.rewrite_cfqueryparam_stmts(b));
                    out.push(Statement::Try(t));
                }
                Statement::Output(mut o) => {
                    o.body = self.rewrite_cfqueryparam_stmts(o.body);
                    out.push(Statement::Output(o));
                }
                other => out.push(other),
            }
        }
        out
    }

    /// Bind a `__cfinvoke(...)` call to its `returnVariable`, shared by every
    /// cfinvoke spelling (bare-attribute, parenthesised, with or without a child
    /// body). A STATIC name becomes a real lvalue so `local.rv` / `variables.x` /
    /// dotted paths go through the normal assignment path; a DYNAMIC one
    /// (`"#arguments.rv#"`) is assigned by name at runtime via setVariable; no
    /// name at all just invokes and drops the result.
    fn bind_invoke_result(
        &self,
        call: Expression,
        return_var_expr: Option<Expression>,
        loc: SourceLocation,
    ) -> CfmlNode {
        let rv = match return_var_expr {
            None => {
                return CfmlNode::Statement(Statement::Expression(ExpressionStatement {
                    expr: call,
                    location: loc,
                }))
            }
            Some(rv) => rv,
        };
        let rv_loc = rv.location();
        let static_name = match &rv {
            Expression::Literal(Literal { value: LiteralValue::String(s), .. }) => Some(s.clone()),
            Expression::Identifier(id) => Some(id.name.clone()),
            _ => None,
        };
        if let Some(name) = static_name {
            if !name.is_empty() {
                if let Some(lvalue) = self.returnvar_lvalue(&name, rv_loc) {
                    return CfmlNode::Statement(Statement::Expression(ExpressionStatement {
                        expr: Expression::BinaryOp(Box::new(BinaryOp {
                            left: Box::new(lvalue),
                            operator: BinaryOpType::Assign,
                            right: Box::new(call),
                            location: loc,
                        })),
                        location: loc,
                    }));
                }
            }
            // Empty/unusable static name: just invoke, drop the result.
            return CfmlNode::Statement(Statement::Expression(ExpressionStatement {
                expr: call,
                location: loc,
            }));
        }
        let set_call = Expression::FunctionCall(Box::new(FunctionCall {
            name: Box::new(Expression::Identifier(Identifier {
                name: "setVariable".to_string(),
                location: loc,
            })),
            arguments: vec![rv, call],
            location: loc,
        }));
        CfmlNode::Statement(Statement::Expression(ExpressionStatement {
            expr: set_call,
            location: loc,
        }))
    }

    /// The `__cftransaction_action(action, savepoint)` call for a transaction
    /// whose `action` attribute is anything but a literal `begin` (or absent),
    /// or `None` when it is a plain begin. A non-literal action is passed
    /// through for run-time dispatch.
    fn transaction_action_call(attrs: &[(String, Expression)], loc: SourceLocation) -> Option<Statement> {
        let action = attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case("action")).map(|(_, v)| v)?;
        if let Expression::Literal(Literal { value: LiteralValue::String(s), .. }) = action {
            if s.trim().eq_ignore_ascii_case("begin") {
                return None;
            }
        }
        Some(Self::transaction_action_call_unchecked(attrs, loc))
    }

    /// `__cftransaction_action(action, savepoint)` for `attrs`, whatever the
    /// action (an absent one is passed as `begin`).
    fn transaction_action_call_unchecked(attrs: &[(String, Expression)], loc: SourceLocation) -> Statement {
        let attr = |name: &str| attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
        let action = attr("action").unwrap_or(Expression::Literal(Literal {
            value: LiteralValue::String("begin".to_string()),
            location: loc,
        }));
        let savepoint = attr("savepoint").unwrap_or(Expression::Literal(Literal {
            value: LiteralValue::String(String::new()),
            location: loc,
        }));
        Statement::Expression(ExpressionStatement {
            expr: Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(Expression::Identifier(Identifier {
                    name: "__cftransaction_action".to_string(),
                    location: loc,
                })),
                arguments: vec![action, savepoint],
                location: loc,
            })),
            location: loc,
        })
    }

    /// Lower a script-call-with-body form (`cfsavecontent(...) { ... }`,
    /// `cflock(...) { ... }`, `cftransaction(...) { ... }`, `cfmail(...) { ... }`)
    /// into the same AST shape the angle-bracket tag forms produce.
    fn lower_script_body_tag(
        &self,
        tag: &str,
        attrs: Vec<(String, Expression)>,
        body: Vec<Statement>,
        loc: SourceLocation,
    ) -> CfmlNode {
        match tag {
            "cfsavecontent" => {
                // The variable= target may be unqualified ("cap") or scope-qualified
                // ("local.cap"); lower it to a proper AssignTarget so the capture
                // lands in the right scope rather than being silently discarded.
                let var_target = attrs.iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("variable"))
                    .map(|(_, v)| match v {
                        Expression::Literal(Literal { value: LiteralValue::String(s), .. }) => {
                            self.assign_target_from_dotted(s, loc)
                        }
                        other => self.expression_to_assign_target(other)
                            .unwrap_or_else(|_| AssignTarget::Variable("__savecontent_result".to_string())),
                    });
                let end_call = Expression::FunctionCall(Box::new(FunctionCall {
                    name: Box::new(Expression::Identifier(Identifier {
                        name: "__cfsavecontent_end".to_string(),
                        location: loc,
                    })),
                    arguments: vec![],
                    location: loc,
                }));
                // No `variable=`: a frame-local temp (`Statement::Var`), never an
                // unscoped name that lands in a shared component's `variables`
                // (GH #493 audit).
                let store = match var_target {
                    Some(target) => Statement::Assignment(Box::new(Assignment {
                        target,
                        value: end_call,
                        operator: AssignOp::Equal,
                        location: loc,
                        target_location: SourceLocation::SYNTHETIC,
                    })),
                    None => Statement::Var(Var {
                        name: "__savecontent_result".to_string(),
                        value: Some(end_call),
                        location: loc,
                    }),
                };
                let mut stmts = vec![Statement::Expression(ExpressionStatement {
                    expr: Expression::FunctionCall(Box::new(FunctionCall {
                        name: Box::new(Expression::Identifier(Identifier {
                            name: "__cfsavecontent_start".to_string(),
                            location: loc,
                        })),
                        arguments: vec![capture_key("cfsavecontent", loc)],
                        location: loc,
                    })),
                    location: loc,
                })];
                stmts.extend(body);
                stmts.push(store);
                CfmlNode::Statement(Statement::Output(Output { body: stmts, location: loc }))
            }
            "cfquery" => {
                // Script cfquery(name="q", datasource="ds", ...) { body } mirrors
                // the dynamic angle-bracket <cfquery> path: the body runs inside a
                // savecontent capture (so its output builds the SQL string) while
                // any cfqueryparam appends to __cfquery_params, then queryExecute
                // runs the captured SQL. Without this, the trailing `{ ... }` was
                // mis-parsed as a struct literal (issue #68).
                // Options struct: EVERY attribute (name, result, datasource,
                // attributeCollection, …) — queryExecute's third argument.
                // The VM intercept expands attributeCollection and delivers
                // `name`/`result` into the caller's scope at runtime (they
                // can be dotted, e.g. Wheels' name="local.query" +
                // result="local.wheels.result", and may only be known at
                // runtime inside an attributeCollection). The __cfquery_tag
                // marker tells the intercept this call came from cfquery, so
                // `name` is honored (direct queryExecute ignores it, like
                // Lucee) and only set when a resultset came back (Lucee
                // leaves `name` untouched for INSERT/UPDATE/DDL).
                let mut pairs: Vec<(Expression, Expression)> = attrs.iter()
                    .map(|(k, v)| {
                        // A bare identifier as the name attr (name=q1) targets
                        // the variable called q1 — normalize to its string.
                        let value = if k.eq_ignore_ascii_case("name") {
                            match v {
                                Expression::Identifier(id) => Expression::Literal(Literal {
                                    value: LiteralValue::String(id.name.clone()),
                                    location: loc,
                                }),
                                other => other.clone(),
                            }
                        } else {
                            v.clone()
                        };
                        (
                            Expression::Literal(Literal {
                                value: LiteralValue::String(k.clone()),
                                location: loc,
                            }),
                            value,
                        )
                    })
                    .collect();
                if !attrs.iter().any(|(k, _)| {
                    k.eq_ignore_ascii_case("name") || k.eq_ignore_ascii_case("attributecollection")
                }) {
                    // Pre-#90 leniency: a nameless script cfquery still
                    // populates `queryResult` (Lucee would require name).
                    pairs.push((
                        Expression::Literal(Literal {
                            value: LiteralValue::String("name".to_string()),
                            location: loc,
                        }),
                        Expression::Literal(Literal {
                            value: LiteralValue::String("queryResult".to_string()),
                            location: loc,
                        }),
                    ));
                }
                pairs.push((
                    Expression::Literal(Literal {
                        value: LiteralValue::String("__cfquery_tag".to_string()),
                        location: loc,
                    }),
                    Expression::Literal(Literal {
                        value: LiteralValue::Bool(true),
                        location: loc,
                    }),
                ));
                let opts_struct = Expression::Struct(Struct {
                    pairs,
                    ordered: false,
                    location: loc,
                });
                let call = |name: &str, arguments: Vec<Expression>| Expression::FunctionCall(Box::new(FunctionCall {
                    name: Box::new(Expression::Identifier(Identifier { name: name.to_string(), location: loc })),
                    arguments,
                    location: loc,
                }));
                let mut stmts = vec![
                    // __cfquery_params = [];
                    Statement::Assignment(Box::new(Assignment {
                        target: AssignTarget::Variable("__cfquery_params".to_string()),
                        value: Expression::Array(Array { elements: vec![], location: loc }),
                        operator: AssignOp::Equal,
                        location: loc,
                        target_location: SourceLocation::SYNTHETIC,
                    })),
                    // __cfsavecontent_start();
                    Statement::Expression(ExpressionStatement {
                        expr: call("__cfsavecontent_start", vec![capture_key("cfquery", loc)]),
                        location: loc,
                    }),
                ];
                // Lower any script-statement cfqueryparam(...) in the body to
                // writeOutput("?") + arrayAppend(__cfquery_params, …), matching
                // the <cfqueryparam> tag path (recurses through control flow).
                stmts.extend(self.rewrite_cfqueryparam_stmts(body));
                // queryExecute(__cfsavecontent_end(), __cfquery_params, OPTS);
                // — the VM intercept delivers name=/result= from OPTS.
                stmts.push(Statement::Expression(ExpressionStatement {
                    expr: call("queryExecute", vec![
                        call("__cfsavecontent_end", vec![]),
                        Expression::Identifier(Identifier { name: "__cfquery_params".to_string(), location: loc }),
                        opts_struct,
                    ]),
                    location: loc,
                }));
                CfmlNode::Statement(Statement::Output(Output { body: stmts, location: loc }))
            }
            // Script `cfzip( file=… ) { cfzipparam( source=… ); }`. The body runs
            // after seeding __cfzip_params = [], each cfzipparam(...) appends to
            // it (including from inside for/if), then cfzip({...attrs}, params)
            // runs. Without this the trailing `{ … }` parsed as a struct literal
            // and the whole component failed to compile.
            "cfzip" => {
                let call = |name: &str, arguments: Vec<Expression>| Expression::FunctionCall(Box::new(FunctionCall {
                    name: Box::new(Expression::Identifier(Identifier { name: name.to_string(), location: loc })),
                    arguments,
                    location: loc,
                }));
                // `name=` / `variable=` name the result variable (cfzip action=list),
                // every other attribute is an option.
                let result_var = attrs.iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("name") || k.eq_ignore_ascii_case("variable"))
                    .and_then(|(_, v)| match v {
                        Expression::Literal(Literal { value: LiteralValue::String(s), .. }) => Some(s.clone()),
                        Expression::Identifier(id) => Some(id.name.clone()),
                        _ => None,
                    });
                let opts_struct = Expression::Struct(Struct {
                    pairs: attrs.iter()
                        .filter(|(k, _)| !k.eq_ignore_ascii_case("name") && !k.eq_ignore_ascii_case("variable"))
                        .map(|(k, v)| (
                            Expression::Literal(Literal {
                                value: LiteralValue::String(k.to_lowercase()),
                                location: loc,
                            }),
                            v.clone(),
                        ))
                        .collect(),
                    ordered: false,
                    location: loc,
                });
                let mut stmts = vec![
                    Statement::Assignment(Box::new(Assignment {
                        target: AssignTarget::Variable("__cfzip_params".to_string()),
                        value: Expression::Array(Array { elements: vec![], location: loc }),
                        operator: AssignOp::Equal,
                        location: loc,
                        target_location: SourceLocation::SYNTHETIC,
                    })),
                ];
                stmts.extend(body);
                let zip_call = call("cfzip", vec![
                    opts_struct,
                    Expression::Identifier(Identifier { name: "__cfzip_params".to_string(), location: loc }),
                ]);
                stmts.push(match result_var {
                    Some(name) if !name.is_empty() => Statement::Assignment(Box::new(Assignment {
                        target: AssignTarget::Variable(name),
                        value: zip_call,
                        operator: AssignOp::Equal,
                        location: loc,
                        target_location: SourceLocation::SYNTHETIC,
                    })),
                    _ => Statement::Expression(ExpressionStatement { expr: zip_call, location: loc }),
                });
                CfmlNode::Statement(Statement::Output(Output { body: stmts, location: loc }))
            }
            // Script `storedproc procedure=… datasource=… { procparam …; procresult …; }`
            // (GH #485). Lowers to the same `CALL proc(?,?)` queryExecute the
            // `<cfstoredproc>` tag builds, with the params collected at RUNTIME
            // so a `procparam` inside `if`/`for` is seen. `procresult name="x"`
            // names the result variable; without one it is `cfresult`, as in tag
            // form.
            "cfstoredproc" => {
                let call = |name: &str, arguments: Vec<Expression>| Expression::FunctionCall(Box::new(FunctionCall {
                    name: Box::new(Expression::Identifier(Identifier { name: name.to_string(), location: loc })),
                    arguments,
                    location: loc,
                }));
                let str_lit = |t: &str| Expression::Literal(Literal {
                    value: LiteralValue::String(t.to_string()),
                    location: loc,
                });
                let ident = |n: &str| Expression::Identifier(Identifier { name: n.to_string(), location: loc });
                let concat = |l: Expression, r: Expression| Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(l),
                    operator: BinaryOpType::Concat,
                    right: Box::new(r),
                    location: loc,
                }));
                let pick = |want: &str| attrs.iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(want))
                    .map(|(_, v)| v.clone());

                // `procresult name="x"` lowers to a marker assignment the body
                // carries; lift the name out of it and drop the marker, so the
                // result lands in the variable the author named.
                let mut proc_results: Vec<(String, Expression, Expression)> = Vec::new();
                let body: Vec<Statement> = body
                    .into_iter()
                    .filter(|st| {
                        if let Statement::Assignment(a) = st {
                            if matches!(&a.target, AssignTarget::Variable(n) if n == PROC_RESULT_MARKER) {
                                if let Expression::Array(arr) = &a.value {
                                    if let [Expression::Literal(Literal { value: LiteralValue::String(nm), .. }), set, maxrows] = arr.elements.as_slice() {
                                        if !nm.is_empty() {
                                            proc_results.push((nm.clone(), set.clone(), maxrows.clone()));
                                        }
                                    }
                                }
                                return false;
                            }
                        }
                        true
                    })
                    .collect();

                let procedure = pick("procedure").unwrap_or_else(|| str_lit(""));
                let mut stmts = vec![Statement::Assignment(Box::new(Assignment {
                    target: AssignTarget::Variable("__cfproc_params".to_string()),
                    value: Expression::Array(Array { elements: vec![], location: loc }),
                    operator: AssignOp::Equal,
                    location: loc,
                    target_location: SourceLocation::SYNTHETIC,
                }))];
                // OUT/INOUT procparams with a literal `variable`: their values are
                // assigned after the call, so the names must be known here.
                let mut out_vars: Vec<String> = Vec::new();
                collect_proc_out_vars(&body, &mut out_vars);
                stmts.extend(body);

                // "?,?," trimmed of its trailing comma — empty when no params.
                let n_params = call("arrayLen", vec![ident("__cfproc_params")]);
                let placeholders = Expression::Ternary(Box::new(Ternary {
                    condition: Box::new(Expression::BinaryOp(Box::new(BinaryOp {
                        left: Box::new(n_params.clone()),
                        operator: BinaryOpType::Equal,
                        right: Box::new(Expression::Literal(Literal {
                            value: LiteralValue::Int(0),
                            location: loc,
                        })),
                        location: loc,
                    }))),
                    then_expr: Box::new(str_lit("")),
                    else_expr: Box::new(call("reReplace", vec![
                        call("repeatString", vec![str_lit("?,"), n_params]),
                        str_lit(",$"),
                        str_lit(""),
                        str_lit("one"),
                    ])),
                    location: loc,
                }));
                let sql = concat(
                    concat(concat(str_lit("CALL "), procedure), str_lit("(")),
                    concat(placeholders, str_lit(")")),
                );

                let mut qe_args = vec![sql, ident("__cfproc_params")];
                let mut opt_pairs = Vec::new();
                if let Some(ds) = pick("datasource") {
                    opt_pairs.push((str_lit("datasource"), ds));
                }
                let assign = |name: &str, value: Expression| Statement::Assignment(Box::new(Assignment {
                    target: AssignTarget::Variable(name.to_string()),
                    value,
                    operator: AssignOp::Equal,
                    location: loc,
                    target_location: SourceLocation::SYNTHETIC,
                }));
                // returnCode=true: the procedure's return value, as
                // result.statusCode. result="x": { executionTime, statusCode }.
                // (Lucee sets no `cfstoredproc` variable, so neither do we.)
                let want_rc = pick("returncode").is_some_and(|e| match e {
                    Expression::Literal(Literal { value: LiteralValue::Bool(b), .. }) => b,
                    Expression::Literal(Literal { value: LiteralValue::String(s), .. }) => {
                        matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "yes" | "1")
                    }
                    Expression::Literal(Literal { value: LiteralValue::Int(i), .. }) => i != 0,
                    _ => false,
                });
                let result_attr = match pick("result") {
                    Some(Expression::Literal(Literal { value: LiteralValue::String(s), .. })) if !s.is_empty() => Some(s),
                    _ => None,
                };
                let proc_mode = !out_vars.is_empty() || want_rc;
                if want_rc || result_attr.is_some() {
                    stmts.push(assign(cfml_source::lowering::PROC_START_TICK_VAR, call("getTickCount", vec![])));
                }
                if proc_results.is_empty() && !proc_mode {
                    if !opt_pairs.is_empty() {
                        qe_args.push(Expression::Struct(Struct { pairs: opt_pairs, ordered: false, location: loc }));
                    }
                    stmts.push(assign("cfresult", call("queryExecute", qe_args)));
                } else {
                    // Fetch every result set; each procresult takes the one its
                    // resultSet names. A set the procedure didn't return leaves
                    // its variable unset. With OUT parameters the result is
                    // `{ resultSets, outputs }` and each `variable` takes its
                    // value (NULL as "").
                    let rt = if !proc_mode {
                        cfml_source::query_options::RESULT_SETS_RETURN_TYPE
                    } else if want_rc {
                        cfml_source::query_options::PROC_RESULT_RC_RETURN_TYPE
                    } else {
                        cfml_source::query_options::PROC_RESULT_RETURN_TYPE
                    };
                    opt_pairs.push((str_lit("returnType"), str_lit(rt)));
                    qe_args.push(Expression::Struct(Struct { pairs: opt_pairs, ordered: false, location: loc }));
                    if !proc_mode {
                        stmts.push(assign(cfml_source::lowering::PROC_RESULT_SETS_VAR, call("queryExecute", qe_args)));
                    } else {
                        stmts.push(assign(cfml_source::lowering::PROC_RESULT_VAR, call("queryExecute", qe_args)));
                        stmts.push(assign(cfml_source::lowering::PROC_RESULT_SETS_VAR, Expression::MemberAccess(Box::new(MemberAccess {
                            object: Box::new(ident(cfml_source::lowering::PROC_RESULT_VAR)),
                            member: "resultSets".to_string(),
                            null_safe: false,
                            location: loc,
                        }))));
                    }
                    if !proc_results.is_empty() {
                        // A driver without multi-set support may hand back one query, and a
                        // procedure that returns no result set yields the mutation struct.
                        let rs_or_empty = Expression::Ternary(Box::new(Ternary {
                            condition: Box::new(call("isQuery", vec![ident(cfml_source::lowering::PROC_RESULT_SETS_VAR)])),
                            then_expr: Box::new(Expression::Array(Array { elements: vec![ident(cfml_source::lowering::PROC_RESULT_SETS_VAR)], location: loc })),
                            else_expr: Box::new(Expression::Array(Array { elements: vec![], location: loc })),
                            location: loc,
                        }));
                        stmts.push(assign(cfml_source::lowering::PROC_RESULT_SETS_VAR, Expression::Ternary(Box::new(Ternary {
                            condition: Box::new(call("isArray", vec![ident(cfml_source::lowering::PROC_RESULT_SETS_VAR)])),
                            then_expr: Box::new(ident(cfml_source::lowering::PROC_RESULT_SETS_VAR)),
                            else_expr: Box::new(rs_or_empty),
                            location: loc,
                        }))));
                    }
                    for (name, set, maxrows) in proc_results {
                        let rs = ident(cfml_source::lowering::PROC_RESULT_SETS_VAR);
                        let mut then_branch = vec![assign(&name, Expression::ArrayAccess(Box::new(ArrayAccess {
                            array: Box::new(rs.clone()),
                            index: Box::new(set.clone()),
                            location: loc,
                        })))];
                        // maxRows caps the rows kept; -1 (the default) or any
                        // negative value is no limit.
                        let unlimited = matches!(&maxrows, Expression::Literal(Literal { value: LiteralValue::Int(n), .. }) if *n < 0);
                        if !unlimited {
                            let m = || call("val", vec![maxrows.clone()]);
                            let bin = |l: Expression, op: BinaryOpType, r: Expression| Expression::BinaryOp(Box::new(BinaryOp {
                                left: Box::new(l), operator: op, right: Box::new(r), location: loc,
                            }));
                            let count = Expression::MemberAccess(Box::new(MemberAccess {
                                object: Box::new(ident(&name)),
                                member: "recordCount".to_string(),
                                null_safe: false,
                                location: loc,
                            }));
                            let zero = Expression::Literal(Literal { value: LiteralValue::Int(0), location: loc });
                            then_branch.push(Statement::If(Box::new(If {
                                condition: bin(
                                    bin(m(), BinaryOpType::GreaterEqual, zero),
                                    BinaryOpType::And,
                                    bin(count, BinaryOpType::Greater, m()),
                                ),
                                // maxRows=0 keeps no rows: querySlice's 0
                                // length means "to the end", so build the
                                // empty query from the columns instead (as the
                                // tag form does).
                                then_branch: vec![assign(&name, Expression::Ternary(Box::new(Ternary {
                                    condition: Box::new(m()),
                                    then_expr: Box::new(call("querySlice", vec![
                                        ident(&name),
                                        Expression::Literal(Literal { value: LiteralValue::Int(1), location: loc }),
                                        m(),
                                    ])),
                                    else_expr: Box::new(call("queryNew", vec![Expression::MemberAccess(Box::new(MemberAccess {
                                        object: Box::new(ident(&name)),
                                        member: "columnList".to_string(),
                                        null_safe: false,
                                        location: loc,
                                    }))])),
                                    location: loc,
                                })))],
                                else_if: vec![],
                                else_branch: None,
                                else_location: None,
                                generated: false,
                                location: loc,
                            })));
                        }
                        stmts.push(Statement::If(Box::new(If {
                            condition: Expression::BinaryOp(Box::new(BinaryOp {
                                left: Box::new(call("arrayLen", vec![rs.clone()])),
                                operator: BinaryOpType::GreaterEqual,
                                right: Box::new(set),
                                location: loc,
                            })),
                            then_branch,
                            else_if: vec![],
                            else_branch: None,
                            else_location: None,
                            generated: false,
                            location: loc,
                        })));
                    }
                    for v in &out_vars {
                        let value = Expression::Elvis(Box::new(Elvis {
                            left: Box::new(Expression::ArrayAccess(Box::new(ArrayAccess {
                                array: Box::new(Expression::MemberAccess(Box::new(MemberAccess {
                                    object: Box::new(ident(cfml_source::lowering::PROC_RESULT_VAR)),
                                    member: "outputs".to_string(),
                                    null_safe: false,
                                    location: loc,
                                }))),
                                index: Box::new(str_lit(v)),
                                location: loc,
                            }))),
                            right: Box::new(str_lit("")),
                            location: loc,
                        }));
                        // A dotted or scoped `variable` (`local.x`) goes through
                        // setVariable; a plain name is an ordinary assignment.
                        stmts.push(if v.contains('.') {
                            Statement::Expression(ExpressionStatement {
                                expr: call("setVariable", vec![str_lit(v), value]),
                                location: loc,
                            })
                        } else {
                            assign(v, value)
                        });
                    }
                }
                let elapsed = || Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(call("getTickCount", vec![])),
                    operator: BinaryOpType::Sub,
                    right: Box::new(ident(cfml_source::lowering::PROC_START_TICK_VAR)),
                    location: loc,
                }));
                let status = || if want_rc {
                    Expression::MemberAccess(Box::new(MemberAccess {
                        object: Box::new(ident(cfml_source::lowering::PROC_RESULT_VAR)),
                        member: "statusCode".to_string(),
                        null_safe: false,
                        location: loc,
                    }))
                } else {
                    Expression::Literal(Literal { value: LiteralValue::Int(0), location: loc })
                };
                let info = || Expression::Struct(Struct {
                    pairs: vec![(str_lit("executionTime"), elapsed()), (str_lit("statusCode"), status())],
                    ordered: false,
                    location: loc,
                });
                if let Some(r) = &result_attr {
                    stmts.push(if r.contains('.') {
                        Statement::Expression(ExpressionStatement {
                            expr: call("setVariable", vec![str_lit(r), info()]),
                            location: loc,
                        })
                    } else {
                        assign(r, info())
                    });
                }
                CfmlNode::Statement(Statement::Output(Output { body: stmts, location: loc }))
            }
            // Script `cfinvoke( component=…, method=… ) { cfinvokeArgument(…); }`.
            // The child arguments accumulate into __cfinvoke_args at runtime, so
            // an argument added inside `if`/`for` is seen — then the same
            // `__cfinvoke(component, method, args)` call the bare-attribute form
            // builds runs with them.
            "cfinvoke" => {
                let pick = |want: &str| attrs.iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(want))
                    .map(|(_, v)| v.clone());
                let str_lit = |s: &str| Expression::Literal(Literal {
                    value: LiteralValue::String(s.to_string()),
                    location: loc,
                });
                // Attributes other than the four structural ones are argument
                // values, exactly as in the tag form (`<cfinvoke … arg1="x">`).
                let seed_pairs: Vec<(Expression, Expression)> = attrs.iter()
                    .filter(|(k, _)| !matches!(k.to_lowercase().as_str(),
                        "component" | "method" | "returnvariable" | "argumentcollection"))
                    .map(|(k, v)| (str_lit(k), v.clone()))
                    .collect();
                // `Var`: the accumulator is frame-local, not the shared
                // component `variables` scope (GH #493 audit).
                let mut stmts = vec![
                    Statement::Var(Var {
                        name: "__cfinvoke_args".to_string(),
                        value: Some(Expression::Struct(Struct { pairs: seed_pairs, ordered: false, location: loc })),
                        location: loc,
                    }),
                ];
                stmts.extend(body);
                let args_expr = pick("argumentcollection").unwrap_or_else(||
                    Expression::Identifier(Identifier { name: "__cfinvoke_args".to_string(), location: loc }));
                let call = Expression::FunctionCall(Box::new(FunctionCall {
                    name: Box::new(Expression::Identifier(Identifier {
                        name: "__cfinvoke".to_string(),
                        location: loc,
                    })),
                    arguments: vec![
                        pick("component").unwrap_or_else(|| str_lit("")),
                        pick("method").unwrap_or_else(|| str_lit("")),
                        args_expr,
                    ],
                    location: loc,
                }));
                match self.bind_invoke_result(call, pick("returnvariable"), loc) {
                    CfmlNode::Statement(st) => stmts.push(st),
                    _ => {}
                }
                CfmlNode::Statement(Statement::Output(Output { body: stmts, location: loc }))
            }
            "cfhttp" => {
                // Script cfhttp(url=…, method=…, result=…) { body } mirrors the
                // dynamic angle-bracket <cfhttp> path: the body runs after
                // seeding __cfhttp_params = [], each cfhttpparam(...) appends to
                // it (incl. inside for/if), then cfhttp({...attrs, params}) runs.
                // Without this the trailing `{ ... }` was mis-parsed as a struct
                // literal, dropping params in control flow (issue #55).
                let result_name = attrs.iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("result"))
                    .and_then(|(_, v)| match v {
                        Expression::Literal(Literal { value: LiteralValue::String(s), .. }) => Some(s.clone()),
                        Expression::Identifier(id) => Some(id.name.clone()),
                        _ => None,
                    })
                    .unwrap_or_else(|| "cfhttp".to_string());
                // Options struct: every attribute except `result`, plus the
                // runtime-collected params array.
                let mut pairs: Vec<(Expression, Expression)> = attrs.iter()
                    .filter(|(k, _)| !k.eq_ignore_ascii_case("result"))
                    .map(|(k, v)| (
                        Expression::Literal(Literal {
                            value: LiteralValue::String(k.clone()),
                            location: loc,
                        }),
                        v.clone(),
                    ))
                    .collect();
                pairs.push((
                    Expression::Literal(Literal {
                        value: LiteralValue::String("params".to_string()),
                        location: loc,
                    }),
                    Expression::Identifier(Identifier { name: "__cfhttp_params".to_string(), location: loc }),
                ));
                let opts_struct = Expression::Struct(Struct { pairs, ordered: false, location: loc });
                let call = |name: &str, arguments: Vec<Expression>| Expression::FunctionCall(Box::new(FunctionCall {
                    name: Box::new(Expression::Identifier(Identifier { name: name.to_string(), location: loc })),
                    arguments,
                    location: loc,
                }));
                let mut stmts = vec![
                    // __cfhttp_params = [];
                    Statement::Assignment(Box::new(Assignment {
                        target: AssignTarget::Variable("__cfhttp_params".to_string()),
                        value: Expression::Array(Array { elements: vec![], location: loc }),
                        operator: AssignOp::Equal,
                        location: loc,
                        target_location: SourceLocation::SYNTHETIC,
                    })),
                ];
                stmts.extend(body);
                // RESULT = cfhttp({ ...attrs, params: __cfhttp_params });
                stmts.push(Statement::Assignment(Box::new(Assignment {
                    target: self.assign_target_from_dotted(&result_name, loc),
                    value: call("cfhttp", vec![opts_struct]),
                    operator: AssignOp::Equal,
                    location: loc,
                    target_location: SourceLocation::SYNTHETIC,
                })));
                CfmlNode::Statement(Statement::Output(Output { body: stmts, location: loc }))
            }
            "cflock" => {
                let attrs_struct = Expression::Struct(Struct {
                    pairs: attrs.iter().map(|(k, v)| (
                        Expression::Literal(Literal {
                            value: LiteralValue::String(k.clone()),
                            location: loc,
                        }),
                        v.clone(),
                    )).collect(),
                    ordered: false,
                    location: loc,
                });
                // __cflock_end gets the same attribute set as __cflock_start, so a
                // scope= lock (which has no name=) resolves to the same key.
                let lock_start_call = Expression::FunctionCall(Box::new(FunctionCall {
                    name: Box::new(Expression::Identifier(Identifier {
                        name: "__cflock_start".to_string(), location: loc,
                    })),
                    arguments: vec![attrs_struct.clone()],
                    location: loc,
                }));
                let lock_end = Statement::Expression(ExpressionStatement {
                    expr: Expression::FunctionCall(Box::new(FunctionCall {
                        name: Box::new(Expression::Identifier(Identifier {
                            name: "__cflock_end".to_string(), location: loc,
                        })),
                        arguments: vec![attrs_struct],
                        location: loc,
                    })),
                    location: loc,
                });
                let try_stmt = Statement::Try(Try {
                    body,
                    catches: vec![],
                    finally_body: Some(vec![lock_end]),
                    finally_location: Some(SourceLocation::SYNTHETIC),
                    generated: false,
                    location: loc,
                });
                // if (__cflock_start(attrs)) { try { body } finally { __cflock_end } } —
                // a throwOnTimeout="false" timeout skips the body.
                let lock_stmt = Statement::If(Box::new(If {
                    condition: lock_start_call,
                    then_branch: vec![try_stmt],
                    else_if: vec![],
                    else_branch: None,
                    else_location: None,
                    generated: false,
                    location: loc,
                }));
                CfmlNode::Statement(Statement::Output(Output {
                    body: vec![lock_stmt],
                    location: loc,
                }))
            }
            "cftransaction" => {
                // __cftransaction_start("begin"); try { body; __cftransaction_commit(); }
                // catch (any e) { __cftransaction_rollback(); throw e; }
                //
                // `transaction action="commit|rollback|setsavepoint" { body }` is,
                // on Lucee 7.1, the action followed by the body inside a block:
                // nested, the action acts on the enclosing transaction and the
                // body joins it; at top level the action finds nothing to act on
                // and the body runs as a transaction of its own.
                let mut body = body;
                if let Some(action_call) = Self::transaction_action_call(&attrs, loc) {
                    body.insert(0, action_call);
                }
                // `isolation` and `datasource` used to be dropped here — the
                // BLOCK form `transaction datasource="other" { … }` silently ran
                // on the DEFAULT datasource while the tag form honoured the
                // attribute (docs known-issues §27).
                let attr_or_empty = |name: &str| {
                    attrs
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(name))
                        .map(|(_, v)| v.clone())
                        .unwrap_or(Expression::Literal(Literal {
                            value: LiteralValue::String(String::new()),
                            location: loc,
                        }))
                };
                CfmlNode::Statement(Statement::Output(Output {
                    body: cfml_ast::tag_build::transaction_block(attr_or_empty("isolation"), attr_or_empty("datasource"), body, loc),
                    location: loc,
                }))
            }
            "cfmail" => {
                // Capture the body text via savecontent, then call __cfmail({...attrs, body: captured}).
                let capture_var = "__cfmail_body_capture".to_string();
                let mut stmts: Vec<Statement> = Vec::new();
                // Seed the runtime arrays that script-form cfmailpart/cfmailparam
                // statements in the body append to (mirrors the angle-bracket
                // runtime cfmail path). __cfmail forwards them as parts/params.
                // `Var`: frame-local, not the shared component `variables`
                // scope (GH #493 audit).
                for arr in ["__cfmail_params", "__cfmail_parts"] {
                    stmts.push(Statement::Var(Var {
                        name: arr.to_string(),
                        value: Some(Expression::Array(Array { elements: vec![], location: loc })),
                        location: loc,
                    }));
                }
                stmts.push(Statement::Expression(ExpressionStatement {
                    expr: Expression::FunctionCall(Box::new(FunctionCall {
                        name: Box::new(Expression::Identifier(Identifier {
                            name: "__cfsavecontent_start".to_string(), location: loc,
                        })),
                        arguments: vec![capture_key("cfmail", loc)],
                        location: loc,
                    })),
                    location: loc,
                }));
                stmts.extend(body);
                stmts.push(Statement::Var(Var {
                    name: capture_var.clone(),
                    value: Some(Expression::FunctionCall(Box::new(FunctionCall {
                        name: Box::new(Expression::Identifier(Identifier {
                            name: "__cfsavecontent_end".to_string(), location: loc,
                        })),
                        arguments: vec![],
                        location: loc,
                    }))),
                    location: loc,
                }));
                // Build {attrs..., body: __cfmail_body_capture}
                let mut pairs: Vec<(Expression, Expression)> = attrs.iter().map(|(k, v)| (
                    Expression::Literal(Literal {
                        value: LiteralValue::String(k.clone()),
                        location: loc,
                    }),
                    v.clone(),
                )).collect();
                pairs.push((
                    Expression::Literal(Literal {
                        value: LiteralValue::String("body".to_string()),
                        location: loc,
                    }),
                    Expression::Identifier(Identifier {
                        name: capture_var, location: loc,
                    }),
                ));
                for arr in ["params", "parts"] {
                    pairs.push((
                        Expression::Literal(Literal {
                            value: LiteralValue::String(arr.to_string()),
                            location: loc,
                        }),
                        Expression::Identifier(Identifier {
                            name: format!("__cfmail_{}", arr), location: loc,
                        }),
                    ));
                }
                let opts_struct = Expression::Struct(Struct {
                    pairs, ordered: false, location: loc,
                });
                stmts.push(Statement::Expression(ExpressionStatement {
                    expr: Expression::FunctionCall(Box::new(FunctionCall {
                        name: Box::new(Expression::Identifier(Identifier {
                            name: "__cfmail".to_string(), location: loc,
                        })),
                        arguments: vec![opts_struct],
                        location: loc,
                    })),
                    location: loc,
                }));
                CfmlNode::Statement(Statement::Output(Output { body: stmts, location: loc }))
            }
            _ => unreachable!("unknown body tag: {}", tag),
        }
    }

    /// Build a `{ key: value, ... }` struct literal from parsed tag-call attrs.
    fn attrs_to_struct_literal(
        &self,
        attrs: &[(String, Expression)],
        loc: SourceLocation,
    ) -> Expression {
        Expression::Struct(Struct {
            pairs: attrs.iter().map(|(k, v)| (
                Expression::Literal(Literal {
                    value: LiteralValue::String(k.clone()),
                    location: loc,
                }),
                v.clone(),
            )).collect(),
            ordered: false,
            location: loc,
        })
    }

    /// Build an `arrayAppend(<array_var>, <value>)` statement-expression.
    fn array_append_stmt(
        &self,
        array_var: &str,
        value: Expression,
        loc: SourceLocation,
    ) -> CfmlNode {
        CfmlNode::Statement(Statement::Expression(ExpressionStatement {
            expr: Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(Expression::Identifier(Identifier {
                    name: "arrayAppend".to_string(),
                    location: loc,
                })),
                arguments: vec![
                    Expression::Identifier(Identifier {
                        name: array_var.to_string(),
                        location: loc,
                    }),
                    value,
                ],
                location: loc,
            })),
            location: loc,
        }))
    }

    /// Lower a script-statement `cfmailpart(...) { body }`: capture the part's
    /// own body via a nested savecontent, then append `{ ...attrs, body }` to
    /// the runtime `__cfmail_parts` array seeded by the surrounding script
    /// `cfmail(){ }` block. Mirrors the tag-form runtime cfmailpart lowering.
    fn lower_script_mailpart(
        &self,
        attrs: Vec<(String, Expression)>,
        body: Vec<Statement>,
        loc: SourceLocation,
    ) -> CfmlNode {
        let mut stmts: Vec<Statement> = Vec::new();
        // __cfsavecontent_start();
        stmts.push(Statement::Expression(ExpressionStatement {
            expr: Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(Expression::Identifier(Identifier {
                    name: "__cfsavecontent_start".to_string(), location: loc,
                })),
                arguments: vec![capture_key("cfmailpart", loc)],
                location: loc,
            })),
            location: loc,
        }));
        stmts.extend(body);
        // { ...attrs, body: __cfsavecontent_end() } — the end() call is
        // evaluated during struct construction, i.e. after the body output.
        let mut pairs: Vec<(Expression, Expression)> = attrs.iter().map(|(k, v)| (
            Expression::Literal(Literal {
                value: LiteralValue::String(k.clone()),
                location: loc,
            }),
            v.clone(),
        )).collect();
        pairs.push((
            Expression::Literal(Literal {
                value: LiteralValue::String("body".to_string()),
                location: loc,
            }),
            Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(Expression::Identifier(Identifier {
                    name: "__cfsavecontent_end".to_string(), location: loc,
                })),
                arguments: vec![],
                location: loc,
            })),
        ));
        let part_struct = Expression::Struct(Struct { pairs, ordered: false, location: loc });
        if let CfmlNode::Statement(s) = self.array_append_stmt("__cfmail_parts", part_struct, loc) {
            stmts.push(s);
        }
        CfmlNode::Statement(Statement::Output(Output { body: stmts, location: loc }))
    }

    fn parse_lock(&mut self, loc: SourceLocation) -> Result<CfmlNode, ParseError> {
        // Parse key=value attributes before the block
        let mut attrs: Vec<(String, Expression)> = Vec::new();
        while let Token::Identifier(_) = self.peek(0) {
            if matches!(self.peek(1), Token::Equal) {
                let key = self.extract_identifier()?;
                self.consume(&Token::Equal)?;
                let value = self.parse_expression()?;
                self.skip_attr_comma();
                attrs.push((key, value));
            } else {
                break;
            }
        }

        // Parse the block body
        let body = self.parse_block()?;
        self.note_tag("lock", Lowering::Lock, self.stmt_start_tok + 1, &attrs, false);

        // Build struct literal for __cflock_start argument
        let struct_pairs: Vec<(Expression, Expression)> = attrs.iter().map(|(k, v)| {
            (Expression::Literal(Literal {
                value: LiteralValue::String(k.clone()),
                location: loc,
            }), v.clone())
        }).collect();

        let attrs_struct = Expression::Struct(Struct {
            pairs: struct_pairs,
            ordered: false,
            location: loc,
        });

        // __cflock_start(attrs)
        let lock_start_call = Expression::FunctionCall(Box::new(FunctionCall {
            name: Box::new(Expression::Identifier(Identifier {
                name: "__cflock_start".to_string(),
                location: loc,
            })),
            arguments: vec![attrs_struct.clone()],
            location: loc,
        }));

        // __cflock_end(attrs) — the same attribute set, so a scope= lock (which has
        // no name=) resolves to the same key the acquire used.
        let lock_end = Statement::Expression(ExpressionStatement {
            expr: Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(Expression::Identifier(Identifier {
                    name: "__cflock_end".to_string(),
                    location: loc,
                })),
                arguments: vec![attrs_struct],
                location: loc,
            })),
            location: loc,
        });

        // try { body } finally { __cflock_end(attrs) }
        let try_stmt = Statement::Try(Try {
            body,
            catches: vec![],
            finally_body: Some(vec![lock_end]),
            finally_location: Some(SourceLocation::SYNTHETIC),
            generated: false,
            location: loc,
        });

        // if (__cflock_start(attrs)) { try { ... } finally { __cflock_end } } — a
        // throwOnTimeout="false" timeout skips the body and continues.
        let output = Statement::Output(Output {
            body: vec![Statement::If(Box::new(If {
                condition: lock_start_call,
                then_branch: vec![try_stmt],
                else_if: vec![],
                else_branch: None,
                else_location: None,
                generated: false,
                location: loc,
            }))],
            location: loc,
        });

        Ok(CfmlNode::Statement(output))
    }

    /// Parse `key=value` / `key:value` pairs for a `throw` call. When
    /// `comma_separated` is true (paren form) pairs are separated by commas;
    /// otherwise (bare statement form) they are whitespace-separated and the
    /// list ends at the first token that isn't `identifier =`.
    /// Parse the argument list of a `throw(...)` / `cfthrow(...)` CALL (the
    /// opening paren is already consumed; the caller consumes the closing one).
    ///
    /// An all-named list stays named (the code generator orders it for the VM's throw
    /// intercept). Anything else — including the MIXED form
    /// `throw( type="x", "the message" )` — goes through the ordinary argument
    /// parser, so it compiles and then fails at RUNTIME with the usual
    /// mixed-arguments error. That distinction matters: Lucee compiles such a
    /// file and only raises when the line executes ("can't mix named and
    /// unNamed arguments"), whereas rejecting it at parse time takes the whole
    /// component down — a Preside extension ships this exact line, and it made
    /// every service in the file unloadable.
    fn parse_throw_call_arguments(&mut self) -> Result<Vec<Expression>, ParseError> {
        let first_is_named = matches!(self.peek(0), Token::Identifier(_))
            && matches!(self.peek(1), Token::Equal | Token::Colon);
        if first_is_named {
            let saved = self.current;
            if let Ok(named) = self.parse_throw_named_attrs(true) {
                if self.check(&Token::RParen) {
                    return Ok(self.throw_named_arguments(named));
                }
            }
            self.current = saved;
        }
        self.parse_arguments()
    }

    fn parse_throw_named_attrs(
        &mut self,
        comma_separated: bool,
    ) -> Result<Vec<(String, Expression, SourceLocation)>, ParseError> {
        let mut named: Vec<(String, Expression, SourceLocation)> = Vec::new();
        loop {
            let key_at = self.current_location();
            let key = self.extract_identifier()?.to_lowercase();
            if !self.match_token(&Token::Equal) {
                self.consume(&Token::Colon)?;
            }
            let value = self.parse_expression()?;
            // The argument spans its name through its value.
            let end = value.location();
            let at = if end.is_synthetic() { key_at } else { key_at.merge(end) };
            named.push((key, value, at));
            // In the parenthesised call form the comma is OPTIONAL: Lucee's
            // tag-in-script syntax accepts `cfthrow( type="x" message="y" )`
            // with whitespace alone between attributes, and lets the two
            // separators mix. Termination is decided by the lookahead below in
            // both forms.
            if comma_separated {
                self.match_token(&Token::Comma);
            }
            // Continue only while another `identifier =/:` pair follows.
            if !(matches!(self.peek(0), Token::Identifier(_))
                && matches!(self.peek(1), Token::Equal | Token::Colon))
            {
                break;
            }
        }
        Ok(named)
    }

    /// The named `throw` attributes as the named arguments they were written as.
    /// (The fixed positional order the VM's throw intercept expects, message, type,
    /// detail, errorcode, extendedinfo, object, attributeCollection, is applied by the
    /// code generator, so the AST keeps what the source says.)
    fn throw_named_arguments(&self, named: Vec<(String, Expression, SourceLocation)>) -> Vec<Expression> {
        named
            .into_iter()
            .map(|(name, value, location)| Expression::NamedArgument(Box::new(NamedArgument { name, value: Box::new(value), location })))
            .collect()
    }

    /// Build a `throw(...)` function-call statement (VM-intercepted).
    fn build_throw_call(&self, arguments: Vec<Expression>, loc: SourceLocation) -> CfmlNode {
        let throw_ident = Expression::Identifier(Identifier {
            name: "throw".to_string(),
            location: loc,
        });
        let call_expr = Expression::FunctionCall(Box::new(FunctionCall {
            name: Box::new(throw_ident),
            arguments,
            location: loc,
        }));
        CfmlNode::Statement(Statement::Expression(ExpressionStatement {
            expr: call_expr,
            location: loc,
        }))
    }

    fn parse_throw(&mut self) -> Result<Throw, ParseError> {
        let loc = self.current_location();
        let message = if !self.check(&Token::Semicolon) && !self.is_at_end() {
            Some(self.parse_expression()?)
        } else {
            None
        };
        self.match_token(&Token::Semicolon);

        Ok(Throw {
            message,
            type_: None,
            location: loc,
        })
    }

    fn parse_return(&mut self) -> Result<Return, ParseError> {
        let loc = self.current_location();
        let value = if !self.check(&Token::Semicolon)
            && !self.check(&Token::RBrace)
            && !self.is_at_end()
        {
            Some(self.parse_expression()?)
        } else {
            None
        };

        self.match_token(&Token::Semicolon);

        Ok(Return {
            value,
            location: loc,
        })
    }

    fn parse_function(&mut self) -> Result<FunctionSpec, ParseError> {
        let loc = self.current_location();
        // Optional return type before function name
        let mut return_type = None;
        let name;

        // Parse a (possibly dotted) run. A function name is always immediately
        // followed by `(`, so if `(` does not follow the first run, that run was
        // a return type and the real name is the next run. Names accept soft
        // keywords and other keyword identifiers (e.g. a method named `new`);
        // in tag-based CFCs they may also be dotted (`upload.profile_id`).
        let first = self.extract_function_name()?;
        let mut dotted = first;
        while self.match_token(&Token::Dot) {
            dotted.push('.');
            dotted.push_str(&self.extract_function_name()?);
        }

        if self.check(&Token::LParen) {
            name = dotted;
        } else {
            return_type = Some(dotted);
            let mut n = self.extract_function_name()?;
            while self.match_token(&Token::Dot) {
                n.push('.');
                n.push_str(&self.extract_function_name()?);
            }
            name = n;
        }

        self.consume(&Token::LParen)?;
        let params = self.parse_param_specs()?;
        self.consume(&Token::RParen)?;

        // Parse function metadata attributes (e.g., httpmethod="GET" restpath="/users",
        // output="false", hint="..."). Accepts both identifiers and keyword tokens as keys.
        let mut metadata = Vec::new();
        let mut source_attributes = Vec::new();
        loop {
            let head_is_keyish = matches!(self.peek(0), Token::Identifier(_))
                || self.token_as_string(&self.peek(0).clone()).is_some();
            if !head_is_keyish {
                break;
            }
            // A key may have several parts joined by `:` or `-` (`rest:uri`,
            // `data-x`, `one:two:three`), as `<cffunction>` allows and Lucee keeps
            // whole in the function metadata. Only before `=`, so nothing else in a
            // header can be mistaken for one.
            let mut key_parts = 0usize;
            while matches!(self.peek(1 + 2 * key_parts), Token::Colon | Token::Minus)
                && (matches!(self.peek(2 + 2 * key_parts), Token::Identifier(_))
                    || self.token_as_string(&self.peek(2 + 2 * key_parts).clone()).is_some())
            {
                key_parts += 1;
            }
            if key_parts > 0 && matches!(self.peek(1 + 2 * key_parts), Token::Equal) {
                let mut key = String::new();
                for i in 0..=2 * key_parts {
                    match self.peek(0).clone() {
                        Token::Colon if i % 2 == 1 => key.push(':'),
                        Token::Minus if i % 2 == 1 => key.push('-'),
                        Token::Identifier(s) => key.push_str(&s),
                        ref t => key.push_str(&self.token_as_string(t).unwrap_or_default()),
                    }
                    self.advance();
                }
                self.consume(&Token::Equal)?;
                let val = match self.parse_decl_attr_value() {
                    Some(v) => v,
                    None => break,
                };
                metadata.push((key, val));
                continue;
            }
            let is_attr_key = matches!(self.peek(1), Token::Equal);
            // Bare boolean attribute: `function foo() skip { … }` — an attribute
            // with no `="value"`, equivalent to `skip="true"`. Recognised when the
            // next token ends the header (`{`) or begins another attribute key.
            // TestBox uses these (`skip`, `output`) on spec methods; Lucee/ACF/
            // BoxLang accept them too. Without this, the bare attr was left before
            // the `{`, so the body never parsed.
            let is_bare_bool = !is_attr_key
                && matches!(self.peek(1), Token::LBrace | Token::Identifier(_));
            if !is_attr_key && !is_bare_bool {
                break;
            }
            let key_start = self.current_location();
            let key = if let Token::Identifier(ref s) = self.peek(0) {
                let s = s.clone();
                self.advance();
                s
            } else if let Some(s) = self.token_as_string(&self.peek(0).clone()) {
                self.advance();
                s
            } else {
                break;
            };
            if is_bare_bool {
                source_attributes.push(self.source_attribute(&key, key_start, None));
                metadata.push((key, "true".to_string()));
                continue;
            }
            self.consume(&Token::Equal)?;
            // Attribute values may be quoted OR unquoted (e.g. `output=true`),
            // matching component/interface headers.
            let (val, lit) = match self.parse_decl_attr_literal() {
                Some(v) => v,
                None => break,
            };
            source_attributes.push(self.source_attribute(&key, key_start, Some(lit)));
            metadata.push((key, val));
        }

        let body = if self.check(&Token::LBrace) {
            self.parse_fn_body_block()?
        } else {
            Vec::new()
        };

        Ok(FunctionSpec {
            name,
            params,
            return_type,
            access: AccessModifier::Public,
            is_static: false,
            body,
            location: loc,
            metadata,
            source_attributes,
        })
    }

    /// Parse a javadoc comment body into `(declaration-level annotations,
    /// per-parameter annotations keyed by lowercased param name)`.
    /// `@key value` → declaration annotation; `@name.sub value` → the parameter
    /// named `name` gets annotation `sub`. A bare `@key` (no value) yields
    /// `"true"` (Lucee parity). Leading non-`@` text becomes the `hint`
    /// annotation unless an explicit `@hint` is present.
    fn parse_doc_comment(
        text: &str,
    ) -> (
        Vec<(String, String)>,
        std::collections::HashMap<String, Vec<(String, String)>>,
    ) {
        let mut decl: Vec<(String, String)> = Vec::new();
        let mut params: std::collections::HashMap<String, Vec<(String, String)>> =
            std::collections::HashMap::new();
        let mut hint_lines: Vec<String> = Vec::new();
        let mut seen_at = false;
        for raw in text.lines() {
            let mut line = raw.trim();
            // Strip the leading '*' (and following space) of javadoc continuation lines.
            if let Some(rest) = line.strip_prefix('*') {
                line = rest.trim_start();
            }
            if let Some(rest) = line.strip_prefix('@') {
                seen_at = true;
                let rest = rest.trim();
                if rest.is_empty() {
                    continue;
                }
                let (key, val) = match rest.find(char::is_whitespace) {
                    Some(i) => (rest[..i].to_string(), rest[i..].trim().to_string()),
                    None => (rest.to_string(), String::new()),
                };
                let value = if val.is_empty() {
                    // A bare annotation with no value (`@foo`) is boolean true.
                    "true".to_string()
                } else {
                    // Strip a single matching pair of surrounding quotes, matching
                    // Lucee: `@k "v"` -> v, `@k ""` -> "" (empty, NOT "true"),
                    // `@k 'v'` -> v, `@k v` -> v. (The quote chars are ASCII, so
                    // the byte-index slice lands on char boundaries.)
                    let b = val.as_bytes();
                    if val.len() >= 2 && (b[0] == b'"' || b[0] == b'\'') && b[val.len() - 1] == b[0]
                    {
                        val[1..val.len() - 1].to_string()
                    } else {
                        val
                    }
                };
                if let Some(dot) = key.find('.') {
                    let pname = key[..dot].to_lowercase();
                    let anno = key[dot + 1..].to_string();
                    params.entry(pname).or_default().push((anno, value));
                } else {
                    decl.push((key, value));
                }
            } else if !seen_at && !line.is_empty() {
                hint_lines.push(line.to_string());
            }
        }
        if !hint_lines.is_empty()
            && !decl.iter().any(|(k, _)| k.eq_ignore_ascii_case("hint"))
        {
            decl.push(("hint".to_string(), hint_lines.join(" ")));
        }
        (decl, params)
    }

    /// If a javadoc comment precedes the declaration starting at token `idx`,
    /// fold its annotations into the function metadata and parameter annotations.
    /// Explicit inline attributes already present win over javadoc.
    fn apply_doc_to_function(&self, idx: usize, func: &mut Function) {
        let Some(text) = self.doc_comments.get(&idx) else {
            return;
        };
        let (decl, params) = Self::parse_doc_comment(text);
        merge_doc(func, decl, params);
    }

    /// Fold a preceding javadoc comment's declaration-level annotations into a
    /// component/interface metadata list.
    fn apply_doc_to_metadata(&self, idx: usize, metadata: &mut Vec<(String, String)>) {
        let Some(text) = self.doc_comments.get(&idx) else {
            return;
        };
        let (decl, _params) = Self::parse_doc_comment(text);
        merge_doc_metadata(metadata, decl);
    }

    fn parse_component(&mut self) -> Result<Component, ParseError> {
        let loc = self.current_location();
        // Where a bare leading name (`component Dog {`) would sit; see
        // `Component::leading_bare_name`.
        let header_start = self.current;
        let mut leading_bare_name: Option<String> = None;
        // Parse component name: can be `component Name extends=...` (rare,
        // RustCFML-tolerant — CFML normally derives the name from the
        // filename). Consume an identifier as the name only when it's
        // followed by `extends` or `implements` — otherwise a bare ident
        // before `{` or another ident is a bare-bool attribute (e.g.
        // `component singleton {`, `component singleton serializable {`),
        // which we let the metadata loop below pick up.
        let mut spec = ComponentSpec::new(loc);
        if matches!(self.peek(0), Token::Identifier(_))
            && matches!(self.peek(1), Token::Extends | Token::Implements)
            && !matches!(self.peek(0), Token::Extends | Token::Implements)
        {
            spec.name = self.extract_identifier().unwrap_or_else(|_| "Anonymous".to_string());
        }

        // Check for name="..." attribute before other metadata
        if spec.name == "Anonymous" && matches!(self.peek(0), Token::Identifier(_))
            && self.peek(0).to_string() == "name"
            && matches!(self.peek(1), Token::Equal)
        {
            let key_start = self.current_location();
            self.advance(); // consume "name"
            self.consume(&Token::Equal)?;
            if let Token::String(val) = self.peek(0).clone() {
                let value_start = self.current_location();
                self.advance();
                spec.name = val.clone();
                let lit = self.string_literal_since(value_start, &val);
                spec.source_attributes.push(self.source_attribute("name", key_start, Some(lit)));
            }
        }

        let extends_start = self.current_location();
        if self.match_token(&Token::Extends) {
            // Handle `extends Animal`, `extends="Animal"`, and the unquoted
            // dotted form `extends=testbox.system.BaseSpec` (TestBox specs use
            // this; Lucee/ACF/BoxLang accept an unquoted dotted path here).
            let has_eq = self.match_token(&Token::Equal);
            let value_start = self.current_location();
            if has_eq {
                if let Token::String(val) = self.peek(0).clone() {
                    self.advance();
                    spec.extends = Some(val);
                } else {
                    spec.extends = self.extract_dotted_identifier().ok();
                }
            } else {
                spec.extends = self.extract_dotted_identifier().ok();
            }
            if let Some(v) = spec.extends.clone() {
                let lit = self.string_literal_since(value_start, &v);
                spec.source_attributes.push(self.source_attribute("extends", extends_start, Some(lit)));
            }
        }

        let implements_start = self.current_location();
        if self.match_token(&Token::Implements) {
            // Handle both `implements IFoo` and `implements="IFoo"` syntax
            let has_eq = self.match_token(&Token::Equal);
            let value_start = self.current_location();
            let before = spec.implements.len();
            if has_eq {
                if let Token::String(val) = self.peek(0).clone() {
                    self.advance();
                    // May be comma-separated: "IFoo,IBar"
                    spec.implements.extend(split_list(&val));
                } else {
                    // Unquoted dotted form: `implements=foo.IBar`
                    loop {
                        if let Ok(iface) = self.extract_dotted_identifier() {
                            spec.implements.push(iface);
                        } else {
                            break;
                        }
                        if !self.match_token(&Token::Comma) {
                            break;
                        }
                    }
                }
            } else {
                loop {
                    if let Ok(iface) = self.extract_dotted_identifier() {
                        spec.implements.push(iface);
                    }
                    if !self.match_token(&Token::Comma) {
                        break;
                    }
                }
            }
            if spec.implements.len() > before {
                let text = spec.implements[before..].join(",");
                let lit = self.string_literal_since(value_start, &text);
                spec.source_attributes.push(self.source_attribute("implements", implements_start, Some(lit)));
            }
        }

        // Parse component metadata attributes (e.g., taffy_uri="/users/{id}", output="false", hint="...", accessors="true")
        // Accepts both identifiers and keyword tokens as attribute keys, plus
        // namespaced colon-separated keys like `taffy:uri` (lex'd as three
        // tokens: ident, `:`, ident).
        loop {
            // Determine whether the upcoming tokens form a metadata attribute.
            // Patterns we recognise as a key:
            //   <ident>            =
            //   <ident> : <ident>  =       (namespaced, e.g. taffy:uri)
            // `extends`/`implements` are accepted here too: component header
            // attributes are order-independent on Lucee/ACF/BoxLang, so they may
            // appear AFTER another attribute (e.g. `component output="false"
            // extends="Foo" {`) and still populate the dedicated fields.
            let head_is_keyish =
                matches!(self.peek(0), Token::Identifier(_) | Token::Extends | Token::Implements)
                    || self.token_as_string(&self.peek(0).clone()).is_some();
            if !head_is_keyish {
                break;
            }
            let is_simple = matches!(self.peek(1), Token::Equal);
            let is_namespaced = matches!(self.peek(1), Token::Colon)
                && (matches!(self.peek(2), Token::Identifier(_))
                    || self.token_as_string(&self.peek(2).clone()).is_some())
                && matches!(self.peek(3), Token::Equal);
            // Bare boolean attribute: `singleton`, `serializable`, … — an
            // attribute with no `="value"`, equivalent to `name="true"`.
            // Recognised when the next token ends the header (`{`) or begins
            // another attribute key. Matches Lucee/ACF/BoxLang. Without this,
            // `component accessors="true" singleton {` left `singleton` before
            // the `{`, failing the body parse → silent null component.
            let is_bare_bool = !is_simple
                && !is_namespaced
                && matches!(
                    self.peek(1),
                    Token::LBrace | Token::Identifier(_) | Token::Extends | Token::Implements
                );
            if !is_simple && !is_namespaced && !is_bare_bool {
                break;
            }
            let key_start = self.current_location();
            if is_bare_bool {
                let at_header_start = self.current == header_start;
                let key = match self.peek(0).clone() {
                    Token::Identifier(s) => {
                        self.advance();
                        if at_header_start && spec.name == "Anonymous" {
                            leading_bare_name = Some(s.clone());
                        }
                        s
                    }
                    ref t => {
                        if let Some(s) = self.token_as_string(t) {
                            self.advance();
                            s
                        } else {
                            break;
                        }
                    }
                };
                let sa = self.source_attribute(&key, key_start, None);
                spec.source_attributes.push(sa);
                spec.metadata.push((key, "true".to_string()));
                continue;
            }
            let mut key = match self.peek(0).clone() {
                Token::Identifier(s) => {
                    self.advance();
                    s
                }
                Token::Extends => {
                    self.advance();
                    "extends".to_string()
                }
                Token::Implements => {
                    self.advance();
                    "implements".to_string()
                }
                ref t => {
                    if let Some(s) = self.token_as_string(t) {
                        self.advance();
                        s
                    } else {
                        break;
                    }
                }
            };
            if is_namespaced {
                self.advance(); // consume ':'
                let suffix = if let Token::Identifier(ref s) = self.peek(0) {
                    let s = s.clone();
                    self.advance();
                    s
                } else if let Some(s) = self.token_as_string(&self.peek(0).clone()) {
                    self.advance();
                    s
                } else {
                    break;
                };
                key = namespaced_key(&key, &suffix);
            }
            self.consume(&Token::Equal)?;
            // The value may be quoted OR unquoted (e.g. `output=false`).
            let (val, lit) = match self.parse_decl_attr_literal() {
                Some(v) => v,
                None => break,
            };
            let sa = self.source_attribute(&key, key_start, Some(lit));
            spec.source_attributes.push(sa);
            spec.attribute(key, val);
        }

        self.consume(&Token::LBrace)?;

        while !self.check(&Token::RBrace) && !self.is_at_end() {
            // Index of the first token of this member — a preceding javadoc
            // comment is anchored here.
            let member_start = self.current;
            // `abstract` / `final` before the access modifier.
            let mut fn_modifier: Option<&'static str> = None;
            self.take_function_modifiers(&mut fn_modifier);
            let member_loc = self.current_location();
            // Check for access modifiers — only consume if followed by function/property/static
            let access = if matches!(
                self.peek(0),
                Token::Public | Token::Private | Token::Remote | Token::Package
            ) && self.is_access_modifier_for_member()
            {
                self.parse_access_modifier()
            } else {
                AccessModifier::Public
            };
            // ... or after it (`public abstract function`, `private final function`).
            self.take_function_modifiers(&mut fn_modifier);

            // `static` at the head of a component-body member is a MODIFIER
            // (`static function`, `static property`, `static { … }`) — but it is
            // also the name of the static SCOPE, and `static.X = v` /
            // `static["X"] = v` in the pseudo-constructor are ordinary
            // statements. Consuming the token unconditionally ate the scope
            // reference and left `.X = v` to parse as junk, so the write
            // vanished without a word (GH #353). A following `.`, `[` or `=`
            // means it is the scope, not a modifier.
            let is_static = if matches!(self.peek(0), Token::Static)
                && !matches!(
                    self.peek(1),
                    Token::Dot | Token::LBracket | Token::Equal
                ) {
                self.advance();
                true
            } else {
                false
            };

            // `static { ... }` class-initialization block (BoxLang/Lucee). The
            // body runs once per component type to populate the shared `static`
            // scope. Distinguished from `static function` / `static property`
            // by the immediately-following `{`.
            if is_static && self.check(&Token::LBrace) {
                self.consume(&Token::LBrace)?;
                while !self.check(&Token::RBrace) && !self.is_at_end() {
                    let node = self.parse_statement()?;
                    if let CfmlNode::Statement(s) = node {
                        spec.static_body.push(s);
                    }
                }
                self.consume(&Token::RBrace)?;
                continue;
            }

            self.take_function_modifiers(&mut fn_modifier);

            // Capture optional return type annotation (e.g. "array function ...",
            // "component function init()", or a dotted component-path type) so it
            // surfaces as meta.returnType.
            let captured_rt = self.capture_dotted_return_type_before_function();

            if self.match_token(&Token::Property) {
                let mut prop = self.parse_property()?;
                prop.location = self.span_from(member_loc);
                spec.properties.push(prop);
            } else if self.match_token(&Token::Function) {
                let mut func_spec = self.parse_function()?;
                func_spec.declared(access, is_static, captured_rt);
                if let Some(m) = fn_modifier {
                    // Surfaces as the function's `modifier` metadata (Lucee) and is what the
                    // class-link abstract/final checks read; `build()` derives `is_abstract` from it.
                    func_spec.metadata.retain(|(k, _)| !k.eq_ignore_ascii_case("modifier"));
                    func_spec.metadata.push(("modifier".to_string(), m.to_string()));
                }
                func_spec.location = self.span_from(member_loc);
                // A function declared without a body (`abstract function f();`) owns its `;`:
                // it is not a statement of the pseudo-constructor.
                if !matches!(self.previous().token, Token::RBrace) {
                    self.match_token(&Token::Semicolon);
                }
                let mut func = func_spec.build();
                self.apply_doc_to_function(member_start, &mut func);
                spec.functions.push(func);
            } else if self.match_token(&Token::Var) {
                let mut var = self.parse_var()?;
                let before = Self::var_ends_before_semicolon(&var);
                var.set_location(self.statement_span(member_loc, before));
                spec.body.push(var);
            } else {
                let node = self.parse_statement()?;
                if let CfmlNode::Statement(s) = node {
                    spec.body.push(s);
                }
            }
        }

        self.consume(&Token::RBrace)?;

        // A class declared in the body is an inner class, not pseudo-constructor
        // code. Like a template class it is always named by the word after its
        // keyword (`class Inner {`), and two may not share a name.
        let mut inner_classes: Vec<Component> = Vec::new();
        let mut rest = Vec::with_capacity(spec.body.len());
        for st in std::mem::take(&mut spec.body) {
            match st {
                Statement::ComponentDecl(cd) => {
                    let mut inner = cd.component;
                    if inner.name == "Anonymous" {
                        if let Some(bare) = inner.leading_bare_name.take() {
                            if let Some(i) = inner.metadata.iter().position(|(k, v)| k == &bare && v == "true") {
                                inner.metadata.remove(i);
                            }
                            inner.name = bare;
                        }
                    }
                    if inner.name == "Anonymous" {
                        return Err(ParseError {
                            message: "An inner class needs a name: class Name { ... }".to_string(),
                            line: inner.location.start.line as usize,
                            column: inner.location.start.column as usize,
                        });
                    }
                    if inner_classes.iter().any(|c| c.name.eq_ignore_ascii_case(&inner.name))
                        || inner.name.eq_ignore_ascii_case(&spec.name)
                    {
                        return Err(ParseError {
                            message: format!("Duplicate class name [{}]: a class of that name is already declared here", inner.name),
                            line: inner.location.start.line as usize,
                            column: inner.location.start.column as usize,
                        });
                    }
                    inner_classes.push(inner);
                }
                other => rest.push(other),
            }
        }
        spec.body = rest;
        spec.inner_classes = inner_classes;
        spec.leading_bare_name = leading_bare_name;

        Ok(spec.build())
    }

    fn parse_interface(&mut self) -> Result<Interface, ParseError> {
        let loc = self.current_location();
        // Optional name (same logic as component — skip if followed by '=')
        let mut spec = InterfaceSpec::new(loc);
        if matches!(self.peek(0), Token::Identifier(_))
            && !matches!(self.peek(1), Token::Equal)
            && !matches!(self.peek(0), Token::Extends)
        {
            spec.name = self.extract_identifier().unwrap_or_else(|_| "Anonymous".to_string());
        }

        // interfaces can extend multiple other interfaces, in either the
        // bareword form (`interface extends Base, Other`) or the attribute form
        // (`interface extends="Base"` / `extends="A,B"`), matching Lucee/ACF.
        if self.match_token(&Token::Extends) {
            if self.match_token(&Token::Equal) {
                if let Some(val) = self.parse_decl_attr_value() {
                    spec.extends.extend(split_list(&val));
                }
            } else {
                loop {
                    if let Ok(parent) = self.extract_dotted_identifier() {
                        spec.extends.push(parent);
                    }
                    if !self.match_token(&Token::Comma) {
                        break;
                    }
                }
            }
        }

        // Parse metadata attributes (same order-independent rules as component:
        // values may be quoted or unquoted, and `extends` may appear here too —
        // e.g. `interface displayname="x" extends="Base" {`).
        loop {
            let head_is_keyish = matches!(self.peek(0), Token::Identifier(_) | Token::Extends)
                || self.token_as_string(&self.peek(0).clone()).is_some();
            if !matches!(self.peek(1), Token::Equal) || !head_is_keyish {
                break;
            }
            let key = match self.peek(0).clone() {
                Token::Identifier(s) => {
                    self.advance();
                    s
                }
                Token::Extends => {
                    self.advance();
                    "extends".to_string()
                }
                ref t => {
                    if let Some(s) = self.token_as_string(t) {
                        self.advance();
                        s
                    } else {
                        break;
                    }
                }
            };
            self.consume(&Token::Equal)?;
            let val = match self.parse_decl_attr_value() {
                Some(v) => v,
                None => break,
            };
            spec.attribute(key, val);
        }

        self.consume(&Token::LBrace)?;


        while !self.check(&Token::RBrace) && !self.is_at_end() {
            // Consume optional semicolons between signatures
            if self.match_token(&Token::Semicolon) {
                continue;
            }
            let member_loc = self.current_location();

            // Parse access modifier — only if followed by function declaration
            let access = if matches!(
                self.peek(0),
                Token::Public | Token::Private | Token::Remote | Token::Package
            ) && self.is_access_modifier_for_function()
            {
                self.parse_access_modifier()
            } else {
                AccessModifier::Public
            };

            // Capture optional return type annotation (incl. dotted component-path)
            let captured_rt = self.capture_dotted_return_type_before_function();

            if self.match_token(&Token::Function) {
                let mut func_spec = self.parse_function()?;
                func_spec.declared(access, false, captured_rt);
                func_spec.location = self.span_from(member_loc);
                spec.functions.push(func_spec.build());
            } else if let (Token::Identifier(f), Token::LParen, Token::String(marker)) = (self.peek(0).clone(), self.peek(1).clone(), self.peek(2).clone()) {
                if f == "__tag_island" {
                    // A tag island (```` ```<cffunction …>``` ````) in the body: the tag front
                    // end replaces this placeholder by the functions the island declares.
                    let at = self.current_location();
                    for _ in 0..3 {
                        self.advance();
                    }
                    self.match_token(&Token::RParen);
                    self.match_token(&Token::Semicolon);
                    spec.functions.push(FunctionSpec::new(marker, at).build());
                } else {
                    self.advance();
                }
            } else {
                // Skip unexpected tokens
                self.advance();
            }
        }

        self.consume(&Token::RBrace)?;

        Ok(spec.build())
    }

    /// The attribute name of a `property` starting at the current token, with the
    /// number of tokens it spans: a word, optionally `ns:word` (Lucee keeps the
    /// whole `ns:word` as the metadata key) and `-word` runs (`data-x`).
    /// The `name` of `break name` / `continue name`: on the keyword's own line,
    /// so a statement starting on the next one is not taken for it.
    fn parse_jump_label(&mut self, keyword: SourceLocation) -> Result<Option<String>, ParseError> {
        if matches!(self.peek(0), Token::Identifier(_)) && self.current_location().start.line == keyword.start.line {
            return Ok(Some(self.extract_identifier()?));
        }
        Ok(None)
    }

    fn property_key(&self) -> Option<(String, usize)> {
        let word = |n: usize| match self.peek(n) {
            Token::Identifier(s) => Some(s.clone()),
            other => self.token_as_string(other),
        };
        let mut key = word(0)?;
        let mut len = 1;
        loop {
            let sep = match self.peek(len) {
                Token::Colon => ':',
                Token::Minus => '-',
                _ => break,
            };
            let Some(next) = word(len + 1) else { break };
            key.push(sep);
            key.push_str(&next);
            len += 2;
        }
        Some((key, len))
    }

    fn parse_property(&mut self) -> Result<Property, ParseError> {
        let loc = self.current_location();

        // Detect key-value syntax: property name="x" [type="y"] [inject="z"] ...;
        // Key-value syntax is `<ident> = <value> [<ident> = <value> ...]`. The value
        // may be QUOTED (`name="x"`) or UNQUOTED — Lucee/ACF accept bare scalars on
        // property attributes (`property name = colour getters = true type = string;`,
        // the FW/1 stub shape). Detecting only quoted values sent the unquoted form to
        // the positional parser below, which mis-read the leading `name` token as the
        // property name (so `getMetadata().properties` was wrong and no implicit
        // accessors were generated — FW/1's `getUserName()` etc. vanished). We do NOT
        // treat a bare numeric (`property foo = 5`) as kv, so the positional
        // default-shorthand `property [type] name = <number>` still parses as a default.
        // `property api:flag name="x"`: a namespaced attribute can only open the
        // key-value form, with or without a value.
        let is_kv = self.property_key().is_some_and(|(key, n)| {
            key.contains(':')
                || (matches!(self.peek(n), Token::Equal)
                    && matches!(
                        self.peek(n + 1),
                        Token::String(_) | Token::Identifier(_) | Token::True | Token::False
                    ))
        });

        if is_kv {
            return self.parse_property_kv(loc);
        }

        // Positional syntax: property [required] [type] name [= default];
        let mut prop_type = None;
        let mut required = false;

        if self.match_token(&Token::Required) {
            required = true;
        }

        let first = self
            .extract_identifier()
            .unwrap_or_else(|_| "unknown".to_string());

        let name = if let Token::Identifier(_) = self.peek(0) {
            prop_type = Some(first);
            self.extract_identifier()
                .unwrap_or_else(|_| "unknown".to_string())
        } else {
            first
        };

        let default = if self.match_token(&Token::Equal) {
            Some(self.parse_expression()?)
        } else {
            None
        };

        self.match_token(&Token::Semicolon);

        Ok(PropertySpec { name, prop_type, default, required, attributes: Vec::new(), source_attributes: Vec::new(), location: loc }.build())
    }

    /// Parse key-value property syntax: property name="x" type="string" inject="Service" default="val";
    fn parse_property_kv(&mut self, loc: SourceLocation) -> Result<Property, ParseError> {
        let mut spec = PropertySpec::new(loc);

        loop {
            // The attribute key: an identifier in any position; a keyword only in
            // the key=value and namespaced forms (e.g. `type="x"`). A token that
            // is not a valid attribute name (`;`, `}`, EOF, …) ends the list.
            let Some((key, key_len)) = self.property_key() else { break };
            let next_is_eq = matches!(self.peek(key_len), Token::Equal);
            if !next_is_eq && key_len == 1 && !matches!(self.peek(0), Token::Identifier(_)) {
                break;
            }

            let key_start = self.current_location();
            if next_is_eq {
                for _ in 0..key_len {
                    self.advance(); // consume key
                }
                self.advance(); // consume =

                // For "default", parse as an expression (number, string, boolean, …).
                if key.eq_ignore_ascii_case("default") {
                    let expr = self.parse_expression()?;
                    spec.source_attributes.push(self.source_attribute(&key, key_start, Some(expr.clone())));
                    spec.default = Some(expr);
                } else {
                    // name, type, inject="X", delegateSuffix="disk", … — string value.
                    // Lucee also accepts UNQUOTED scalar values on property attributes
                    // (e.g. `required=false`, `maxlength=100`, `ondelete=cascade`); these
                    // must NOT terminate the attribute list, or every later attribute
                    // (e.g. a trailing `feature="…"`) is silently dropped.
                    let value_start = self.current_location();
                    let (val, value) = match self.peek(0).clone() {
                        Token::String(v) => {
                            self.advance();
                            (v.clone(), LiteralValue::String(v))
                        }
                        Token::Integer(i) => {
                            self.advance();
                            (i.to_string(), LiteralValue::Int(i))
                        }
                        Token::Double(d) => {
                            self.advance();
                            (d.to_string(), LiteralValue::Double(d))
                        }
                        Token::True => {
                            self.advance();
                            ("true".to_string(), LiteralValue::Bool(true))
                        }
                        Token::False => {
                            self.advance();
                            ("false".to_string(), LiteralValue::Bool(false))
                        }
                        Token::Identifier(s) => {
                            self.advance();
                            (s.clone(), LiteralValue::String(s))
                        }
                        _ => break,
                    };
                    let lit = Expression::Literal(Literal { value, location: self.span_from(value_start) });
                    spec.source_attributes.push(self.source_attribute(&key, key_start, Some(lit)));

                    spec.attribute(&key, val);
                }
            } else {
                // Bare annotation with no value (e.g. `inject delegate delegatePrefix`).
                // Lucee records these with an empty-string value; parsing MUST continue
                // past them so following annotations aren't dropped.
                for _ in 0..key_len {
                    self.advance(); // consume key
                }
                spec.source_attributes.push(self.source_attribute(&key, key_start, None));
                spec.flag(&key);
            }
        }

        self.match_token(&Token::Semicolon);

        Ok(spec.build())
    }

    fn parse_param_list(&mut self) -> Result<Vec<Param>, ParseError> {
        Ok(self.parse_param_specs()?.into_iter().map(ParamSpec::build).collect())
    }

    fn parse_param_specs(&mut self) -> Result<Vec<ParamSpec>, ParseError> {
        let mut params = Vec::new();

        if self.check(&Token::RParen) {
            return Ok(params);
        }

        loop {
            let param_start = self.current_location();
            // `required` is the modifier only when something follows it in this
            // parameter; a bare `required` is the parameter NAME (Lucee reads
            // `function f( required )` that way, and `f( required=1 )` then
            // binds it by name).
            let required = matches!(self.peek(0), Token::Required)
                && !matches!(self.peek(1), Token::Comma | Token::RParen | Token::Equal)
                && self.match_token(&Token::Required);
            let mut param_type = None;

            // The leading token(s) are EITHER the parameter name, OR a type
            // annotation followed by the name. A type may be a dotted FQN
            // (`wheels.system.TestResult`), so parse it as a dotted word; the
            // name itself is always a single word. Both are keyword-tolerant:
            // CFML allows reserved words (`in`, `do`, `for`, `eq`, `is`, …) as
            // parameter names on Lucee/ACF/BoxLang (e.g. ColdBox Util.cfc's
            // `arrayToStruct(in)`), so extract_param_word accepts them.
            let first = self
                .extract_param_word()
                .unwrap_or_else(|_| "arg".to_string());

            // A type may also be a typed-array annotation — `string[] names`,
            // `pkg.Widget[][] grid` (Lucee validates such a parameter
            // element-by-element; see the v0.557.0 type rules). Consume any
            // run of `[]` pairs directly after the first word and keep them on
            // the type string; the name still follows.
            let mut first = first;
            while matches!(self.peek(0), Token::LBracket) && matches!(self.peek(1), Token::RBracket)
            {
                self.advance();
                self.advance();
                first.push_str("[]");
            }

            // If next is also a word (identifier, soft keyword, or reserved
            // word), then first was the type annotation and next is the name.
            let name = if self.is_param_word_at(0) {
                param_type = Some(first);
                self.extract_param_word()
                    .unwrap_or_else(|_| "arg".to_string())
            } else {
                first
            };

            let default = if self.match_token(&Token::Equal) {
                Some(self.parse_expression()?)
            } else {
                None
            };

            // Capture optional per-parameter attributes (e.g. `inject="..."`,
            // `hint="..."`). These mirror the javadoc `@param.key value` form and
            // are surfaced as parameter annotations in getMetadata() (WireBox DI
            // reads `param.inject`).
            let mut annotations: Vec<(String, String)> = Vec::new();
            // A bareword token usable as an annotation key: a plain identifier
            // or a soft keyword (public, required, default, …).
            let key_string = |p: &Self, n: usize| -> Option<String> {
                if let Token::Identifier(ref s) = p.peek(n) {
                    Some(s.clone())
                } else {
                    p.token_as_string(&p.peek(n).clone())
                }
            };
            loop {
                if key_string(self, 0).is_none() {
                    break;
                }
                // Namespaced attribute keys — `colddoc:generic="x.Y"` from a tag
                // attribute like `<cfargument colddoc:generic="...">`. Lucee
                // accepts these and surfaces them in metadata; without this the
                // `:` fell through as an unexpected token ("Expected RParen,
                // found Colon"). Detect `ident : ident =`.
                let namespaced = matches!(self.peek(1), Token::Colon)
                    && key_string(self, 2).is_some()
                    && matches!(self.peek(3), Token::Equal);
                let plain = matches!(self.peek(1), Token::Equal);
                if !namespaced && !plain {
                    break;
                }
                let mut key = key_string(self, 0).unwrap();
                self.advance();
                if namespaced {
                    self.advance(); // consume ':'
                    key.push(':');
                    key.push_str(&key_string(self, 0).unwrap());
                    self.advance();
                }
                self.consume(&Token::Equal)?;
                if let Token::String(ref v) = self.peek(0) {
                    let v = v.clone();
                    self.advance();
                    annotations.push((key, v));
                } else {
                    // Tolerate bare identifier / number / etc. as attribute value
                    let _ = self.parse_expression();
                }
            }

            params.push(ParamSpec { name, param_type, required, default, annotations, location: self.span_from(param_start) });

            if !self.match_token(&Token::Comma) {
                // Lucee/ACF/BoxLang treat a newline between parameters as a soft
                // separator and tolerate a missing comma. Mirror that: only stop
                // looping at the closing paren / EOF, or when the next token
                // clearly isn't another parameter.
                if self.check(&Token::RParen) || self.is_at_end() {
                    break;
                }
                if !(self.is_param_word_at(0) || self.check(&Token::Required)) {
                    break;
                }
                // otherwise fall through and parse the next param
            }
        }

        Ok(params)
    }

    /// `parse_block` for the body of a function, closure or block arrow: the
    /// body counts towards `fn_body_depth`, which forbids class declarations.
    fn parse_fn_body_block(&mut self) -> Result<Vec<Statement>, ParseError> {
        self.fn_body_depth += 1;
        // A group is walked by the loops of its own body, not by a function's.
        let outer_groups = std::mem::take(&mut self.group_ctx);
        let result = self.parse_block();
        self.group_ctx = outer_groups;
        self.fn_body_depth -= 1;
        result
    }

    fn parse_block(&mut self) -> Result<Vec<Statement>, ParseError> {
        self.consume(&Token::LBrace)?;
        let mut statements = Vec::new();

        while !self.check(&Token::RBrace) && !self.is_at_end() {
            let node = self.parse_statement()?;
            if let CfmlNode::Statement(s) = node {
                statements.push(s);
            }
        }

        self.consume(&Token::RBrace)?;
        Ok(statements)
    }

    /// Parse either a braced block or a single statement (CFML allows braceless for/if/while bodies)
    fn parse_block_or_statement(&mut self) -> Result<Vec<Statement>, ParseError> {
        if self.check(&Token::LBrace) {
            self.parse_block()
        } else {
            let node = self.parse_statement()?;
            if let CfmlNode::Statement(s) = node {
                Ok(vec![s])
            } else {
                Ok(Vec::new())
            }
        }
    }

    /// Check whether an access modifier (public/private/remote/package) at peek(0)
    /// is used as a function declaration prefix vs. a plain identifier.
    /// Returns true if the modifier is followed by: function, static, or a return-type + function.
    /// A token usable as the (leading) return-type name in a function signature.
    /// Most type names lex as plain identifiers (`array`, `string`, `query`…),
    /// but `component` and `interface` are reserved keyword tokens — yet both are
    /// legal return types (`public component function init()`, as in Wheels'
    /// Seeder.cfc). Used for return-type lookahead and skipping.
    fn is_return_type_token(&self, offset: usize) -> bool {
        matches!(
            self.peek(offset),
            Token::Identifier(_) | Token::Component | Token::Interface
        )
    }

    /// If the current token begins a (possibly dotted) return-type annotation
    /// that is immediately followed by `function`, advance past the whole
    /// annotation and return the captured (possibly dotted) return-type string,
    /// so the declared return type in `access returnType function name(...)` is
    /// not dropped (it must surface as `meta.returnType` in getMetadata()).
    /// Returns `None` (consuming nothing) when no return type precedes
    /// `function`. A single-token check (`type function`) misses dotted
    /// component-path return types like
    /// `testbox.system.mockutils.MockGenerator function getMockGenerator()`
    /// (MockBox / any CFC returning a typed object) — silently dropping the
    /// whole method declaration. (GitHub #177)
    fn capture_dotted_return_type_before_function(&mut self) -> Option<String> {
        if !self.is_return_type_token(0) {
            return None;
        }
        let mut lookahead = 1;
        while matches!(self.peek(lookahead), Token::Dot)
            && matches!(self.peek(lookahead + 1), Token::Identifier(_))
        {
            lookahead += 2;
        }
        if matches!(self.peek(lookahead), Token::Function) {
            let mut parts = String::new();
            for _ in 0..lookahead {
                // peek(0), NOT peek(i): the cursor moves with every advance(),
                // so an index-based peek walked away from the annotation and
                // spliced the function name and its first parameter type into
                // the captured string — `pkg.sub.Res function make( any a )`
                // came out as `pkgsubResmakeany`. Harmless while the value only
                // reached getMetadata(); fatal once the declared return type is
                // enforced (§29), because no value can satisfy that name.
                let tok = self.peek(0).clone();
                self.advance();
                match tok {
                    Token::Dot => parts.push('.'),
                    Token::Identifier(s) => parts.push_str(&s),
                    Token::Component => parts.push_str("component"),
                    Token::Interface => parts.push_str("interface"),
                    _ => {}
                }
            }
            return Some(parts);
        }
        None
    }

    /// Does a run of function modifiers (`abstract`, `final`, access, `static`,
    /// in any order) starting at `offset` end in `[returnType] function`?
    fn function_follows_modifiers(&self, offset: usize) -> bool {
        let mut la = offset;
        while matches!(
            self.peek(la),
            Token::Abstract | Token::Final | Token::Static
                | Token::Public | Token::Private | Token::Remote | Token::Package
        ) {
            la += 1;
        }
        if matches!(self.peek(la), Token::Function) {
            return true;
        }
        if self.is_return_type_token(la) {
            la += 1;
            while matches!(self.peek(la), Token::Dot) && matches!(self.peek(la + 1), Token::Identifier(_)) {
                la += 2;
            }
            return matches!(self.peek(la), Token::Function);
        }
        false
    }

    /// Consume leading `abstract` / `final` function modifiers when they head a
    /// function declaration. The FIRST one seen is the function's modifier
    /// (`abstract final` reads as abstract, `final abstract` as final — what
    /// Lucee's `modifier` metadata reports for the two spellings).
    fn take_function_modifiers(&mut self, modifier: &mut Option<&'static str>) {
        while matches!(self.peek(0), Token::Abstract | Token::Final) && self.function_follows_modifiers(0) {
            let m = if matches!(self.peek(0), Token::Abstract) { "abstract" } else { "final" };
            self.advance();
            if modifier.is_none() {
                *modifier = Some(m);
            }
        }
    }

    fn is_access_modifier_for_function(&self) -> bool {
        // peek(0) is the access modifier token itself; check what follows at peek(1)+
        let mut la = 1;
        // Skip optional "static"
        if matches!(self.peek(la), Token::Static | Token::Abstract | Token::Final) {
            la += 1;
        }
        // Direct "function" after modifier (or static)
        if matches!(self.peek(la), Token::Function) {
            return true;
        }
        // Return-type annotation: type-name(.Identifier)* followed by "function"
        if self.is_return_type_token(la) {
            la += 1;
            while matches!(self.peek(la), Token::Dot) && matches!(self.peek(la + 1), Token::Identifier(_)) {
                la += 2;
            }
            if matches!(self.peek(la), Token::Function) {
                return true;
            }
        }
        false
    }

    /// Check whether an access modifier at peek(0) precedes a component member
    /// (function, property, static) vs. being used as a plain identifier.
    fn is_access_modifier_for_member(&self) -> bool {
        let mut la = 1;
        // Skip optional "static" / "abstract" / "final"
        while matches!(self.peek(la), Token::Static | Token::Abstract | Token::Final) {
            la += 1;
        }
        // Direct function/property after modifier
        if matches!(self.peek(la), Token::Function | Token::Property) {
            return true;
        }
        // Return-type annotation: type-name(.Identifier)* followed by "function"
        if self.is_return_type_token(la) {
            la += 1;
            while matches!(self.peek(la), Token::Dot) && matches!(self.peek(la + 1), Token::Identifier(_)) {
                la += 2;
            }
            if matches!(self.peek(la), Token::Function) {
                return true;
            }
        }
        false
    }

    /// Check if the next token can be used as an identifier (true Identifier or soft keyword).
    fn is_identifier_like(&self) -> bool {
        self.is_identifier_like_at(0)
    }

    /// Whether the token at `offset` can be a TAG ATTRIBUTE name.
    ///
    /// Identical to [`Self::is_identifier_like_at`] plus the `null` keyword:
    /// `null` is an ordinary attribute of `cfprocparam`/`cfqueryparam`/`cfcookie`,
    /// but it lexes as [`Token::Null`], so every attribute loop stopped dead at
    /// `null=false` (GH #485). `parse_struct_literal` already softens it the same
    /// way for the `{value:…, cfsqltype:…, null:true}` shape the cfqueryparam
    /// compiler emits. Deliberately NOT folded into `is_identifier_like_at`,
    /// which also governs expression and declaration contexts where `null` must
    /// keep its literal meaning.
    fn is_tag_attr_key_at(&self, offset: usize) -> bool {
        self.is_identifier_like_at(offset) || matches!(self.peek(offset), Token::Null)
    }

    /// Consume a tag attribute name — see [`Self::is_tag_attr_key_at`].
    fn extract_tag_attr_key(&mut self) -> Result<String, ParseError> {
        if matches!(self.peek(0), Token::Null) {
            self.advance();
            return Ok("null".to_string());
        }
        self.extract_identifier()
    }

    /// Decide whether a `component` token at the current position begins a CFC
    /// declaration (vs. being used as an ordinary identifier). A declaration is
    /// `component`, optionally followed by a name and/or metadata attributes,
    /// then a `{` body. The token immediately after `component` is decisive:
    ///   - `{`                       -> anonymous component body
    ///   - `extends` / `implements`  -> inheritance clause
    ///   - an identifier-like token  -> the CFC name, or a metadata key such as
    ///                                  `output=` / `displayname=` / `hint=`
    ///                                  (note `output` and friends lex as keyword
    ///                                  tokens, hence is_identifier_like_at, not a
    ///                                  bare Identifier check).
    /// Anything else (`=`, `.`, `[`, `(`, `;`, an operator, EOF) means `component`
    /// is an identifier — e.g. `component = "x"` or a cfinvoke `component="..."`
    /// attribute — so it is NOT a declaration and falls through to expressions.
    /// Is the token at `offset` a keyword that may open a class declaration:
    /// `component`, or BoxLang's `class` (an ordinary identifier to the lexer)?
    fn is_class_keyword_at(&self, offset: usize) -> bool {
        match self.peek(offset) {
            Token::Component => true,
            Token::Identifier(s) => s.eq_ignore_ascii_case("class"),
            _ => false,
        }
    }

    /// Does the class keyword at `offset` actually begin a declaration (a name,
    /// an attribute, `extends`/`implements` or the body follows), rather than
    /// being used as a variable?
    fn is_component_declaration_at(&self, offset: usize) -> bool {
        self.is_identifier_like_at(offset + 1)
            || matches!(self.peek(offset + 1), Token::LBrace | Token::Extends | Token::Implements)
    }

    /// Check if the token at offset can be used as an identifier.
    fn is_identifier_like_at(&self, offset: usize) -> bool {
        matches!(self.peek(offset),
            Token::Identifier(_) | Token::Local | Token::Param | Token::Output
            | Token::Required | Token::Default | Token::Include | Token::Import
            | Token::Property | Token::Abstract | Token::Final | Token::Static | Token::Lock
            | Token::Function | Token::Var | Token::Throw | Token::Component
            | Token::Interface | Token::Package | Token::Remote
            | Token::Public | Token::Private | Token::Extends | Token::Implements
            // The BINARY operator words. None of them can begin an expression,
            // so in a position that wants an identifier they are unambiguous —
            // and CFML lets an app use them as ordinary names: Preside's
            // SharePoint wrapper has `catch ( any le ) {}`, which is a parse
            // error if `le` is only ever the <= operator. (`not` is excluded: it
            // is a PREFIX operator, so `not x` really is an expression.)
            | Token::ImpKeyword | Token::Contains | Token::EqKeyword | Token::NeqKeyword
            | Token::GtKeyword | Token::GteKeyword | Token::LtKeyword | Token::LteKeyword
            | Token::ModKeyword | Token::IsKeyword | Token::XorKeyword | Token::EqvKeyword
            | Token::AndKeyword | Token::OrKeyword
        )
    }

    /// Whether the token at `offset` can be consumed by `extract_property_name`
    /// as a dotted path/member segment. CFML lets ANY keyword follow a dot —
    /// including the operator words (`contains`, `eq`, `is`, `mod`, `and`, …) —
    /// so `new pkg.string.Contains()` and `obj.Contains()` are valid (cfflow's
    /// string-condition CFCs are literally named `Contains`/`Not`-style words).
    /// Mirror the exact set `extract_property_name` accepts.
    fn is_property_name_at(&self, offset: usize) -> bool {
        self.is_identifier_like_at(offset)
            || matches!(self.peek(offset),
                Token::If | Token::Else | Token::ElseIf | Token::For | Token::In
                | Token::While | Token::Do | Token::Break | Token::Continue
                | Token::Return | Token::Switch | Token::Case | Token::Try
                | Token::Catch | Token::Finally | Token::Rethrow | Token::New
                | Token::This | Token::Super | Token::True | Token::False | Token::Null
                | Token::Contains | Token::NotKeyword | Token::AndKeyword | Token::OrKeyword
                | Token::XorKeyword | Token::EqKeyword | Token::NeqKeyword
                | Token::GtKeyword | Token::GteKeyword | Token::LtKeyword
                | Token::LteKeyword | Token::ModKeyword | Token::IsKeyword)
    }

    /// The bare dotted path of an unquoted `import`: `a.b.C`, `a.b.*`, or a
    /// `java:`-prefixed one. Stops at `;`, a newline-separated next statement,
    /// or `as` (our alias extension), none of which can continue the path.
    fn parse_import_path(&mut self) -> Result<String, ParseError> {
        let mut path = self.extract_identifier()?;
        if matches!(self.peek(0), Token::Colon) && self.is_identifier_like_at(1) {
            self.advance();
            path.push(':');
            path.push_str(&self.extract_identifier()?);
        }
        while matches!(self.peek(0), Token::Dot) {
            self.advance();
            path.push('.');
            if matches!(self.peek(0), Token::Star) {
                self.advance();
                path.push('*');
                break;
            }
            path.push_str(&self.extract_identifier()?);
        }
        Ok(path)
    }

    fn extract_identifier(&mut self) -> Result<String, ParseError> {
        match self.peek(0) {
            Token::Identifier(_) => {
                if let Token::Identifier(id) = self.advance().token.clone() {
                    Ok(id)
                } else {
                    unreachable!()
                }
            }
            // CFML soft keywords — can be used as identifiers in most contexts
            Token::Local => { self.advance(); Ok(self.consumed_keyword_name("local")) }
            Token::Param => { self.advance(); Ok(self.consumed_keyword_name("param")) }
            Token::Output => { self.advance(); Ok(self.consumed_keyword_name("output")) }
            Token::Required => { self.advance(); Ok(self.consumed_keyword_name("required")) }
            Token::Default => { self.advance(); Ok(self.consumed_keyword_name("default")) }
            Token::Include => { self.advance(); Ok(self.consumed_keyword_name("include")) }
            Token::Import => { self.advance(); Ok(self.consumed_keyword_name("import")) }
            Token::Property => { self.advance(); Ok(self.consumed_keyword_name("property")) }
            Token::Abstract => { self.advance(); Ok(self.consumed_keyword_name("abstract")) }
            Token::Final => { self.advance(); Ok(self.consumed_keyword_name("final")) }
            Token::Static => { self.advance(); Ok(self.consumed_keyword_name("static")) }
            Token::Lock => { self.advance(); Ok(self.consumed_keyword_name("lock")) }
            Token::Function => { self.advance(); Ok(self.consumed_keyword_name("function")) }
            Token::Var => { self.advance(); Ok(self.consumed_keyword_name("var")) }
            Token::Throw => { self.advance(); Ok(self.consumed_keyword_name("throw")) }
            Token::Component => { self.advance(); Ok(self.consumed_keyword_name("component")) }
            Token::Interface => { self.advance(); Ok(self.consumed_keyword_name("interface")) }
            Token::Package => { self.advance(); Ok(self.consumed_keyword_name("package")) }
            Token::Remote => { self.advance(); Ok(self.consumed_keyword_name("remote")) }
            Token::Public => { self.advance(); Ok(self.consumed_keyword_name("public")) }
            Token::Private => { self.advance(); Ok(self.consumed_keyword_name("private")) }
            // `extends` / `implements` are declaration keywords but, like the
            // other soft keywords above, are legal ordinary identifiers (e.g.
            // function parameter names) on Lucee/Adobe CF/BoxLang. Component and
            // interface headers match these tokens explicitly before reaching
            // here, so accepting them as identifiers does not shadow inheritance.
            Token::Extends => { self.advance(); Ok(self.consumed_keyword_name("extends")) }
            Token::Implements => { self.advance(); Ok(self.consumed_keyword_name("implements")) }
            // `imp` (logical implication) is an operator only between two
            // operands; as a bare token it is a legal identifier on Lucee/Adobe
            // CF/BoxLang (e.g. `var imp = ...`). The operator is consumed at the
            // parse_imp precedence level before primary/identifier contexts see it.
            Token::ImpKeyword => { self.advance(); Ok(self.consumed_keyword_name("imp")) }
            // The rest of the binary operator words, for the same reason: they
            // are operators only BETWEEN two operands, and each precedence level
            // consumes them before an identifier position is ever reached. See
            // `is_identifier_like_at`.
            Token::Contains => { self.advance(); Ok(self.consumed_keyword_name("contains")) }
            Token::EqKeyword => { self.advance(); Ok(self.consumed_keyword_name("eq")) }
            Token::NeqKeyword => { self.advance(); Ok(self.consumed_keyword_name("neq")) }
            Token::GtKeyword => { self.advance(); Ok(self.consumed_keyword_name("gt")) }
            Token::GteKeyword => { self.advance(); Ok(self.consumed_keyword_name("gte")) }
            Token::LtKeyword => { self.advance(); Ok(self.consumed_keyword_name("lt")) }
            Token::LteKeyword => { self.advance(); Ok(self.consumed_keyword_name("lte")) }
            Token::ModKeyword => { self.advance(); Ok(self.consumed_keyword_name("mod")) }
            Token::IsKeyword => { self.advance(); Ok(self.consumed_keyword_name("is")) }
            Token::XorKeyword => { self.advance(); Ok(self.consumed_keyword_name("xor")) }
            Token::EqvKeyword => { self.advance(); Ok(self.consumed_keyword_name("eqv")) }
            Token::AndKeyword => { self.advance(); Ok(self.consumed_keyword_name("and")) }
            Token::OrKeyword => { self.advance(); Ok(self.consumed_keyword_name("or")) }
            _ => Err(self.parse_error("Expected identifier")),
        }
    }

    /// Extract a function/method name. Accepts identifiers, soft keywords, and
    /// other keywords that are legal member names in CFML (e.g. a method named
    /// `new`), mirroring property-name rules.
    fn extract_function_name(&mut self) -> Result<String, ParseError> {
        self.extract_property_name()
    }

    /// Extract a property name after a dot — any keyword or identifier is valid in CFML.
    /// Can the token at `offset` fill a NAME SLOT — a position whose surrounding
    /// syntax already fixes it as a name (a catch variable, a named argument
    /// before its `=`, a for-in loop variable)? CFML lets essentially any
    /// keyword be a name there, because no statement form can begin in that
    /// slot; Lucee accepts all of them. Mirrors `extract_property_name`, which
    /// is what consumes the token.
    fn is_name_slot_at(&self, offset: usize) -> bool {
        self.is_property_name_at(offset)
    }

    fn extract_property_name(&mut self) -> Result<String, ParseError> {
        // First try normal identifier extraction (handles identifiers + soft keywords)
        if let Ok(name) = self.extract_identifier() {
            return Ok(name);
        }
        // After a dot, any keyword can be used as a property name in CFML
        let name = match self.peek(0) {
            Token::If => "if", Token::Else => "else", Token::ElseIf => "elseif",
            Token::For => "for", Token::In => "in", Token::While => "while",
            Token::Do => "do", Token::Break => "break", Token::Continue => "continue",
            Token::Return => "return", Token::Switch => "switch", Token::Case => "case",
            Token::Try => "try", Token::Catch => "catch", Token::Finally => "finally",
            Token::Throw => "throw", Token::Rethrow => "rethrow", Token::Function => "function", Token::Var => "var",
            Token::New => "new", Token::This => "this", Token::Super => "super",
            Token::Component => "component", Token::Extends => "extends",
            Token::Implements => "implements", Token::Interface => "interface",
            Token::Public => "public", Token::Private => "private",
            Token::Remote => "remote", Token::Package => "package",
            Token::Static => "static",
            Token::True => "true", Token::False => "false", Token::Null => "null",
            Token::Contains => "contains", Token::NotKeyword => "not",
            Token::AndKeyword => "and", Token::OrKeyword => "or", Token::XorKeyword => "xor",
            Token::EqKeyword => "eq", Token::NeqKeyword => "neq",
            Token::GtKeyword => "gt", Token::GteKeyword => "gte",
            Token::LtKeyword => "lt", Token::LteKeyword => "lte",
            Token::ModKeyword => "mod", Token::IsKeyword => "is",
            _ => return Err(self.parse_error("Expected property name")),
        };
        self.advance();
        Ok(self.consumed_keyword_name(name))
    }

    /// Extract a component/interface declaration attribute VALUE. CFML accepts
    /// the value quoted OR unquoted: a string literal, a boolean/number keyword,
    /// or a bare (optionally dotted) identifier are all legal value positions on
    /// Lucee/Adobe CF/BoxLang. Returns the value rendered as a string, or None if
    /// the next token cannot begin a value.
    fn parse_decl_attr_value(&mut self) -> Option<String> {
        self.parse_decl_attr_literal().map(|(text, _)| text)
    }

    /// [`Self::parse_decl_attr_value`] that also returns the value as the literal it was
    /// written as, with its own extent (`SourceAttribute::value`): a quoted string, a
    /// boolean, a number, and an unquoted (dotted) word as a string literal.
    fn parse_decl_attr_literal(&mut self) -> Option<(String, Expression)> {
        let start = self.current_location();
        let (text, value) = match self.peek(0).clone() {
            Token::String(s) => {
                self.advance();
                (s.clone(), LiteralValue::String(s))
            }
            Token::True => {
                self.advance();
                ("true".to_string(), LiteralValue::Bool(true))
            }
            Token::False => {
                self.advance();
                ("false".to_string(), LiteralValue::Bool(false))
            }
            Token::Integer(n) => {
                self.advance();
                (n.to_string(), LiteralValue::Int(n))
            }
            Token::Double(d) => {
                self.advance();
                (d.to_string(), LiteralValue::Double(d))
            }
            Token::Identifier(_) => {
                let w = self.extract_dotted_identifier().ok()?;
                (w.clone(), LiteralValue::String(w))
            }
            _ => return None,
        };
        let location = self.span_from(start);
        Some((text, Expression::Literal(Literal { value, location })))
    }

    /// A header attribute as written: from `key_start` through the last token consumed.
    fn source_attribute(&self, name: &str, key_start: SourceLocation, value: Option<Expression>) -> SourceAttribute {
        SourceAttribute { name: name.to_string(), location: self.span_from(key_start), value }
    }

    /// A string literal over the tokens consumed since `start`.
    fn string_literal_since(&self, start: SourceLocation, text: &str) -> Expression {
        Expression::Literal(Literal { value: LiteralValue::String(text.to_string()), location: self.span_from(start) })
    }

    /// Convert a keyword token to its string representation for use as metadata keys.
    fn token_as_string(&self, token: &Token) -> Option<String> {
        match token {
            Token::Output => Some("output".to_string()),
            Token::Public => Some("public".to_string()),
            Token::Private => Some("private".to_string()),
            Token::Remote => Some("remote".to_string()),
            Token::Package => Some("package".to_string()),
            Token::Static => Some("static".to_string()),
            Token::Abstract => Some("abstract".to_string()),
            Token::Final => Some("final".to_string()),
            Token::Required => Some("required".to_string()),
            Token::Default => Some("default".to_string()),
            Token::Lock => Some("lock".to_string()),
            _ => None,
        }
    }

    fn extract_dotted_identifier(&mut self) -> Result<String, ParseError> {
        let mut path = self.extract_identifier()?;
        while self.match_token(&Token::Dot) {
            let next = self.extract_property_name()?;
            path.push('.');
            path.push_str(&next);
        }
        Ok(path)
    }

    /// Extract a (possibly dotted) word in a function parameter list. Unlike
    /// extract_dotted_identifier, the leading segment is keyword-tolerant:
    /// CFML accepts reserved words (`in`, `do`, `for`, `eq`, `is`, …) as
    /// parameter names on Lucee/Adobe CF/BoxLang. extract_property_name already
    /// accepts identifiers, soft keywords, and the full reserved-word set.
    fn extract_param_word(&mut self) -> Result<String, ParseError> {
        let mut path = self.extract_property_name()?;
        while self.match_token(&Token::Dot) {
            let next = self.extract_property_name()?;
            path.push('.');
            path.push_str(&next);
        }
        Ok(path)
    }

    /// Whether the token at `offset` can begin a parameter name. Mirrors the
    /// keyword set extract_param_word / extract_property_name accept, so a
    /// reserved word used as a parameter name is recognised both as the name
    /// itself and when disambiguating `type name` from a lone `name`.
    fn is_param_word_at(&self, offset: usize) -> bool {
        self.is_identifier_like_at(offset)
            || matches!(self.peek(offset),
                Token::If | Token::Else | Token::ElseIf | Token::For | Token::In
                | Token::While | Token::Do | Token::Break | Token::Continue
                | Token::Return | Token::Switch | Token::Case | Token::Try
                | Token::Catch | Token::Finally | Token::Rethrow | Token::New
                | Token::This | Token::Super | Token::True | Token::False | Token::Null
                | Token::Contains | Token::NotKeyword | Token::AndKeyword | Token::OrKeyword
                | Token::EqKeyword | Token::NeqKeyword | Token::GtKeyword | Token::GteKeyword
                | Token::LtKeyword | Token::LteKeyword | Token::ModKeyword | Token::IsKeyword)
    }

    fn consume(&mut self, token: &Token) -> Result<(), ParseError> {
        if self.check(token) {
            self.advance();
            Ok(())
        } else {
            Err(ParseError {
                message: format!("Expected {:?}, found {:?}", token, self.peek(0)),
                line: self.current_location().start.line as usize,
                column: self.current_location().start.column as usize,
            })
        }
    }

    // ---- Expression Parsing (Pratt-style precedence climbing) ----

    /// Enter one level of expression recursion, erroring rather than recursing
    /// past `MAX_EXPR_DEPTH`. Every caller must pair a successful call with a
    /// matching `self.expr_depth -= 1`.
    fn enter_expr_depth(&mut self) -> Result<(), ParseError> {
        self.expr_depth += 1;
        if self.expr_depth > MAX_EXPR_DEPTH {
            self.expr_depth -= 1;
            return Err(self.parse_error("expression nesting too deep"));
        }
        Ok(())
    }

    /// Count one more operand on the binary-operator chain being parsed,
    /// erroring past `MAX_CHAIN_TERMS` (see there).
    fn count_chain_term(&self, terms: &mut usize) -> Result<(), ParseError> {
        *terms += 1;
        if *terms > MAX_CHAIN_TERMS {
            return Err(self.parse_error(&format!(
                "expression nesting too deep: more than {} operands chained in one expression",
                MAX_CHAIN_TERMS
            )));
        }
        Ok(())
    }

    fn parse_expression(&mut self) -> Result<Expression, ParseError> {
        // Bound expression recursion so deeply nested input (e.g. `((((...))))`)
        // returns a parse error instead of overflowing the stack.
        self.enter_expr_depth()?;
        let result = self.parse_assignment_expr();
        self.expr_depth -= 1;
        result
    }

    fn parse_assignment_expr(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        // Only this level belongs to the statement; nested expressions do not.
        let stmt_lhs = std::mem::take(&mut self.stmt_lhs);
        let expr = self.parse_ternary()?;

        if !stmt_lhs {
            if let Some(op) = self.compound_assign_binop() {
                if Self::is_compound_target(&expr) {
                    return self.parse_compound_value(expr, op, start);
                }
            }
        }

        if self.check(&Token::Equal) {
            if let Expression::Identifier(ref ident) = expr {
                let name = ident.name.clone();
                let ident_loc = ident.location;
                self.advance(); // consume =
                let value = self.parse_assignment_rhs()?;
                return Ok(Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(Expression::Identifier(Identifier {
                        name,
                        location: ident_loc,
                    })),
                    operator: BinaryOpType::Assign,
                    right: Box::new(value),
                    location: self.span_from(start),
                })));
            } else if let Expression::MemberAccess(_) | Expression::ArrayAccess(_) = &expr {
                self.advance(); // consume =
                let value = self.parse_assignment_rhs()?;
                return Ok(Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(expr),
                    operator: BinaryOpType::Assign,
                    right: Box::new(value),
                    location: self.span_from(start),
                })));
            } else if matches!(
                &expr,
                Expression::Literal(Literal { value: LiteralValue::String(_), .. })
                    | Expression::StringInterpolation(_)
            ) {
                // Dynamic/quoted-string LHS: `"variables.x" = v` or
                // `"#scope#.#prop#" = v`. CFML (Lucee/ACF) treats a string-valued
                // lvalue as a runtime scope path. Codegen emits SetDynamicVar.
                self.advance(); // consume =
                let value = self.parse_assignment_rhs()?;
                return Ok(Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(expr),
                    operator: BinaryOpType::Assign,
                    right: Box::new(value),
                    location: self.span_from(start),
                })));
            }
        }

        Ok(expr)
    }

    /// Parse the right-hand side of an assignment. Unlike `parse_assignment_expr`,
    /// this also accepts a *compound* assignment operator (`&=`, `+=`, …) so a
    /// chained assignment like `local.sql = local.sql &= ";"` parses as
    /// `local.sql = (local.sql = local.sql & ";")`. Top-level statement
    /// compound-assignment is intentionally NOT routed here: the statement parser
    /// handles `lhs OP= rhs` directly (check_assignment_op) to keep the
    /// single-evaluation semantics of struct/array targets in codegen
    /// (Statement::Assignment / emit_load_current_target).
    fn parse_assignment_rhs(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        let expr = self.parse_ternary()?;

        if self.check(&Token::Equal) {
            if let Expression::Identifier(_) | Expression::MemberAccess(_) | Expression::ArrayAccess(_) = &expr {
                self.advance(); // consume =
                let value = self.parse_assignment_rhs()?;
                return Ok(Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(expr),
                    operator: BinaryOpType::Assign,
                    right: Box::new(value),
                    location: self.span_from(start),
                })));
            }
        } else if let Some(op) = self.compound_assign_binop() {
            if Self::is_compound_target(&expr) {
                return self.parse_compound_value(expr, op, start);
            }
        }

        Ok(expr)
    }

    fn is_compound_target(expr: &Expression) -> bool {
        matches!(expr, Expression::Identifier(_) | Expression::MemberAccess(_) | Expression::ArrayAccess(_))
    }

    /// `target OP= value` used as a value: `target = (target OP value)`, whose
    /// value is the new one. The target appears twice, so an index or a call in
    /// it goes into a temporary and runs once, as on Lucee.
    fn parse_compound_value(&mut self, target: Expression, op: BinaryOpType, start: SourceLocation) -> Result<Expression, ParseError> {
        let operator_at = self.current_location();
        self.advance(); // consume the compound operator
        self.enter_expr_depth()?;
        let value = self.parse_assignment_rhs();
        self.expr_depth -= 1;
        let value = value?;
        let mut read = target.clone();
        let mut write = target;
        let mut temps = 0;
        let location = self.span_from(start);
        let prefix = format!("__compound_{}_{}", operator_at.start.line, operator_at.start.column);
        // `a[i] += i++` reads `i` as an index before the value changes it.
        let keep_names = Self::may_run_code(&value);
        Self::evaluate_once(&mut read, &mut write, keep_names, &prefix, &mut temps);
        let binary = |left, operator, right| {
            Expression::BinaryOp(Box::new(BinaryOp { left: Box::new(left), operator, right: Box::new(right), location }))
        };
        let combined = binary(read, op, value);
        Ok(binary(write, BinaryOpType::Assign, combined))
    }

    /// Whether evaluating `expr` can change a variable.
    fn may_run_code(expr: &Expression) -> bool {
        match expr {
            Expression::Literal(_) | Expression::Identifier(_) | Expression::This(_) => false,
            Expression::MemberAccess(a) => Self::may_run_code(&a.object),
            Expression::ArrayAccess(a) => Self::may_run_code(&a.array) || Self::may_run_code(&a.index),
            Expression::BinaryOp(b) => {
                b.operator == BinaryOpType::Assign || Self::may_run_code(&b.left) || Self::may_run_code(&b.right)
            }
            Expression::StringInterpolation(s) => s.parts.iter().any(Self::may_run_code),
            _ => true,
        }
    }

    /// Walk the two copies of a compound target together. Where evaluating a part
    /// twice could differ, `read` (compiled first) keeps the expression and
    /// stores its result in a temporary, and `write` loads the temporary.
    fn evaluate_once(read: &mut Expression, write: &mut Expression, keep_names: bool, prefix: &str, temps: &mut usize) {
        fn hoist(read: &mut Expression, write: &mut Expression, prefix: &str, temps: &mut usize) {
            if !matches!(read, Expression::Identifier(_) | Expression::Literal(_)) {
                hoist_any(read, write, prefix, temps);
            }
        }
        fn hoist_any(read: &mut Expression, write: &mut Expression, prefix: &str, temps: &mut usize) {
            // Nothing in the source is this temporary.
            let location = SourceLocation::SYNTHETIC;
            let temp = Expression::Identifier(Identifier { name: format!("{prefix}_{temps}"), location });
            *temps += 1;
            let value = std::mem::replace(read, temp.clone());
            *read = Expression::BinaryOp(Box::new(BinaryOp {
                left: Box::new(temp.clone()),
                operator: BinaryOpType::Assign,
                right: Box::new(value),
                location,
            }));
            *write = temp;
        }
        match (read, write) {
            (Expression::MemberAccess(r), Expression::MemberAccess(w)) => {
                Self::evaluate_once(&mut r.object, &mut w.object, keep_names, prefix, temps);
            }
            (Expression::ArrayAccess(r), Expression::ArrayAccess(w)) => {
                Self::evaluate_once(&mut r.array, &mut w.array, keep_names, prefix, temps);
                if keep_names && matches!(r.index.as_ref(), Expression::Identifier(_)) {
                    hoist_any(&mut r.index, &mut w.index, prefix, temps);
                } else {
                    hoist(&mut r.index, &mut w.index, prefix, temps);
                }
            }
            (Expression::Identifier(_), _) => {}
            (r, w) => hoist(r, w, prefix, temps),
        }
    }

    fn parse_ternary(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        let expr = self.parse_imp()?;

        if self.match_token(&Token::Question) {
            // `cond ? : fallback` — Lucee's lexer allows whitespace (and
            // newlines) between the `?` and the `:` of the elvis operator, so
            // the two-token form means exactly what `?:` means. Real code writes
            // it: `action = wasEdit ? : "datamanager_add_record"`.
            if self.match_token(&Token::Colon) {
                let right = Box::new(self.parse_expression()?);
                return Ok(Expression::Elvis(Box::new(Elvis {
                    left: Box::new(expr),
                    right,
                    location: self.span_from(start),
                })));
            }
            let then_expr = Box::new(self.parse_expression()?);
            self.consume(&Token::Colon)?;
            let else_expr = Box::new(self.parse_expression()?);

            return Ok(Expression::Ternary(Box::new(Ternary {
                condition: Box::new(expr),
                then_expr,
                else_expr,
                location: self.span_from(start),
            })));
        }

        // Elvis operator ?: (null coalescing) and ?? (null coalescing alias)
        if self.match_token(&Token::QuestionColon) || self.match_token(&Token::QuestionQuestion) {
            let right = Box::new(self.parse_expression()?);
            return Ok(Expression::Elvis(Box::new(Elvis {
                left: Box::new(expr),
                right,
                location: self.span_from(start),
            })));
        }

        Ok(expr)
    }

    fn parse_imp(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        let mut left = self.parse_eqv()?;
        let mut terms = 0usize;

        while self.match_token(&Token::ImpKeyword) {
            let right = Box::new(self.parse_eqv()?);
            self.count_chain_term(&mut terms)?;
            left = Expression::BinaryOp(Box::new(BinaryOp {
                left: Box::new(left),
                operator: BinaryOpType::Imp,
                right,
                location: self.span_from(start),
            }));
        }

        Ok(left)
    }

    fn parse_eqv(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        let mut left = self.parse_xor()?;
        let mut terms = 0usize;

        while self.match_token(&Token::EqvKeyword) {
            let right = Box::new(self.parse_xor()?);
            self.count_chain_term(&mut terms)?;
            left = Expression::BinaryOp(Box::new(BinaryOp {
                left: Box::new(left),
                operator: BinaryOpType::Eqv,
                right,
                location: self.span_from(start),
            }));
        }

        Ok(left)
    }

    fn parse_xor(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        let mut left = self.parse_or()?;
        let mut terms = 0usize;

        while self.match_token(&Token::XorKeyword) {
            let right = Box::new(self.parse_or()?);
            self.count_chain_term(&mut terms)?;
            left = Expression::BinaryOp(Box::new(BinaryOp {
                left: Box::new(left),
                operator: BinaryOpType::Xor,
                right,
                location: self.span_from(start),
            }));
        }

        Ok(left)
    }

    fn parse_or(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        let mut left = self.parse_and()?;
        let mut terms = 0usize;

        while self.match_token(&Token::BarBar) || self.match_token(&Token::OrKeyword) {
            let right = Box::new(self.parse_and()?);
            self.count_chain_term(&mut terms)?;
            left = Expression::BinaryOp(Box::new(BinaryOp {
                left: Box::new(left),
                operator: BinaryOpType::Or,
                right,
                location: self.span_from(start),
            }));
        }

        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        let mut left = self.parse_not()?;
        let mut terms = 0usize;

        while self.match_token(&Token::AmpAmp) || self.match_token(&Token::AndKeyword) {
            let right = Box::new(self.parse_not()?);
            self.count_chain_term(&mut terms)?;
            left = Expression::BinaryOp(Box::new(BinaryOp {
                left: Box::new(left),
                operator: BinaryOpType::And,
                right,
                location: self.span_from(start),
            }));
        }

        Ok(left)
    }

    fn parse_not(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        if self.match_token(&Token::NotKeyword) || self.match_token(&Token::Bang) {
            // `!!!!...x` self-recurses without re-entering `parse_expression`.
            self.enter_expr_depth()?;
            let inner = self.parse_not();
            self.expr_depth -= 1;
            let operand = Box::new(inner?);
            return Ok(Expression::UnaryOp(Box::new(UnaryOp {
                operator: UnaryOpType::Not,
                operand,
                location: self.span_from(start),
            })));
        }

        self.parse_equality()
    }

    fn parse_equality(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        let mut left = self.parse_comparison()?;
        let mut terms = 0usize;

        loop {
            // `EQUAL` / `EQUALS` (verbose alias for EQ) and `==`/`EQ`.
            if self.match_token(&Token::EqualEqualEqual) {
                let right = Box::new(self.parse_comparison()?);
                self.count_chain_term(&mut terms)?;
                left = Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(left),
                    operator: BinaryOpType::StrictEqual,
                    right,
                    location: self.span_from(start),
                }));
            } else if self.match_token(&Token::BangEqualEqual) {
                let right = Box::new(self.parse_comparison()?);
                self.count_chain_term(&mut terms)?;
                left = Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(left),
                    operator: BinaryOpType::StrictNotEqual,
                    right,
                    location: self.span_from(start),
                }));
            } else if self.match_token(&Token::EqualEqual)
                || self.match_token(&Token::EqKeyword)
                || self.match_word("equal")
                || self.match_word("equals")
            {
                let right = Box::new(self.parse_comparison()?);
                self.count_chain_term(&mut terms)?;
                left = Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(left),
                    operator: BinaryOpType::Equal,
                    right,
                    location: self.span_from(start),
                }));
            } else if self.match_token(&Token::IsKeyword) {
                // `IS NOT` is the verbose alias for NEQ; bare `IS` is EQ.
                let operator = if self.match_token(&Token::NotKeyword) {
                    BinaryOpType::NotEqual
                } else {
                    BinaryOpType::Equal
                };
                let right = Box::new(self.parse_comparison()?);
                self.count_chain_term(&mut terms)?;
                left = Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(left),
                    operator,
                    right,
                    location: self.span_from(start),
                }));
            } else if self.match_token(&Token::BangEqual) || self.match_token(&Token::NeqKeyword) {
                let right = Box::new(self.parse_comparison()?);
                self.count_chain_term(&mut terms)?;
                left = Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(left),
                    operator: BinaryOpType::NotEqual,
                    right,
                    location: self.span_from(start),
                }));
            } else if matches!(self.peek(0), Token::NotKeyword)
                && (self.peek_word(1, "equal") || self.peek_word(1, "equals"))
            {
                // `NOT EQUAL` / `NOT EQUALS` — verbose alias for NEQ. Only consume
                // the `NOT` once the following word confirms the operator, so a
                // leading unary `NOT` elsewhere is untouched.
                self.advance(); // NOT
                self.advance(); // EQUAL / EQUALS
                let right = Box::new(self.parse_comparison()?);
                self.count_chain_term(&mut terms)?;
                left = Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(left),
                    operator: BinaryOpType::NotEqual,
                    right,
                    location: self.span_from(start),
                }));
            } else {
                break;
            }
        }

        Ok(left)
    }

    fn parse_comparison(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        let mut left = self.parse_contains()?;
        let mut terms = 0usize;

        loop {
            if self.match_token(&Token::Greater) || self.match_token(&Token::GtKeyword) {
                let right = Box::new(self.parse_contains()?);
                self.count_chain_term(&mut terms)?;
                left = Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(left),
                    operator: BinaryOpType::Greater,
                    right,
                    location: self.span_from(start),
                }));
            } else if self.match_token(&Token::GreaterEqual) || self.match_token(&Token::GteKeyword) {
                let right = Box::new(self.parse_contains()?);
                self.count_chain_term(&mut terms)?;
                left = Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(left),
                    operator: BinaryOpType::GreaterEqual,
                    right,
                    location: self.span_from(start),
                }));
            } else if self.match_token(&Token::Less) || self.match_token(&Token::LtKeyword) {
                let right = Box::new(self.parse_contains()?);
                self.count_chain_term(&mut terms)?;
                left = Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(left),
                    operator: BinaryOpType::Less,
                    right,
                    location: self.span_from(start),
                }));
            } else if self.match_token(&Token::LessEqual) || self.match_token(&Token::LteKeyword) {
                let right = Box::new(self.parse_contains()?);
                self.count_chain_term(&mut terms)?;
                left = Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(left),
                    operator: BinaryOpType::LessEqual,
                    right,
                    location: self.span_from(start),
                }));
            } else if self.peek_word(0, "greater") && self.peek_word(1, "than") {
                // `GREATER THAN` (GT) and `GREATER THAN OR EQUAL TO` (GTE).
                self.advance(); // greater
                self.advance(); // than
                let operator = self.match_or_equal_to_suffix(
                    BinaryOpType::Greater,
                    BinaryOpType::GreaterEqual,
                );
                let right = Box::new(self.parse_contains()?);
                self.count_chain_term(&mut terms)?;
                left = Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(left),
                    operator,
                    right,
                    location: self.span_from(start),
                }));
            } else if self.peek_word(0, "less") && self.peek_word(1, "than") {
                // `LESS THAN` (LT) and `LESS THAN OR EQUAL TO` (LTE).
                self.advance(); // less
                self.advance(); // than
                let operator = self.match_or_equal_to_suffix(
                    BinaryOpType::Less,
                    BinaryOpType::LessEqual,
                );
                let right = Box::new(self.parse_contains()?);
                self.count_chain_term(&mut terms)?;
                left = Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(left),
                    operator,
                    right,
                    location: self.span_from(start),
                }));
            } else {
                break;
            }
        }

        Ok(left)
    }

    /// After a `GREATER THAN` / `LESS THAN`, consume an optional `OR EQUAL TO`
    /// suffix. Returns `with_suffix` if it was present, else `base`. (`OR` lexes
    /// as the logical-or keyword; `equal`/`to` are plain identifiers.)
    fn match_or_equal_to_suffix(
        &mut self,
        base: BinaryOpType,
        with_suffix: BinaryOpType,
    ) -> BinaryOpType {
        if matches!(self.peek(0), Token::OrKeyword)
            && self.peek_word(1, "equal")
            && self.peek_word(2, "to")
        {
            self.advance(); // or
            self.advance(); // equal
            self.advance(); // to
            with_suffix
        } else {
            base
        }
    }

    fn parse_contains(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        let mut left = self.parse_concatenation()?;

        if self.match_token(&Token::Contains) {
            let right = Box::new(self.parse_concatenation()?);
            left = Expression::BinaryOp(Box::new(BinaryOp {
                left: Box::new(left),
                operator: BinaryOpType::Contains,
                right,
                location: self.span_from(start),
            }));
        } else if self.peek_word(0, "does")
            && matches!(self.peek(1), Token::NotKeyword)
            && (self.peek_word(2, "contain")
                || self.peek_word(2, "contains")
                || matches!(self.peek(2), Token::Contains))
        {
            // `DOES NOT CONTAIN` — verbose negated CONTAINS. The positive form is
            // the `CONTAINS` keyword, but the negated form's `CONTAIN` (singular)
            // lexes as a plain identifier.
            self.advance(); // does
            self.advance(); // not
            self.advance(); // contain(s)
            let right = Box::new(self.parse_concatenation()?);
            left = Expression::BinaryOp(Box::new(BinaryOp {
                left: Box::new(left),
                operator: BinaryOpType::DoesNotContain,
                right,
                location: self.span_from(start),
            }));
        } else if self.match_token(&Token::NotKeyword) {
            // "NOT CONTAINS" as two-word operator
            if self.match_token(&Token::Contains) {
                let right = Box::new(self.parse_concatenation()?);
                left = Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(left),
                    operator: BinaryOpType::DoesNotContain,
                    right,
                    location: self.span_from(start),
                }));
            } else {
                // It was just NOT used as unary, put it back
                self.current -= 1;
            }
        }

        Ok(left)
    }

    fn parse_concatenation(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        let mut left = self.parse_term()?;
        let mut terms = 0usize;

        while self.match_token(&Token::Amp) {
            let right = Box::new(self.parse_term()?);
            self.count_chain_term(&mut terms)?;
            left = Expression::BinaryOp(Box::new(BinaryOp {
                left: Box::new(left),
                operator: BinaryOpType::Concat,
                right,
                location: self.span_from(start),
            }));
        }

        Ok(left)
    }

    fn parse_term(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        let mut left = self.parse_factor()?;
        let mut terms = 0usize;

        while self.match_token(&Token::Plus) || self.match_token(&Token::Minus) {
            let operator = match self.previous().token {
                Token::Plus => BinaryOpType::Add,
                _ => BinaryOpType::Sub,
            };
            let right = Box::new(self.parse_factor()?);
            self.count_chain_term(&mut terms)?;
            left = Expression::BinaryOp(Box::new(BinaryOp {
                left: Box::new(left),
                operator,
                right,
                location: self.span_from(start),
            }));
        }

        Ok(left)
    }

    fn parse_factor(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        let mut left = self.parse_power()?;
        let mut terms = 0usize;

        while self.match_token(&Token::Star)
            || self.match_token(&Token::Slash)
            || self.match_token(&Token::Percent)
            || self.match_token(&Token::ModKeyword)
            || self.match_token(&Token::Backslash)
        {
            let operator = match self.previous().token {
                Token::Star => BinaryOpType::Mul,
                Token::Slash => BinaryOpType::Div,
                Token::Backslash => BinaryOpType::IntDiv,
                _ => BinaryOpType::Mod,
            };
            let right = Box::new(self.parse_power()?);
            self.count_chain_term(&mut terms)?;
            left = Expression::BinaryOp(Box::new(BinaryOp {
                left: Box::new(left),
                operator,
                right,
                location: self.span_from(start),
            }));
        }

        Ok(left)
    }

    /// `^` is LEFT-associative in CFML — `2^3^2` is `(2^3)^2` = 64 on Lucee
    /// (`AbstrCFMLExprTransformer.expoOp` folds a `while` loop leftwards) and
    /// on ACF; mathematics' right-associative convention does not apply.
    /// Consuming a single `^` here made the second one a parse error.
    fn parse_power(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        let mut left = self.parse_unary()?;
        let mut terms = 0usize;

        while self.match_token(&Token::Caret) {
            let right = Box::new(self.parse_unary()?);
            self.count_chain_term(&mut terms)?;
            left = Expression::BinaryOp(Box::new(BinaryOp {
                left: Box::new(left),
                operator: BinaryOpType::Pow,
                right,
                location: self.span_from(start),
            }));
        }

        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        if self.match_token(&Token::Minus) {
            // `----...x` self-recurses without re-entering `parse_expression`.
            self.enter_expr_depth()?;
            let inner = self.parse_unary();
            self.expr_depth -= 1;
            let operand = Box::new(inner?);
            return Ok(Expression::UnaryOp(Box::new(UnaryOp {
                operator: UnaryOpType::Minus,
                operand,
                location: self.span_from(start),
            })));
        }

        // Unary plus (`+1`, `+x`, `3 + +1`) is a numeric-identity prefix in CFML (Lucee/ACF
        // accept it). It is a node (`UnaryOpType::Plus`, positioned at the `+`) that
        // compiles to its operand alone, so the value is unchanged and the tree keeps the `+`.
        if self.match_token(&Token::Plus) {
            self.enter_expr_depth()?;
            let inner = self.parse_unary();
            self.expr_depth -= 1;
            let operand = Box::new(inner?);
            return Ok(Expression::UnaryOp(Box::new(UnaryOp {
                operator: UnaryOpType::Plus,
                operand,
                location: self.span_from(start),
            })));
        }

        // Prefix ++ / --
        if self.match_token(&Token::PlusPlus) {
            let operand = Box::new(self.parse_call()?);
            return Ok(Expression::UnaryOp(Box::new(UnaryOp {
                operator: UnaryOpType::PrefixIncrement,
                operand,
                location: self.span_from(start),
            })));
        }
        if self.match_token(&Token::MinusMinus) {
            let operand = Box::new(self.parse_call()?);
            return Ok(Expression::UnaryOp(Box::new(UnaryOp {
                operator: UnaryOpType::PrefixDecrement,
                operand,
                location: self.span_from(start),
            })));
        }

        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        let mut expr = self.parse_call()?;

        // Postfix ++ / --
        if self.match_token(&Token::PlusPlus) {
            expr = Expression::PostfixOp(Box::new(PostfixOp {
                operand: Box::new(expr),
                operator: PostfixOpType::Increment,
                location: self.span_from(start),
            }));
        } else if self.match_token(&Token::MinusMinus) {
            expr = Expression::PostfixOp(Box::new(PostfixOp {
                operand: Box::new(expr),
                operator: PostfixOpType::Decrement,
                location: self.span_from(start),
            }));
        }

        Ok(expr)
    }

    fn parse_call(&mut self) -> Result<Expression, ParseError> {
        let start = self.current_location();
        let mut expr = self.parse_primary()?;

        let mut postfix_terms = 0usize;
        loop {
            postfix_terms += 1;
            if postfix_terms > MAX_POSTFIX_TERMS {
                return Err(self.parse_error(&format!(
                    "expression nesting too deep: more than {} chained member accesses, indexes or calls",
                    MAX_POSTFIX_TERMS
                )));
            }
            if self.match_token(&Token::Dot) {
                // CFML allows a numeric-literal member key: `a.1` is equivalent
                // to `a[1]` for both arrays (index) and structs (key "1").
                // Lucee/ACF accept this; treat it as bracket access.
                if let Token::Integer(i) = self.peek(0).clone() {
                    self.advance();
                    let key_loc = self.previous().location;
                    expr = Expression::ArrayAccess(Box::new(ArrayAccess {
                        array: Box::new(expr),
                        index: Box::new(Expression::Literal(Literal {
                            value: LiteralValue::Int(i),
                            location: key_loc,
                        })),
                        location: self.span_from(start),
                    }));
                    continue;
                }
                // Chained numeric keys like `m.1.2` lex the `1.2` as a single
                // Double token after the leading dot. Decompose it into two
                // successive integer-key accesses (`m[1][2]`).
                if let Token::Double(d) = self.peek(0).clone() {
                    let text = format!("{}", d);
                    let parts: Vec<&str> = text.split('.').collect();
                    if parts.len() == 2 && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit())) {
                        self.advance();
                        // The one token `1.2` holds two keys: the digits before its dot
                        // and the digits after it.
                        let tok = self.previous().location;
                        let shift = |p: cfml_source::position::Position, n: usize, back: bool| {
                            let mut p = p;
                            if back {
                                p.column = p.column.saturating_sub(n as u32);
                                p.offset = p.offset.saturating_sub(n as u32);
                            } else {
                                p.column += n as u32;
                                p.offset += n as u32;
                            }
                            p
                        };
                        let last = parts.len() - 1;
                        for (k, part) in parts.iter().enumerate() {
                            if let Ok(n) = part.parse::<i64>() {
                                let key_loc = if k == 0 {
                                    SourceLocation::new(tok.start, shift(tok.start, part.len(), false))
                                } else {
                                    SourceLocation::new(shift(tok.end, part.len(), true), tok.end)
                                };
                                let mut access = self.span_from(start);
                                if k < last {
                                    access.end = key_loc.end;
                                }
                                expr = Expression::ArrayAccess(Box::new(ArrayAccess {
                                    array: Box::new(expr),
                                    index: Box::new(Expression::Literal(Literal {
                                        value: LiteralValue::Int(n),
                                        location: key_loc,
                                    })),
                                    location: access,
                                }));
                            }
                        }
                        continue;
                    }
                }
                let method = self.extract_property_name().unwrap_or_default();
                if self.match_token(&Token::LParen) {
                    let args = self.parse_arguments()?;
                    self.consume(&Token::RParen)?;
                    expr = Expression::MethodCall(Box::new(MethodCall {
                        object: Box::new(expr),
                        method,
                        arguments: args,
                        null_safe: false,
                        location: self.span_from(start),
                    }));
                } else {
                    expr = Expression::MemberAccess(Box::new(MemberAccess {
                        object: Box::new(expr),
                        member: method,
                        null_safe: false,
                        location: self.span_from(start),
                    }));
                }
            } else if self.match_token(&Token::LParen) {
                // Tag-in-script calls (`cfTag(attr=… attr=…)`) may separate
                // their attributes with whitespace instead of commas — see
                // `parse_arguments_inner`. Only the cfXXX() form gets that
                // licence, matching Lucee.
                let tag_call = matches!(&expr, Expression::Identifier(id)
                    if id.name.len() > 2 && id.name[..2].eq_ignore_ascii_case("cf"));
                let args = self.parse_arguments_inner(tag_call)?;
                self.consume(&Token::RParen)?;
                expr = Expression::FunctionCall(Box::new(FunctionCall {
                    name: Box::new(expr),
                    arguments: args,
                    location: self.span_from(start),
                }));
            } else if self.match_token(&Token::LBracket) {
                let index = Box::new(self.parse_expression()?);
                self.consume(&Token::RBracket)?;
                expr = Expression::ArrayAccess(Box::new(ArrayAccess {
                    array: Box::new(expr),
                    index,
                    location: self.span_from(start),
                }));
            } else if self.match_token(&Token::ColonColon) {
                // `::` static member access. `Component::member` reads a static
                // member; `Component::method(args)` calls a static method —
                // neither requires an instance.
                let member = self.extract_property_name().unwrap_or_default();
                if self.match_token(&Token::LParen) {
                    let args = self.parse_arguments()?;
                    self.consume(&Token::RParen)?;
                    expr = Expression::StaticCall(Box::new(StaticCall {
                        class: Box::new(expr),
                        method: member,
                        arguments: args,
                        location: self.span_from(start),
                    }));
                } else {
                    expr = Expression::StaticMember(Box::new(StaticMember {
                        class: Box::new(expr),
                        member,
                        location: self.span_from(start),
                    }));
                }
            } else if self.match_token(&Token::QuestionDot) {
                // Null-safe navigation: obj?.method() or obj?.property
                let member = self.extract_property_name().unwrap_or_default();
                if self.match_token(&Token::LParen) {
                    let args = self.parse_arguments()?;
                    self.consume(&Token::RParen)?;
                    expr = Expression::MethodCall(Box::new(MethodCall {
                        object: Box::new(expr),
                        method: member,
                        arguments: args,
                        null_safe: true,
                        location: self.span_from(start),
                    }));
                } else {
                    expr = Expression::MemberAccess(Box::new(MemberAccess {
                        object: Box::new(expr),
                        member,
                        null_safe: true,
                        location: self.span_from(start),
                    }));
                }
            } else {
                break;
            }
        }

        Ok(expr)
    }

    /// True when the tokens at the current position form a quoted or
    /// interpolated string literal immediately followed by `=` or `:` — i.e. a
    /// *dynamic* named argument whose name is computed at runtime, like
    /// `func( "#property#" = value )`. Lucee supports these; RustCFML lowers the
    /// whole call to `argumentCollection` (see `parse_arguments`) since a
    /// runtime name cannot live in the static names array.
    fn is_dynamic_named_arg(&self) -> bool {
        match self.peek(0) {
            Token::String(_) => matches!(self.peek(1), Token::Equal | Token::Colon),
            Token::InterpolatedStringStart => {
                let mut k = 1;
                loop {
                    match self.peek(k) {
                        Token::InterpolatedStringEnd => {
                            return matches!(self.peek(k + 1), Token::Equal | Token::Colon);
                        }
                        Token::Eof => return false,
                        _ => {
                            k += 1;
                            if k > 4096 {
                                return false;
                            }
                        }
                    }
                }
            }
            _ => false,
        }
    }

    fn parse_arguments(&mut self) -> Result<Vec<Expression>, ParseError> {
        self.parse_arguments_inner(false)
    }

    /// True when the next two tokens open a named-argument binding
    /// (`name =` / `name :`). Used to let the tag-in-script call form continue
    /// an argument list without a comma.
    fn named_binding_ahead(&self) -> bool {
        (matches!(self.peek(0), Token::Identifier(_)) || self.is_identifier_like())
            && matches!(self.peek(1), Token::Equal | Token::Colon)
    }

    /// `optional_commas` accepts Lucee's tag-in-script call form, where the
    /// attributes of a `cfTag(...)` call may be separated by whitespace alone:
    /// `cfthrow( type="Invalid Token" message="…" )`. Lucee allows this ONLY for
    /// the cfXXX() tag aliases — a UDF or BIF call written that way is a
    /// compile error there ("Closing [)] for function call [f] not found"), so
    /// the caller decides. Mixing the two separators is fine, as it is on Lucee.
    fn parse_arguments_inner(
        &mut self,
        optional_commas: bool,
    ) -> Result<Vec<Expression>, ParseError> {
        let mut args = Vec::new();

        if self.check(&Token::RParen) {
            return Ok(args);
        }

        // Each collected entry is (name-key expression, value). A `None` name
        // marks a positional argument. Identifier and literal-string names are
        // stored as string literals; interpolated names keep their expression so
        // they can be resolved at runtime.
        let mut collected: Vec<(Option<Expression>, Expression)> = Vec::new();
        let mut has_dynamic_name = false;
        let args_start = self.current_location();

        loop {
            if self.match_token(&Token::DotDotDot) {
                let expr = self.parse_expression()?;
                collected.push((None, Expression::Spread(Box::new(expr))));
            } else {
                // Check for named argument: identifier = value or identifier : value
                // CFML supports foo(name = value, name2 = value2) and foo(name : value)
                // We must detect this before parse_expression consumes `=` as assignment.
                // A NAME SLOT: a word followed by `=`/`:` inside an argument
                // list is an argument NAME, so any keyword is legal (Lucee takes
                // `f( case=1 )`, `f( in=2 )`, `f( return=3 )`, …).
                let is_named_arg = self.is_name_slot_at(0)
                    && (matches!(self.peek(1), Token::Equal | Token::Colon));
                // Parenthesized named argument: Lucee strips redundant parens
                // around a simple `( name = value )` binding and treats it as a
                // NAMED argument. Preside ships this idiom
                // (`event.buildLink( ( assetId=args.id ), derivative=... )` in
                // system/views/renderers/asset/image/richEditor.cfm). It only
                // applies when the WHOLE argument is the parenthesized binding;
                // `(x=1) & y` is a positional expression, so we tentatively
                // parse and backtrack if anything other than the argument
                // terminator (`,`/`)`) follows the inner close paren.
                let paren_named = matches!(self.peek(0), Token::LParen)
                    && matches!(self.peek(1), Token::Identifier(_))
                    && matches!(self.peek(2), Token::Equal | Token::Colon);
                if paren_named {
                    let saved = self.current;
                    self.advance(); // consume '('
                    let name = self.extract_identifier()?;
                    let loc = self.previous().location;
                    if !self.match_token(&Token::Equal) {
                        self.consume(&Token::Colon)?;
                    }
                    let value = self.parse_expression()?;
                    // The inner ')' must close here, and the next token must end
                    // this argument — otherwise it's a positional expression.
                    if self.check(&Token::RParen)
                        && matches!(self.peek(1), Token::Comma | Token::RParen)
                    {
                        self.advance(); // consume the inner ')'
                        collected.push((
                            Some(Expression::Literal(Literal {
                                value: LiteralValue::String(name),
                                location: loc,
                            })),
                            value,
                        ));
                    } else {
                        self.current = saved;
                        collected.push((None, self.parse_expression()?));
                    }
                } else if is_named_arg {
                    // Consume with the NAME-SLOT extractor, not the identifier
                    // one: the detection above already established this is a
                    // name, so every keyword it accepted has to be consumable.
                    let name = self.extract_property_name()?;
                    let loc = self.previous().location;
                    // Consume either = or :
                    if !self.match_token(&Token::Equal) {
                        self.consume(&Token::Colon)?;
                    }
                    let value = self.parse_expression()?;
                    collected.push((
                        Some(Expression::Literal(Literal {
                            value: LiteralValue::String(name),
                            location: loc,
                        })),
                        value,
                    ));
                } else if self.is_dynamic_named_arg() {
                    // Dynamic named argument: a quoted/interpolated string as the
                    // parameter name, e.g. `func( "#property#" = value )`.
                    let name_expr = self.parse_primary()?;
                    if !self.match_token(&Token::Equal) {
                        self.consume(&Token::Colon)?;
                    }
                    let value = self.parse_expression()?;
                    has_dynamic_name = true;
                    collected.push((Some(name_expr), value));
                } else {
                    collected.push((None, self.parse_expression()?));
                }
            }
            if !self.match_token(&Token::Comma)
                && !(optional_commas && self.named_binding_ahead())
            {
                break;
            }
        }

        let any_positional = collected.iter().any(|(name, _)| name.is_none());

        if has_dynamic_name && !any_positional {
            // Every argument is named and at least one name is runtime-computed.
            // Fold them into a single `argumentCollection` struct literal so the
            // computed names resolve at call time (struct literals already
            // support dynamic/interpolated keys). Matches Lucee.
            let loc = self.span_from(args_start);
            let pairs: Vec<(Expression, Expression)> = collected
                .into_iter()
                .map(|(name, value)| (name.expect("all args named here"), value))
                .collect();
            let struct_expr = Expression::Struct(Struct {
                pairs,
                ordered: false,
                location: loc.clone(),
            });
            args.push(Expression::NamedArgument(Box::new(NamedArgument {
                name: "argumentCollection".to_string(),
                value: Box::new(struct_expr),
                location: loc,
            })));
        } else {
            // Fast path (no runtime-computed names): reconstruct the original
            // argument expressions exactly as before.
            for (name, value) in collected {
                match name {
                    Some(Expression::Literal(Literal {
                        value: LiteralValue::String(n),
                        location,
                    })) => {
                        // The argument spans its name through its value.
                        let end = value.location();
                        let location = if end.is_synthetic() { location } else { location.merge(end) };
                        args.push(Expression::NamedArgument(Box::new(NamedArgument {
                            name: n,
                            value: Box::new(value),
                            location,
                        })));
                    }
                    // Interpolated name mixed with positional args (invalid CFML):
                    // emit the value positionally so the runtime raises the
                    // mixed named/positional-arguments error, as Lucee does.
                    Some(_) => args.push(value),
                    None => args.push(value),
                }
            }
        }

        Ok(args)
    }

    fn parse_primary(&mut self) -> Result<Expression, ParseError> {
        // At end of input `advance()` does not move and returns the token
        // BEFORE it, so `x = {` re-read the `{` as a fresh primary forever and
        // overflowed the stack. Nothing can start an expression at EOF.
        if self.is_at_end() {
            return Err(self.parse_error("Unexpected end of input, expected an expression"));
        }
        let start = self.current_location();
        let token = self.advance().token.clone();

        match token {
            // Lucee tolerates redundant `#expr#` around an expression in SCRIPT
            // context and just strips the hashes (e.g. Mura/Masa's
            // formBuilderManager `if(!directoryExists(#expandPath(...)# & "/x"))`
            // written inside a <cfscript> block). Parse the inner expression and
            // consume the matching closing `#`, returning the inner value.
            Token::HashSign => {
                let inner = self.parse_expression()?;
                self.consume(&Token::HashSign)?;
                Ok(inner)
            }
            Token::True => Ok(Expression::Literal(Literal {
                value: LiteralValue::Bool(true),
                location: self.span_from(start),
            })),
            Token::False => Ok(Expression::Literal(Literal {
                value: LiteralValue::Bool(false),
                location: self.span_from(start),
            })),
            Token::Null => Ok(Expression::Literal(Literal {
                value: LiteralValue::Null,
                location: self.span_from(start),
            })),
            Token::Integer(i) => Ok(Expression::Literal(Literal {
                value: LiteralValue::Int(i),
                location: self.span_from(start),
            })),
            Token::Double(d) => Ok(Expression::Literal(Literal {
                value: LiteralValue::Double(d),
                location: self.span_from(start),
            })),
            Token::String(s) => Ok(Expression::Literal(Literal {
                value: LiteralValue::String(s),
                location: self.span_from(start),
            })),
            Token::InterpolatedStringStart => {
                let mut parts: Vec<Expression> = Vec::new();
                while !self.is_at_end() && !self.check(&Token::InterpolatedStringEnd) {
                    let part_token = self.advance().token.clone();
                    let part_loc = self.previous().location;
                    match part_token {
                        Token::String(s) => {
                            parts.push(Expression::Literal(Literal {
                                value: LiteralValue::String(s),
                                location: part_loc,
                            }));
                        }
                        Token::InterpolatedExpr(expr_str) => {
                            // Add semicolon so sub-parser can parse as a statement.
                            // A source mark makes its positions the expression's own
                            // in the file: it resumes counting at where the text sits
                            // (frozen when the lexer was, as in generated code).
                            let mark = Self::mark_at(&part_loc, 0);
                            let mut sub_parser = Parser::new(format!("{mark}{};", expr_str));
                            if let Ok(program) = sub_parser.parse() {
                                let expr = program.statements.into_iter().next().and_then(|node| {
                                    match node {
                                        CfmlNode::Statement(Statement::Expression(es)) => Some(es.expr),
                                        CfmlNode::Expression(expr) => Some(expr),
                                        // `#n += 1#` reads as a statement above; its
                                        // value is wanted here.
                                        CfmlNode::Statement(Statement::Assignment(a)) if !matches!(a.operator, AssignOp::Equal) => {
                                            Parser::new(format!("{mark}{}", expr_str)).parse_expression().ok()
                                        }
                                        _ => None,
                                    }
                                });
                                parts.push(expr.unwrap_or(Expression::Empty));
                            } else {
                                // Fallback: treat as identifier
                                parts.push(Expression::Identifier(Identifier {
                                    name: expr_str.trim().to_string(),
                                    location: part_loc,
                                }));
                            }
                        }
                        _ => break,
                    }
                }
                self.match_token(&Token::InterpolatedStringEnd);
                Ok(Expression::StringInterpolation(StringInterpolation {
                    parts,
                    location: self.span_from(start),
                }))
            }
            Token::Identifier(id) => Ok(Expression::Identifier(Identifier {
                name: id,
                location: self.span_from(start),
            })),
            // `throw(...)` in EXPRESSION position. Lucee exposes throw() as a
            // BIF, so idioms like `x ?: throw("msg","type")` are valid (Preside
            // `WebflowSpecLibrary.getWebflow` uses exactly this). The statement
            // form is handled in `parse_statement`; here we mirror its lowering
            // to a VM-intercepted `throw(...)` call, supporting both positional
            // and named args.
            Token::Throw => {
                let loc = start;
                if self.check(&Token::LParen) {
                    self.consume(&Token::LParen)?;
                    let arguments = self.parse_throw_call_arguments()?;
                    self.consume(&Token::RParen)?;
                    Ok(Expression::FunctionCall(Box::new(FunctionCall {
                        name: Box::new(Expression::Identifier(Identifier {
                            name: "throw".to_string(),
                            location: loc,
                        })),
                        arguments,
                        location: self.span_from(start),
                    })))
                } else {
                    // Bare `throw` with no parens — treat as an identifier
                    // (permissive, matching the soft-keyword arms below).
                    Ok(Expression::Identifier(Identifier {
                        name: "throw".to_string(),
                        location: loc,
                    }))
                }
            }
            // CFML soft keywords used as variables in expressions
            Token::Component => Ok(Expression::Identifier(Identifier {
                name: "component".to_string(),
                location: self.span_from(start),
            })),
            Token::Local => Ok(Expression::Identifier(Identifier {
                name: "local".to_string(),
                location: self.span_from(start),
            })),
            Token::Param => Ok(Expression::Identifier(Identifier {
                name: "param".to_string(),
                location: self.span_from(start),
            })),
            Token::Output => Ok(Expression::Identifier(Identifier {
                name: "output".to_string(),
                location: self.span_from(start),
            })),
            Token::Required => Ok(Expression::Identifier(Identifier {
                name: "required".to_string(),
                location: self.span_from(start),
            })),
            Token::Default => Ok(Expression::Identifier(Identifier {
                name: "default".to_string(),
                location: self.span_from(start),
            })),
            Token::Include => Ok(Expression::Identifier(Identifier {
                name: "include".to_string(),
                location: self.span_from(start),
            })),
            Token::Import => Ok(Expression::Identifier(Identifier {
                name: "import".to_string(),
                location: self.span_from(start),
            })),
            Token::Property => Ok(Expression::Identifier(Identifier {
                name: "property".to_string(),
                location: self.span_from(start),
            })),
            Token::Abstract => Ok(Expression::Identifier(Identifier {
                name: "abstract".to_string(),
                location: self.span_from(start),
            })),
            Token::Final => Ok(Expression::Identifier(Identifier {
                name: "final".to_string(),
                location: self.span_from(start),
            })),
            Token::Static => Ok(Expression::Identifier(Identifier {
                name: "static".to_string(),
                location: self.span_from(start),
            })),
            Token::Lock => Ok(Expression::Identifier(Identifier {
                name: "lock".to_string(),
                location: self.span_from(start),
            })),
            Token::Private => Ok(Expression::Identifier(Identifier {
                name: "private".to_string(),
                location: self.span_from(start),
            })),
            Token::Public => Ok(Expression::Identifier(Identifier {
                name: "public".to_string(),
                location: self.span_from(start),
            })),
            Token::Remote => Ok(Expression::Identifier(Identifier {
                name: "remote".to_string(),
                location: self.span_from(start),
            })),
            Token::Package => Ok(Expression::Identifier(Identifier {
                name: "package".to_string(),
                location: self.span_from(start),
            })),
            Token::Extends => Ok(Expression::Identifier(Identifier {
                name: "extends".to_string(),
                location: self.span_from(start),
            })),
            Token::Implements => Ok(Expression::Identifier(Identifier {
                name: "implements".to_string(),
                location: self.span_from(start),
            })),
            // The BINARY operator words in EXPRESSION position are ordinary
            // identifiers: an operator needs a left operand, and each precedence
            // level consumes it long before parse_primary (which is only reached
            // where a VALUE is expected) ever sees the token. Lucee accepts all
            // of them as variable names — Preside's SharePoint wrapper has
            // `catch ( any le )`, and a bare `le` then has to READ as that
            // variable too, or the catch block silently sees nothing.
            // `consumed_keyword_name` recovers the source spelling, so an alias
            // (`le`, `ge`) stays the name the app actually wrote rather than
            // collapsing to the canonical `lte`/`gte`.
            // Statement keywords in VALUE position. parse_primary is only
            // reached where a value is expected, and every one of these begins a
            // STATEMENT — so the statement parser has already had its chance and
            // what is left can only be a variable of that name. Lucee reads them
            // all (`for( var case in q )`, `catch ( any return )`, `s.break`),
            // and without this a keyword-named variable parsed but read as
            // nothing. `true`/`false`/`null` are NOT here (they are literals),
            // nor `function`/`new` (they introduce a value of their own).
            Token::Break | Token::Continue | Token::Else | Token::ElseIf | Token::For
            | Token::If | Token::In | Token::Interface | Token::Return | Token::Var
            | Token::While
            | Token::ImpKeyword | Token::Contains | Token::EqKeyword | Token::NeqKeyword
            | Token::GtKeyword | Token::GteKeyword | Token::LtKeyword | Token::LteKeyword
            | Token::ModKeyword | Token::IsKeyword | Token::XorKeyword | Token::EqvKeyword
            | Token::AndKeyword | Token::OrKeyword => {
                let canonical = match token {
                    Token::Break => "break",
                    Token::Continue => "continue",
                    Token::Else => "else",
                    Token::ElseIf => "elseif",
                    Token::For => "for",
                    Token::If => "if",
                    Token::In => "in",
                    Token::Interface => "interface",
                    Token::Return => "return",
                    Token::Var => "var",
                    Token::While => "while",
                    Token::ImpKeyword => "imp",
                    Token::Contains => "contains",
                    Token::EqKeyword => "eq",
                    Token::NeqKeyword => "neq",
                    Token::GtKeyword => "gt",
                    Token::GteKeyword => "gte",
                    Token::LtKeyword => "lt",
                    Token::LteKeyword => "lte",
                    Token::ModKeyword => "mod",
                    Token::IsKeyword => "is",
                    Token::XorKeyword => "xor",
                    Token::EqvKeyword => "eqv",
                    Token::AndKeyword => "and",
                    _ => "or",
                };
                Ok(Expression::Identifier(Identifier {
                    name: self.consumed_keyword_name(canonical),
                    location: self.span_from(start),
                }))
            }
            // Error-handling / switch keywords used as ordinary identifiers in
            // EXPRESSION position (Lucee/ACF accept any keyword as a variable
            // name). parse_primary is only reached where a value is expected, so
            // these can't shadow their statement forms. Preside's ErrorLogService
            // does `var catch = arguments.error;` and errorTemplate.cfm reads
            // `catch.message` / `catch.type`. (The `var`-declaration side is
            // handled by parse_var's permissive name extraction.)
            Token::Catch => Ok(Expression::Identifier(Identifier {
                name: "catch".to_string(),
                location: self.span_from(start),
            })),
            Token::Try => Ok(Expression::Identifier(Identifier {
                name: "try".to_string(),
                location: self.span_from(start),
            })),
            Token::Finally => Ok(Expression::Identifier(Identifier {
                name: "finally".to_string(),
                location: self.span_from(start),
            })),
            Token::Rethrow => Ok(Expression::Identifier(Identifier {
                name: "rethrow".to_string(),
                location: self.span_from(start),
            })),
            Token::Switch => Ok(Expression::Identifier(Identifier {
                name: "switch".to_string(),
                location: self.span_from(start),
            })),
            Token::Case => Ok(Expression::Identifier(Identifier {
                name: "case".to_string(),
                location: self.span_from(start),
            })),
            Token::Do => Ok(Expression::Identifier(Identifier {
                name: "do".to_string(),
                location: self.span_from(start),
            })),
            Token::This => Ok(Expression::This(This {
                location: self.span_from(start),
            })),
            Token::Super => Ok(Expression::Super(Super {
                location: self.span_from(start),
            })),
            Token::New => {
                // After `new`, collect a dotted class name: Ident(.Ident)*
                // e.g. `new framework.one()`, `new com.myapp.Service()`
                // Then parse arguments in parens.
                if let Token::Identifier(_) = self.peek(0) {
                    let class_start = self.current_location();
                    let mut name_parts = Vec::new();
                    if let Token::Identifier(first) = self.advance().token.clone() {
                        name_parts.push(first);
                    }
                    while self.check(&Token::Dot) {
                        // Accept reserved-word segments (public/private/remote/
                        // package/static, …) as ordinary path parts. JVM engines
                        // only reserve these words in modifier/statement position,
                        // never inside a dotted component path after `new`, so
                        // `new pkg.public.Inner()` and `new pkg.Public()` are
                        // valid (GitHub #246). extract_property_name accepts the
                        // full keyword set; guard the dot-consume with the same
                        // set via is_identifier_like_at + the reserved words.
                        let seg_ok = self.is_property_name_at(1);
                        if seg_ok {
                            self.advance(); // consume dot
                            match self.extract_property_name() {
                                Ok(part) => name_parts.push(part),
                                Err(_) => break,
                            }
                        } else {
                            break;
                        }
                    }
                    let class_name = name_parts.join(".");
                    let class = Box::new(Expression::Identifier(Identifier {
                        name: class_name,
                        location: self.span_from(class_start),
                    }));
                    let args = if self.match_token(&Token::LParen) {
                        let a = self.parse_arguments()?;
                        self.consume(&Token::RParen)?;
                        a
                    } else {
                        Vec::new()
                    };
                    Ok(Expression::New(Box::new(NewExpression {
                        class,
                        arguments: args,
                        location: self.span_from(start),
                    })))
                } else if self.check(&Token::LParen) {
                    // `new` is a SOFT keyword (Lucee/ACF/BoxLang): with no
                    // component path after it, `new (argumentCollection = {...})`
                    // is a plain call to a function named `new` — the Wheels
                    // model-create shape — not the new-operator. Return the bare
                    // identifier and let parse_call's postfix loop consume the
                    // parens as a normal FunctionCall.
                    Ok(Expression::Identifier(Identifier {
                        name: "new".to_string(),
                        location: self.span_from(start),
                    }))
                } else if matches!(
                    self.peek(0),
                    Token::Comma
                        | Token::RParen
                        | Token::RBracket
                        | Token::RBrace
                        | Token::Semicolon
                        | Token::Colon
                        | Token::Eof
                        | Token::Plus
                        | Token::Minus
                        | Token::Star
                        | Token::Slash
                        | Token::Percent
                        | Token::Equal
                        | Token::EqualEqual
                        | Token::BangEqual
                        | Token::Less
                        | Token::Greater
                        | Token::LessEqual
                        | Token::GreaterEqual
                        | Token::Amp
                        | Token::AndKeyword
                        | Token::OrKeyword
                        // `new.a = 1` / `new?.a`: a member access, never a class path.
                        | Token::Dot
                        | Token::QuestionDot
                ) {
                    // `new` is followed by a value-terminator or binary operator,
                    // so it's a plain variable named `new` (Lucee/ACF allow this;
                    // Mura/Masa's fileWriter does `var new = FileOpen(...);
                    // FileWrite(new, x)`). Return it as an ordinary identifier.
                    Ok(Expression::Identifier(Identifier {
                        name: "new".to_string(),
                        location: self.span_from(start),
                    }))
                } else {
                    // Fallback for new with a non-Identifier class name — a
                    // string (`new "#path#"()`) OR a reserved-word class name
                    // that lexes as a keyword (`new Component()`, `new Query()`).
                    // Parse ONLY the class-name expression as a primary — NOT a
                    // full call — then consume the constructor `(args)` here. If
                    // we used parse_call, its postfix loop would swallow the
                    // constructor parens (calling the class-name string as a
                    // function) and any following `.method()` chain, so
                    // `new "#path#"().setX()` mis-compiled to "(call the string)".
                    // Leaving the chain unconsumed lets the outer postfix loop
                    // apply it to the New result, exactly like `new Ident().m()`.
                    let class = Box::new(self.parse_primary()?);
                    let args = if self.match_token(&Token::LParen) {
                        let a = self.parse_arguments()?;
                        self.consume(&Token::RParen)?;
                        a
                    } else {
                        Vec::new()
                    };
                    Ok(Expression::New(Box::new(NewExpression {
                        class,
                        arguments: args,
                        location: self.span_from(start),
                    })))
                }
            }
            // `function.a` / `function = x`: a variable named `function`, not a closure.
            Token::Function if matches!(self.peek(0), Token::Dot | Token::QuestionDot | Token::Equal) => {
                Ok(Expression::Identifier(Identifier {
                    name: self.consumed_keyword_name("function"),
                    location: self.span_from(start),
                }))
            }
            Token::Function => self.parse_closure(),
            Token::LParen => {
                // Arrow function check: (params) => expr or regular grouping: (expr)
                // We need to peek ahead to see if this is an arrow function
                // Note: parse_primary() already advanced past the LParen, so self.current points to the next token

                // Look ahead to find the matching `)` and check if `=>` follows.
                // Track bracket depth so default-value expressions
                // (`(a = 1, b = [2]) => ...`) and nested calls don't confuse the
                // scan — we want the close paren that balances the one already
                // consumed, then peek for the fat arrow.
                let mut is_arrow = false;
                {
                    let mut offset = 0;
                    let mut depth: i32 = 1; // the opening `(` is already consumed
                    while self.current + offset < self.tokens.len() {
                        match &self.tokens[self.current + offset].token {
                            Token::LParen | Token::LBracket | Token::LBrace => depth += 1,
                            Token::RParen | Token::RBracket | Token::RBrace => {
                                depth -= 1;
                                if depth == 0 {
                                    is_arrow = self.current + offset + 1 < self.tokens.len()
                                        && matches!(
                                            &self.tokens[self.current + offset + 1].token,
                                            Token::FatArrow
                                        );
                                    break;
                                }
                            }
                            _ => {}
                        }
                        offset += 1;
                    }
                }

                if is_arrow {
                    // Parse as arrow function. Reuse the full parameter parser so
                    // default values, type annotations and `required` are honoured
                    // exactly like `function(...)` declarations.
                    let params = self.parse_param_list()?;
                    self.consume(&Token::RParen)?;
                    self.match_token(&Token::FatArrow); // consume =>

                    // Block-bodied arrow function: `(p) => { stmt; stmt; }`
                    // Compile as a closure so statements are supported.
                    if self.check(&Token::LBrace) {
                        let body = self.parse_fn_body_block()?;
                        return Ok(Expression::Closure(Box::new(Closure {
                            params,
                            body,
                            location: self.span_from(start),
                            metadata: Vec::new(),
                            arrow: true,
                        })));
                    }

                    let body_start = self.span_from(start);
                    let body = self.parse_expression()?;
                    let body_location = SourceLocation::new(body_start.start, self.previous().location.end);
                    return Ok(Expression::ArrowFunction(Box::new(ArrowFunction {
                        params,
                        body: Box::new(body),
                        location: self.span_from(start),
                        body_location,
                    })));
                }

                // Not an arrow function - parse as grouped expression
                let expr = self.parse_expression()?;
                self.consume(&Token::RParen)?;
                Ok(expr)
            }
            Token::LBracket => self.parse_array_literal(),
            Token::LBrace => self.parse_struct_literal(),
            // A token that cannot start an expression where an operand is due
            // (`a +`, `x = ;`, `!`): Lucee refuses to compile it. The empty
            // statement `;` never gets here (`parse_statement`).
            _ => {
                self.current = self.current.saturating_sub(1);
                Err(self.parse_error("Expected an expression"))
            }
        }
    }

    fn parse_closure(&mut self) -> Result<Expression, ParseError> {
        let start = self.previous().location;
        // Optional name for named closures
        let _name = if let Token::Identifier(_) = self.peek(0) {
            Some(self.extract_identifier()?)
        } else {
            None
        };

        self.consume(&Token::LParen)?;
        let params = self.parse_param_list()?;
        self.consume(&Token::RParen)?;

        // Capture optional closure metadata attributes (e.g.,
        // `localmode = "classic"`). These appear between the RParen and
        // LBrace. Only literal-string values are stored — anything else is
        // skipped to preserve forward-compat with future attribute kinds.
        let mut metadata: Vec<(String, String)> = Vec::new();
        while !self.check(&Token::LBrace) && !self.is_at_end() {
            if self.is_identifier_like() && matches!(self.peek(1), Token::Equal) {
                let key = self.extract_identifier()?;
                self.advance(); // skip =
                if let Token::String(val) = self.peek(0).clone() {
                    self.advance();
                    metadata.push((key, val));
                } else {
                    // Non-string value — preserve old behaviour and skip.
                    self.parse_expression()?;
                }
            } else {
                break;
            }
        }

        let body = self.parse_fn_body_block()?;

        Ok(Expression::Closure(Box::new(Closure {
            params,
            body,
            location: self.span_from(start),
            metadata,
            arrow: false,
        })))
    }

    fn parse_array_literal(&mut self) -> Result<Expression, ParseError> {
        let start = self.previous().location;
        let mut elements = Vec::new();

        // `[:]` / `[=]` is the empty ordered struct literal (Lucee/BoxLang).
        if matches!(self.peek(0), Token::Colon | Token::Equal)
            && matches!(self.peek(1), Token::RBracket)
        {
            self.advance();
            self.consume(&Token::RBracket)?;
            return Ok(Expression::Struct(Struct {
                pairs: Vec::new(),
                ordered: true,
                location: self.span_from(start),
            }));
        }

        if !self.check(&Token::RBracket) {
            loop {
                if self.check(&Token::RBracket) {
                    break; // trailing comma
                }
                if self.match_token(&Token::DotDotDot) {
                    let expr = self.parse_expression()?;
                    elements.push(Expression::Spread(Box::new(expr)));
                } else if elements.is_empty()
                    && self.is_identifier_like_at(0)
                    && matches!(self.peek(1), Token::Equal)
                {
                    // `[ key = value, ... ]`: Lucee parses each bracket element as a
                    // function argument, and a first NAMED argument (`k:v` or `k=v`)
                    // makes the literal an ordered struct (LiteralArray evaluator).
                    // Parsing `a=1` as an expression would build an assignment.
                    let key = self.parse_ternary()?;
                    self.consume(&Token::Equal)?;
                    return self.parse_bracket_struct_literal(key, start);
                } else {
                    let expr = self.parse_expression()?;
                    // `[ key: value, ... ]` is an ordered struct literal (Lucee).
                    // We only learn this once we hit the first colon, so hand off
                    // to the bracket-struct parser carrying the key parsed so far.
                    if elements.is_empty() && self.match_token(&Token::Colon) {
                        return self.parse_bracket_struct_literal(expr, start);
                    }
                    elements.push(expr);
                }
                if !self.match_token(&Token::Comma) {
                    break;
                }
            }
        }

        self.consume(&Token::RBracket)?;

        Ok(Expression::Array(Array {
            elements,
            location: self.span_from(start),
        }))
    }

    /// Finish parsing a bracket-delimited ordered struct literal
    /// (`[ "key": value, ... ]`). `first_key` is the already-parsed key whose
    /// trailing `:` has just been consumed.
    fn parse_bracket_struct_literal(
        &mut self,
        first_key: Expression,
        start: SourceLocation,
    ) -> Result<Expression, ParseError> {
        let mut pairs = Vec::new();
        let first_value = self.parse_expression()?;
        pairs.push((first_key, first_value));

        while self.match_token(&Token::Comma) {
            if self.check(&Token::RBracket) {
                break; // trailing comma
            }
            if self.match_token(&Token::DotDotDot) {
                let expr = self.parse_expression()?;
                pairs.push((Expression::Spread(Box::new(expr.clone())), expr));
                continue;
            }
            let is_key_eq =
                self.is_identifier_like_at(0) && matches!(self.peek(1), Token::Equal);
            let key = if is_key_eq {
                self.parse_ternary()?
            } else {
                self.parse_expression()?
            };
            if self.match_token(&Token::Colon) || self.match_token(&Token::Equal) {
                let value = self.parse_expression()?;
                pairs.push((key, value));
            } else {
                // Shorthand [x] means [x: x]
                pairs.push((key.clone(), key));
            }
        }

        self.consume(&Token::RBracket)?;

        Ok(Expression::Struct(Struct {
            pairs,
            ordered: true,
            location: self.span_from(start),
        }))
    }

    fn parse_struct_literal(&mut self) -> Result<Expression, ParseError> {
        let start = self.previous().location;
        let mut pairs = Vec::new();

        if !self.check(&Token::RBrace) {
            loop {
                if self.check(&Token::RBrace) {
                    break; // trailing comma
                }
                if self.match_token(&Token::DotDotDot) {
                    // Spread: ...expr merges another struct
                    let expr = self.parse_expression()?;
                    // Use a sentinel key to mark this as a spread entry
                    pairs.push((Expression::Spread(Box::new(expr.clone())), expr));
                } else {
                    // Soften `null`/`true`/`false` when they appear as a struct-
                    // literal key (followed by `:` or `=`) — Lucee/ACF/BoxLang
                    // accept them as identifier-style keys here, and the
                    // cfqueryparam compiler emits exactly this shape
                    // (`{value: ..., cfsqltype: ..., null: true}`). Without this
                    // softening, `null:` parses as a Null literal-key, and the
                    // struct ends up missing the "null" entry — so
                    // queryExecute's struct-unwrap can't see null=true.
                    let key = match self.peek(0) {
                        // ANY reserved word is a legal struct key on
                        // Lucee/ACF/BoxLang — `{ type="function", function={...} }`
                        // is how an LLM tool definition is built, and Preside app
                        // code writes `{ function = frame.function ?: "" }`.
                        // Softening applies only when the word is immediately
                        // followed by a key/value separator, so `{ x }` shorthand
                        // and expression keys are untouched. Identifiers keep the
                        // expression path (which preserves their source casing);
                        // a keyword token carries no lexeme, so its key takes the
                        // canonical lower-case spelling.
                        t if !matches!(t, Token::Identifier(_))
                            && self.is_property_name_at(0)
                            && matches!(self.peek(1), Token::Colon | Token::Equal) =>
                        {
                            let name = self.extract_property_name()?;
                            Expression::Literal(Literal {
                                value: LiteralValue::String(name),
                                location: self.previous().location,
                            })
                        }
                        // In struct literals, `=` is a key-value separator (like
                        // `:`), NOT an assignment operator. parse_expression()
                        // is greedy and would consume `"key" = value` as an
                        // assignment expression (yielding the value, not the
                        // key), so always parse the key at ternary precedence —
                        // that covers identifiers, soft keywords
                        // (`{ component = x }`), string literals
                        // (`{ "default" = x }`), and bracketed/parenthesized
                        // expressions, but stops at `=`/`:`.
                        _ => self.parse_ternary()?,
                    };

                    // A key that consumed nothing (`{:}`, `{: 1}`, `{= 1}`) is a
                    // syntax error on Lucee ("Invalid Construct"). `parse_primary`
                    // returns `Empty` for a token it cannot start an expression
                    // with, which used to become a struct with one `""` key.
                    if matches!(key, Expression::Empty) {
                        return Err(self.parse_error("Syntax Error, Invalid Construct"));
                    }

                    // Support both : and = for struct initialization
                    if self.match_token(&Token::Colon) || self.match_token(&Token::Equal) {
                        let value = self.parse_expression()?;
                        pairs.push((key, value));
                    } else {
                        // Shorthand {x} means {x: x}
                        pairs.push((key.clone(), key));
                    }
                }

                if !self.match_token(&Token::Comma) {
                    break;
                }
            }
        }

        self.consume(&Token::RBrace)?;

        Ok(Expression::Struct(Struct {
            pairs,
            ordered: false,
            location: self.span_from(start),
        }))
    }
}

/// Try to lower `param name="<dotted.path>['#expr#']" default=<d>;` into:
///
///   if (!structKeyExists(<dotted.path>, <expr>)) {
///       <dotted.path>[<expr>] = <d>;
///   }
///
/// Returns None if the interpolation does not match this exact shape.
/// This is a deliberately narrow optimisation aimed at the Taffy/FW1
/// `mimeExtensions['#ext#']` idiom — anything more general falls through
/// to the runtime `__cfparam` dispatch.
fn try_lower_dynamic_param(
    interp: &StringInterpolation,
    default_val: &Expression,
    loc: SourceLocation,
) -> Option<Statement> {
    // Three accepted shapes:
    //   1. parts.len() == 3 — `<path>['#expr#']` (or "...")
    //   2. parts.len() == 2 — `<path>.#expr#` (interpolated trailing key)
    //   3. parts.len() == 3 — `<path>['#expr#'].<lit>(.<lit>...)` — bracket then dotted literal tail
    let prefix_path: &str;
    let key_part_index: usize;
    let mut trailing_literals: Vec<String> = Vec::new();
    match interp.parts.len() {
        3 => {
            let prefix = match &interp.parts[0] {
                Expression::Literal(Literal { value: LiteralValue::String(s), .. }) => s,
                _ => return None,
            };
            let suffix = match &interp.parts[2] {
                Expression::Literal(Literal { value: LiteralValue::String(s), .. }) => s,
                _ => return None,
            };
            let p = if let Some(p) = prefix.strip_suffix("['") {
                p
            } else if let Some(p) = prefix.strip_suffix("[\"") {
                p
            } else {
                return None;
            };
            // Suffix must start with the matching closing quote+bracket; anything after
            // is a dotted literal tail (shape 3).
            let after_close = if let Some(rest) = suffix.strip_prefix("']") {
                rest
            } else if let Some(rest) = suffix.strip_prefix("\"]") {
                rest
            } else {
                return None;
            };
            if !after_close.is_empty() {
                // Expect `.<ident>(.<ident>)*`
                if !after_close.starts_with('.') {
                    return None;
                }
                for seg in after_close[1..].split('.') {
                    if !is_simple_ident(seg) {
                        return None;
                    }
                    trailing_literals.push(seg.to_string());
                }
            }
            prefix_path = p;
            key_part_index = 1;
        }
        2 => {
            let prefix = match &interp.parts[0] {
                Expression::Literal(Literal { value: LiteralValue::String(s), .. }) => s,
                _ => return None,
            };
            let p = match prefix.strip_suffix('.') {
                Some(p) => p,
                None => return None,
            };
            prefix_path = p;
            key_part_index = 1;
        }
        _ => return None,
    }
    if prefix_path.is_empty() {
        return None;
    }
    // Build a MemberAccess chain from the dotted prefix.
    let segments: Vec<&str> = prefix_path.split('.').collect();
    if segments.iter().any(|s| s.is_empty() || !is_simple_ident(s)) {
        return None;
    }
    let mut base = Expression::Identifier(Identifier {
        name: segments[0].to_string(),
        location: loc,
    });
    for seg in &segments[1..] {
        base = Expression::MemberAccess(Box::new(MemberAccess {
            object: Box::new(base),
            member: (*seg).to_string(),
            null_safe: false,
            location: loc,
        }));
    }
    let key_expr = interp.parts[key_part_index].clone();

    if trailing_literals.is_empty() {
        // Shape 1 & 2: `base[key]` is the leaf.
        // Condition: !structKeyExists(base, key)
        let cond = Expression::UnaryOp(Box::new(UnaryOp {
            operator: UnaryOpType::Not,
            operand: Box::new(Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(Expression::Identifier(Identifier {
                    name: "structKeyExists".to_string(),
                    location: loc,
                })),
                arguments: vec![base.clone(), key_expr.clone()],
                location: loc,
            }))),
            location: loc,
        }));
        let assign = Statement::Assignment(Box::new(Assignment {
            target: AssignTarget::ArrayAccess(Box::new(base), Box::new(key_expr)),
            value: default_val.clone(),
            operator: AssignOp::Equal,
            location: loc,
            target_location: SourceLocation::SYNTHETIC,
        }));
        Some(Statement::If(Box::new(If {
            condition: cond,
            then_branch: vec![assign],
            else_if: vec![],
            else_branch: None,
            else_location: None,
            generated: false,
            location: loc,
        })))
    } else {
        // Shape 3: `base[key].lit1.lit2...litN` is the leaf.
        // Build expr `base[key].lit1...litN-1` (parent of leaf) and the leaf member name.
        let mut parent = Expression::ArrayAccess(Box::new(ArrayAccess {
            array: Box::new(base),
            index: Box::new(key_expr),
            location: loc,
        }));
        let leaf = trailing_literals.last().unwrap().clone();
        for seg in &trailing_literals[..trailing_literals.len() - 1] {
            parent = Expression::MemberAccess(Box::new(MemberAccess {
                object: Box::new(parent),
                member: seg.clone(),
                null_safe: false,
                location: loc,
            }));
        }
        // Condition: !structKeyExists(parent, "leaf")
        let cond = Expression::UnaryOp(Box::new(UnaryOp {
            operator: UnaryOpType::Not,
            operand: Box::new(Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(Expression::Identifier(Identifier {
                    name: "structKeyExists".to_string(),
                    location: loc,
                })),
                arguments: vec![
                    parent.clone(),
                    Expression::Literal(Literal {
                        value: LiteralValue::String(leaf.clone()),
                        location: loc,
                    }),
                ],
                location: loc,
            }))),
            location: loc,
        }));
        // Body: parent.leaf = default
        let assign = Statement::Assignment(Box::new(Assignment {
            target: AssignTarget::StructAccess(Box::new(parent), leaf),
            value: default_val.clone(),
            operator: AssignOp::Equal,
            location: loc,
            target_location: SourceLocation::SYNTHETIC,
        }));
        Some(Statement::If(Box::new(If {
            condition: cond,
            then_branch: vec![assign],
            else_if: vec![],
            else_branch: None,
            else_location: None,
            generated: false,
            location: loc,
        })))
    }
}

fn is_simple_ident(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The `variable` of each OUT/INOUT `procparam` in a script `storedproc` body,
/// read from the `arrayAppend(__cfproc_params, { … })` it lowers to. Only a
/// literal `type` and `variable` count: the variable is an assignment target.
fn collect_proc_out_vars(stmts: &[Statement], out: &mut Vec<String>) {
    let literal = |e: &Expression| match e {
        Expression::Literal(Literal { value: LiteralValue::String(s), .. }) => Some(s.clone()),
        _ => None,
    };
    for st in stmts {
        match st {
            Statement::Expression(ExpressionStatement { expr: Expression::FunctionCall(fc), .. }) => {
                let is_append = matches!(&*fc.name, Expression::Identifier(Identifier { name, .. }) if name.eq_ignore_ascii_case("arrayAppend"));
                let to_params = matches!(fc.arguments.first(), Some(Expression::Identifier(Identifier { name, .. })) if name == "__cfproc_params");
                if let (true, true, Some(Expression::Struct(st))) = (is_append, to_params, fc.arguments.get(1)) {
                    let get = |key: &str| st.pairs.iter().find(|(k, _)| literal(k).is_some_and(|k| k.eq_ignore_ascii_case(key))).and_then(|(_, v)| literal(v));
                    let mode = get("type").unwrap_or_default().to_ascii_lowercase();
                    if mode == "out" || mode == "inout" {
                        if let Some(v) = get("variable").filter(|v| !v.is_empty()) {
                            out.push(v);
                        }
                    }
                }
            }
            Statement::If(i) => {
                collect_proc_out_vars(&i.then_branch, out);
                for e in &i.else_if {
                    collect_proc_out_vars(&e.body, out);
                }
                if let Some(b) = &i.else_branch {
                    collect_proc_out_vars(b, out);
                }
            }
            _ => {}
        }
    }
}

/// The argument a lowering passes to `__cfsavecontent_start` to name the built-in
/// tag whose body the capture holds. The VM lists that tag in `getBaseTagList()`
/// while the body runs (only the tags Lucee lists; see `intercepts_tags.rs`).
fn capture_key(key: &str, location: SourceLocation) -> Expression {
    Expression::Literal(Literal { value: LiteralValue::String(key.to_string()), location })
}
