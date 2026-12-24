//! Statement constructors for the scaffolding a construct stands for, shared by
//! the script parser (`transaction { }`) and the tag front-end (`<cftransaction>`)
//! so the block is built in one place.

use crate::ast::*;
use cfml_source::position::SourceLocation;

pub fn ident(name: &str, location: SourceLocation) -> Expression {
    Expression::Identifier(Identifier { name: name.to_string(), location })
}

pub fn string(s: &str, location: SourceLocation) -> Expression {
    Expression::Literal(Literal { value: LiteralValue::String(s.to_string()), location })
}

pub fn call(name: &str, arguments: Vec<Expression>, location: SourceLocation) -> Expression {
    Expression::FunctionCall(Box::new(FunctionCall { name: Box::new(ident(name, location)), arguments, location }))
}

pub fn call_statement(name: &str, arguments: Vec<Expression>, location: SourceLocation) -> Statement {
    Statement::Expression(ExpressionStatement { expr: call(name, arguments, location), location })
}

/// A transaction BLOCK: `__cftransaction_start("begin", isolation, datasource,
/// "block"); try { body; commit } catch (any e) { rollback; throw e } finally { end }`.
///
/// `isolation` and `datasource` sit in fixed positions with an empty string for
/// an absent attribute (omitting them shifted the arguments left, so an
/// isolation level was read as the datasource). The `finally` ends the block
/// however control leaves it; without it a `return`/`break` out of the body ran
/// neither the commit nor the rollback and the raised depth poisoned every later
/// transaction in the request (GH #308). The `try` is scaffolding, not a decision
/// of the source.
pub fn transaction_block(isolation: Expression, datasource: Expression, mut body: Vec<Statement>, loc: SourceLocation) -> Vec<Statement> {
    // The start call is the construct (one counted statement, at its position); the
    // try, the commit, the rollback and the rethrow are what it stands for.
    let g = loc.generated();
    let start = call_statement(
        "__cftransaction_start",
        vec![string("begin", loc), isolation, datasource, string("block", loc)],
        loc,
    );
    body.push(call_statement("__cftransaction_commit", vec![], g));
    let rollback = call_statement("__cftransaction_rollback", vec![], g);
    let rethrow = Statement::Throw(Throw { message: Some(ident("__txn_e", loc)), type_: None, location: g });
    let try_stmt = Statement::Try(Try {
        body,
        catches: vec![Catch {
            var_type: Some("any".to_string()),
            var_name: "__txn_e".to_string(),
            body: vec![rollback, rethrow],
            location: SourceLocation::SYNTHETIC,
        }],
        finally_body: Some(vec![call_statement("__cftransaction_end", vec![], g)]),
        finally_location: Some(SourceLocation::SYNTHETIC),
        location: g,
        generated: true,
    });
    vec![start, try_stmt]
}

// --- the iterating shells -------------------------------------------------
//
// `<cfloop>` in its forms and `<cfoutput query=...>` are not a single construct
// but a protocol written as statements: a query is walked by moving its cursor
// with the query on the VM's query scope stack (restored in a `finally`), a
// counted loop picks its direction from the sign of a step evaluated once,
// a control break collects row numbers and splits them on a group column. The
// constructors below build each of those shapes. They take the expressions the
// tag's attributes were read into and the body already built, and name their
// temporaries after the tag's source offset (`uniq`) so nested loops never share
// a counter. Every `if`/`try` here is scaffolding (`generated`): coverage
// measures the decisions of the source, not these.

pub fn int(n: i64, loc: SourceLocation) -> Expression {
    Expression::Literal(Literal { value: LiteralValue::Int(n), location: loc })
}

pub fn null(loc: SourceLocation) -> Expression {
    Expression::Literal(Literal { value: LiteralValue::Null, location: loc })
}

/// `-1`, which the parser reads as a negation of `1`.
pub fn minus_one(loc: SourceLocation) -> Expression {
    Expression::UnaryOp(Box::new(UnaryOp { operator: UnaryOpType::Minus, operand: Box::new(int(1, loc)), location: loc }))
}

