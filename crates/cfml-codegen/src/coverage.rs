//! Coverage probes for the bytecode compiler (the `coverage` feature).
//!
//! With coverage on (`cfml_coverage::enabled()` when a file is compiled) the compiler registers
//! every statement and every arm of a decision in the recorder's registry and emits a
//! `CoverageHit` / `CoverageCond` / `CoverageNotNull` in front of it. This module holds all of
//! that: the state, the registration and the emission. `compiler.rs` only calls the methods
//! below at the places a probe goes; `coverage_off.rs` has the same methods as empty inline
//! functions, which is what a build without the feature compiles.
//!
//! Probes never change the program's behaviour, only what the registry holds: the bytecode of a
//! file compiled with coverage on differs by the probe ops alone (and by the loop fusions that
//! would hide a statement, which are skipped while measuring).

use super::*;
use cfml_common::position::SourceLocation;

/// What the compiler tracks while it compiles a file for coverage.
#[derive(Default)]
pub(super) struct CovState {
    /// Coverage registry id of the file being compiled, when coverage is on.
    pub(super) file: Option<u32>,
    /// Line of the innermost statement being compiled (0 = none): the line an expression
    /// decision (`&&`, `||`, `?:`) hangs from.
    pub(super) line: u32,
    /// > 0 while compiling the header of a classic `for ( ; ; )`: its expressions are not
    /// decisions (contract: "the header of a for is not measured").
    pub(super) expr_off: u32,
    /// The next statement compiled is not counted (a `for` init).
    pub(super) skip_next: bool,
    /// Which node each statement extent was first counted for: see `cov_statement`.
    counted: std::collections::HashMap<(u32, u32), usize>,
}

/// A `(file, site if true, site if false)` triple a `CoverageCond` / `CoverageHit` emits.
pub(super) type Probes = Option<(u32, u32, u32)>;

/// The `property` declarations of a component still to be emitted, in source order.
pub(super) type CovProps<'a> = std::collections::VecDeque<&'a Property>;

/// An expression decision being instrumented (see `cov_expr_decision`).
pub(super) struct CovExprDecision {
    pub(super) file: u32,
    kind: &'static str,
    start: cfml_coverage::Pos,
    end_key: u32,
    whole: Option<[(cfml_coverage::Pos, cfml_coverage::Pos); 2]>,
}


impl CfmlCompiler {
    /// Record coverage for `path` without otherwise treating it as the source
    /// file (the CLI's direct compile has none, and giving it one would change
    /// how functions are identified).
    pub fn with_coverage_path(mut self, path: Option<&str>) -> Self {
        if cfml_coverage::enabled() {
            self.cov.file = path.map(cfml_coverage::begin_file);
        }
        self
    }

    /// Measure what this compiler builds in the same file as `parent`: a template class
    /// compiled on its own still stands in its parent's source.
    pub(super) fn inherit_coverage(&mut self, parent: &Self) {
        self.cov.file = parent.cov.file;
    }

    /// With coverage on: the loop's body with a `__coverageHit(file, site)` call
    /// in front, counting each entry of the body (a decision with one arm,
    /// "body entered", as lucee-coverage reports loops). `None` when off.
    pub(super) fn loop_body_with_hit(
        &mut self,
        loop_loc: &cfml_common::position::SourceLocation,
        condition: Option<&Expression>,
        body: &[Statement],
    ) -> Option<Vec<Statement>> {
        let file = self.cov.file?;
        if loop_loc.is_uncounted() {
            return None;
        }
        let site = cfml_coverage::add_site(file, cfml_coverage::Site {
            kind: cfml_coverage::SiteKind::Arm,
            start: Self::cov_pos(&loop_loc.start),
            end: Self::cov_pos(&loop_loc.end),
            decision: "loop",
            decision_start: Self::cov_pos(&loop_loc.start),
            label: "body",
            arm: 0,
            measurable: true,
            condition: condition.and_then(|c| Self::cov_extent(c, &[loop_loc.start.offset])),
            part: None,
            whole: None,
            decision_end: 0,
        });
        let syn = cfml_common::position::SourceLocation::SYNTHETIC;
        let int = |n: u32| Expression::Literal(Literal { value: LiteralValue::Int(n as i64), location: syn });
        let call = Expression::FunctionCall(Box::new(FunctionCall {
            name: Box::new(Expression::Identifier(Identifier { name: "__coverageHit".to_string(), location: syn })),
            arguments: vec![int(file), int(site)],
            location: syn,
        }));
        let mut v = Vec::with_capacity(body.len() + 1);
        v.push(Statement::Expression(ExpressionStatement { expr: call, location: syn }));
        v.extend_from_slice(body);
        Some(v)
    }

