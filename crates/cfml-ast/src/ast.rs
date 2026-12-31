//! CFML Abstract Syntax Tree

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
    pub location: SourceLocation,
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
