//! Class-link rules for abstract / final functions and interface signatures.
//!
//! Lucee checks these when a component is loaded (`new`, `createObject`):
//!   * a concrete component must implement every abstract function it inherits
//!     (from an abstract ancestor or an interface);
//!   * the implementation's declaration must match the abstract one;
//!   * `abstract` functions are only allowed in an abstract component;
//!   * a `final` function cannot be overridden.
//! This module holds the pure parts: signatures, their comparison and the
//! Lucee-worded messages. The VM drives them from `merge_child_onto_resolved_parent`
//! and `validate_interface_implementation`.

use cfml_codegen::compiler::BytecodeFunction;
use cfml_common::dynamic::{CfmlAccess, CfmlFunction, CfmlValue};

/// One parameter of a declaration, reduced to what Lucee compares.
#[derive(Debug, Clone)]
pub struct SigParam {
    pub ty: String,
    pub name: String,
    pub required: bool,
}

/// A function declaration, reduced to what Lucee compares: access, return type
/// and the parameter list (type, name, required — defaults are not part of it).
#[derive(Debug, Clone)]
pub struct Sig {
    pub access: &'static str,
    pub ret: String,
    pub params: Vec<SigParam>,
}

fn access_name(a: &CfmlAccess) -> &'static str {
    match a {
        CfmlAccess::Public => "public",
        CfmlAccess::Private => "private",
        CfmlAccess::Package => "package",
        CfmlAccess::Remote => "remote",
    }
}

fn access_from_str(s: &str) -> &'static str {
    match s.to_ascii_lowercase().as_str() {
        "private" => "private",
        "package" => "package",
        "remote" => "remote",
        _ => "public",
    }
}

/// How visible an access level is; `remote` is a public function that is also
/// exposed over HTTP, so it ranks with `public`.
fn rank(a: &str) -> u8 {
    match a {
        "private" => 0,
        "package" => 1,
        _ => 2,
    }
}

fn ty(t: &Option<String>) -> String {
    match t {
        Some(t) if !t.trim().is_empty() => t.trim().to_ascii_lowercase(),
        _ => "any".to_string(),
    }
}

/// The spellings Lucee treats as one type when it compares two declarations.
/// Only these: `integer`, `varchar`, `udf` and the rest of the `<cfargument>`
/// alias list are distinct types here (probed on Lucee 7.1.2.191).
fn canonical_arg_type(t: &str) -> &str {
    match t {
        "bool" => "boolean",
        "number" => "numeric",
        "datetime" | "time" | "timestamp" => "date",
        "object" => "any",
        "variable_name" => "variablename",
        "variable_string" => "variablestring",
        other => other,
    }
}

/// Return types fold two spellings more than argument types do.
fn canonical_return_type(t: &str) -> &str {
    match t {
        "base64" => "string",
        "eurodate" => "date",
        other => canonical_arg_type(other),
    }
}

pub fn sig_from_function(f: &CfmlFunction) -> Sig {
    Sig {
        access: access_name(&f.access),
        ret: ty(&f.return_type),
        params: f
            .params
            .iter()
            .map(|p| SigParam { ty: ty(&p.param_type), name: p.name.clone(), required: p.required })
            .collect(),
    }
}

pub fn sig_from_bytecode(b: &BytecodeFunction) -> Sig {
    Sig {
        access: access_name(&b.access),
        ret: ty(&b.return_type),
        params: b
            .params
            .iter()
            .enumerate()
            .map(|(i, n)| SigParam {
                ty: ty(&b.param_types.get(i).cloned().unwrap_or(None)),
                name: n.clone(),
                required: b.required_params.get(i).copied().unwrap_or(false),
            })
            .collect(),
    }
}

/// An interface's `__methods` entry: `{ name, access, returntype, parameters:[{name,type,required}] }`.
pub fn sig_from_iface_method(m: &CfmlValue) -> Option<Sig> {
    let CfmlValue::Struct(s) = m else { return None };
    let access = s.get("access").map(|v| access_from_str(&v.as_string())).unwrap_or("public");
    let ret = ty(&s.get("returntype").map(|v| v.as_string()));
    let mut params = Vec::new();
    if let Some(CfmlValue::Array(arr)) = s.get("parameters") {
        for p in arr.iter() {
            if let CfmlValue::Struct(ps) = p {
                params.push(SigParam {
                    ty: ty(&ps.get("type").map(|v| v.as_string())),
                    name: ps.get("name").map(|v| v.as_string()).unwrap_or_default(),
                    required: ps.get("required").map(|v| v.is_true()).unwrap_or(false),
                });
            }
        }
    }
    Some(Sig { access, ret, params })
}

