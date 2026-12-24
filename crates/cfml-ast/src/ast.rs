//! CFML Abstract Syntax Tree
//!
//! # Source extents
//!
//! Every node's `location` is the construct's real extent: `start` is the first
//! character of its first token and `end` is just past the last character of its
//! last token (`SourceLocation` ends are exclusive). Offsets are CODE POINT
//! (Unicode scalar) indexes into the source, the unit of `mid()` / `len()`, so
//! `mid(src, start.offset + 1, end.offset - start.offset)` is the node's text.
//!
//! Conventions, pinned by `crates/cfml-compiler/tests/ast_extents.rs`:
//!
//! * Whether a statement's extent includes its trailing `;` is per kind, as in
//!   Lucee 7.1's AST (probed with `astFromString`; `Parser::statement_span` is the
//!   one place). An EXPRESSION statement (`save( a );`, `x = 1;`, `x += 2;`, `x++;`,
//!   `var x = 1;`) ends BEFORE its `;`: an `ExpressionStatement` has exactly the
//!   extent of the expression it holds. `return`, `break`, `continue`, `throw`,
//!   `include`, `import`, `rethrow`, `var x;`, `param`, `abort`, `exit`, a script-form
//!   tag (`location url="x";`), a property and `do { } while (x);` INCLUDE the `;`.
//!   A block statement (`if`, `for`, `try`, a function or component declaration…)
//!   ends at its closing `}`; a `;` after it is no part of it.
//! * `#...#` interpolation delimiters and grouping parentheses are NOT part of
//!   the inner expression's extent: `(a + b) * c` has a `+` node covering
//!   `a + b`, and the `*` node covering `(a + b) * c` because it starts at its
//!   left operand's first token, the `(`.
//! * A binary, ternary, elvis, assignment, call, member, index and postfix node
//!   starts where its leftmost operand starts and ends with its last token.
//! * A `Program` covers the whole source; a tag template node covers
//!   `<cfxxx …>` through `</cfxxx>` (or the end of the tag when it has no body).
//! * Scaffolding the tag lowering invents carries the `generated` / synthetic
//!   location and has no extent of its own.

use cfml_source::position::SourceLocation;

#[derive(Debug, Clone)]
pub enum CfmlNode {
    Statement(Statement),
    Expression(Expression),
}

#[derive(Debug, Clone)]
pub struct Program {
    pub statements: Vec<CfmlNode>,
    pub location: SourceLocation,
}

/// An attribute of a component header, a `property` or a function header, as written
/// (`accessors=true`, `hint="x"`, `singleton`): kept next to the `metadata` /
/// `attributes` string pairs, which stay what the compiler reads, so the value layer
/// (`astFromString`) can report each one with its source location. Not read by codegen.
#[derive(Debug, Clone)]
pub struct SourceAttribute {
    pub name: String,
    /// From the first character of the name through the end of the value
    /// (`accessors=true`); the name alone for a bare attribute.
    pub location: SourceLocation,
    /// The value as the literal it was written as, with its own tight extent
    /// (`true`, `"x"`, `1`; an unquoted word such as `cascade` is a string literal).
    /// `None` for a bare attribute (`singleton`, `inject`), which has no value text.
    pub value: Option<Expression>,
}

