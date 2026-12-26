//! A declaration written as script and the same declaration written as tags
//! come out of the shared builders (`decl.rs`) as the same tree: the same
//! functions (access, return type, metadata and its order, parameters and their
//! annotations), properties, extends/implements and component/interface metadata.

use cfml_compiler::ast::*;
use cfml_compiler::parser::Parser;
use cfml_compiler::tag_ast::parse_template;

fn script_stmts(src: &str) -> Vec<Statement> {
    let program = Parser::new(src.to_string()).parse().expect("script parses");
    program.statements.into_iter().filter_map(|n| if let CfmlNode::Statement(s) = n { Some(s) } else { None }).collect()
}

fn tag_stmts(src: &str) -> Vec<Statement> {
    let program = parse_template(src, "t.cfc").unwrap_or_else(|e| panic!("tag template parses: {e:?}"));
    program.statements.into_iter().filter_map(|n| if let CfmlNode::Statement(s) = n { Some(s) } else { None }).collect()
}

fn func_line(f: &Function) -> String {
    let params: Vec<String> = f
        .params
        .iter()
        .map(|p| format!("{}|{:?}|{}|{:?}", p.name, p.param_type, p.required, p.annotations))
        .collect();
    format!(
        "{} {:?} rt={:?} static={} abstract={} meta={:?} params=[{}]",
        f.name,
        f.access,
        f.return_type,
        f.is_static,
        f.is_abstract,
        f.metadata,
        params.join("; ")
    )
}

fn prop_line(p: &Property) -> String {
    format!("{} type={:?} required={} attrs={:?} default={}", p.name, p.prop_type, p.required, p.attributes, p.default.is_some())
}

fn component_lines(stmts: &[Statement]) -> Vec<String> {
    let Some(Statement::ComponentDecl(c)) = stmts.first() else { panic!("no component in {stmts:?}") };
    let c = &c.component;
    let mut out = vec![format!(
        "component name={} extends={:?} implements={:?} accessors={} meta={:?}",
        c.name, c.extends, c.implements, c.accessors, c.metadata
    )];
    out.extend(c.properties.iter().map(|p| format!("prop {}", prop_line(p))));
    out.extend(c.functions.iter().map(|f| format!("fn {}", func_line(f))));
    out
}

fn interface_lines(stmts: &[Statement]) -> Vec<String> {
    let Some(Statement::InterfaceDecl(i)) = stmts.first() else { panic!("no interface") };
    let i = &i.interface;
    let mut out = vec![format!("interface name={} extends={:?} meta={:?}", i.name, i.extends, i.metadata)];
    out.extend(i.functions.iter().map(|f| format!("fn {}", func_line(f))));
    out
}

#[test]
fn function_headers_match() {
    let tag = tag_stmts(
        r#"<cfcomponent><cffunction name="f" access="private" returntype="array" output="false" hint="Does it" roles="admin,user" custom="x">
            <cfargument name="a" type="string" required="true" hint="the a" inject="svc">
            <cfargument name="b">
            <cfreturn []>
        </cffunction></cfcomponent>"#,
    );
    let script = script_stmts(
        r#"component {
            private array function f(required string a hint="the a" inject="svc", any b) output="false" hint="Does it" roles="admin,user" custom="x" { return []; }
        }"#,
    );
    assert_eq!(component_lines(&tag), component_lines(&script));
}

#[test]
fn dotted_return_type_remote_and_package_access() {
    let tag = tag_stmts(
        r#"<cfcomponent><cffunction name="g" access="remote" returntype="testbox.system.MockGenerator"></cffunction><cffunction name="h" access="package"></cffunction></cfcomponent>"#,
    );
    let script = script_stmts(
        "component { remote testbox.system.MockGenerator function g() {} package function h() {} }",
    );
    assert_eq!(component_lines(&tag), component_lines(&script));
}