/// `name(type name, [type name])` the way Lucee prints a declaration: an
/// optional parameter opens a bracket, and every bracket closes at the end.
pub fn display(name: &str, sig: &Sig) -> String {
    let mut out = String::new();
    let mut open = 0;
    for (i, p) in sig.params.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        if !p.required {
            out.push('[');
            open += 1;
        }
        out.push_str(&p.ty);
        out.push(' ');
        out.push_str(&p.name);
    }
    for _ in 0..open {
        out.push(']');
    }
    format!("{}({})", name.to_ascii_lowercase(), out)
}

/// Why `child` does not match the abstract/interface declaration `parent`
/// (Lucee's wording, which becomes the exception detail), or `None` if it does.
pub fn mismatch(child: &Sig, parent: &Sig) -> Option<String> {
    if rank(child.access) < rank(parent.access) {
        return Some(format!(
            "access [{}] has to be at least [{}]",
            child.access, parent.access
        ));
    }
    if canonical_return_type(&child.ret) != canonical_return_type(&parent.ret) {
        return Some(format!(
            "return type [{}] does not match the abstract component/interface function return type [{}]",
            child.ret, parent.ret
        ));
    }
    if child.params.len() != parent.params.len() {
        return Some("not the same argument count".to_string());
    }
    for (c, p) in child.params.iter().zip(parent.params.iter()) {
        if canonical_arg_type(&c.ty) != canonical_arg_type(&p.ty) {
            return Some(format!(
                "argument type [{}] does not match the abstract component/interface function argument type [{}]",
                c.ty, p.ty
            ));
        }
        if !c.name.eq_ignore_ascii_case(&p.name) {
            return Some(format!(
                "argument name [{}] does not match the abstract component/interface function argument name [{}]",
                c.name, p.name
            ));
        }
        if c.required != p.required {
            return Some(format!(
                "argument [{}] should {}be required",
                p.name,
                if p.required { "" } else { "not " }
            ));
        }
    }
    None
}

/// A stable hash of everything [`mismatch`] reads, for the per-process
/// "this implementation was already verified against this declaration" cache.
pub fn sig_hash(sig: &Sig) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    sig.access.hash(&mut h);
    sig.ret.hash(&mut h);
    for p in &sig.params {
        p.ty.hash(&mut h);
        p.name.to_ascii_lowercase().hash(&mut h);
        p.required.hash(&mut h);
    }
    h.finish()
}

pub fn msg_not_implemented(comp: &str, fn_name: &str, decl: &Sig, decl_src: &str) -> String {
    format!(
        "component [{}] does not implement the function [{}] of the abstract component/interface [{}]",
        comp,
        display(fn_name, decl),
        decl_src
    )
}

pub fn msg_mismatch(
    child_name: &str,
    child: &Sig,
    child_src: &str,
    decl_name: &str,
    decl: &Sig,
    decl_src: &str,
) -> String {
    format!(
        "function [{}] of component [{}] does not match the function declaration [{}] of the abstract component/interface [{}]",
        display(child_name, child),
        child_src,
        display(decl_name, decl),
        decl_src
    )
}

pub fn msg_abstract_in_concrete(fn_name: &str, comp_src: &str) -> String {
    format!(
        "the abstract function [{}] is not allowed within the no abstract component [{}]",
        fn_name.to_ascii_uppercase(),
        comp_src
    )
}

pub fn msg_final_override(fn_name: &str, child_src: &str, final_src: &str) -> String {
    format!(
        "the function [{}] from component [{}] tries to override a final method with the same name from component [{}]",
        fn_name.to_ascii_uppercase(),
        child_src,
        final_src
    )
}

static VERIFIED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<(i64, u64)>>> =
    std::sync::OnceLock::new();

/// Whether the function with global id `.0` was already checked against the
/// declaration hashing to `.1`. Global ids are never reused and a changed
/// declaration changes its hash, so a hit stays correct across reloads.
pub fn verified(key: (i64, u64)) -> bool {
    VERIFIED
        .get()
        .and_then(|m| m.lock().ok())
        .is_some_and(|set| set.contains(&key))
}

pub fn remember(key: (i64, u64)) {
    if let Ok(mut set) = VERIFIED.get_or_init(Default::default).lock() {
        set.insert(key);
    }
}
