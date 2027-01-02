//! `structSort( struct, comparator )`, which has to call a CFML closure.
//!
//! As on Lucee the comparator receives two KEYS and the result is the array of
//! keys in its order; `structSort( s, ( a, b ) => s[ a ] - s[ b ] )` sorts by
//! value. The sort-type form stays with the plain builtin.

use super::*;

/// Names this module claims; only the comparator form returns, every other
/// call falls through.
#[inline]
pub(crate) fn handles(name_lower: &str) -> bool {
    matches!(name_lower, "structsort")
}

impl CfmlVirtualMachine {
    pub(crate) fn dispatch_sort(
        &mut self,
        name_lower: &str,
        args: &[CfmlValue],
        locals: &ValueMap,
    ) -> CfmlResult {
        match (name_lower, args) {
            (
                "structsort",
                [base, callback @ (CfmlValue::Function(_) | CfmlValue::Closure(_))],
            ) => self.struct_sort_by_callback(base, callback, locals, false),
            _ => Err(intercepts_common::unhandled()),
        }
    }

    /// `member` selects the scope a member call runs the callback in.
    pub(crate) fn struct_sort_by_callback(
        &mut self,
        base: &CfmlValue,
        callback: &CfmlValue,
        locals: &ValueMap,
        member: bool,
    ) -> CfmlResult {
        // `structKeyArray` knows what the keys of a component instance are.
        let Some((_, key_array)) = self.builtin_lookup_ci("structKeyArray", "structkeyarray")
        else {
            return Err(CfmlError::expression("structKeyArray is not available".to_string()));
        };
        let mut keys = match key_array(vec![base.clone()])? {
            CfmlValue::Array(a) => a.snapshot(),
            _ => Vec::new(),
        };
        // A Java-map shim's markers are not entries.
        if matches!(base, CfmlValue::Struct(s) if s.contains_key("__java_shim")) {
            keys.retain(|k| !k.as_string().starts_with("__"));
        }
        let keys = self.sort_by_callback(keys, callback, locals, member, &|k| k.clone())?;
        Ok(CfmlValue::array(keys))
    }
}
