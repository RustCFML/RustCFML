//! `pagePoolClear()`: drop every compiled page held by the engine, so the next
//! `include`, `new` or `createObject` reads its source from disk again. Returns
//! `true`, as Lucee does.
//!
//! What a load goes through, and what is dropped here:
//!
//! * the shared bytecode cache (`ServerState::bytecode_cache`; in `--production`
//!   it is trusted without an mtime check, so nothing else would ever evict it);
//! * what was resolved from a component / custom-tag name to a file
//!   (`component_path_cache`, `custom_tag_path_cache`, and their per-request
//!   twins), so a moved or replaced file is found again;
//! * the constructor prototypes (`createObject` / `new` replay a component built earlier
//!   in the request), the class records and the per-template class lists;
//! * the "this path does not exist" answers (`--production` keeps them across
//!   requests) and the memoised realpaths, so an include or module path that
//!   was missing and has been created since is found;
//! * the per-class static scope and the cached static holder, so a new
//!   instance runs the new `static {}` block instead of seeing the old values;
//! * the cross-request class tables (`class_caches`) and this request's copies
//!   of them, the component metadata memos and the freshness memo
//!   (`request_validated_files`) that lets a request skip the mtime stat.
//!
//! Independent of this module, `coverage`'s `recompile(path)` drops ONE file's
//! entries; this is the whole-pool counterpart.

use super::*;

#[inline]
pub(crate) fn handles(name_lower: &str) -> bool {
    name_lower == "pagepoolclear"
}

impl CfmlVirtualMachine {
    /// Drop every compiled-page cache. See the module docs for the list.
    pub(crate) fn page_pool_clear(&mut self) -> CfmlValue {
        if let Some(ss) = self.server_state.as_ref() {
            ss.bytecode_cache.clear();
            ss.component_path_cache.write().clear();
            ss.custom_tag_path_cache.write().clear();
            ss.class_caches.write().clear();
            ss.app_cfc_path_cache.write().clear();
        }
        self.request_validated_files.write().clear();
        // Existence answers, absent ones included, and remembered realpaths.
        self.clear_exists_caches_wholesale();
        self.request_canon_cache.write().clear();
        if let Some(ss) = self.server_state.as_ref() {
            ss.canonicalize_cache.write().clear();
        }
        // The static scope of every class and the holders built from it.
        self.static_stores.clear();
        self.static_ctor_types.clear();
        self.static_holders.clear();
        self.request_component_cache.clear();
        self.request_custom_tag_cache.write().clear();
        self.class_meta_cache.clear();
        self.component_inherit_meta_cache.clear();
        self.component_path_meta_cache.clear();
        self.component_meta_template_cache.clear();
        #[cfg(feature = "component-instance")]
        self.component_blueprints.clear();
        self.local_class_metadata.clear();
        self.class_method_tables.clear();
        self.class_own_method_tables.clear();
        self.class_super_values.clear();
        self.class_generations.clear();
        #[cfg(feature = "component-instance")]
        self.ctor_prototypes.clear();
        self.class_records.clear();
        self.template_classes.clear();
        self.resolved_template_keys_seen.clear();
        CfmlValue::Bool(true)
    }
}
