//! RustCFML WebAssembly bindings

use cfml_codegen::compiler::CfmlCompiler;
use cfml_common::VERSION;
use cfml_stdlib::builtins::{get_builtin_functions, get_builtins};
use cfml_vm::CfmlVirtualMachine;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn version() -> String {
    VERSION.to_string()
}

#[wasm_bindgen]
pub struct CfmlEngine {
    output: String,
}

#[wasm_bindgen]
impl CfmlEngine {
    #[wasm_bindgen(constructor)]
    pub fn new() -> CfmlEngine {
        CfmlEngine {
            output: String::new(),
        }
    }

    #[wasm_bindgen]
    pub fn execute(&mut self, code: &str) -> Result<String, JsValue> {
        // Parse (tag templates through the tag front-end)
        let ast = cfml_compiler::tag_ast::program_from_source(code, "snippet.cfm")
            .map_err(|e| JsValue::from_str(&format!("Parse Error {e}")))?;

        // Compile
        let compiler = CfmlCompiler::new();
        let program = compiler.compile(ast);

        // Execute
        let mut vm = CfmlVirtualMachine::new(program);

        // Register builtins: tables built once, copied into each VM.
        static BUILTIN_TABLES: std::sync::OnceLock<cfml_vm::BuiltinTables> = std::sync::OnceLock::new();
        vm.install_builtin_tables(BUILTIN_TABLES.get_or_init(|| {
            cfml_vm::BuiltinTables::new(get_builtins(), get_builtin_functions())
        }));

        match vm.execute() {
            Ok(_) => {
                self.output = vm.get_output();
                Ok(self.output.clone())
            }
            Err(e) => Err(JsValue::from_str(&format!("{}", e))),
        }
    }

    #[wasm_bindgen]
    pub fn get_output(&self) -> String {
        self.output.clone()
    }
}

#[wasm_bindgen(start)]
pub fn main() {
    // Future: add console_error_panic_hook for better wasm error messages
}
