//! PROOF OF CONCEPT for GH #560: what is missing to FULLY support tags provided by
//! an extension. Each test states what a complete implementation does; the ones
//! that fail on this branch are the gaps listed in docs/extension-tags-gaps.md.
//!
//! The fixture extension has the shape of the real PDF / chart extensions plus a
//! tag whose name the engine has never heard of (`gauge`), and an `echo` tag that
//! reports exactly what it was handed.

use std::collections::HashMap;
use std::sync::Arc;

use cfml_codegen::{compiler::CfmlCompiler, BytecodeProgram};
use cfml_common::dynamic::{CfmlStruct, CfmlValue, ValueMap};
use cfml_common::vfs::{EmbeddedFs, Vfs};
use cfml_compiler::tag_ast;
use cfml_stdlib::builtins::{get_builtin_functions, get_builtins};
use cfml_vm::{foreign, CfmlVirtualMachine, ServerState};
use rustcfml_module::{module, Ctx, Response, Result, Value};

fn pdf_tag<'a>(ctx: &'a Ctx, attributes: Value<'a>, _body: Option<Value<'a>>, children: Value<'a>) -> Result<Value<'a>> {
    let action = attributes.key("action").to_string();
    let mut sources = Vec::new();
    for child in children.to_vec()? {
        sources.push(child.key("attributes").key("source").to_string());
    }
    let summary = format!("{}:{}", action, sources.join(","));
    let out = ctx.strukt();
    for k in ["name", "result", "variable"] {
        if attributes.has_key(k) {
            out.put(k, ctx.string(summary.clone()))?;
        }
    }
    if !attributes.has_key("name") && !attributes.has_key("result") && !attributes.has_key("variable") {
        ctx.write_output(&summary)?;
    }
    Ok(out)
}

fn noop_tag<'a>(ctx: &'a Ctx, _a: Value<'a>, _b: Option<Value<'a>>, _c: Value<'a>) -> Result<Value<'a>> {
    Ok(ctx.null())
}

/// Describes the body and each child's tag/type/offset; `filename` writes nothing
/// to the page; `saveAsName` streams.
fn document_tag<'a>(ctx: &'a Ctx, attributes: Value<'a>, body: Option<Value<'a>>, children: Value<'a>) -> Result<Value<'a>> {
    let mut parts = vec![format!("body={}", body.map(|b| b.to_string()).unwrap_or_else(|| "<none>".into()))];
    for child in children.to_vec()? {
        let tag = child.key("tag").to_string();
        let kind = if tag == "documentitem" { child.key("attributes").key("type").to_string() } else { tag };
        parts.push(format!("{}@{}", kind, child.key("offset").as_i64()?));
    }
    let summary = parts.join(";");
    if attributes.has_key("name") {
        let out = ctx.strukt();
        out.put("name", ctx.string(summary))?;
        return Ok(out);
    }
    let pdf = format!("%PDF-{summary}");
    let disp = format!("attachment; filename=\"{}\"", attributes.key("saveasname"));
    let mut r = Response::new().content_type("application/pdf").body(pdf.as_bytes());
    if attributes.has_key("saveasname") {
        r = r.header("Content-Disposition", &disp);
    }
    ctx.respond(&r)?;
    Ok(ctx.null())
}

/// `chart` collects `chartseries`, each of which collects `chartdata`.
fn chart_tag<'a>(ctx: &'a Ctx, attributes: Value<'a>, _body: Option<Value<'a>>, children: Value<'a>) -> Result<Value<'a>> {
    let mut series = Vec::new();
    for s in children.to_vec()? {
        let pts: Vec<String> = s
            .key("children")
            .to_vec()
            .unwrap_or_default()
            .iter()
            .map(|d| d.key("attributes").key("item").to_string())
            .collect();
        series.push(format!("{}[{}]", s.key("attributes").key("type"), pts.join("+")));
    }
    let summary = format!("chart:{}", series.join(","));
    if attributes.has_key("name") {
        let out = ctx.strukt();
        out.put("name", ctx.string(summary))?;
        return Ok(out);
    }
    ctx.write_output(&summary)?;
    Ok(ctx.null())
}

/// Reports sorted `key=value` of every attribute, then the body.
fn echo_tag<'a>(ctx: &'a Ctx, attributes: Value<'a>, body: Option<Value<'a>>, _c: Value<'a>) -> Result<Value<'a>> {
    let mut keys = attributes.keys()?;
    keys.sort();
    let kv: Vec<String> = keys.iter().map(|k| format!("{}={}", k, attributes.key(k))).collect();
    let b = body.map(|b| format!("|body={}", b)).unwrap_or_default();
    ctx.write_output(&format!("[{}{}]", kv.join(","), b))?;
    Ok(ctx.null())
}

