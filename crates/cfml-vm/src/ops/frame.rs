//! Frame-state handlers that need exactly one piece of the frame — the `locals`
//! map or the slot vector — plus, for the two path-writing ops, the frame's
//! `effective_local_mode_modern` flag. Extracting these first keeps the parameter
//! lists honest: a `FrameCtx` struct only earns its place once an op genuinely
//! touches most of the frame, which is true of the call/store ops but not these.
//!
//! Bodies moved verbatim (roadmap P3 slice 4); see `super` for the rules.

use crate::{CfmlVirtualMachine, DeclaredLocals, InheritedKeys};
use cfml_codegen::BytecodeFunction;
use cfml_common::dynamic::{CfmlValue, ValueMap};
use cfml_common::name::Name;
use std::sync::Arc;

/// `IsDefined`
#[inline]
pub(crate) fn op_is_defined(
    vm: &mut CfmlVirtualMachine,
    stack: &mut Vec<CfmlValue>,
    locals: &ValueMap,
    var_name: &Name,
) {
    let defined = vm.is_variable_defined(&var_name, &locals);
    stack.push(CfmlValue::Bool(defined));
}

/// `LoadStaticHolder`
///
/// A class that EXISTS but fails to load (a parse error, or a `static { }` block
/// that throws on this first load) raises its own error, exactly as `new` does;
/// a name that resolves to nothing at all still pushes `null`.
#[inline]
pub(crate) fn op_load_static_holder(
    vm: &mut CfmlVirtualMachine,
    stack: &mut Vec<CfmlValue>,
    locals: &ValueMap,
    name: &Name,
) -> Result<(), cfml_common::vm::CfmlError> {
    match vm.resolve_static_holder(name, &locals) {
        Some(holder) => stack.push(holder),
        None => {
            if let Some(err) = vm.last_component_compile_error.take() {
                return Err(err);
            }
            stack.push(CfmlValue::Null);
        }
    }
    Ok(())
}

/// `SetLastExceptionFromLocal`
#[inline]
pub(crate) fn op_set_last_exception_from_local(
    vm: &mut CfmlVirtualMachine,
    locals: &ValueMap,
    name: &Name,
) {
    // GH #244: re-point `last_exception` at the exception bound to
    // the enclosing catch clause's variable (the full cfcatch
    // struct) so the following Rethrow re-raises it, not an
    // already-handled inner exception left in the register by a
    // nested try/catch. A missing local (shouldn't happen for a
    // real catch var) leaves the register untouched.
    if let Some(v) = vm.lookup_name_in_scopes(name, name.lower(), &locals) {
        if !matches!(v, CfmlValue::Null) {
            vm.last_exception = Some(v);
        }
    }
}

/// `DeleteScopeKey`
#[inline]
pub(crate) fn op_delete_scope_key(
    vm: &mut CfmlVirtualMachine,
    stack: &mut Vec<CfmlValue>,
    func: &BytecodeFunction,
    locals: &mut ValueMap,
    declared_locals: &DeclaredLocals,
    inherited_or_param_keys: &mut InheritedKeys,
    effective_local_mode_modern: bool,
    scope: &Name,
) -> Result<(), cfml_common::vm::CfmlError> {
    // `StructDelete(<scope>, keyExpr)` — pop the key and delete
    // `<scope>.<key>` from the live scope container (scopes are
    // snapshotted when passed as a builtin arg, so an in-place
    // struct mutation wouldn't reach them).
    let key = stack.pop().unwrap_or(CfmlValue::Null).as_string();
    if scope.lower() == "arguments" {
        // §106: on Lucee the arguments scope IS the storage for a parameter, so
        // deleting `arguments.a` makes bare `a` fall through the resolution
        // chain (throws / `isDefined("a")` false). We bind each parameter into
        // the frame's locals under its own name as well, so the mirror has to
        // go with the key. A `var a` / `local.a` is a SEPARATE slot on both
        // engines and stays (`declared_locals`). Codegen emits the empty key
        // for `structClear(arguments)`: every parameter mirror goes.
        let args = locals
            .get(&*cfml_common::key::well_known::ARGUMENTS_SCOPE)
            .and_then(|v| v.as_cfml_struct());
        if key.is_empty() {
            if let Some(a) = &args {
                a.clear();
            }
            for p in func.params.iter() {
                if !declared_locals.contains(p.as_str()) {
                    crate::imap_remove_ci(locals, p.as_str());
                    inherited_or_param_keys.remove_ci(p.as_str());
                }
            }
            return Ok(());
        }
        if let Some(a) = &args {
            a.remove_ci(&key);
        }
        if func.params.iter().any(|p| p.eq_ignore_ascii_case(&key))
            && !declared_locals.contains(&key)
        {
            crate::imap_remove_ci(locals, &key);
            inherited_or_param_keys.remove_ci(&key);
        }
        return Ok(());
    }
    let path = format!("{}.{}", scope, key);
    vm.delete_scope_path(&path, locals, effective_local_mode_modern)?;
    Ok(())
}

