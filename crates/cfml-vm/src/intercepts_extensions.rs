//! Introspection that has to see loaded extensions.
//!
//! `getFunctionList()` is an ordinary stdlib function that walks the compiled-in
//! registration table — which knows nothing about a `.rcx`. Left alone, an
//! extension's BIFs are callable but invisible: they never appear in
//! `getFunctionList()`, and anything that enumerates the engine's functions (an
//! IDE completion feed, a docs generator, `<cfdump>` of the function list)
//! reports them as absent. That is worse than a missing feature, because the
//! answer looks authoritative.

use super::*;

/// Names this module handles. Every one returns — there is no fall-through.
/// `extensionList()` is here for the same reason: only the engine knows which
/// extensions are loaded.
#[inline]
pub(crate) fn handles(name_lower: &str) -> bool {
    matches!(name_lower, "getfunctionlist" | "extensionlist")
}

impl CfmlVirtualMachine {
    pub(crate) fn dispatch_extension_introspection(
        &mut self,
        name_lower: &str,
        _args: Vec<CfmlValue>,
    ) -> CfmlResult {
        match name_lower {
            // Every callable builtin name, compiled-in AND extension-provided.
            // The value is the providing extension's name for a foreign
            // function and an empty string otherwise, which keeps the CFML
            // contract (a struct keyed by name) while making provenance
            // available to anything that wants it.
            "getfunctionlist" => {
                let mut out = ValueMap::default();
                for name in self.builtins.keys() {
                    out.insert(name.clone(), CfmlValue::string(String::new()));
                }
                for fb in self.foreign_builtins.values() {
                    out.insert(fb.name.to_string(), CfmlValue::string(fb.module.to_string()));
                }
                Ok(CfmlValue::strukt(out))
            }
            "extensionlist" => Ok(extension_list_query()),
            // Not ours: the caller turns this back into fall-through.
            _ => Err(intercepts_common::unhandled()),
        }
    }
}

/// `extensionList()`: Lucee's query of installed extensions, one row per loaded
/// `.rcx`. The columns are Lucee's that mean something here; an extension has
/// no GUID, so its name is its `id`. Outside the dispatch `match`, whose string
/// literals the intercept-declaration guard reads as builtin names.
fn extension_list_query() -> CfmlValue {
    const COLUMNS: [&str; 10] = [
        "id", "version", "name", "symbolicName", "type", "description", "releaseType", "trial",
        "tags", "functions",
    ];
    let query = cfml_common::dynamic::CfmlQuery::new(COLUMNS.iter().map(|c| c.to_string()).collect());
    let strings =
        |v: &[String]| CfmlValue::array(v.iter().map(|s| CfmlValue::string(s.clone())).collect());
    for ext in foreign::extension_summaries() {
        query.add_row_positional(vec![
            CfmlValue::string(ext.name.clone()),
            CfmlValue::string(ext.version.clone()),
            CfmlValue::string(ext.name.clone()),
            CfmlValue::string(ext.name.clone()),
            CfmlValue::string("server".to_string()),
            CfmlValue::string(ext.description.clone()),
            CfmlValue::string("all".to_string()),
            CfmlValue::Bool(false),
            strings(&ext.tags),
            strings(&ext.functions),
        ]);
    }
    CfmlValue::Query(query)
}