    /// The extent of a tested expression, for a decision's `condition`; `None` when the
    /// front-end gave it no extent of its own (scaffolding it invented).
    ///
    /// A tag front-end that could not place the expression inside its tag leaves it the extent
    /// of the whole tag (`<cfloop from= to=>`'s generated test, a `<cfif #x# gt 1>`): such an
    /// expression starts where the construct (`at`) does, which no parsed condition can.
    pub(super) fn cov_extent(e: &Expression, at: &[u32]) -> Option<(cfml_coverage::Pos, cfml_coverage::Pos)> {
        let loc = e.location();
        if loc.is_uncounted() || loc.end.offset < loc.start.offset || at.contains(&loc.start.offset) {
            return None;
        }
        Some((Self::cov_pos(&loc.start), Self::cov_pos(&loc.end)))
    }

    pub(super) fn cov_pos(p: &cfml_common::position::Position) -> cfml_coverage::Pos {
        cfml_coverage::Pos { line: p.line, column: p.column.saturating_sub(1), offset: p.offset }
    }

    /// An expression decision (`and`, `or`, `ternary`, `elvis`) to register arms for, when coverage
    /// is on and the statement it is in is known. `first`: the extent of the decision's first
    /// part that has one (where it sorts), `key_end`: where the tested part ends (tells apart the
    /// decisions that start at the same place); `whole`: the two parts its `condition` runs between.
    pub(super) fn cov_expr_decision(
        &self,
        kind: &'static str,
        first: Option<(cfml_coverage::Pos, cfml_coverage::Pos)>,
        key_end: Option<u32>,
        whole: [&Expression; 2],
        siblings: &[&Expression],
    ) -> Option<CovExprDecision> {
        let file = self.cov.file?;
        // The parts of one decision are different pieces of the source, in order. A front-end
        // that could not place them gives them all the extent of the tag they are in: such a
        // decision is not registered (its spans would be invented).
        let mut last_end = 0u32;
        for (i, e) in siblings.iter().enumerate() {
            let (from, to) = Self::cov_extent(e, &[])?;
            if to.offset <= from.offset || (i > 0 && from.offset < last_end) {
                return None;
            }
            last_end = to.offset;
        }
        if self.cov.line == 0 || self.cov.expr_off > 0 {
            return None;
        }
        let first = first?;
        let w0 = Self::cov_extent(whole[0], &[])?;
        let w1 = Self::cov_extent(whole[1], &[]);
        Some(CovExprDecision {
            file,
            kind,
            start: cfml_coverage::Pos { line: self.cov.line, column: 0, offset: first.0.offset },
            end_key: key_end.unwrap_or(first.1.offset),
            whole: w1.map(|w1| [w0, w1]),
        })
    }

    /// Register one arm of an expression decision; returns the site its probe counts.
    pub(super) fn cov_expr_arm(
        &self,
        d: &CovExprDecision,
        label: &'static str,
        arm: u16,
        part: Option<(cfml_coverage::Pos, cfml_coverage::Pos)>,
    ) -> u32 {
        let (start, end) = part.unwrap_or((d.start, d.start));
        cfml_coverage::add_site(d.file, cfml_coverage::Site {
            kind: cfml_coverage::SiteKind::Arm,
            start,
            end,
            decision: d.kind,
            decision_start: d.start,
            label,
            arm,
            measurable: true,
            condition: None,
            part,
            whole: d.whole,
            decision_end: d.end_key,
        })
    }