#[test]
fn output_value_and_attribute_values_are_literal() {
    // `output` comes first, then the others in source order; a `#` stays a `#`.
    let tag = tag_stmts(r##"<cfcomponent><cffunction name="f" hint="a ## b" output="true" zed="1" alpha="2"></cffunction></cfcomponent>"##);
    let Some(Statement::ComponentDecl(c)) = tag.first() else { panic!() };
    let meta = &c.component.functions[0].metadata;
    assert_eq!(
        meta.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>(),
        vec!["output=true", "hint=a ## b", "zed=1", "alpha=2"]
    );
    // The script form of the same value says it with `##`.
    let script = script_stmts(r#"component { function f() output="true" hint="a #### b" zed="1" alpha="2" {} }"#);
    assert_eq!(component_lines(&tag), component_lines(&script));
}

#[test]
fn argument_defaults_are_body_tests_not_parameter_defaults() {
    let tag = tag_stmts(r#"<cfcomponent><cffunction name="f"><cfargument name="x" required="true" default="5"><cfreturn x></cffunction></cfcomponent>"#);
    let Some(Statement::ComponentDecl(c)) = tag.first() else { panic!() };
    let f = &c.component.functions[0];
    assert_eq!(f.params.len(), 1);
    assert!(!f.params[0].required, "a defaulted argument is optional");
    assert!(f.params[0].default.is_none());
    // The test of the default is scaffolding, not a decision of the source.
    let Statement::If(i) = &f.body[0] else { panic!("{:?}", f.body[0]) };
    assert!(i.generated);
}

#[test]
fn component_headers_match() {
    let tag = tag_stmts(
        r#"<cfcomponent name="Ignored" extends="base.Parent" implements="I1, I2" output="false" accessors="true" hint="a component" taffy:uri="/x" singleton>
            <cfproperty name="id" type="numeric" required="true" default="0">
            <cfproperty name="label" type="string" inject="svc" required="false">
        </cfcomponent>"#,
    );
    let script = script_stmts(
        r#"component extends="base.Parent" implements="I1, I2" output="false" accessors="true" hint="a component" taffy_uri="/x" singleton="" {
            property name="id" type="numeric" required="true" default="0";
            property name="label" type="string" inject="svc" required="false";
        }"#,
    );
    // The tag component ignores `name`; the script one has none either.
    let (t, s) = (component_lines(&tag), component_lines(&script));
    assert_eq!(t[0], s[0]);
    assert_eq!(t[1..], s[1..]);
}

#[test]
fn property_attribute_rules() {
    let tag = tag_stmts(r#"<cfcomponent><cfproperty name="n" type="string" required="false" ormtype="x" Inject="y"></cfcomponent>"#);
    let Some(Statement::ComponentDecl(c)) = tag.first() else { panic!() };
    let p = &c.component.properties[0];
    assert_eq!(p.name, "n");
    assert_eq!(p.prop_type.as_deref(), Some("string"));
    // `required="false"` is kept verbatim as an attribute, the flag stays false.
    assert!(!p.required);
    assert_eq!(
        p.attributes,
        vec![
            ("required".to_string(), "false".to_string()),
            ("ormtype".to_string(), "x".to_string()),
            ("inject".to_string(), "y".to_string())
        ]
    );
}

#[test]
fn interfaces_match() {
    let tag = tag_stmts(
        r#"<cfinterface extends="A,B" hint="an interface"><cffunction name="m" access="public" returntype="string" hint="m"><cfargument name="x" type="numeric"></cffunction></cfinterface>"#,
    );
    let script = script_stmts(r#"interface extends="A,B" hint="an interface" { public string function m(numeric x) hint="m"; }"#);
    assert_eq!(interface_lines(&tag), interface_lines(&script));
}

#[test]
fn accessors_are_read_off_the_metadata_by_both() {
    let tag = tag_stmts(r#"<cfcomponent accessors="TRUE"></cfcomponent>"#);
    let script = script_stmts(r#"component accessors="TRUE" {}"#);
    assert_eq!(component_lines(&tag), component_lines(&script));
    assert!(component_lines(&tag)[0].contains("accessors=true"));
}

#[test]
fn cfproperty_outside_a_component_is_an_error() {
    let err = parse_template(r#"<cfproperty name="x">"#, "t.cfm").unwrap_err();
    assert!(format!("{err:?}").contains("only allowed inside <cfcomponent>"), "{err:?}");
}

#[test]
fn argument_after_the_declaring_run_still_tests_its_default() {
    // An argument that follows a body tag is not part of the declaration (the
    // contiguous run after the open tag is); it only tests its default.
    let tag = tag_stmts(
        r#"<cfcomponent><cffunction name="f"><cfargument name="a"><cfset x = 1><cfargument name="b" default="2"></cffunction></cfcomponent>"#,
    );
    let Some(Statement::ComponentDecl(c)) = tag.first() else { panic!() };
    let f = &c.component.functions[0];
    assert_eq!(f.params.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["a"]);
    assert!(f.body.iter().any(|s| matches!(s, Statement::If(i) if i.generated)), "{:?}", f.body);
}

#[test]
fn a_function_outside_a_component_is_a_function_statement() {
    let tag = tag_stmts(r#"<cffunction name="helper" returntype="numeric" output="false"><cfargument name="n" type="numeric"><cfreturn n></cffunction>"#);
    let Some(Statement::FunctionDecl(f)) = tag.first() else { panic!("{tag:?}") };
    let script = script_stmts("numeric function helper(numeric n) output=\"false\" { return n; }");
    let Some(Statement::FunctionDecl(g)) = script.first() else { panic!() };
    assert_eq!(func_line(&f.func), func_line(&g.func));
}