/// `SetDynamicVar`
#[inline]
pub(crate) fn op_set_dynamic_var(
    vm: &mut CfmlVirtualMachine,
    stack: &mut Vec<CfmlValue>,
    locals: &mut ValueMap,
    effective_local_mode_modern: bool,
) -> Result<(), cfml_common::vm::CfmlError> {
    // Dynamic/quoted-string LHS assignment: the path string was
    // resolved at runtime (e.g. "variables.propDep" from
    // `"#scope#.#prop#" = v`). Store scope-aware into the current
    // frame so `variables.x` lands in a CFC's __variables (not the
    // page scope) — matching a normal `variables.x = v` assignment.
    let value = stack.pop().unwrap_or(CfmlValue::Null);
    let path = stack
        .pop()
        .map(|v| v.as_string())
        .unwrap_or_default();
    vm.store_runtime_path(&path, value.clone(), locals, effective_local_mode_modern)?;
    stack.push(value);
    Ok(())
}


/// Lucee's numeric cast for a bracket subscript that addresses a 1-based
/// position (an array element, a query row, a binary byte).
///
/// Lucee casts the subscript to a number and truncates toward zero, so
/// `a[1.7]` writes element 1 and `a[-1.7]` reports position `-1`; a numeric
/// STRING casts the same way, which is why `a["2.7"]` and `a["1e1"]` are real
/// writes on Lucee and were silently dropped here while the subscript was
/// decoded with `parse::<i64>().unwrap_or(0)` (GH #428). A complex value
/// raises its own cast error via `to_string_strict`, matching Lucee's
/// `Can't cast Complex Object Type [Array] to String`.
fn subscript_position(index: &CfmlValue) -> Result<i64, cfml_common::vm::CfmlError> {
    match index {
        CfmlValue::Int(i) => Ok(*i),
        CfmlValue::Double(d) | CfmlValue::TimeSpan(d) => Ok(*d as i64),
        CfmlValue::Bool(b) => Ok(*b as i64),
        other => {
            let s = other.to_string_strict()?;
            let t = s.trim();
            if t.is_empty() {
                return Err(cfml_common::vm::CfmlError::expression(
                    "can't cast empty string to a number value".to_string(),
                ));
            }
            t.parse::<f64>().map(|d| d as i64).map_err(|_| {
                cfml_common::vm::CfmlError::expression(format!(
                    "cannot cast [{}] string to a number value",
                    t
                ))
            })
        }
    }
}

/// Lucee's refusal for an array write outside `1..`. Before GH #428 this write
/// was a silent no-op — the write neither landed nor complained, so a 0-based
/// loop ported from another language reported success having stored nothing.
#[cold]
fn err_cannot_set_position(pos: i64) -> cfml_common::vm::CfmlError {
    cfml_common::vm::CfmlError::expression(format!(
        "can not set Element at position [{}]",
        pos
    ))
}

/// Lucee's refusal for a subscript write into a value that holds no members
/// (`s = 1; s[2] = 3`). Type wording follows Lucee: `Number`, `Boolean`,
/// `String`, `user defined function (name)`.
#[cold]
fn err_not_a_container(target: &CfmlValue, key: &CfmlValue) -> cfml_common::vm::CfmlError {
    let type_name = match target {
        CfmlValue::Int(_) | CfmlValue::Double(_) | CfmlValue::TimeSpan(_) => "Number".to_string(),
        CfmlValue::Bool(_) => "Boolean".to_string(),
        CfmlValue::DateTime(_) => "Datetime".to_string(),
        CfmlValue::String(_) => "String".to_string(),
        CfmlValue::Function(f) => format!("user defined function ({})", f.name),
        CfmlValue::Closure(_) => "user defined function (closure)".to_string(),
        other => other.type_name().to_string(),
    };
    cfml_common::vm::CfmlError::expression(format!(
        "Can't assign value to an Object of this type [{}] with key [{}]",
        type_name,
        key.as_string().to_uppercase()
    ))
}