    pub(super) fn cov_part(e: &Expression) -> Option<(cfml_coverage::Pos, cfml_coverage::Pos)> {
        Self::cov_extent(e, &[])
    }

    /// Register a statement's hit
    /// Register and emit a hit for an executable statement (coverage on only).
    ///
    /// `node` is the address of what is being compiled. One construct of the source is often
    /// built as several statements with its extent (`lock` is an `if`, a `try` and a call), and
    /// no two statements of a source share an extent: only the first node at an extent counts.
    /// The same node compiled again (a `finally` block on each exit) still does.
    pub(super) fn cov_statement(&mut self, loc: &cfml_common::position::SourceLocation, node: usize, instructions: &mut Vec<BytecodeOp>) {
        let Some(file) = self.cov.file else { return };
        // Synthetic or generated: not a statement of the source.
        if loc.is_uncounted() {
            return;
        }
        if *self.cov.counted.entry((loc.start.offset, loc.end.offset)).or_insert(node) != node {
            return;
        }
        let site = cfml_coverage::add_site(file, cfml_coverage::Site {
            kind: cfml_coverage::SiteKind::Statement,
            start: Self::cov_pos(&loc.start),
            end: Self::cov_pos(&loc.end),
            decision: "",
            decision_start: Default::default(),
            label: "",
            arm: 0,
            measurable: true,
            condition: None,
            part: None,
            whole: None,
            decision_end: 0,
        });
        instructions.push(BytecodeOp::CoverageHit(file, site));
    }

    /// A `property` declaration counted as a statement of the pseudo-constructor. The
    /// statement's start is where lucee-coverage's agent keys it (observed on Lucee 7.1,
    /// not pinned by a fixture): the `<` of a `<cfproperty`, but for the script form the
    /// first token AFTER the `property` keyword, not the keyword. The one place to change
    /// that choice.
    pub(super) fn cov_property(&mut self, p: &Property, instructions: &mut Vec<BytecodeOp>) {
        let mut loc = p.location;
        if let Some(start) = p.cov_start {
            if start.offset > loc.start.offset && start.offset <= loc.end.offset {
                loc.start = start;
            }
        }
        self.cov_statement(&loc, p as *const _ as usize, instructions);
    }

    /// Register and emit a hit for one arm of a decision (coverage on only). The
    /// decision is identified by its kind and where it starts; `loc` is the arm's
    /// own position (a synthetic one falls back to the decision's).
    ///
    /// `generated`: the decision is scaffolding of a tag, not the template's own:
    /// nothing is registered. `empty`: the arm has no body to count: it is
    /// registered, marked not measurable, and no probe is emitted.
    pub(super) fn cov_arm(
        &mut self,
        generated: bool,
        empty: bool,
        decision: &'static str,
        decision_loc: &cfml_common::position::SourceLocation,
        label: &'static str,
        arm: u16,
        loc: &cfml_common::position::SourceLocation,
        condition: Option<&Expression>,
        instructions: &mut Vec<BytecodeOp>,
    ) {
        let Some(file) = self.cov.file else { return };
        if generated || decision_loc.is_uncounted() {
            return;
        }
        let at = if loc.is_uncounted() { decision_loc } else { loc };
        let site = cfml_coverage::add_site(file, cfml_coverage::Site {
            kind: cfml_coverage::SiteKind::Arm,
            start: Self::cov_pos(&at.start),
            end: Self::cov_pos(&at.end),
            decision,
            decision_start: Self::cov_pos(&decision_loc.start),
            label,
            arm,
            measurable: !empty,
            condition: condition.and_then(|c| Self::cov_extent(c, &[at.start.offset, decision_loc.start.offset])),
            part: None,
            whole: None,
            decision_end: 0,
        });
        if !empty {
            instructions.push(BytecodeOp::CoverageHit(file, site));
        }
    }

