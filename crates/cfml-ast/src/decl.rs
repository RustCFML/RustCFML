//! Declaration builders shared by the script parser and the tag front-end.
//!
//! A function, component, interface or property is written two ways: in
//! CFScript (`public string function f(x) hint="…" {}`, `component extends="B" {}`)
//! and as tags (`<cffunction>` + `<cfargument>`, `<cfcomponent>`, `<cfinterface>`,
//! `<cfproperty>`). Reading the two *grammars* is the business of their own
//! front-ends; what a declaration MEANS is not. These plain-data specs are the
//! meeting point: each front-end gathers one from its source and calls
//! `build()`, and every rule that is about the declaration rather than the
//! syntax lives here, once:
//!
//! * a function's own return type wins over a leading one (`access type
//!   function`), and `access`/`static` are applied to the declared function;
//! * `extends` is taken once (the first wins), `implements`/interface `extends`
//!   are comma lists, and a component's `name` attribute names an anonymous one;
//! * a property's `name`/`type`/`required` attributes have fields of their own,
//!   everything else (and `required="false"`, kept verbatim) is an ordered
//!   attribute;
//! * `accessors` is read off the component metadata;
//! * a javadoc comment only adds what the declaration does not state itself.
//!
//! What stays with the producers is what only exists in one syntax: the tag
//! front-end ignores a `<cfcomponent name>` (the name comes from the file),
//! reads `<cfargument default>` as a body statement, and so on.

use crate::ast::*;
use cfml_source::position::SourceLocation;
use std::collections::HashMap;

/// A comma list (`implements="A, B"`), trimmed, without the empty items.
pub fn split_list(val: &str) -> Vec<String> {
    val.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// `a:b` (a namespaced component/interface attribute) is the metadata key `a_b`.
pub fn namespaced_key(prefix: &str, suffix: &str) -> String {
    format!("{prefix}_{suffix}")
}

/// A parameter of a function or closure.
#[derive(Debug, Clone)]
pub struct ParamSpec {
    pub name: String,
    pub param_type: Option<String>,
    pub required: bool,
    pub default: Option<Expression>,
    pub annotations: Vec<(String, String)>,
    pub location: SourceLocation,
}

impl ParamSpec {
    pub fn new(name: impl Into<String>) -> Self {
        ParamSpec {
            name: name.into(),
            param_type: None,
            required: false,
            default: None,
            annotations: Vec::new(),
            location: SourceLocation::SYNTHETIC,
        }
    }

    pub fn build(self) -> Param {
        Param {
            name: self.name,
            param_type: self.param_type,
            default: self.default,
            required: self.required,
            annotations: self.annotations,
            location: self.location,
        }
    }
}

/// A function declaration.
#[derive(Debug, Clone)]
pub struct FunctionSpec {
    pub name: String,
    pub return_type: Option<String>,
    pub access: AccessModifier,
    pub is_static: bool,
    pub params: Vec<ParamSpec>,
    pub metadata: Vec<(String, String)>,
    pub source_attributes: Vec<SourceAttribute>,
    pub body: Vec<Statement>,
    pub location: SourceLocation,
}

impl FunctionSpec {
    pub fn new(name: impl Into<String>, location: SourceLocation) -> Self {
        FunctionSpec {
            name: name.into(),
            return_type: None,
            access: AccessModifier::Public,
            is_static: false,
            params: Vec::new(),
            metadata: Vec::new(),
            source_attributes: Vec::new(),
            body: Vec::new(),
            location,
        }
    }

    /// What precedes `function` in the declaration: its access, whether it is
    /// static, and a return type written before the keyword. A return type the
    /// declaration states itself wins over the leading one.
    pub fn declared(&mut self, access: AccessModifier, is_static: bool, leading_return_type: Option<String>) {
        self.access = access;
        self.is_static = is_static;
        if self.return_type.is_none() {
            self.return_type = leading_return_type;
        }
    }

    pub fn build(self) -> Function {
        // `modifier="abstract"` (the attribute form, script or tag) makes the function abstract.
        let is_abstract = self
            .metadata
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("modifier") && v.trim().eq_ignore_ascii_case("abstract"));
        Function {
            name: self.name,
            params: self.params.into_iter().map(ParamSpec::build).collect(),
            return_type: self.return_type,
            access: self.access,
            is_static: self.is_static,
            is_abstract,
            body: self.body,
            location: self.location,
            metadata: self.metadata,
            source_attributes: self.source_attributes,
        }
    }
}

/// Fold a javadoc comment into a function: its declaration-level annotations
/// into the metadata and `@param.key` ones into that parameter's annotations.
/// What the declaration already says explicitly wins.
pub fn merge_doc(func: &mut Function, decl: Vec<(String, String)>, params: HashMap<String, Vec<(String, String)>>) {
    merge_doc_metadata(&mut func.metadata, decl);
    for p in func.params.iter_mut() {
        if let Some(annos) = params.get(&p.name.to_lowercase()) {
            for (k, v) in annos {
                if !p.annotations.iter().any(|(ek, _)| ek.eq_ignore_ascii_case(k)) {
                    p.annotations.push((k.clone(), v.clone()));
                }
            }
        }
    }
}

/// Fold javadoc declaration annotations into a metadata list (first wins).
pub fn merge_doc_metadata(metadata: &mut Vec<(String, String)>, decl: Vec<(String, String)>) {
    for (k, v) in decl {
        if !metadata.iter().any(|(ek, _)| ek.eq_ignore_ascii_case(&k)) {
            metadata.push((k, v));
        }
    }
}