pub fn bin(left: Expression, operator: BinaryOpType, right: Expression, loc: SourceLocation) -> Expression {
    Expression::BinaryOp(Box::new(BinaryOp { left: Box::new(left), operator, right: Box::new(right), location: loc }))
}

pub fn member(object: Expression, name: &str, loc: SourceLocation) -> Expression {
    Expression::MemberAccess(Box::new(MemberAccess { object: Box::new(object), member: name.to_string(), null_safe: false, location: loc }))
}

pub fn at(array: Expression, index: Expression, loc: SourceLocation) -> Expression {
    Expression::ArrayAccess(Box::new(ArrayAccess { array: Box::new(array), index: Box::new(index), location: loc }))
}

pub fn var(name: &str, value: Expression, loc: SourceLocation) -> Statement {
    Statement::Var(Var { name: name.to_string(), value: Some(value), location: loc })
}

/// `target = value` as an expression.
pub fn assign_expr(target: Expression, value: Expression, loc: SourceLocation) -> Expression {
    bin(target, BinaryOpType::Assign, value, loc)
}

/// `target = value;`
pub fn assign(target: Expression, value: Expression, loc: SourceLocation) -> Statement {
    Statement::Expression(ExpressionStatement { expr: assign_expr(target, value, loc), location: loc })
}

/// `name = name + 1` as an expression.
pub fn bump(name: &str, loc: SourceLocation) -> Expression {
    assign_expr(ident(name, loc), bin(ident(name, loc), BinaryOpType::Add, int(1, loc), loc), loc)
}

/// `if (condition) { then }`, scaffolding.
fn guard(condition: Expression, then: Vec<Statement>, loc: SourceLocation) -> Statement {
    Statement::If(Box::new(If {
        condition,
        then_branch: then,
        else_if: vec![],
        else_branch: None,
        else_location: None,
        location: loc,
        generated: true,
    }))
}

pub fn counted(init: Statement, condition: Expression, increment: Expression, body: Vec<Statement>, loc: SourceLocation) -> Statement {
    Statement::For(Box::new(For { label: None, init: Some(Box::new(init)), condition: Some(condition), increment: Some(Box::new(increment)), body, location: loc }))
}

/// `for (var variable in iterable) { body }`
pub fn for_in(variable: &str, iterable: Expression, body: Vec<Statement>, loc: SourceLocation) -> Statement {
    Statement::ForIn(Box::new(ForIn { label: None, variable: variable.to_string(), var_declared: true, iterable, body, location: loc }))
}

/// What a counted loop writes its counter to: a plain name is declared
/// function-local (`for (var i = ...)`), a scoped one (`local.i`) is only
/// assigned, as Lucee does.
pub enum Counter {
    Local(String),
    Path(Expression),
}

impl Counter {
    fn read(&self, loc: SourceLocation) -> Expression {
        match self {
            Counter::Local(name) => ident(name, loc),
            Counter::Path(path) => path.clone(),
        }
    }

    fn start(&self, from: Expression, loc: SourceLocation) -> Statement {
        match self {
            Counter::Local(name) => var(name, from, loc),
            Counter::Path(path) => assign(path.clone(), from, loc),
        }
    }
}

/// `<cfloop from= to= index= [step=]>`: the step is evaluated once and the test
/// follows its sign (`step < 0` counts down), as Lucee does.
pub fn index_loop(counter: Counter, from: Expression, to: Expression, step: Expression, uniq: usize, body: Vec<Statement>, loc: SourceLocation) -> Vec<Statement> {
    let step_var = format!("__cfloop_step_{uniq}");
    let i = counter.read(loc);
    let direction = Expression::Ternary(Box::new(Ternary {
        condition: Box::new(bin(ident(&step_var, loc), BinaryOpType::Less, int(0, loc), loc)),
        then_expr: Box::new(bin(i.clone(), BinaryOpType::GreaterEqual, to.clone(), loc)),
        else_expr: Box::new(bin(i.clone(), BinaryOpType::LessEqual, to, loc)),
        location: loc,
    }));
    let advance = assign_expr(i.clone(), bin(i, BinaryOpType::Add, ident(&step_var, loc), loc), loc);
    let g = loc.generated();
    vec![var(&step_var, step, g), counted(counter.start(from, g), direction, advance, body, loc)]
}