    /// Where a statement starts and ends, when it has a position to report.
    pub(super) fn stmt_location(stmt: &Statement) -> Option<cfml_common::position::SourceLocation> {
        Some(match stmt {
            Statement::Expression(e) => e.location,
            Statement::Var(v) => v.location,
            Statement::Assignment(a) => a.location,
            Statement::If(i) => i.location,
            Statement::For(f) => f.location,
            Statement::ForIn(f) => f.location,
            Statement::While(w) => w.location,
            Statement::Do(d) => d.location,
            Statement::Switch(s) => s.location,
            Statement::Return(r) => r.location,
            Statement::Try(t) => t.location,
            Statement::Throw(t) => t.location,
            Statement::Rethrow(l) => *l,
            Statement::Include(i) => i.location,
            Statement::Break(b) => b.location,
            Statement::Continue(c) => c.location,
            // Declarations are reported through their bodies' statements.
            _ => return None,
        })
    }

    /// The literal of a template's text statement (`__writeText("...")`).
    pub(super) fn template_text(stmt: &Statement) -> Option<std::sync::Arc<str>> {
        match stmt {
            Statement::Expression(e) => Self::literal_write_text(&e.expr),
            _ => None,
        }
    }

    /// Where the first non-blank character of a template's text node is, given
    /// the node's own location (which starts right after the previous tag).
    /// `None` when the text is only whitespace.
    pub(super) fn visible_text_location(
        loc: &cfml_common::position::SourceLocation,
        text: &str,
    ) -> Option<cfml_common::position::SourceLocation> {
        let lead: Vec<char> = text.chars().take_while(|c| c.is_whitespace()).collect();
        if lead.len() == text.chars().count() {
            return None;
        }
        let mut at = *loc;
        let newlines = lead.iter().filter(|c| **c == '\n').count() as u32;
        at.start.offset += lead.len() as u32;
        if newlines > 0 {
            at.start.line += newlines;
            at.start.column = lead.iter().rev().take_while(|c| **c != '\n').count() as u32 + 1;
        } else {
            at.start.column += lead.len() as u32;
        }
        Some(at)
    }

    /// Compile one block's statements. With coverage on, a statement that follows a
    /// `return`, `break` or `continue` of the same block is dead code and is compiled
    /// uncounted (no site, no decisions), as Lucee's agent drops it; code after `throw`
    /// or a constant `if` is not dead here and stays counted. The bytecode is the same
    /// either way: only the coverage registry differs.
    pub(super) fn compile_stmts(&mut self, stmts: &[Statement], instructions: &mut Vec<BytecodeOp>) {
        let mut dead = false;
        for stmt in stmts {
            if let Some(op) = Self::loop_hit_probe(stmt) {
                instructions.push(op);
                continue;
            }
            let cov = self.cov.file;
            if dead {
                self.cov.file = None;
            }
            self.compile_statement(stmt, instructions);
            self.cov.file = cov;
            if matches!(stmt, Statement::Return(_) | Statement::Break(_) | Statement::Continue(_)) {
                dead = true;
            }
        }
    }

    /// Compile one statement; with coverage on, the line its expression decisions hang from is
    /// the statement's, restored after it (so what follows a closure in the middle of an
    /// expression is still the outer statement's).
    pub(super) fn compile_statement(&mut self, stmt: &Statement, instructions: &mut Vec<BytecodeOp>) {
        if self.cov.file.is_none() {
            return self.compile_statement_inner(stmt, instructions);
        }
        // The line expression decisions inside this statement hang from: restored after it, so
        // what follows a closure in the middle of an expression is still the outer statement's.
        let saved = self.cov.line;
        if !matches!(stmt, Statement::Do(_)) && !self.cov.skip_next {
            if let Some(loc) = Self::stmt_location(stmt) {
                if !loc.is_uncounted() {
                    self.cov.line = loc.start.line;
                }
            }
        }
        self.compile_statement_inner(stmt, instructions);
        self.cov.line = saved;
    }