#[derive(Debug, Clone)]
pub struct Component {
    pub name: String,
    pub extends: Option<String>,
    pub implements: Vec<String>,
    pub properties: Vec<Property>,
    pub functions: Vec<Function>,
    pub body: Vec<Statement>,
    /// Statements inside a `static { ... }` initialization block. Executed once
    /// per component type (on first load), populating the shared `static` scope.
    pub static_body: Vec<Statement>,
    pub location: SourceLocation,
    pub metadata: Vec<(String, String)>,
    /// The header attributes with their locations (see [`SourceAttribute`]).
    pub source_attributes: Vec<SourceAttribute>,
    pub accessors: bool,
    /// The bare word straight after `component`/`class` when nothing else
    /// claimed it as a name (`component Dog {`). In a CFC file that word is a
    /// boolean attribute (`component singleton {`); in a template it is the
    /// class name. The parser cannot tell which until the whole file is read,
    /// so it parses it as an attribute and records it here for the post-pass
    /// (`Parser::resolve_template_classes`) to decide.
    pub leading_bare_name: Option<String>,
    /// Declared in a script or template alongside other code — a BoxLang-style
    /// template class (`class Dog { … }` / `component Dog { … }`), as opposed to
    /// the one component a CFC file defines. Template classes are hoisted:
    /// `new Dog()` works above the declaration.
    pub is_template_class: bool,
    /// Classes declared inside this one's body (BoxLang inner classes):
    /// `class Outer { class Inner { … } }`. Each compiles as a class of its own
    /// under `<outer path>$<Name>`; see `BytecodeProgram::template_classes`.
    pub inner_classes: Vec<Component>,
}