/// `<cfloop times=N>`: the bound is evaluated once.
pub fn times_loop(times: Expression, uniq: usize, body: Vec<Statement>, loc: SourceLocation) -> Vec<Statement> {
    let limit = format!("__cfloop_timesmax_{uniq}");
    let counter = format!("__cfloop_times_{uniq}");
    let test = bin(ident(&counter, loc), BinaryOpType::LessEqual, ident(&limit, loc), loc);
    let g = loc.generated();
    vec![var(&limit, times, g), counted(var(&counter, int(1, loc), g), test, bump(&counter, loc), body, loc)]
}

/// A positional loop over `items` (an array held in `holder`): `index = n;
/// item = holder[n];` at the top of each pass, `n` running from 1 while `bound`
/// holds. Shared by the array and list forms.
fn positional(holder: &str, n: &str, bound: Expression, index: Expression, item: Expression, mut body: Vec<Statement>, loc: SourceLocation) -> Statement {
    let g = loc.generated();
    body.insert(0, assign(item, at(ident(holder, loc), ident(n, loc), loc), g));
    body.insert(0, assign(index, ident(n, loc), g));
    counted(var(n, int(1, loc), g), bound, bump(n, loc), body, loc)
}

/// `<cfloop array= item= index=>`: element in `item`, 1-based position in `index`.
/// The bound is the smaller of the length at entry and the live length, so an
/// element deleted during the loop ends it early and one appended is not visited.
pub fn array_loop(array: Expression, item: Expression, index: Expression, uniq: usize, body: Vec<Statement>, loc: SourceLocation) -> Vec<Statement> {
    let held = format!("__cfloop_array_{uniq}");
    let cap = format!("{held}_cap");
    let n = format!("__cfloop_index_{uniq}");
    let length = |h: &str| call("arrayLen", vec![ident(h, loc)], loc);
    let bound = bin(
        bin(ident(&n, loc), BinaryOpType::LessEqual, ident(&cap, loc), loc),
        BinaryOpType::And,
        bin(ident(&n, loc), BinaryOpType::LessEqual, length(&held), loc),
        loc,
    );
    vec![
        var(&held, array, loc.generated()),
        var(&cap, length(&held), loc.generated()),
        positional(&held, &n, bound, index, item, body, loc),
    ]
}

/// `<cfloop array= item=>` over the elements, bounded as above by a marker the
/// code generator reads.
pub fn array_items(array: Expression, item: &str, body: Vec<Statement>, loc: SourceLocation) -> Statement {
    for_in(item, call("__cfloop_array_iter", vec![array], loc), body, loc)
}

/// `<cfloop list= item= index=>`: the list is split once.
pub fn list_loop(list: Expression, delimiters: Expression, item: Expression, index: Expression, uniq: usize, body: Vec<Statement>, loc: SourceLocation) -> Vec<Statement> {
    let held = format!("__cfloop_list_{uniq}");
    let n = format!("__cfloop_listidx_{uniq}");
    let bound = bin(ident(&n, loc), BinaryOpType::LessEqual, call("arrayLen", vec![ident(&held, loc)], loc), loc);
    vec![
        var(&held, call("listToArray", vec![list, delimiters], loc), loc.generated()),
        positional(&held, &n, bound, index, item, body, loc),
    ]
}

/// `<cfloop list= item=>`
pub fn list_items(list: Expression, delimiters: Expression, item: &str, body: Vec<Statement>, loc: SourceLocation) -> Statement {
    for_in(item, call("listToArray", vec![list, delimiters], loc), body, loc)
}