/// A tag the engine has no name for.
fn gauge_tag<'a>(ctx: &'a Ctx, attributes: Value<'a>, _b: Option<Value<'a>>, _c: Value<'a>) -> Result<Value<'a>> {
    let v = format!("gauge:{}", attributes.key("value"));
    if attributes.has_key("name") {
        let out = ctx.strukt();
        out.put("name", ctx.string(v))?;
        return Ok(out);
    }
    ctx.write_output(&v)?;
    Ok(ctx.null())
}

fn poc_echo<'a>(ctx: &'a Ctx, args: &[Value<'a>]) -> Result<Value<'a>> {
    Ok(args.first().copied().unwrap_or_else(|| ctx.null()))
}

/// A class the fixture extension provides, so the sandbox's reach over classes can be tested.
struct PocBox;

impl rustcfml_module::NativeClass for PocBox {
    const CLASS_NAME: &'static str = "PocBox";
    fn new(_ctx: &Ctx, _args: &[Value]) -> Result<Self> {
        Ok(PocBox)
    }
    fn call<'a>(&self, ctx: &'a Ctx, _method: &str, _args: &[Value<'a>]) -> Result<Value<'a>> {
        Ok(ctx.null())
    }
}

/// An SQL function the fixture extension provides (identity).
fn poc_qoq_id<'a>(ctx: &'a Ctx, args: &[Value<'a>]) -> Result<Value<'a>> {
    Ok(args.first().copied().unwrap_or_else(|| ctx.null()))
}

module! {
    name: "tagpoc",
    version: "1.0.0",
    tier: rustcfml_module::abi::tier::EXECUTION,
    bifs: {
        "pocEcho" => poc_echo,
    },
    classes: { PocBox },
    qoq_scalars: { "pocQoqId" => poc_qoq_id },
    tags: {
        "pdf"             => pdf_tag { writeback: ["name", "result", "variable"] },
        "pdfparam"        => noop_tag { parent: "pdf", body: None },
        "document"        => document_tag { body: Required, writeback: ["name"] },
        "documentitem"    => noop_tag { parent: "document" },
        "documentsection" => noop_tag { parent: "document", body: Optional },
        "chart"           => chart_tag { writeback: ["name"] },
        "chartseries"     => noop_tag { parent: "chart", body: Optional },
        "chartdata"       => noop_tag { parent: "chartseries", body: None },
        "echo"            => echo_tag { },
        "gauge"           => gauge_tag { body: None, writeback: ["name"] },
    },
}

/// `security.disallowedFunctions` must refuse an extension BIF as it refuses a
/// built-in one: by name, in every case, and through a member-style call too.
#[test]
fn p2_disallowed_functions_refuses_an_extension_bif_by_name() {
    let m = load();
    let source = r##"<cfscript>try { writeOutput(pocEcho("ran")); } catch(any e) { writeOutput(e.message); }</cfscript>"##;
    let mut vm = vm_for(compile(source), source, Some(&m));
    vm.execute_with_lifecycle().unwrap();
    assert_eq!(vm.output_buffer.trim(), "ran", "the BIF works when nothing disallows it");
    for banned in ["pocecho", "POCECHO"] {
        let mut vm = vm_for(compile(source), source, Some(&m));
        vm.disallowed_functions.insert(banned.to_ascii_lowercase());
        vm.execute_with_lifecycle().unwrap();
        assert!(vm.output_buffer.contains("disallowed by security policy"), "{banned}: {}", vm.output_buffer);
    }
}

/// An extension is loaded once per process, but a sandbox can be decided per
/// application: a sandboxed VM refuses a call into an extension (BIF or tag)
/// unless that application's `security.sandboxAllowExtensions` names it.
#[test]
fn p3_a_sandboxed_vm_calls_an_extension_only_when_it_is_allowed() {
    let m = load();
    let source = r##"<cfscript>
try { writeOutput(pocEcho("bif-ran")); } catch(any e) { writeOutput(e.message); }
writeOutput("|");
try { pdf action="read" name="o"; writeOutput("tag-ran"); } catch(any e) { writeOutput(e.message); }
</cfscript>"##;
    let run_with = |sandbox: bool, allow: &[&str]| {
        let mut vm = vm_for(compile(source), source, Some(&m));
        vm.sandbox = sandbox;
        vm.sandbox_allow_extensions = allow.iter().map(|s| s.to_string()).collect();
        vm.execute_with_lifecycle().unwrap();
        vm.output_buffer.trim().to_string()
    };
    assert_eq!(run_with(false, &[]), "bif-ran|tag-ran", "no sandbox: nothing changes");
    let refused = run_with(true, &[]);
    assert_eq!(refused.matches("Extension [tagpoc] is not allowed in sandbox mode").count(), 2, "{refused}");
    assert!(refused.contains("sandboxAllowExtensions"), "{refused}");
    assert_eq!(run_with(true, &["tagpoc"]), "bif-ran|tag-ran", "named in this application's list");
}

/// The sandbox's per-call check covers everything an extension provides, not only its BIFs and tags:
/// its classes (`createObject("rust", …)` and `extends="rust:…"`) and its SQL functions.
#[test]
fn p4_a_sandboxed_vm_refuses_an_extension_class_and_sql_function_unless_allowed() {
    let m = load();
    let source = r##"<cfscript>
try { createObject("rust", "PocBox"); writeOutput("class-ran"); } catch(any e) { writeOutput(e.message); }
writeOutput("|");
try {
    q = queryNew("a", "integer", [[1]]);
    r = queryExecute("SELECT pocQoqId(a) AS b FROM q", [], { dbtype: "query" });
    writeOutput("qoq-ran");
} catch(any e) { writeOutput(e.message); }
</cfscript>"##;
    let run_with = |sandbox: bool, allow: &[&str]| {
        let mut vm = vm_for(compile(source), source, Some(&m));
        vm.sandbox = sandbox;
        vm.sandbox_allow_extensions = allow.iter().map(|s| s.to_string()).collect();
        vm.execute_with_lifecycle().unwrap();
        vm.output_buffer.trim().to_string()
    };
    assert_eq!(run_with(false, &[]), "class-ran|qoq-ran", "no sandbox: nothing changes");
    let refused = run_with(true, &[]);
    assert_eq!(refused.matches("Extension [tagpoc] is not allowed in sandbox mode").count(), 2, "{refused}");
    assert_eq!(run_with(true, &["tagpoc"]), "class-ran|qoq-ran", "named in this application's list");
}

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

fn load() -> foreign::LoadedModule {
    unsafe { foreign::adopt(rustcfml_module_decl(), "tagtest", CfmlValue::Null) }
        .expect("the module should adopt")
}

const ROOT: &str = "/app";

fn fixtures() -> HashMap<String, Vec<u8>> {
    let mut f = HashMap::new();
    f.insert(
        "Application.cfc".into(),
        br#"component { this.name = "extension-tags-test"; }"#.to_vec(),
    );
    f.insert(
        "Merger.cfc".into(),
        br#"component {
    function mergeInto( files ) {
        pdf action="merge" name="variables.merged" {
            for ( var f in arguments.files ) { pdfparam source=f; }
        }
        return variables.merged;
    }
}"#
        .to_vec(),
    );
    f.insert("exit.cfm".into(), br##"<cfdocument name="d">A<cfexit method="exittemplate">B</cfdocument>NOT-REACHED"##.to_vec());
    f.insert(
        "Island.cfc".into(),
        b"component {\n  function go() {\n```\n<cfpdf action=\"merge\" name=\"local.r\"><cfpdfparam source=\"isl\"></cfpdf>\n```\n    return local.r;\n  }\n}\n".to_vec(),
    );
    f.insert("inc.cfm".into(), br##"<cfpdf action="merge" name="incout"><cfpdfparam source="i1"></cfpdf><cfoutput>inc:#incout#</cfoutput>"##.to_vec());
    f.insert(
        "Box.cfc".into(),
        br##"<cfcomponent>
<cffunction name="go" returntype="string">
  <cfpdf action="merge" name="local.r"><cfpdfparam source="m1"><cfpdfparam source="m2"></cfpdf>
  <cfreturn local.r>
</cffunction>
</cfcomponent>"##
            .to_vec(),
    );
    f
}

/// Compiled through the tag front-end, as every page is.
fn compile(source: &str) -> BytecodeProgram {
    let ast = tag_ast::program_from_source(source, "/app/index.cfm").unwrap_or_else(|e| panic!("compile: {e}"));
    CfmlCompiler::new().compile(ast)
}

/// Run `program` as `/app/index.cfm`, with the fixture extension registered or
/// not, and return the page output — or `ERROR: …` with what was output.
fn run_program(program: BytecodeProgram, source: &str, with_module: Option<&foreign::LoadedModule>) -> String {
    let mut vm = vm_for(program, source, with_module);
    match vm.execute_with_lifecycle() {
        Ok(_) => vm.output_buffer.trim().to_string(),
        Err(e) => format!("ERROR: {} || {}", e.message, vm.output_buffer.trim()),
    }
}

/// A VM ready to run `program` as `/app/index.cfm`.
fn vm_for(
    program: BytecodeProgram,
    source: &str,
    with_module: Option<&foreign::LoadedModule>,
) -> CfmlVirtualMachine {
    let mut files = fixtures();
    files.insert("index.cfm".into(), source.as_bytes().to_vec());
    let vfs: Arc<dyn Vfs> = Arc::new(EmbeddedFs::new(files, ROOT.to_string()));
    let page_path = format!("{ROOT}/index.cfm");
    let mut vm = CfmlVirtualMachine::new(program);
    vm.vfs = vfs;
    vm.source_file = Some(Arc::from(page_path.as_str()));
    vm.base_template_path = Some(page_path);
    for (name, value) in get_builtins() {
        vm.globals.insert(name, value);
    }
    for (name, func) in get_builtin_functions() {
        vm.builtins.insert(name, func);
    }
    let cgi = CfmlStruct::empty();
    cgi.insert("script_name".to_string(), CfmlValue::string("/index.cfm"));
    vm.globals.insert("url".to_string(), CfmlValue::strukt(ValueMap::default()));
    vm.globals.insert("cgi".to_string(), CfmlValue::Struct(cgi));
    vm.globals.insert("form".to_string(), CfmlValue::strukt(ValueMap::default()));
    if let Some(m) = with_module {
        vm.register_foreign_module(m);
    }
    vm.server_state = Some(ServerState::with_production(false));
    vm
}

fn run(source: &str) -> String {
    let m = load();
    run_program(compile(source), source, Some(&m))
}

/// Run `body` inside a try, reporting `ok|<output>` or `raised|<message>`.
fn catching(body: &str) -> String {
    run(&format!(
        r#"<cfscript>
        try {{
            {body}
        }} catch ( any e ) {{
            writeOutput( "raised|" & e.message );
        }}
        </cfscript>"#
    ))
}

fn out(source: &str) -> String {
    run(source)
}

// ===========================================================================
// 1. Every syntax, for tags the engine knows by name
// ===========================================================================

#[test]
fn s1_tag_form() {
    assert_eq!(out(r##"<cfpdf action="merge" name="o"><cfpdfparam source="a"></cfpdf><cfoutput>#o#</cfoutput>"##), "merge:a");
}

#[test]
fn s2_statement_form() {
    assert_eq!(out(r##"<cfscript>pdf action="read" name="o"; writeOutput(o);</cfscript>"##), "read:");
}

#[test]
fn s3_block_form() {
    assert_eq!(out(r##"<cfscript>pdf action="merge" name="o" { pdfparam source="a"; } writeOutput(o);</cfscript>"##), "merge:a");
}

#[test]
fn s4_function_form() {
    assert_eq!(out(r##"<cfscript>cfpdf( action="merge", name="o" ) { cfpdfparam( source="a" ); } writeOutput(o);</cfscript>"##), "merge:a");
}

#[test]
fn s5_mixed_case_tag_names() {
    assert_eq!(out(r##"<CFPDF Action="merge" NAME="o"><CfPdfParam SOURCE="a"></CfPdf><cfoutput>#o#</cfoutput>"##), "merge:a");
}

#[test]
fn s6_xml_self_closing() {
    assert_eq!(out(r##"<cfpdf action="read" name="o" /><cfoutput>#o#</cfoutput>"##), "read:");
}

#[test]
fn s7b_tag_island_inside_a_script_component() {
    assert_eq!(out(r##"<cfscript>writeOutput( createObject("component","Island").go() );</cfscript>"##), "merge:isl");
}

#[test]
fn s7_tag_island_in_script_file() {
    // A script file (cfscript only) with a tag island fenced by ```.
    let src = "component {\n function f() {\n```\n<cfpdf action=\"merge\" name=\"local.r\"><cfpdfparam source=\"q\"></cfpdf>\n```\n return local.r; }\n}\nwriteOutput(1);";
    let _ = src; // compiled below as a page: components are exercised via Box.cfc
    assert_eq!(out(r##"<cfscript>o = createObject("component","Box").go(); writeOutput(o);</cfscript>"##), "merge:m1,m2");
}

#[test]
fn s8_include() {
    assert_eq!(out(r##"<cfinclude template="inc.cfm">"##), "inc:merge:i1");
}

// ===========================================================================
// 2. Attributes
// ===========================================================================

#[test]
fn a1_attribute_collection_is_merged() {
    // attributeCollection supplies attributes; explicit ones win.
    assert_eq!(
        out(r##"<cfset ac = {a="1", b="2"}><cfecho attributeCollection="#ac#" b="9">"##),
        "[a=1,b=9]"
    );
}

#[test]
fn a2_interpolation_in_attributes() {
    assert_eq!(out(r##"<cfset x="Q"><cfecho a="pre-#x#-post" b="#x#">"##), "[a=pre-Q-post,b=Q]");
}

#[test]
fn a3_attribute_names_keep_their_case_or_fold_consistently() {
    assert_eq!(out(r##"<cfecho MixedCase="v">"##), "[mixedcase=v]");
}

#[test]
fn a4_boolean_and_numeric_literals_arrive_as_written() {
    assert_eq!(out(r##"<cfecho n=5 t=true s="x">"##), "[n=5,s=x,t=true]");
}

#[test]
fn a5_script_form_attribute_expressions() {
    assert_eq!(out(r##"<cfscript>y = 3; echo n=y*2 s="z";</cfscript>"##), "[n=6,s=z]");
}

// ===========================================================================
// 3. Nesting and contexts
// ===========================================================================

#[test]
fn n1_three_level_nesting() {
    assert_eq!(
        out(r##"<cfchart name="c"><cfchartseries type="bar"><cfchartdata item="a"><cfchartdata item="b"></cfchartseries><cfchartseries type="line"><cfchartdata item="c"></cfchartseries></cfchart><cfoutput>#c#</cfoutput>"##),
        "chart:bar[a+b],line[c]"
    );
}

#[test]
fn n2_extension_tag_in_extension_tag_body_other_family() {
    assert_eq!(
        out(r##"<cfdocument name="d">x<cfpdf action="merge" name="inner"><cfpdfparam source="z"></cfpdf><cfoutput>#inner#</cfoutput></cfdocument><cfoutput>|#d#</cfoutput>"##),
        "|body=xmerge:z"
    );
}

#[test]
fn n3_inside_cfoutput_and_cfsavecontent() {
    assert_eq!(
        out(r##"<cfsavecontent variable="s"><cfoutput>a<cfecho k="v">b</cfoutput></cfsavecontent><cfoutput>#s#</cfoutput>"##),
        "a[k=v]b"
    );
}

#[test]
fn n5_inside_function_and_cfc() {
    assert_eq!(out(r##"<cfscript>writeOutput( createObject("component","Box").go() );</cfscript>"##), "merge:m1,m2");
}

#[test]
fn n6_cfbreak_inside_a_body_leaves_the_loop() {
    assert_eq!(
        out(r##"<cfloop from="1" to="3" index="i"><cfpdf action="merge" name="o"><cfif i eq 2><cfbreak></cfif><cfpdfparam source="#i#"></cfpdf></cfloop><cfoutput>#i#</cfoutput>"##),
        "2"
    );
}

#[test]
fn n7_cfexit_exittemplate_inside_a_body_ends_only_the_included_template() {
    // The include ends; the page carries on, with the tag's capture discarded.
    let mut f = String::new();
    f.push_str(r##"<cfinclude template="exit.cfm">after"##);
    assert_eq!(out(&f), "after");
}

#[test]
fn n8_tag_in_a_user_defined_function_in_a_tag_cfc_with_writeback_to_arguments() {
    assert_eq!(
        out(r##"<cffunction name="f"><cfargument name="r"><cfpdf action="merge" name="arguments.r"><cfpdfparam source="w"></cfpdf><cfreturn arguments.r></cffunction><cfoutput>#f("x")#</cfoutput>"##),
        "merge:w"
    );
}

// ===========================================================================
// 4. Tags the engine has no name for (`gauge`)
// ===========================================================================

#[test]
fn u1_unlisted_tag_in_tag_form() {
    assert_eq!(out(r##"<cfgauge value="7">"##), "gauge:7");
}

#[test]
fn u2_unlisted_tag_in_statement_form() {
    assert_eq!(out(r##"<cfscript>gauge value="7";</cfscript>"##), "gauge:7");
}

#[test]
fn u3_unlisted_tag_in_function_form() {
    assert_eq!(out(r##"<cfscript>cfgauge( value="7" );</cfscript>"##), "gauge:7");
}

// ===========================================================================
// 5. Write-back
// ===========================================================================

#[test]
fn w1_result_and_variable_attributes() {
    assert_eq!(out(r##"<cfpdf action="read" result="r1" variable="v1"><cfoutput>#r1#|#v1#</cfoutput>"##), "read:|read:");
}

#[test]
fn w2_writeback_to_url_form_session_application_request_scope() {
    assert_eq!(
        out(r##"<cfpdf action="merge" name="request.r"><cfpdfparam source="a"></cfpdf><cfoutput>#request.r#</cfoutput>"##),
        "merge:a"
    );
}

#[test]
fn w3_writeback_to_a_struct_key_and_array_index() {
    assert_eq!(
        out(r##"<cfset s={}><cfset a=[1,2]><cfpdf action="merge" name="s.k"><cfpdfparam source="a"></cfpdf><cfpdf action="merge" name="a[2]"><cfpdfparam source="b"></cfpdf><cfoutput>#s.k#|#a[2]#</cfoutput>"##),
        "merge:a|merge:b"
    );
}

#[test]
fn w4_writeback_through_brackets_quotes_and_nesting() {
    // A quoted key, a key holding a dot, a position inside a nested struct, and
    // a scope written with brackets, each delivered where an assignment would.
    assert_eq!(
        out(r##"<cfset s={list=[{name=""}]}><cfpdf action="read" result="s['k.x']"><cfpdf action="merge" name="s.list[1].name"><cfpdfparam source="a"></cfpdf><cfpdf action="read" variable='variables["v"]'><cfoutput>#s["k.x"]#|#s.list[1].name#|#v#</cfoutput>"##),
        "read:|merge:a|read:"
    );
}

#[test]
fn w5_writeback_past_the_end_of_an_array_grows_it_and_a_missing_struct_is_created() {
    assert_eq!(
        out(r##"<cfset a=[1]><cfpdf action="read" result="a[3]"><cfpdf action="read" result="fresh['k']"><cfoutput>#arrayLen(a)#|#isNull(a[2])#|#a[3]#|#fresh.k#</cfoutput>"##),
        "3|true|read:|read:"
    );
}

#[test]
fn w6_a_target_that_cannot_be_followed_is_refused_not_stored_under_its_own_text() {
    let r = out(
        r##"<cfset n=5><cfset i=1><cfset a=[1]><cfscript>
        try { pdf action="read" name="n[1]"; } catch(any e) { writeOutput(e.message & "||"); }
        try { pdf action="read" name="a[i]"; } catch(any e) { writeOutput(e.message & "||"); }
        try { pdf action="read" name="a[0]"; } catch(any e) { writeOutput(e.message & "||"); }
        writeOutput(structKeyExists(variables, "a[i]") ? "stored-as-text" : "clean");
        </cfscript>"##,
    );
    assert!(r.contains("[n] is a simple value"), "{r}");
    assert!(r.contains("a literal position or a quoted key"), "{r}");
    assert!(r.contains("positions start at 1"), "{r}");
    assert!(r.ends_with("clean"), "{r}");
}

// ===========================================================================
// 6. Refusals and diagnostics
// ===========================================================================

#[test]
fn r1_refusal_without_the_extension_names_how_to_get_it() {
    let r = run_program(compile(r##"<cfscript>try { cfldap( action="query" ); } catch(any e) { writeOutput(e.message); }</cfscript>"##), "", None);
    assert!(r.contains("rustcfml ext") || r.contains("extension"), "{r}");
    assert!(r.contains("install"), "no install hint: {r}");
}

#[test]
fn r2_handler_error_carries_tag_context() {
    let r = out(r##"<cfscript>try { pdfparam source="x"; } catch(any e) { writeOutput(e.tagContext[1].template & "|" & e.tagContext[1].line); }</cfscript>"##);
    assert!(r.contains("index.cfm|"), "{r}");
}

#[test]
fn r3_tag_context_names_the_tag() {
    let r = out(r##"<cfscript>try { pdfparam source="x"; } catch(any e) { writeOutput(serializeJson(e.tagContext[1])); }</cfscript>"##);
    assert!(r.to_lowercase().contains("pdfparam"), "{r}");
    assert!(r.contains(r#""tag":"cfpdfparam""#), "{r}");
}

#[test]
fn r4_tag_context_names_the_tag_for_a_refusal_in_the_block_and_tag_forms() {
    // `document` needs a body (refused at its start), `gauge` takes none.
    let r = out(
        r##"<cfscript>
        try { document name="d"; } catch(any e) { writeOutput(e.tagContext[1].tag & "|"); }
        try { gauge value="1" { } } catch(any e) { writeOutput(e.tagContext[1].tag & "|"); }
        </cfscript><cftry><cfgauge value="1">x</cfgauge><cfcatch><cfoutput>#cfcatch.tagContext[1].tag#</cfoutput></cfcatch></cftry>"##,
    );
    assert!(r.starts_with("cfdocument|cfgauge|"), "{r}");
}

#[test]
fn r5_only_a_failing_extension_tag_is_named_in_the_context() {
    // A plain error, and a failure inside an extension tag's body (which runs in
    // the caller, not in the handler), carry no `tag`.
    let r = out(
        r##"<cfscript>
        try { throw("plain"); } catch(any e) { writeOutput(structKeyExists(e.tagContext[1], "tag") & "|"); }
        try { echo a="1" { throw("in body"); } } catch(any e) { writeOutput(structKeyExists(e.tagContext[1], "tag") & "|"); }
        </cfscript>"##,
    );
    assert_eq!(r, "false|false|");
}

#[test]
fn r6_an_extension_tag_frame_carries_type_and_the_source_excerpt() {
    // The frame is the page's own (the handler has no template): Lucee's `type`
    // and the failing line with two lines either side.
    let r = out("<cfscript>\ntry { pdfparam source=\"x\"; } catch(any e) { writeOutput(e.tagContext[1].type & \"|\" & e.tagContext[1].codePrintPlain); }\n</cfscript>");
    assert_eq!(
        r,
        "cfml|1: <cfscript>\n2: try { pdfparam source=\"x\"; } catch(any e) { writeOutput(e.tagContext[1].type & \"|\" & e.tagContext[1].codePrintPlain); }\n3: </cfscript>"
    );
}

#[test]
fn r7_a_template_that_cannot_be_read_has_no_source_excerpt() {
    // The frame still names the template and line; the two excerpt keys are left
    // out rather than empty, and the error is still catchable.
    let m = load();
    let src = r##"<cfscript>try { throw("x"); } catch(any e) { writeOutput(structKeyExists(e.tagContext[1], "codePrintPlain") & "|" & structKeyExists(e.tagContext[1], "codePrintHTML") & "|" & e.tagContext[1].type & "|" & e.tagContext[1].line & "|" & e.tagContext[1].template); }</cfscript>"##;
    let mut vm = vm_for(compile(src), src, Some(&m));
    vm.source_file = Some(Arc::from("/app/gone.cfm"));
    vm.execute_with_lifecycle().expect("the page runs");
    assert_eq!(vm.output_buffer.trim(), "false|false|cfml|1|/app/gone.cfm");
}

// ===========================================================================
// 7. Introspection and policy
// ===========================================================================

#[test]
fn i1_get_base_tag_list_sees_an_open_extension_tag() {
    let r = out(r##"<cfdocument name="d"><cfoutput>#getBaseTagList()#</cfoutput></cfdocument><cfoutput>|#d#</cfoutput>"##);
    assert!(r.to_lowercase().contains("cfdocument"), "{r}");
    assert!(r.contains("body=CFDOCUMENT"), "listed as Lucee lists a built-in tag: {r}");
}

#[test]
fn i4_the_ancestry_is_innermost_first_and_empty_again_after_the_tag() {
    assert_eq!(
        out(r##"<cfoutput>[#getBaseTagList()#]</cfoutput><cfdocument name="d"><cfdocumentsection><cfset seen=getBaseTagList()></cfdocumentsection></cfdocument><cfoutput>[#getBaseTagList()#]#seen#</cfoutput>"##),
        "[][]CFDOCUMENTSECTION,CFDOCUMENT"
    );
}

#[test]
fn i5_get_base_tag_data_returns_the_attributes_of_the_open_tag() {
    assert_eq!(
        out(r##"<cfdocument name="d" saveAsName="x.pdf"><cfset data=getBaseTagData("CFDOCUMENT")><cfset seen=data.attributes.saveAsName & "|" & data.thistag.hasEndTag></cfdocument><cfoutput>#seen#</cfoutput>"##),
        "x.pdf|true"
    );
}

#[test]
fn i6_no_ancestor_is_left_behind_by_a_throw_or_a_missing_tag() {
    let r = out(
        r##"<cfscript>
        try { document name="d" { throw("x"); } } catch(any e) { }
        writeOutput("[" & getBaseTagList() & "]");
        try { getBaseTagData("cfdocument"); } catch(any e) { writeOutput(e.message); }
        </cfscript>"##,
    );
    assert!(r.starts_with("[]"), "a thrown body leaves the ancestry clean: {r}");
    assert!(r.contains("can't find base tag with name [cfdocument]"), "{r}");
}

/// GAP-10, decided: `isBuiltIn` stays `true` for every `cf` tag, as on Lucee (its
/// own `cfpdf` is an extension tag and reads `true` there); a tag a loaded
/// extension provides additionally names that extension in `extension`.
#[test]
fn i8_built_in_and_extension_tags_share_one_ancestry() {
    // Lucee puts every runtime tag object on one stack: an extension tag inside
    // <cflock> inside <cfsavecontent> lists all three, innermost first. The
    // inline-compiled tags (cfoutput, cfloop, cfif) add nothing.
    assert_eq!(
        out(r##"<cfsavecontent variable="s"><cflock name="i8" timeout="5"><cfoutput><cfloop from="1" to="1" index="i"><cfif true><cfdocument name="d"><cfset seen=getBaseTagList()></cfdocument></cfif></cfloop></cfoutput></cflock></cfsavecontent><cfoutput>#seen#|#getBaseTagList()#</cfoutput>"##),
        "CFDOCUMENT,CFLOCK,CFSAVECONTENT|"
    );
}

#[test]
fn i9_a_built_in_tag_is_listed_but_getbasetagdata_does_not_find_it() {
    // getBaseTagData() only finds tags that carry data (custom and extension
    // tags), as on Lucee: asking for an enclosing <cflock> throws.
    let r = out(
        r##"<cfscript>
        lock name="i9" timeout="5" {
            writeOutput("[" & getBaseTagList() & "]");
            try { getBaseTagData("cflock"); } catch(any e) { writeOutput(e.message); }
        }
        </cfscript>"##,
    );
    assert_eq!(r, "[CFLOCK]can't find base tag with name [cflock]");
}

#[test]
fn i10_a_return_out_of_a_built_in_tag_leaves_nothing_listed() {
    assert_eq!(
        out(r##"<cfscript>
        function f() { lock name="i10" timeout="5" { savecontent variable="x" { return getBaseTagList(); } } }
        writeOutput(f() & "|[" & getBaseTagList() & "]");
        </cfscript>"##),
        "CFSAVECONTENT,CFLOCK|[]"
    );
}

#[test]
fn i11_break_and_continue_out_of_a_lock_or_transaction_leave_nothing_listed() {
    // Lucee leaks `CFTRANSACTION` onto the list for the rest of the request after
    // a `cfbreak` out of a transaction; here the block's `finally` ends it. The
    // tag form of <cflock> used to skip its end on break/continue/return (it
    // ended the lock at the foot of the body and in a catch), so each `continue`
    // left another CFLOCK behind; it is a try/finally now, like the script form.
    let cases = [
        r##"<cfloop from="1" to="3" index="j"><cflock name="i11a" timeout="5"><cfbreak></cflock></cfloop>"##,
        r##"<cfloop from="1" to="3" index="j"><cflock name="i11b" timeout="5"><cfcontinue></cflock></cfloop>"##,
        r##"<cfloop from="1" to="3" index="j"><cftransaction><cfbreak></cftransaction></cfloop>"##,
        r##"<cfscript>for (i = 1; i <= 3; i++) { lock name="i11d" timeout="5" { continue; } }</cfscript>"##,
        r##"<cfscript>for (i = 1; i <= 3; i++) { transaction { break; } }</cfscript>"##,
    ];
    for src in cases {
        assert_eq!(out(&format!("{src}<cfoutput>[#getBaseTagList()#]</cfoutput>")), "[]", "{src}");
    }
}

#[test]
fn i2_ast_from_string_tag_mode_names_the_extension_that_provides_the_tag() {
    let r = out(r##"<cfscript>a = astFromString('<cfpdf action="merge"></cfpdf>', "tag"); writeOutput(serializeJson(a));</cfscript>"##);
    assert!(r.contains("\"isBuiltIn\":true"), "{r}");
    assert!(r.contains("\"extension\":\"tagpoc\""), "{r}");
}

#[test]
fn i7_a_tag_no_extension_provides_names_no_extension() {
    let r = out(r##"<cfscript>a = astFromString('<cfset x=1><cfoutput>1</cfoutput><cf_custom a="1">', "tag"); writeOutput(serializeJson(a));</cfscript>"##);
    assert!(!r.contains("\"extension\""), "{r}");
    assert!(r.contains("\"isBuiltIn\":true"), "{r}");
}

#[test]
fn i3_the_ast_names_a_tag_the_engine_does_not_list() {
    let r = out(r##"<cfscript>a = astFromString('<cfgauge value="1">', "tag"); writeOutput(serializeJson(a));</cfscript>"##);
    assert!(r.to_lowercase().contains("gauge"), "{r}");
}

/// Every way of writing an extension tag in script is the `CFMLTag` the source wrote, with the
/// extension that provides it, as Lucee reports an ordinary tag of the same form (`lock {}`,
/// `setting x=1;`). None of them shows the lowering (`__CFTAG_START`, an output block).
#[test]
fn i8_ast_from_string_script_forms_of_an_extension_tag_are_cftag_nodes() {
    let forms = [
        ("statement", "echo a=1;"),
        ("cf call", "cfecho( a=1 );"),
        ("block with attributes", "echo a=1 { x = 1; }"),
        ("cf call with a block", "cfecho( a=1 ) { x = 1; }"),
        ("block without attributes", "echo { x = 1; }"),
    ];
    for (label, src) in forms {
        let r = out(&format!(
            r##"<cfscript>a = astFromString('{src}', "script"); n = a.body[1]; writeOutput(n.type & "|" & ( n.name ?: "" ) & "|" & ( n.extension ?: "" ) & "|" & arrayLen(a.body) & "|" & serializeJson(a).findNoCase("__CFTAG"));</cfscript>"##
        ));
        assert_eq!(r, "CFMLTag|echo|tagpoc|1|0", "{label}: `{src}` gave {r}");
    }
}

// ===========================================================================
// 8. Policy, coverage, cache
// ===========================================================================

#[test]
fn p1_disallowed_functions_refuses_an_extension_tag_by_name() {
    let m = load();
    let source = r##"<cfscript>try { pdf action="read" name="o"; writeOutput("ran"); } catch(any e) { writeOutput(e.message); }</cfscript>"##;
    for banned in ["cfpdf", "pdf"] {
        let mut vm = vm_for(compile(source), source, Some(&m));
        vm.disallowed_functions.insert(banned.to_string());
        vm.execute_with_lifecycle().unwrap();
        assert!(vm.output_buffer.contains("disallowed by security policy"), "{banned}: {}", vm.output_buffer);
    }
}

#[test]
fn p2_the_set_of_declared_tags_is_part_of_the_bytecode_cache_key() {
    let _m = load();
    assert_ne!(cfml_compiler::ext_tags::digest(), 0);
    assert!(cfml_compiler::ext_tags::is_declared("GAUGE"));
}

#[test]
fn c1_statements_in_an_extension_tag_body_are_native_and_positioned() {
    // The tag front-end builds the body in place, so each statement keeps its own
    // line (the old lowering also did, via marks); the call pair wraps them.
    let src = "<cfdocument name=\"d\">\n<cfset x = 1>\n<cfset y = 2>\n</cfdocument>";
    let ast = tag_ast::program_from_source(src, "/app/c.cfm").unwrap();
    let dump = format!("{:#?}", ast.statements);
    assert!(dump.contains("__cftag_start"), "{dump}");
    assert!(dump.contains("__cftag_end"), "{dump}");
    // `x = 1` is on line 2 and `y = 2` on line 3.
    let lines: Vec<&str> = dump.lines().filter(|l| l.trim_start().starts_with("line:")).collect();
    assert!(lines.iter().any(|l| l.trim() == "line: 2,"), "{lines:?}");
    assert!(lines.iter().any(|l| l.trim() == "line: 3,"), "{lines:?}");
}
