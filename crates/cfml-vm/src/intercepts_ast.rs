//! `astFromString(code [, mode])` and `astFromPath(path)`: the parsed program as
//! CFML data, after Lucee 7's functions of the same names (see
//! `cfml_compiler::ast_value` for the shape, and how it differs from Lucee's).
//!
//! * `astFromString`: `mode` is `"tag"` (the default, as in Lucee) or
//!   `"script"`; anything else is an error.
//! * `astFromPath`: reads the template the way `include` does and picks the mode
//!   as the engine does when it compiles it: tag mode for a `.cfm`, or for any file
//!   that contains CFML tags, script mode otherwise.

use super::*;

#[inline]
pub(crate) fn handles(name_lower: &str) -> bool {
    matches!(name_lower, "astfromstring" | "astfrompath")
}

impl CfmlVirtualMachine {
    pub(crate) fn dispatch_ast(&mut self, which: &str, args: &[CfmlValue]) -> CfmlResult {
        // (`which`, not `name_lower`: the declaration guard scans the quoted strings
        // after every use of that identifier for builtin names.)
        let from_string = which.ends_with("string");
        match from_string {
            true => {
                if args.is_empty() || args.len() > 2 {
                    return Err(CfmlError::runtime(format!(
                        "The function astFromString takes 1 to 2 arguments, {} passed",
                        args.len()
                    )));
                }
                let code = if matches!(args[0], CfmlValue::Null) { String::new() } else { args[0].as_string() };
                let tag = match args.get(1) {
                    None | Some(CfmlValue::Null) => true,
                    Some(m) => {
                        let mode = m.as_string().to_lowercase();
                        if mode == "script" {
                            false
                        } else if mode == "tag" {
                            true
                        } else {
                            return Err(CfmlError::runtime(format!(
                                "invalid mode [{mode}], valid values are [tag, script]"
                            )));
                        }
                    }
                };
                cfml_compiler::ast_value::ast_from_source(&code, "", tag).map_err(|m| CfmlError::new(m, cfml_common::vm::CfmlErrorType::Compile))
            }
            false => {
                if args.len() != 1 {
                    return Err(CfmlError::runtime(format!(
                        "The function astFromPath takes 1 argument, {} passed",
                        args.len()
                    )));
                }
                let given = args[0].as_string();
                let path = self.resolve_template_relative(&given, true);
                let source = self
                    .vfs
                    .read_to_string(&path)
                    .map_err(|e| CfmlError::runtime(format!("Cannot read '{given}': {e}")))?;
                let tag = path.to_lowercase().ends_with(".cfm") || cfml_compiler::tag_parser::has_cfml_tags(&source);
                cfml_compiler::ast_value::ast_from_source(&source, &path, tag).map_err(|m| CfmlError::new(m, cfml_common::vm::CfmlErrorType::Compile))
            }
        }
    }
}