/// `<cfloop collection= item= key=>`: `item` is the value, `key` the key.
pub fn collection_loop(collection: Expression, item: &str, key: &str, body: Vec<Statement>, loc: SourceLocation) -> Statement {
    let mut inner = vec![var(item, at(collection.clone(), ident(key, loc), loc), loc.generated())];
    inner.extend(body);
    for_in(key, call("structKeyArray", vec![collection], loc), inner, loc)
}

/// `<cfloop file= index=>`: the lines (or character chunks) of a file. An absent
/// option is `null`, not 0: `to="0"` is a real value.
pub fn file_loop(index: &str, options: Vec<Expression>, body: Vec<Statement>, loc: SourceLocation) -> Statement {
    for_in(index, call("__cfloop_file_lines", options, loc), body, loc)
}

/// Names of the temporaries of one query walk: `{prefix}_q_{uniq}` and so on.
pub struct QueryNames {
    pub q: String,
    pub rc: String,
    pub sr: String,
    pub er: String,
    pub mr: String,
    pub i: String,
    pub depth: String,
    pub cur: String,
}

impl QueryNames {
    pub fn new(prefix: &str, uniq: usize) -> Self {
        let n = |part: &str| format!("__{prefix}_{part}_{uniq}");
        QueryNames { q: n("q"), rc: n("rc"), sr: n("sr"), er: n("er"), mr: n("mr"), i: n("i"), depth: n("d"), cur: n("cur") }
    }
}

/// The part of a query walk before the loop: the query, its row count and the
/// 1-based window `sr..er` to visit, clamped to the recordset. `endrow` is absent
/// for `<cfoutput>`, which has none.
pub fn row_window(n: &QueryNames, query: Expression, startrow: Expression, endrow: Option<Expression>, maxrows: Expression, loc: SourceLocation) -> Vec<Statement> {
    // All of it is scaffolding of the tag that walks the window (its loop is the statement).
    let (expr_loc, loc) = (loc, loc.generated());
    let id = |s: &str| ident(s, expr_loc);
    let mut out = vec![
        var(&n.q, query, loc),
        var(&n.rc, member(id(&n.q), "recordcount", loc), loc),
        var(&n.sr, startrow, loc),
        guard(bin(id(&n.sr), BinaryOpType::Less, int(1, loc), loc), vec![assign(id(&n.sr), int(1, loc), loc)], loc),
    ];
    match endrow {
        Some(endrow) => {
            out.push(var(&n.er, endrow, loc));
            let outside = bin(
                bin(id(&n.er), BinaryOpType::Less, int(0, loc), loc),
                BinaryOpType::Or,
                bin(id(&n.er), BinaryOpType::Greater, id(&n.rc), loc),
                loc,
            );
            out.push(guard(outside, vec![assign(id(&n.er), id(&n.rc), loc)], loc));
        }
        None => out.push(var(&n.er, id(&n.rc), loc)),
    }
    out.push(var(&n.mr, maxrows, loc));
    // `maxrows` caps the window: `er = sr + mr - 1` when that is smaller.
    let last = bin(bin(id(&n.sr), BinaryOpType::Add, id(&n.mr), loc), BinaryOpType::Sub, int(1, loc), loc);
    let capped = bin(
        bin(id(&n.mr), BinaryOpType::GreaterEqual, int(0, loc), loc),
        BinaryOpType::And,
        bin(last.clone(), BinaryOpType::Less, id(&n.er), loc),
        loc,
    );
    out.push(guard(capped, vec![assign(id(&n.er), last, loc)], loc));
    out
}

