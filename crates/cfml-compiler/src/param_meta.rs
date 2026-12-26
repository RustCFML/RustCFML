//! Reflection metadata derived from AST nodes. Lives in the facade because it
//! produces a `CfmlValue`, which the AST crate must not depend on.

use crate::ast::{Expression, LiteralValue, Param, UnaryOpType};
use cfml_common::dynamic::CfmlValue;

/// The value `getMetaData()` reports for this parameter's `default` key, or
/// `None` when the parameter has no default (the key is then absent, as it
/// is on Lucee).
///
/// A LITERAL default is reported as its value, preserving the declared type
/// — `someParam="test"` reports the string `test`, `anotherParam=false` the
/// boolean `false`, `b=7` the number `7`. Anything the engine must evaluate
/// at call time (`a=now()`, `b=[1,2]`, `c={x:1}`) has no value to report at
/// reflection time, and Lucee reports the fixed marker string
/// `[runtime expression]` rather than the source text. Verified against
/// Lucee 7.1.0.204 (GH #399).
pub fn param_metadata_default(param: &Param) -> Option<CfmlValue> {
    let expr = param.default.as_ref()?;
    Some(match expr {
        // `+1` / `+1.5` is the literal it always was: a unary plus is the identity.
        Expression::UnaryOp(u) if matches!(u.operator, UnaryOpType::Plus) && matches!(&*u.operand, Expression::Literal(l) if matches!(l.value, LiteralValue::Int(_) | LiteralValue::Double(_))) => {
            match &*u.operand {
                Expression::Literal(l) => match &l.value {
                    LiteralValue::Int(i) => CfmlValue::Int(*i),
                    LiteralValue::Double(d) => CfmlValue::Double(*d),
                    _ => unreachable!(),
                },
                _ => unreachable!(),
            }
        }
        Expression::Literal(lit) => match &lit.value {
            LiteralValue::Null => CfmlValue::Null,
            LiteralValue::Bool(b) => CfmlValue::Bool(*b),
            LiteralValue::Int(i) => CfmlValue::Int(*i),
            LiteralValue::Double(d) => CfmlValue::Double(*d),
            LiteralValue::String(s) => CfmlValue::string(s.clone()),
        },
        _ => CfmlValue::string("[runtime expression]".to_string()),
    })
}