    /// The statement `__coverageHit(file, site)` that `loop_body_with_hit` puts in front of a
    /// loop body (built with the synthetic location, which no source statement has).
    pub(super) fn loop_hit_probe(stmt: &Statement) -> Option<BytecodeOp> {
        let Statement::Expression(e) = stmt else { return None };
        let Expression::FunctionCall(call) = &e.expr else { return None };
        let Expression::Identifier(name) = &*call.name else { return None };
        if !call.location.is_synthetic() || name.name != "__coverageHit" {
            return None;
        }
        match call.arguments.as_slice() {
            [Expression::Literal(Literal { value: LiteralValue::Int(file), .. }), Expression::Literal(Literal { value: LiteralValue::Int(site), .. })] => {
                Some(BytecodeOp::CoverageHit(*file as u32, *site as u32))
            }
            _ => None,
        }
    }

    // ---- the small entry points compiler.rs calls (see `coverage_off.rs`) ----

    /// Whether the file being compiled carries probes.
    pub(super) fn cov_on(&self) -> bool {
        self.cov.file.is_some()
    }

    /// Enter the line of `loc` for the expression decisions compiled next; give the result
    /// back to [`Self::cov_line_leave`].
    pub(super) fn cov_line_enter(&mut self, loc: &SourceLocation) -> u32 {
        let saved = self.cov.line;
        if self.cov.file.is_some() && !loc.is_uncounted() {
            self.cov.line = loc.start.line;
        }
        saved
    }

    pub(super) fn cov_line_leave(&mut self, saved: u32) {
        self.cov.line = saved;
    }

    /// `for (init; ...)`: the init is part of the `for`, not a statement of its own, and its
    /// expressions are not decisions.
    pub(super) fn cov_for_init_enter(&mut self) {
        self.cov.skip_next = true;
        self.cov.expr_off += 1;
    }

    pub(super) fn cov_for_init_leave(&mut self) {
        self.cov.expr_off -= 1;
        self.cov.skip_next = false;
    }

    /// The condition and the increment of a classic `for` are not decisions either.
    pub(super) fn cov_header_enter(&mut self) {
        self.cov.expr_off += 1;
    }

    pub(super) fn cov_header_leave(&mut self) {
        self.cov.expr_off -= 1;
    }

    /// Count the statement about to be compiled (or, for a template's text, where its first
    /// visible character is).
    pub(super) fn cov_before_statement(&mut self, stmt: &Statement, instructions: &mut Vec<BytecodeOp>) {
        // `for (init; ...)`: the init is part of the `for`, not a statement of its own.
        // `do { }`: the keyword is not a statement either (its body and its `while (...)` are).
        let skip = std::mem::take(&mut self.cov.skip_next) || matches!(stmt, Statement::Do(_));
        if self.cov.file.is_some() && !skip {
            if let Some(loc) = Self::stmt_location(stmt) {
                match Self::template_text(stmt) {
                    // Markup between tags: whitespace alone is not a statement, and
                    // the rest counts where its first visible character is.
                    Some(text) => {
                        if let Some(at) = Self::visible_text_location(&loc, &text) {
                            self.cov_statement(&at, stmt as *const _ as usize, instructions);
                        }
                    }
                    None => self.cov_statement(&loc, stmt as *const _ as usize, instructions),
                }
            }
        }
    }

    /// A counted `property` runs a hit in the pseudo-constructor on every construction, so a
    /// component with one is not "declaration only" (see the constructor-prototype marker).
    pub(super) fn cov_counts_properties(&self, component: &Component) -> bool {
        self.cov.file.is_some() && component.properties.iter().any(|p| !p.location.is_uncounted())
    }