/// A grouped walk finishes the group its last row lands in: when `endrow` or
/// `maxrows` ends the window `sr..er` inside a run of rows with the same `column`
/// value, `er` moves to the end of that run (Lucee 7.1.2: `endrow="2"` over groups
/// at rows 1-3 and 4-6 visits rows 1-3). An empty window stays empty.
pub fn finish_group(n: &QueryNames, q: &str, column: Expression, compare: &str, loc: SourceLocation) -> Vec<Statement> {
    let g = loc.generated();
    let id = |s: &str| ident(s, loc);
    let cell = |row: Expression| call("queryGetCell", vec![id(q), column.clone(), row], loc);
    let live = bin(bin(id(&n.er), BinaryOpType::GreaterEqual, id(&n.sr), loc), BinaryOpType::And, bin(id(&n.er), BinaryOpType::Less, id(&n.rc), loc), loc);
    let same = bin(
        call(compare, vec![cell(id(&n.er)), cell(bin(id(&n.er), BinaryOpType::Add, int(1, loc), loc))], loc),
        BinaryOpType::Equal,
        int(0, loc),
        loc,
    );
    vec![Statement::While(While { label: None,
        condition: bin(live, BinaryOpType::And, same, loc),
        body: vec![Statement::Expression(ExpressionStatement { expr: bump(&n.er, loc), location: g })],
        location: g,
    })]
}

/// Walk `inner` with the query on the VM's query scope stack, so a bare column,
/// `currentRow`, `recordCount` or `columnList` reads the current row (GH #544),
/// then put the stack and the query's own cursor back, however control leaves
/// (`return`, `break`, an error).
pub fn query_scope(q: &str, cur: &str, depth: &str, inner: Vec<Statement>, loc: SourceLocation) -> Vec<Statement> {
    // Scaffolding throughout: the statements inside `inner` are the tag's own.
    let loc = loc.generated();
    let set_row = |row: Expression| call_statement("__querySetRow", vec![ident(q, loc), row], loc);
    vec![
        var(cur, member(ident(q, loc), "currentrow", loc), loc),
        var(depth, call("__queryScopePush", vec![ident(q, loc)], loc), loc),
        Statement::Try(Try {
            body: inner,
            catches: vec![],
            finally_body: Some(vec![
                call_statement("__queryScopePop", vec![ident(depth, loc)], loc),
                set_row(ident(cur, loc)),
            ]),
            finally_location: Some(SourceLocation::SYNTHETIC),
            location: loc,
            generated: true,
        }),
    ]
}

/// `for (var i = sr; i <= er; i = i + 1) { __querySetRow(q, i); body }`
fn cursor_loop(n: &QueryNames, body: Vec<Statement>, loc: SourceLocation) -> Statement {
    let mut inner = vec![call_statement("__querySetRow", vec![ident(&n.q, loc), ident(&n.i, loc)], loc.generated())];
    inner.extend(body);
    counted(
        var(&n.i, ident(&n.sr, loc), loc.generated()),
        bin(ident(&n.i, loc), BinaryOpType::LessEqual, ident(&n.er, loc), loc),
        bump(&n.i, loc),
        inner,
        loc,
    )
}

/// `<cfloop query=>` / `<cfoutput query=>`: the window, then every row of it with
/// the cursor on that row.
pub fn query_loop(n: &QueryNames, window: Vec<Statement>, body: Vec<Statement>, loc: SourceLocation) -> Vec<Statement> {
    let mut out = window;
    out.extend(query_scope(&n.q, &n.cur, &n.depth, vec![cursor_loop(n, body, loc)], loc));
    out
}

/// `var rows = []; <between> for (var i = from; i <= to; i = i + 1) { arrayAppend(rows, i); }`
/// collects the row numbers a control break runs over. `between` holds what the
/// bound `to` needs declared first.
pub fn collect_rows(rows: &str, i: &str, from: Expression, to: Expression, between: Vec<Statement>, loc: SourceLocation) -> Vec<Statement> {
    // Collecting the rows is the tag's scaffolding: its loop is not the tag's loop.
    let g = loc.generated();
    let mut out = vec![var(rows, Expression::Array(Array { elements: vec![], location: loc }), g)];
    out.extend(between);
    out.push(counted(
        var(i, from, g),
        bin(ident(i, loc), BinaryOpType::LessEqual, to, loc),
        bump(i, loc),
        vec![call_statement("arrayAppend", vec![ident(rows, loc), ident(i, loc)], g)],
        g,
    ));
    out
}