/// `SetIndex`
#[inline]
pub(crate) fn op_set_index(
    stack: &mut Vec<CfmlValue>,
) -> Result<(), cfml_common::vm::CfmlError> {
    let index = stack.pop().unwrap_or(CfmlValue::Null);
    let mut collection = stack.pop().unwrap_or(CfmlValue::Null);
    let value = stack.pop().unwrap_or(CfmlValue::Null);
    // GitHub #372: `cgi["x"] = v` is the same write as `cgi.x = v` and gets the
    // same refusal — read-only is a property of the struct, not of the syntax.
    if collection.is_read_only_struct() {
        collection.check_struct_writable(&index.as_string())?;
    }
    match &mut collection {
        // `list[i] = v` on a java.util List (1-based; grows with null holes).
        coll @ CfmlValue::NativeObject(_) if crate::java_collections::is_list(coll) => {
            let one_based = subscript_position(&index)?;
            if one_based < 1 {
                return Err(err_cannot_set_position(one_based));
            }
            crate::java_collections::list_set_1based(coll, one_based, value)?;
        }
        CfmlValue::Array(arr) => {
            // 1-based position, cast the way Lucee casts it (GH #428).
            let one_based = subscript_position(&index)?;
            if one_based < 1 {
                return Err(err_cannot_set_position(one_based));
            }
            // `as usize` truncated a position past `u32::MAX` on 32-bit wasm,
            // silently writing a low element. Saturate so it meets the cap.
            let idx = usize::try_from(one_based - 1).unwrap_or(usize::MAX);
            // Interior mutability on the shared handle: the
            // assignment is visible to every alias. Auto-grow
            // past the end leaves skipped slots as null holes
            // (Lucee): `a=[]; a[3]="x"` → len 3, [1]/[2] null. A position
            // that would grow the array past `MAX_GROW_PER_CALL` throws.
            arr.set_or_grow(idx, value)?;
        }
        CfmlValue::Struct(s) => {
            // The key is only BORROWED here. `CfmlValue::String` is an
            // `Arc<String>`, so `into_string()` deep-copied the text whenever
            // the value was shared — which it always is for a bytecode literal
            // (`st["w7"] = v`) — and `Key::from_string` then copied it a second
            // time into the `Arc<str>`, only for `IndexMap::insert` to drop
            // that key again because the entry already existed. Probing with a
            // borrowed `&str` (see `IntoKey::insert_into`) makes the common
            // overwrite allocation-free and leaves the miss path at one copy.
            // A complex subscript is a cast error on Lucee
            // (`Can't cast Complex Object Type [Array] to String`), not a
            // stringified dump used as a key. The discriminant test keeps the
            // scalar-key fast path below untouched.
            if matches!(
                index,
                CfmlValue::Array(_)
                    | CfmlValue::Struct(_)
                    | CfmlValue::Query(_)
                    | CfmlValue::Component(_)
                    | CfmlValue::Closure(_)
                    | CfmlValue::Function(_)
            ) {
                index.to_string_strict()?;
            }
            let key = index.as_str_cow();
            let key = key.as_ref();
            // Propagate to __variables for declared CFC properties
            if s.contains_key(&*cfml_common::key::well_known::VARIABLES) && s.contains_key(&*cfml_common::key::well_known::PROPERTIES) {
                let key_lower = key.to_lowercase();
                let is_declared =
                    if let Some(CfmlValue::Array(props)) = s.get(&*cfml_common::key::well_known::PROPERTIES) {
                        props.iter().any(|p| {
                            if let CfmlValue::Struct(ps) = p {
                                ps.iter().any(|(k, v)| {
                                    k.to_lowercase() == "name"
                                        && v.as_string().to_lowercase() == key_lower
                                })
                            } else {
                                false
                            }
                        })
                    } else {
                        false
                    };
                if is_declared {
                    if let Some(CfmlValue::Struct(vars)) = s.get(&*cfml_common::key::well_known::VARIABLES) {
                        vars.insert(key, value.clone());
                    }
                }
            }
            s.insert(key, value);
        }
        CfmlValue::Null => {
            // Auto-vivification: subscript-assigning into a variable (or
            // member) that does not yet exist creates it, matching
            // Lucee/ACF/BoxLang — e.g. `this.mappings["/app"] = x` where
            // `this.mappings` is unset.
            //
            // It is ALWAYS a Struct, whatever the subscript's type (GH #429).
            // We used to build an Array for a numeric index >= 1, which made
            // `u[2]=1` an array of length 2 where Lucee has `{"2":1}` — a
            // difference invisible to the immediate read, and only surfacing
            // once something inspected the container (isArray/isStruct,
            // arrayLen vs structCount, serializeJSON, a later arrayAppend).
            // Lucee has no special vivified type: the result is an ordinary
            // struct, and the array BIFs accept it via the general
            // struct->array cast (see `struct_as_array` in cfml-stdlib).
            let mut s = ValueMap::default();
            s.insert(index.as_str_cow().as_ref(), value);
            collection = CfmlValue::strukt(s);
        }
        CfmlValue::QueryColumn(arc, _) => {
            // Inner step of `q[col][row] = v`: GetIndex(query, col)
            // produced this column proxy; assign the 1-based row cell.
            // The column CoW-detaches here; the outer SetIndex's
            // Query arm writes the whole modified column back.
            // A row outside `1..recordCount` is `invalid row number [n]` on
            // Lucee. Growing the column instead (the pre-GH #428 behaviour)
            // desynced it from every other column, so the query itself came
            // out corrupt — and a row `< 1` was dropped in silence.
            let one_based = subscript_position(&index)?;
            let len = arc.len();
            // Compared as i64: `one_based as usize` truncates on 32-bit wasm,
            // letting a huge row past the check.
            if one_based < 1 || one_based > len as i64 {
                return Err(cfml_common::vm::CfmlError::database(format!(
                    "invalid row number [{}]",
                    one_based
                )));
            }
            let idx = (one_based - 1) as usize; // in 0..len, checked above
            let col = Arc::make_mut(arc);
            col[idx] = value;
        }
        CfmlValue::Query(q) => {
            // Outer step of `q[col][row] = v`, or a whole-column
            // assign `q[col] = arrayOrColumn`. Replace the named
            // column in place on the shared query so every alias
            // (e.g. the cached query in request scope) observes it.
            let col_name = index.as_string();
            let new_values: Vec<CfmlValue> = match value {
                CfmlValue::QueryColumn(a, _) => a.as_ref().clone(),
                CfmlValue::Array(a) => a.snapshot(),
                other => vec![other],
            };
            q.set_column(&col_name, new_values);
        }
        // Phase C.3 — Slice 3: `instance["key"] = v` writes the public
        // DATA map in place (shared Arc → persists on the instance).
        #[cfg(feature = "component-instance")]
        CfmlValue::Instance(inst) => {
            inst.read().set_public_member(index.as_string(), value);
        }
        // A binary IS a Java `byte[]` on Lucee: an in-range 1-based write
        // stores the byte, and anything else is
        // `Invalid index [n] for Native Array, can't expand Native Arrays`
        // — Lucee will not grow a native array to fit.
        CfmlValue::Binary(bytes) => {
            // Copy-on-write: a binary shared with another variable is
            // unaffected, exactly as when `Binary` held a plain `Vec`.
            let bytes = std::sync::Arc::make_mut(bytes);
            let one_based = subscript_position(&index)?;
            if one_based < 1 || one_based > bytes.len() as i64 {
                return Err(cfml_common::vm::CfmlError::expression(format!(
                    "Invalid index [{}] for Native Array, can't expand Native Arrays",
                    one_based
                )));
            }
            // Same numeric cast as the subscript; Lucee stores the low byte.
            bytes[(one_based - 1) as usize] = subscript_position(&value)? as u8;
        }
        // A value with no members cannot take a subscript write. This used to
        // fall into a bare `_ => {}`, so `s = 1; s[2] = 3` reported success
        // having done nothing (GH #428); Lucee throws. Container-ish and
        // engine-internal receivers (Query, NativeObject, Component,
        // Instance) keep their existing handling above.
        CfmlValue::Bool(_)
        | CfmlValue::Int(_)
        | CfmlValue::Double(_)
        | CfmlValue::TimeSpan(_)
        | CfmlValue::DateTime(_)
        | CfmlValue::String(_)
        | CfmlValue::Function(_)
        | CfmlValue::Closure(_) => {
            return Err(err_not_a_container(&collection, &index));
        }
        _ => {}
    }
    stack.push(collection);
    Ok(())
}