/// A `property`.
#[derive(Debug, Clone)]
pub struct PropertySpec {
    pub name: String,
    pub prop_type: Option<String>,
    pub default: Option<Expression>,
    pub required: bool,
    pub attributes: Vec<(String, String)>,
    pub source_attributes: Vec<SourceAttribute>,
    pub location: SourceLocation,
}

impl PropertySpec {
    pub fn new(location: SourceLocation) -> Self {
        PropertySpec { name: String::new(), prop_type: None, default: None, required: false, attributes: Vec::new(), source_attributes: Vec::new(), location }
    }

    /// `key=value`. `name` and `type` have fields; `required="false"` is KEPT as
    /// an attribute (Lucee reports it verbatim, and the flag only says `true`);
    /// every other key is lowercased into the ordered attributes.
    pub fn attribute(&mut self, key: &str, val: String) {
        match key.to_lowercase().as_str() {
            "name" => self.name = val,
            "type" => self.prop_type = Some(val),
            "required" => self.attributes.push(("required".to_string(), val)),
            other => self.attributes.push((other.to_string(), val)),
        }
    }

    /// A bare annotation (`inject`): `required` is the flag, any other is
    /// recorded with an empty value.
    pub fn flag(&mut self, key: &str) {
        match key.to_lowercase().as_str() {
            "required" => self.required = true,
            other => self.attributes.push((other.to_string(), String::new())),
        }
    }

    pub fn build(self) -> Property {
        Property {
            name: self.name,
            prop_type: self.prop_type,
            default: self.default,
            required: self.required,
            attributes: self.attributes,
            source_attributes: self.source_attributes,
            location: self.location,
            cov_start: None,
        }
    }
}

/// A component.
#[derive(Debug, Clone)]
pub struct ComponentSpec {
    pub name: String,
    pub extends: Option<String>,
    pub implements: Vec<String>,
    pub metadata: Vec<(String, String)>,
    pub source_attributes: Vec<SourceAttribute>,
    pub properties: Vec<Property>,
    pub functions: Vec<Function>,
    pub body: Vec<Statement>,
    pub static_body: Vec<Statement>,
    pub location: SourceLocation,
    /// The bare word straight after `component`/`class` (see `Component::leading_bare_name`).
    pub leading_bare_name: Option<String>,
    /// Classes declared inside the body (BoxLang inner classes).
    pub inner_classes: Vec<Component>,
}

impl ComponentSpec {
    pub fn new(location: SourceLocation) -> Self {
        ComponentSpec {
            name: "Anonymous".to_string(),
            extends: None,
            implements: Vec::new(),
            metadata: Vec::new(),
            source_attributes: Vec::new(),
            properties: Vec::new(),
            functions: Vec::new(),
            body: Vec::new(),
            static_body: Vec::new(),
            location,
            leading_bare_name: None,
            inner_classes: Vec::new(),
        }
    }

    /// `extends=…`: taken once, the first wins.
    pub fn set_extends(&mut self, val: String) {
        if self.extends.is_none() {
            self.extends = Some(val);
        }
    }

    /// A header attribute: `extends` and `implements` have fields (the latter a
    /// comma list), `name` names a component that has none yet (and stays in the
    /// metadata), everything else is metadata in source order.
    pub fn attribute(&mut self, key: String, val: String) {
        if key.eq_ignore_ascii_case("extends") {
            self.set_extends(val);
        } else if key.eq_ignore_ascii_case("implements") {
            self.implements.extend(split_list(&val));
        } else {
            if key.eq_ignore_ascii_case("name") && self.name == "Anonymous" {
                self.name = val.clone();
            }
            self.metadata.push((key, val));
        }
    }

    pub fn build(self) -> Component {
        let accessors = self
            .metadata
            .iter()
            .any(|(key, value)| key.eq_ignore_ascii_case("accessors") && value.eq_ignore_ascii_case("true"));
        Component {
            name: self.name,
            extends: self.extends,
            implements: self.implements,
            properties: self.properties,
            functions: self.functions,
            body: self.body,
            static_body: self.static_body,
            location: self.location,
            metadata: self.metadata,
            source_attributes: self.source_attributes,
            accessors,
            leading_bare_name: self.leading_bare_name,
            is_template_class: false,
            inner_classes: self.inner_classes,
        }
    }
}

/// An interface.
#[derive(Debug, Clone)]
pub struct InterfaceSpec {
    pub name: String,
    pub extends: Vec<String>,
    pub metadata: Vec<(String, String)>,
    pub functions: Vec<Function>,
    pub location: SourceLocation,
}

impl InterfaceSpec {
    pub fn new(location: SourceLocation) -> Self {
        InterfaceSpec { name: "Anonymous".to_string(), extends: Vec::new(), metadata: Vec::new(), functions: Vec::new(), location }
    }

    /// A header attribute: `extends` is a comma list of parents, the rest is metadata.
    pub fn attribute(&mut self, key: String, val: String) {
        if key.eq_ignore_ascii_case("extends") {
            self.extends.extend(split_list(&val));
        } else {
            self.metadata.push((key, val));
        }
    }

    pub fn build(self) -> Interface {
        Interface { name: self.name, extends: self.extends, functions: self.functions, metadata: self.metadata, location: self.location }
    }
}
