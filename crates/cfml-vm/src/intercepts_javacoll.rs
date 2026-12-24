//! The BIFs that read a `java.util` collection (`ArrayList`, `LinkedList`,
//! `HashSet`, `LinkedHashSet`, `TreeSet`) the way Lucee does.
//!
//! Lucee casts a Collection to an array wherever a BIF wants an array, so
//! `arrayLen(set)`, `arrayMerge(list, [1])`, `arrayPop(list)` and
//! `queryNew("a", "integer", [list1, list2])` all work there. The BIFs here are
//! plain functions over CFML arrays, so a call that carries a collection is
//! rewritten first: a reader gets a snapshot array, a mutator runs on a copy that
//! is written back, and the type questions (`isArray`, `len`, …) are answered
//! from the collection itself. See [`crate::java_collections`] for the rewrites.
//!
//! Every name matched in [`dispatch_javacoll`] is declared in
//! `cfml_common::builtins_meta::VM_INTERCEPTED`: this is a VM intercept like the
//! others, which keeps those calls off the compile-time-bound path. The
//! `intercept_declaration_guard` test reads the arms below, so a name added here
//! without being declared fails the build.
//!
//! It runs only for a call that carries a collection argument, and only after
//! the call is known not to be a user function: a component method named
//! `isEmpty` must receive the collection, not have it answered by the BIF.

use super::*;

impl CfmlVirtualMachine {
    /// `Some(result)` — fully handled here; `None` — carry on with `args`, which
    /// may have been rewritten.
    pub(crate) fn dispatch_javacoll(
        &mut self,
        name_lower: &str,
        args: &mut Vec<CfmlValue>,
        locals: &ValueMap,
    ) -> Option<CfmlResult> {
        match name_lower {
            "isarray" | "len" | "isvalid" | "isinstanceof" | "isobject" | "isempty"
            | "arrayisempty" => java_collections::predicate_seam(name_lower, args),
            "arrayappend" | "arrayprepend" | "arraypush" | "arrayunshift" | "arraypop"
            | "arrayshift" | "arrayinsertat" | "arraydeleteat" | "arraydelete"
            | "arraydeletenocase" | "arrayclear" | "arraysort" | "arrayset" | "arrayresize"
            | "arrayswap" | "arraysplice" => {
                java_collections::mutator_seam(self, name_lower, args, locals)
            }
            "arraylen" | "arraytolist" | "arraymap" | "arrayfilter" | "arrayeach"
            | "arrayreduce" | "arrayreduceright" | "arraysome" | "arrayevery" | "arrayfirst"
            | "arraylast" | "arraycontains" | "arraycontainsnocase" | "arrayfind"
            | "arrayfindnocase" | "arrayfindall" | "arrayfindallnocase" | "arraymin"
            | "arraymax" | "arraysum" | "arrayavg" | "arraymedian" | "arrayslice"
            | "arrayreverse" | "arrayisdefined" | "arrayindexexists" | "arraytostruct"
            | "arraymid" | "arraymerge" => {
                java_collections::reader_seam(name_lower, args);
                None
            }
            "each" | "querynew" | "queryaddrow" | "queryaddcolumn" | "queryexecute" => {
                java_collections::list_arg_seam(name_lower, args);
                None
            }
            _ => None,
        }
    }
}