    /// The `property` declarations to emit as statements of the pseudo-constructor, in source
    /// order. Empty when coverage is off.
    pub(super) fn cov_property_queue<'a>(&self, component: &'a Component) -> CovProps<'a> {
        if self.cov.file.is_some() {
            let mut v: Vec<_> = component.properties.iter().filter(|p| !p.location.is_uncounted()).collect();
            v.sort_by_key(|p| p.location.start.offset);
            v.into()
        } else {
            Default::default()
        }
    }

    /// Emit the properties declared before `stmt` (source order among the body statements).
    pub(super) fn cov_properties_before(&mut self, props: &mut CovProps, stmt: &Statement, instructions: &mut Vec<BytecodeOp>) {
        if !props.is_empty() {
            if let Some(at) = Self::stmt_location(stmt) {
                while props.front().is_some_and(|p| p.location.start.offset <= at.start.offset) {
                    let p = props.pop_front().unwrap();
                    self.cov_property(p, instructions);
                }
            }
        }
    }

    /// Emit the properties declared after the last body statement.
    pub(super) fn cov_properties_rest(&mut self, props: CovProps, instructions: &mut Vec<BytecodeOp>) {
        for p in props {
            self.cov_property(p, instructions);
        }
    }

    /// The probes of the left and the right operand of one `&&` / `||`.
    pub(super) fn cov_and_or_probes(&mut self, kind: &'static str, binop: &BinaryOp) -> (Probes, Probes) {
        let Some(file) = self.cov.file else { return (None, None) };
        let whole = [&*binop.left, &*binop.right];
        let sites = |this: &mut Self, label_true: &'static str, label_false: &'static str, operand: &Expression| {
            let part = Self::cov_part(operand);
            this.cov_expr_decision(kind, part, part.map(|p| p.1.offset), whole, &[&*binop.left, &*binop.right]).map(|d| {
                let t = this.cov_expr_arm(&d, label_true, 0, part);
                let f = this.cov_expr_arm(&d, label_false, 1, part);
                (file, t, f)
            })
        };
        (sites(self, "left true", "left false", &binop.left), sites(self, "right true", "right false", &binop.right))
    }

    /// `(file, then site, else site)` of a `?:`.
    pub(super) fn cov_ternary_probes(&mut self, tern: &Ternary) -> Probes {
        let (then_part, else_part) = (Self::cov_part(&tern.then_expr), Self::cov_part(&tern.else_expr));
        self.cov_expr_decision("ternary", then_part, Self::cov_part(&tern.condition).map(|p| p.1.offset), [&*tern.condition, &*tern.else_expr], &[&*tern.condition, &*tern.then_expr, &*tern.else_expr]).map(|d| {
            (d.file, self.cov_expr_arm(&d, "then", 0, then_part), self.cov_expr_arm(&d, "else", 1, else_part))
        })
    }

    /// `(file, left site, right site)` of a `?:` (elvis): `left` counts a value that was
    /// there, `right` the default running (left null, or left raised).
    pub(super) fn cov_elvis_probes(&mut self, elvis: &Elvis) -> Probes {
        let (left_part, right_part) = (Self::cov_part(&elvis.left), Self::cov_part(&elvis.right));
        self.cov_expr_decision("elvis", left_part, left_part.map(|p| p.1.offset), [&*elvis.left, &*elvis.right], &[&*elvis.left, &*elvis.right]).map(|d| {
            (d.file, self.cov_expr_arm(&d, "left", 0, left_part), self.cov_expr_arm(&d, "right", 1, right_part))
        })
    }

    /// An arrow function's body expression is the function's one statement.
    pub(super) fn cov_arrow_body(&mut self, loc: &SourceLocation, instructions: &mut Vec<BytecodeOp>) -> u32 {
        self.cov_statement(loc, loc as *const _ as usize, instructions);
        self.cov_line_enter(loc)
    }
}