#[derive(Debug, Clone)]
pub struct Interface {
    pub name: String,
    pub extends: Vec<String>,
    pub functions: Vec<Function>,
    pub metadata: Vec<(String, String)>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct Property {
    pub name: String,
    pub prop_type: Option<String>,
    pub default: Option<Expression>,
    pub required: bool,
    pub attributes: Vec<(String, String)>,
    /// The attributes as written, with their locations (see [`SourceAttribute`]).
    pub source_attributes: Vec<SourceAttribute>,
    pub location: SourceLocation,
    /// Script form: where the first attribute / type token after `property` starts.
    /// Coverage keys the statement there, as lucee-coverage's agent reports it
    /// (`None` for `<cfproperty>`: the tag's own `<`).
    pub cov_start: Option<cfml_source::position::Position>,
}

#[derive(Debug, Clone)]
pub struct Function {
    pub name: String,
    pub params: Vec<Param>,
    pub return_type: Option<String>,
    pub access: AccessModifier,
    pub is_static: bool,
    pub is_abstract: bool,
    pub body: Vec<Statement>,
    pub location: SourceLocation,
    pub metadata: Vec<(String, String)>,
    /// The header attributes with their locations (see [`SourceAttribute`]).
    pub source_attributes: Vec<SourceAttribute>,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub param_type: Option<String>,
    pub default: Option<Expression>,
    pub required: bool,
    /// Javadoc-style `@paramname.key value` annotations attached to this
    /// parameter (e.g. WireBox `@configuredFeatures.inject coldbox:setting:features`).
    pub annotations: Vec<(String, String)>,
    /// The parameter as written: `required string name = "x"`, without the comma.
    /// `SYNTHETIC` for a parameter no source text declared.
    pub location: SourceLocation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessModifier {
    Public,
    Private,
    Package,
    Remote,
}

#[derive(Debug, Clone)]
/// Large variants are boxed: a statement list's element is the size of the
/// LARGEST variant, and `ComponentDecl` (216 B) / `FunctionDecl` / `If` made
/// every statement in every block 216 bytes. Boxed, the enum is ~96 B, which
/// cut a big component's parse allocation.
pub enum Statement {
    Expression(ExpressionStatement),
    Assignment(Box<Assignment>),
    Return(Return),
    If(Box<If>),
    Switch(Box<Switch>),
    For(Box<For>),
    ForIn(Box<ForIn>),
    While(While),
    Do(Do),
    Break(Break),
    Continue(Continue),
    Try(Try),
    Throw(Throw),
    Rethrow(SourceLocation),
    Import(Import),
    Var(Var),
    ComponentDecl(Box<ComponentDecl>),
    InterfaceDecl(Box<InterfaceDecl>),
    FunctionDecl(Box<FunctionDecl>),
    Output(Output),
    Include(Include),
}

#[derive(Debug, Clone)]
pub struct ExpressionStatement {
    pub expr: Expression,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct Assignment {
    pub target: AssignTarget,
    pub value: Expression,
    pub operator: AssignOp,
    pub location: SourceLocation,
    /// The assigned-to expression as written (`a.b[1]` in `a.b[1] += 2;`);
    /// `SYNTHETIC` for an assignment the parser lowered from something else.
    pub target_location: SourceLocation,
}

#[derive(Debug, Clone)]
pub enum AssignTarget {
    Variable(String),
    ArrayAccess(Box<Expression>, Box<Expression>),
    StructAccess(Box<Expression>, String),
}

#[derive(Debug, Clone, Copy)]
pub enum AssignOp {
    Equal,
    PlusEqual,
    MinusEqual,
    StarEqual,
    SlashEqual,
    PercentEqual,
    ConcatEqual,
}

#[derive(Debug, Clone)]
pub struct Return {
    pub value: Option<Expression>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct If {
    pub condition: Expression,
    pub then_branch: Vec<Statement>,
    pub else_if: Vec<ElseIf>,
    pub else_branch: Option<Vec<Statement>>,
    /// The `else` keyword of the terminal `else`, when there is one.
    pub else_location: Option<SourceLocation>,
    pub location: SourceLocation,
    /// Scaffolding the tag lowering made up (a `cfparam` default test, a lock's
    /// acquire test), not a decision in the user's source: it is not measured
    /// for branch coverage.
    pub generated: bool,
}

#[derive(Debug, Clone)]
pub struct ElseIf {
    pub condition: Expression,
    pub body: Vec<Statement>,
    /// From the `else if` / `elseif` keyword. Each arm of a decision has a
    /// location of its own, so a consumer can attribute execution to the arm.
    pub location: SourceLocation,
    /// The `if` of `else if` (the same as `location` for `elseif` and for a tag): the line
    /// the condition is reported at, whatever sits between it and the `else`.
    pub if_location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct Switch {
    pub expression: Expression,
    pub cases: Vec<SwitchCase>,
    pub default_case: Option<Vec<Statement>>,
    /// The `default` label, when there is one.
    pub default_location: Option<SourceLocation>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct SwitchCase {
    pub values: Vec<Expression>,
    pub body: Vec<Statement>,
    /// From the `case` keyword.
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct For {
    /// `name: for (…)`: what `break name` and `continue name` refer to.
    pub label: Option<String>,
    pub init: Option<Box<Statement>>,
    pub condition: Option<Expression>,
    pub increment: Option<Box<Expression>>,
    pub body: Vec<Statement>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct ForIn {
    /// `name: for (…)`: what `break name` and `continue name` refer to.
    pub label: Option<String>,
    pub variable: String,
    /// `for (var x in …)`: the loop variable is declared function-local.
    /// Without it the variable is an ordinary unscoped write (routed like
    /// `x = …`: `variables` in a classic method, the page scope at page level).
    pub var_declared: bool,
    pub iterable: Expression,
    pub body: Vec<Statement>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct While {
    /// `name: for (…)`: what `break name` and `continue name` refer to.
    pub label: Option<String>,
    pub condition: Expression,
    pub body: Vec<Statement>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct Do {
    /// `name: for (…)`: what `break name` and `continue name` refer to.
    pub label: Option<String>,
    pub body: Vec<Statement>,
    pub condition: Expression,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct Break {
    pub label: Option<String>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct Continue {
    pub label: Option<String>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct Try {
    pub body: Vec<Statement>,
    pub catches: Vec<Catch>,
    pub finally_body: Option<Vec<Statement>>,
    /// The `finally` keyword, when there is one.
    pub finally_location: Option<SourceLocation>,
    pub location: SourceLocation,
    /// Lowering scaffolding, as for [`If::generated`].
    pub generated: bool,
}

#[derive(Debug, Clone)]
pub struct Catch {
    pub var_type: Option<String>,
    pub var_name: String,
    pub body: Vec<Statement>,
    /// From the `catch` keyword.
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct Throw {
    pub message: Option<Expression>,
    pub type_: Option<String>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct Import {
    pub path: String,
    pub alias: Option<String>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct Var {
    pub name: String,
    pub value: Option<Expression>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct ComponentDecl {
    pub component: Component,
}

#[derive(Debug, Clone)]
pub struct InterfaceDecl {
    pub interface: Interface,
}

#[derive(Debug, Clone)]
pub struct FunctionDecl {
    pub func: Function,
}

#[derive(Debug, Clone)]
pub struct Output {
    pub body: Vec<Statement>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct Include {
    pub path: Expression,
    pub location: SourceLocation,
}

/// Calls `f` on every location of the tree below (and including) a node, so a
/// pass can rewrite them in place. Used by the parser to give the nodes a
/// statement's lowering invented the statement's extent (see `Parser::parse_statement`).
pub type LocationVisitor<'a> = &'a mut dyn FnMut(&mut SourceLocation);

fn visit_stmts(v: &mut [Statement], f: LocationVisitor) {
    for s in v {
        s.visit_locations_mut(f);
    }
}

fn visit_exprs(v: &mut [Expression], f: LocationVisitor) {
    for e in v {
        e.visit_locations_mut(f);
    }
}

fn visit_params(v: &mut [Param], f: LocationVisitor) {
    for p in v {
        f(&mut p.location);
        if let Some(d) = &mut p.default {
            d.visit_locations_mut(f);
        }
    }
}

fn visit_function(func: &mut Function, f: LocationVisitor) {
    f(&mut func.location);
    visit_params(&mut func.params, f);
    visit_stmts(&mut func.body, f);
}

fn visit_component(c: &mut Component, f: LocationVisitor) {
    f(&mut c.location);
    for p in &mut c.properties {
        f(&mut p.location);
        if let Some(d) = &mut p.default {
            d.visit_locations_mut(f);
        }
    }
    for func in &mut c.functions {
        visit_function(func, f);
    }
    visit_stmts(&mut c.body, f);
    visit_stmts(&mut c.static_body, f);
    for inner in &mut c.inner_classes {
        visit_component(inner, f);
    }
}

impl Statement {
    /// See [`LocationVisitor`].
    pub fn visit_locations_mut(&mut self, f: LocationVisitor) {
        match self {
            Statement::Expression(s) => {
                f(&mut s.location);
                s.expr.visit_locations_mut(f);
            }
            Statement::Assignment(s) => {
                f(&mut s.location);
                f(&mut s.target_location);
                match &mut s.target {
                    AssignTarget::Variable(_) => {}
                    AssignTarget::ArrayAccess(a, b) => {
                        a.visit_locations_mut(f);
                        b.visit_locations_mut(f);
                    }
                    AssignTarget::StructAccess(a, _) => a.visit_locations_mut(f),
                }
                s.value.visit_locations_mut(f);
            }
            Statement::Return(s) => {
                f(&mut s.location);
                if let Some(v) = &mut s.value {
                    v.visit_locations_mut(f);
                }
            }
            Statement::If(s) => {
                f(&mut s.location);
                if let Some(l) = &mut s.else_location {
                    f(l);
                }
                s.condition.visit_locations_mut(f);
                visit_stmts(&mut s.then_branch, f);
                for arm in &mut s.else_if {
                    f(&mut arm.location);
                    f(&mut arm.if_location);
                    arm.condition.visit_locations_mut(f);
                    visit_stmts(&mut arm.body, f);
                }
                if let Some(b) = &mut s.else_branch {
                    visit_stmts(b, f);
                }
            }
            Statement::Switch(s) => {
                f(&mut s.location);
                if let Some(l) = &mut s.default_location {
                    f(l);
                }
                s.expression.visit_locations_mut(f);
                for c in &mut s.cases {
                    f(&mut c.location);
                    visit_exprs(&mut c.values, f);
                    visit_stmts(&mut c.body, f);
                }
                if let Some(b) = &mut s.default_case {
                    visit_stmts(b, f);
                }
            }
            Statement::For(s) => {
                f(&mut s.location);
                if let Some(i) = &mut s.init {
                    i.visit_locations_mut(f);
                }
                if let Some(c) = &mut s.condition {
                    c.visit_locations_mut(f);
                }
                if let Some(i) = &mut s.increment {
                    i.visit_locations_mut(f);
                }
                visit_stmts(&mut s.body, f);
            }
            Statement::ForIn(s) => {
                f(&mut s.location);
                s.iterable.visit_locations_mut(f);
                visit_stmts(&mut s.body, f);
            }
            Statement::While(s) => {
                f(&mut s.location);
                s.condition.visit_locations_mut(f);
                visit_stmts(&mut s.body, f);
            }
            Statement::Do(s) => {
                f(&mut s.location);
                visit_stmts(&mut s.body, f);
                s.condition.visit_locations_mut(f);
            }
            Statement::Break(s) => f(&mut s.location),
            Statement::Continue(s) => f(&mut s.location),
            Statement::Try(s) => {
                f(&mut s.location);
                if let Some(l) = &mut s.finally_location {
                    f(l);
                }
                visit_stmts(&mut s.body, f);
                for c in &mut s.catches {
                    f(&mut c.location);
                    visit_stmts(&mut c.body, f);
                }
                if let Some(b) = &mut s.finally_body {
                    visit_stmts(b, f);
                }
            }
            Statement::Throw(s) => {
                f(&mut s.location);
                if let Some(m) = &mut s.message {
                    m.visit_locations_mut(f);
                }
            }
            Statement::Rethrow(l) => f(l),
            Statement::Import(s) => f(&mut s.location),
            Statement::Var(s) => {
                f(&mut s.location);
                if let Some(v) = &mut s.value {
                    v.visit_locations_mut(f);
                }
            }
            Statement::ComponentDecl(s) => visit_component(&mut s.component, f),
            Statement::InterfaceDecl(s) => {
                f(&mut s.interface.location);
                for func in &mut s.interface.functions {
                    visit_function(func, f);
                }
            }
            Statement::FunctionDecl(s) => visit_function(&mut s.func, f),
            Statement::Output(s) => {
                f(&mut s.location);
                visit_stmts(&mut s.body, f);
            }
            Statement::Include(s) => {
                f(&mut s.location);
                s.path.visit_locations_mut(f);
            }
        }
    }
}

impl Expression {
    /// See [`LocationVisitor`].
    pub fn visit_locations_mut(&mut self, f: LocationVisitor) {
        match self {
            Expression::Literal(e) => f(&mut e.location),
            Expression::Identifier(e) => f(&mut e.location),
            Expression::Array(e) => {
                f(&mut e.location);
                visit_exprs(&mut e.elements, f);
            }
            Expression::Struct(e) => {
                f(&mut e.location);
                for (k, v) in &mut e.pairs {
                    k.visit_locations_mut(f);
                    v.visit_locations_mut(f);
                }
            }
            Expression::FunctionCall(e) => {
                f(&mut e.location);
                e.name.visit_locations_mut(f);
                visit_exprs(&mut e.arguments, f);
            }
            Expression::MethodCall(e) => {
                f(&mut e.location);
                e.object.visit_locations_mut(f);
                visit_exprs(&mut e.arguments, f);
            }
            Expression::StaticCall(e) => {
                f(&mut e.location);
                e.class.visit_locations_mut(f);
                visit_exprs(&mut e.arguments, f);
            }
            Expression::StaticMember(e) => {
                f(&mut e.location);
                e.class.visit_locations_mut(f);
            }
            Expression::MemberAccess(e) => {
                f(&mut e.location);
                e.object.visit_locations_mut(f);
            }
            Expression::ArrayAccess(e) => {
                f(&mut e.location);
                e.array.visit_locations_mut(f);
                e.index.visit_locations_mut(f);
            }
            Expression::UnaryOp(e) => {
                f(&mut e.location);
                e.operand.visit_locations_mut(f);
            }
            Expression::BinaryOp(e) => {
                f(&mut e.location);
                e.left.visit_locations_mut(f);
                e.right.visit_locations_mut(f);
            }
            Expression::Ternary(e) => {
                f(&mut e.location);
                e.condition.visit_locations_mut(f);
                e.then_expr.visit_locations_mut(f);
                e.else_expr.visit_locations_mut(f);
            }
            Expression::New(e) => {
                f(&mut e.location);
                e.class.visit_locations_mut(f);
                visit_exprs(&mut e.arguments, f);
            }
            Expression::Closure(e) => {
                f(&mut e.location);
                visit_params(&mut e.params, f);
                visit_stmts(&mut e.body, f);
            }
            Expression::ArrowFunction(e) => {
                f(&mut e.location);
                f(&mut e.body_location);
                visit_params(&mut e.params, f);
                e.body.visit_locations_mut(f);
            }
            Expression::This(e) => f(&mut e.location),
            Expression::Super(e) => f(&mut e.location),
            Expression::PostfixOp(e) => {
                f(&mut e.location);
                e.operand.visit_locations_mut(f);
            }
            Expression::StringInterpolation(e) => {
                f(&mut e.location);
                visit_exprs(&mut e.parts, f);
            }
            Expression::Elvis(e) => {
                f(&mut e.location);
                e.left.visit_locations_mut(f);
                e.right.visit_locations_mut(f);
            }
            Expression::Spread(e) => e.visit_locations_mut(f),
            Expression::NamedArgument(e) => {
                f(&mut e.location);
                e.value.visit_locations_mut(f);
            }
            Expression::Empty => {}
        }
    }
}

impl Statement {
    /// The statement's extent (see the module docs).
    pub fn location(&self) -> SourceLocation {
        match self {
            Statement::Expression(s) => s.location,
            Statement::Assignment(s) => s.location,
            Statement::Return(s) => s.location,
            Statement::If(s) => s.location,
            Statement::Switch(s) => s.location,
            Statement::For(s) => s.location,
            Statement::ForIn(s) => s.location,
            Statement::While(s) => s.location,
            Statement::Do(s) => s.location,
            Statement::Break(s) => s.location,
            Statement::Continue(s) => s.location,
            Statement::Try(s) => s.location,
            Statement::Throw(s) => s.location,
            Statement::Rethrow(l) => *l,
            Statement::Import(s) => s.location,
            Statement::Var(s) => s.location,
            Statement::ComponentDecl(s) => s.component.location,
            Statement::InterfaceDecl(s) => s.interface.location,
            Statement::FunctionDecl(s) => s.func.location,
            Statement::Output(s) => s.location,
            Statement::Include(s) => s.location,
        }
    }

    /// Replace the statement's extent. Only the node's own location changes:
    /// nested nodes keep theirs.
    pub fn set_location(&mut self, loc: SourceLocation) {
        match self {
            Statement::Expression(s) => s.location = loc,
            Statement::Assignment(s) => s.location = loc,
            Statement::Return(s) => s.location = loc,
            Statement::If(s) => s.location = loc,
            Statement::Switch(s) => s.location = loc,
            Statement::For(s) => s.location = loc,
            Statement::ForIn(s) => s.location = loc,
            Statement::While(s) => s.location = loc,
            Statement::Do(s) => s.location = loc,
            Statement::Break(s) => s.location = loc,
            Statement::Continue(s) => s.location = loc,
            Statement::Try(s) => s.location = loc,
            Statement::Throw(s) => s.location = loc,
            Statement::Rethrow(l) => *l = loc,
            Statement::Import(s) => s.location = loc,
            Statement::Var(s) => s.location = loc,
            Statement::ComponentDecl(s) => s.component.location = loc,
            Statement::InterfaceDecl(s) => s.interface.location = loc,
            Statement::FunctionDecl(s) => s.func.location = loc,
            Statement::Output(s) => s.location = loc,
            Statement::Include(s) => s.location = loc,
        }
    }
}

impl Expression {
    /// The expression's extent (see the module docs). `Empty` has none.
    pub fn location(&self) -> SourceLocation {
        match self {
            Expression::Literal(e) => e.location,
            Expression::Identifier(e) => e.location,
            Expression::Array(e) => e.location,
            Expression::Struct(e) => e.location,
            Expression::FunctionCall(e) => e.location,
            Expression::MethodCall(e) => e.location,
            Expression::StaticCall(e) => e.location,
            Expression::StaticMember(e) => e.location,
            Expression::MemberAccess(e) => e.location,
            Expression::ArrayAccess(e) => e.location,
            Expression::UnaryOp(e) => e.location,
            Expression::BinaryOp(e) => e.location,
            Expression::Ternary(e) => e.location,
            Expression::New(e) => e.location,
            Expression::Closure(e) => e.location,
            Expression::ArrowFunction(e) => e.location,
            Expression::This(e) => e.location,
            Expression::Super(e) => e.location,
            Expression::PostfixOp(e) => e.location,
            Expression::StringInterpolation(e) => e.location,
            Expression::Elvis(e) => e.location,
            Expression::Spread(e) => e.location(),
            Expression::NamedArgument(e) => e.location,
            Expression::Empty => SourceLocation::SYNTHETIC,
        }
    }

    /// Replace the expression's extent. Only the node's own location changes: nested nodes keep theirs.
    /// (`Empty` has none, and `Spread` takes its operand's.)
    pub fn set_location(&mut self, loc: SourceLocation) {
        match self {
            Expression::Literal(e) => e.location = loc,
            Expression::Identifier(e) => e.location = loc,
            Expression::Array(e) => e.location = loc,
            Expression::Struct(e) => e.location = loc,
            Expression::FunctionCall(e) => e.location = loc,
            Expression::MethodCall(e) => e.location = loc,
            Expression::StaticCall(e) => e.location = loc,
            Expression::StaticMember(e) => e.location = loc,
            Expression::MemberAccess(e) => e.location = loc,
            Expression::ArrayAccess(e) => e.location = loc,
            Expression::UnaryOp(e) => e.location = loc,
            Expression::BinaryOp(e) => e.location = loc,
            Expression::Ternary(e) => e.location = loc,
            Expression::New(e) => e.location = loc,
            Expression::Closure(e) => e.location = loc,
            Expression::ArrowFunction(e) => e.location = loc,
            Expression::This(e) => e.location = loc,
            Expression::Super(e) => e.location = loc,
            Expression::PostfixOp(e) => e.location = loc,
            Expression::StringInterpolation(e) => e.location = loc,
            Expression::Elvis(e) => e.location = loc,
            Expression::Spread(e) => e.set_location(loc),
            Expression::NamedArgument(e) => e.location = loc,
            Expression::Empty => {}
        }
    }
}

#[derive(Debug, Clone)]
pub enum Expression {
    Literal(Literal),
    Identifier(Identifier),
    Array(Array),
    Struct(Struct),
    FunctionCall(Box<FunctionCall>),
    MethodCall(Box<MethodCall>),
    StaticCall(Box<StaticCall>),
    StaticMember(Box<StaticMember>),
    MemberAccess(Box<MemberAccess>),
    ArrayAccess(Box<ArrayAccess>),
    UnaryOp(Box<UnaryOp>),
    BinaryOp(Box<BinaryOp>),
    Ternary(Box<Ternary>),
    New(Box<NewExpression>),
    Closure(Box<Closure>),
    ArrowFunction(Box<ArrowFunction>),
    This(This),
    Super(Super),
    PostfixOp(Box<PostfixOp>),
    StringInterpolation(StringInterpolation),
    Elvis(Box<Elvis>),
    Spread(Box<Expression>),
    NamedArgument(Box<NamedArgument>),
    Empty,
}

#[derive(Debug, Clone)]
pub struct StringInterpolation {
    pub parts: Vec<Expression>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct NamedArgument {
    pub name: String,
    pub value: Box<Expression>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct Elvis {
    pub left: Box<Expression>,
    pub right: Box<Expression>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct Literal {
    pub value: LiteralValue,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub enum LiteralValue {
    Null,
    Bool(bool),
    Int(i64),
    Double(f64),
    String(String),
}

#[derive(Debug, Clone)]
pub struct Identifier {
    pub name: String,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct Array {
    pub elements: Vec<Expression>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct Struct {
    pub pairs: Vec<(Expression, Expression)>,
    pub ordered: bool, // true for ordered structs [:]
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct FunctionCall {
    pub name: Box<Expression>,
    pub arguments: Vec<Expression>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct MethodCall {
    pub object: Box<Expression>,
    pub method: String,
    pub arguments: Vec<Expression>,
    pub null_safe: bool,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct StaticCall {
    pub class: Box<Expression>,
    pub method: String,
    pub arguments: Vec<Expression>,
    pub location: SourceLocation,
}

/// `Component::member` — read a static member of a component type without an
/// instance (the `::` operator). The method-call form `Component::fn(...)` is
/// `StaticCall`.
#[derive(Debug, Clone)]
pub struct StaticMember {
    pub class: Box<Expression>,
    pub member: String,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct MemberAccess {
    pub object: Box<Expression>,
    pub member: String,
    pub null_safe: bool,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct ArrayAccess {
    pub array: Box<Expression>,
    pub index: Box<Expression>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct UnaryOp {
    pub operator: UnaryOpType,
    pub operand: Box<Expression>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone, Copy)]
pub enum UnaryOpType {
    /// `+x`: the numeric identity prefix. Compiles to its operand alone (no opcode), so
    /// the value is exactly what it was when the parser discarded the `+`; the node
    /// exists so the tree keeps where the `+` was (`astFromString`'s `UNARY_PLUS`).
    Plus,
    Minus,
    Not,
    PrefixIncrement,
    PrefixDecrement,
}

#[derive(Debug, Clone)]
pub struct BinaryOp {
    pub left: Box<Expression>,
    pub operator: BinaryOpType,
    pub right: Box<Expression>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BinaryOpType {
    // Arithmetic
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    IntDiv,
    // String
    Concat,
    // Comparison
    Equal,
    NotEqual,
    /// `===` / `!==` strict (same-type) equality — no cross-type coercion.
    StrictEqual,
    StrictNotEqual,
    Greater,
    GreaterEqual,
    Less,
    LessEqual,
    // Logical
    And,
    Or,
    Xor,
    // CFML-specific
    Contains,
    DoesNotContain,
    Eqv,
    Imp,
    // Assignment (used internally)
    Assign,
}

#[derive(Debug, Clone)]
pub struct Ternary {
    pub condition: Box<Expression>,
    pub then_expr: Box<Expression>,
    pub else_expr: Box<Expression>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct NewExpression {
    pub class: Box<Expression>,
    pub arguments: Vec<Expression>,
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct Closure {
    pub params: Vec<Param>,
    pub body: Vec<Statement>,
    pub location: SourceLocation,
    /// Function attributes parsed between `)` and `{` — e.g.
    /// `function (x) localMode="modern" { ... }`.
    pub metadata: Vec<(String, String)>,
    /// A block-bodied arrow function, `(x) => { ... }`. It compiles as a
    /// closure (it holds statements) but is a lambda, as the expression-bodied
    /// `(x) => expr` is: `isValid("lambda")`, `isCustomFunction(f, "lambda")`.
    pub arrow: bool,
}

#[derive(Debug, Clone)]
pub struct ArrowFunction {
    pub params: Vec<Param>,
    pub body: Box<Expression>,
    pub location: SourceLocation,
    /// Where the body expression is: it is the function's one statement (an implicit
    /// `return`), which coverage counts.
    pub body_location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct PostfixOp {
    pub operand: Box<Expression>,
    pub operator: PostfixOpType,
    pub location: SourceLocation,
}

#[derive(Debug, Clone, Copy)]
pub enum PostfixOpType {
    Increment,
    Decrement,
}

#[derive(Debug, Clone)]
pub struct This {
    pub location: SourceLocation,
}

#[derive(Debug, Clone)]
pub struct Super {
    pub location: SourceLocation,
}

impl TryFrom<CfmlNode> for Statement {
    type Error = ();

    fn try_from(node: CfmlNode) -> Result<Self, Self::Error> {
        match node {
            CfmlNode::Statement(s) => Ok(s),
            _ => Err(()),
        }
    }
}