/// The grouped walk of a query: `rows` are collected, then the control break
/// runs with the query on the scope stack.
pub fn grouped_query(prelude: Vec<Statement>, cur: &str, q: &str, depth: &str, break_loop: Vec<Statement>, loc: SourceLocation) -> Vec<Statement> {
    let mut out = prelude;
    out.extend(query_scope(q, cur, depth, break_loop, loc));
    out
}

/// One level of a control break over `rows`, a CFML array of 1-based row numbers
/// of the query in `q`: each run of consecutive rows with the same `column` value
/// is a group. `sub` holds the group's rows, the cursor is put on its first row,
/// then `pre` runs once, `detail` (the nested block over the group's rows, or a
/// further break) and `post` once. `sfx` keeps the temporaries unique per level.
pub struct ControlBreak<'a> {
    pub rows: &'a str,
    pub q: &'a str,
    pub column: Expression,
    pub compare: &'a str,
    pub sfx: &'a str,
}

impl ControlBreak<'_> {
    pub fn sub(&self) -> String {
        format!("__cfg_sub_{}", self.sfx)
    }

    pub fn build(&self, pre: Vec<Statement>, detail: Vec<Statement>, post: Vec<Statement>, loc: SourceLocation) -> Vec<Statement> {
        let g = loc.generated();
        let id = |s: &str| ident(s, loc);
        let (i, gval, gstart, sub) = (
            format!("__cfg_i_{}", self.sfx),
            format!("__cfg_gval_{}", self.sfx),
            format!("__cfg_gstart_{}", self.sfx),
            self.sub(),
        );
        let rows_len = || call("arrayLen", vec![id(self.rows)], loc);
        let value_at = |row: Expression| call("queryGetCell", vec![id(self.q), self.column.clone(), at(id(self.rows), row, loc)], loc);
        let within = bin(id(&i), BinaryOpType::LessEqual, rows_len(), loc);
        let same = bin(
            call(self.compare, vec![value_at(id(&i)), id(&gval)], loc),
            BinaryOpType::Equal,
            int(0, loc),
            loc,
        );
        let skip = Statement::While(While { label: None,
            condition: bin(within.clone(), BinaryOpType::And, same, loc),
            body: vec![assign(id(&i), bin(id(&i), BinaryOpType::Add, int(1, loc), loc), g)],
            location: g,
        });
        let mut body = vec![
            var(&gval, value_at(id(&i)), g),
            var(&gstart, id(&i), g),
            skip,
            var(&sub, call("arraySlice", vec![id(self.rows), id(&gstart), bin(id(&i), BinaryOpType::Sub, id(&gstart), loc)], loc), g),
            call_statement("__querySetRow", vec![id(self.q), at(id(&sub), int(1, loc), loc)], g),
        ];
        body.extend(pre);
        body.extend(detail);
        body.extend(post);
        vec![var(&i, int(1, loc), g), Statement::While(While { label: None, condition: within, body, location: loc })]
    }

    /// The innermost detail block: every row of the current group, the cursor on each.
    pub fn rows_of_group(&self, body: Vec<Statement>, loc: SourceLocation) -> Vec<Statement> {
        rows_of_group(self.q, self.sfx, body, loc)
    }
}

/// The detail block of the control break level `sfx` over the query in `q`: every
/// row of the group it is in, the cursor on each. A counted `for`, so a `continue`
/// in the body still moves on to the next row.
pub fn rows_of_group(q: &str, sfx: &str, body: Vec<Statement>, loc: SourceLocation) -> Vec<Statement> {
    let ri = format!("__cfg_ri_{sfx}");
    let sub = format!("__cfg_sub_{sfx}");
    let g = loc.generated();
    let mut inner = vec![call_statement("__querySetRow", vec![ident(q, loc), at(ident(&sub, loc), ident(&ri, loc), loc)], g)];
    inner.extend(body);
    vec![counted(
        var(&ri, int(1, loc), g),
        bin(ident(&ri, loc), BinaryOpType::LessEqual, call("arrayLen", vec![ident(&sub, loc)], loc), loc),
        bump(&ri, loc),
        inner,
        loc,
    )]
}
