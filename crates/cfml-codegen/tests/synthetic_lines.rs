//! Generated code (`SourceLocation::SYNTHETIC`) has no line: no `LineInfo` is
//! emitted for it, so it never shows up as a line in a trace or a profile.

use cfml_codegen::{compiler::CfmlCompiler, BytecodeOp};
use cfml_common::position::{Position, SourceLocation};
use cfml_compiler::ast::*;

fn lit_stmt(location: SourceLocation) -> CfmlNode {
    CfmlNode::Statement(Statement::Expression(ExpressionStatement {
        expr: Expression::Literal(Literal { value: LiteralValue::Int(1), location }),
        location,
    }))
}

fn line_infos(statements: Vec<CfmlNode>) -> Vec<usize> {
    let program = CfmlCompiler::new().compile(Program { statements, location: SourceLocation::default() });
    program
        .functions
        .iter()
        .flat_map(|f| f.instructions.iter())
        .filter_map(|op| if let BytecodeOp::LineInfo(l, _) = op { Some(*l) } else { None })
        .collect()
}

#[test]
fn synthetic_location_is_recognised() {
    assert!(SourceLocation::SYNTHETIC.is_synthetic());
    assert!(!SourceLocation::default().is_synthetic());
}

#[test]
fn synthetic_statements_emit_no_line_info() {
    let real = SourceLocation::new(Position::at(7, 1, 40), Position::at(7, 5, 44));
    let lines = line_infos(vec![lit_stmt(SourceLocation::SYNTHETIC), lit_stmt(real), lit_stmt(SourceLocation::SYNTHETIC)]);
    assert_eq!(lines, vec![7]);
}
