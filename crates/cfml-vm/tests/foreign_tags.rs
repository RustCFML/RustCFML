//! Tags provided by an extension (GH #560), exercised in-process.
//!
//! The fixture below declares the shape of a real PDF extension — a parent tag
//! that collects its children (`pdf` / `pdfparam`), and one that captures its
//! body as HTML with children placed in it (`document` / `documentitem` /
//! `documentsection`) — with handlers that report what they were given, so
//! each assertion reads what the engine handed over.

use std::collections::HashMap;
use std::sync::Arc;

use cfml_codegen::{compiler::CfmlCompiler, BytecodeProgram};
use cfml_common::dynamic::{CfmlStruct, CfmlValue, ValueMap};
use cfml_common::vfs::{EmbeddedFs, Vfs};
use cfml_stdlib::builtins::{get_builtin_functions, get_builtins};
use cfml_vm::{foreign, CfmlVirtualMachine, ServerState};
use rustcfml_module::{module, Ctx, Response, Result, Value};

// ---------------------------------------------------------------------------
// The fixture extension
// ---------------------------------------------------------------------------

/// `<cfpdf action="merge" name="x">` → `x = "merge:a,b"`, the sources of its
/// `<cfpdfparam>` children in order. Without `name`, writes the same to the page.
fn pdf_tag<'a>(
    ctx: &'a Ctx,
    attributes: Value<'a>,
    _body: Option<Value<'a>>,
    children: Value<'a>,
) -> Result<Value<'a>> {
    let action = attributes.key("action").to_string();
    let mut sources = Vec::new();
    for child in children.to_vec()? {
        sources.push(child.key("attributes").key("source").to_string());
    }
    let summary = format!("{}:{}", action, sources.join(","));
    if action == "badwrite" {
        let out = ctx.strukt();
        out.put("destination", ctx.string("nope"))?;
        return Ok(out);
    }
    if action == "notastruct" {
        return Ok(ctx.string("plain"));
    }
    if !attributes.has_key("name") {
        ctx.write_output(&summary)?;
    }
    let out = ctx.strukt();
    out.put("name", ctx.string(summary))?;
    Ok(out)
}

/// Children do nothing themselves; the parent reads them.
fn noop_tag<'a>(
    ctx: &'a Ctx,
    _attributes: Value<'a>,
    _body: Option<Value<'a>>,
    _children: Value<'a>,
) -> Result<Value<'a>> {
    Ok(ctx.null())
}

/// `<cfdocument name="x">` → `x` describes the captured body and where each
/// child sat in it: `body=AB;header@1(H);pagebreak@2()`. Without `name` the
/// same description is sent as the response, the way a PDF tag streams its
/// document: `%PDF-` + the description, as `application/pdf`, with the
/// `disposition` attribute as the Content-Disposition header.
fn document_tag<'a>(
    ctx: &'a Ctx,
    attributes: Value<'a>,
    body: Option<Value<'a>>,
    children: Value<'a>,
) -> Result<Value<'a>> {
    let mut parts = vec![format!(
        "body={}",
        body.map(|b| b.to_string()).unwrap_or_else(|| "<none>".into())
    )];
    for child in children.to_vec()? {
        let tag = child.key("tag").to_string();
        let kind = if tag == "documentitem" {
            child.key("attributes").key("type").to_string()
        } else {
            tag
        };
        let child_body = child.key("body");
        parts.push(format!(
            "{}@{}({})",
            kind,
            child.key("offset").as_i64()?,
            if child_body.is_null() { "-".to_string() } else { child_body.to_string() }
        ));
    }
    let summary = parts.join(";");
    if !attributes.has_key("name") {
        let disposition = if attributes.has_key("disposition") {
            attributes.key("disposition").to_string()
        } else {
            "inline; filename=\"doc.pdf\"".to_string()
        };
        let pdf = format!("%PDF-{summary}");
        ctx.respond(
            &Response::new()
                .status_text(201, "Made")
                .header("Content-Disposition", &disposition)
                .content_type("application/pdf")
                .body(pdf.as_bytes()),
        )?;
        return Ok(ctx.null());
    }
    let out = ctx.strukt();
    out.put("name", ctx.string(summary))?;
    Ok(out)
}

thread_local! {
    /// What each pass of a repeating tag's body output, until its last pass.
    static PASSES: std::cell::RefCell<Vec<Vec<String>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Start hook of `<cfreport times="n">`: `variables.cfrepeat = { n: 1, times }`
/// for the body to read, and a count of how often the hook ran in
/// `variables.starts`. `fail` makes it throw before the body.
fn repeat_start<'a>(ctx: &'a Ctx, attributes: Value<'a>) -> Result<()> {
    if attributes.has_key("fail") {
        return Err(rustcfml_module::Error::new("start refused"));
    }
    let vars = ctx.scope("variables");
    let info = ctx.strukt();
    info.put("n", ctx.int(1))?;
    info.put("times", attributes.key("times"))?;
    vars.set("cfrepeat", info)?;
    let starts = if vars.has("starts")? { vars.get("starts")?.as_i64()? } else { 0 };
    vars.set("starts", ctx.int(starts + 1))?;
    PASSES.with(|p| p.borrow_mut().push(Vec::new()));
    Ok(())
}

/// `<cfreport times="n">` runs its body n times, `cfrepeat.n` counting from 1,
/// and outputs (or writes to `name`) the passes joined with `|`, plus how many
/// children the last pass had: `a|b|c#0`.
fn repeat_tag<'a>(
    ctx: &'a Ctx,
    attributes: Value<'a>,
    body: Option<Value<'a>>,
    children: Value<'a>,
) -> Result<Value<'a>> {
    let pass = ctx.body_pass();
    let times = attributes.key("times").as_i64()? as u32;
    PASSES.with(|p| {
        if let Some(top) = p.borrow_mut().last_mut() {
            top.push(body.map(|b| b.to_string()).unwrap_or_default());
        }
    });
    if pass < times {
        ctx.scope("variables").get("cfrepeat")?.put("n", ctx.int(i64::from(pass) + 1))?;
        ctx.repeat_body()?;
        // Discarded: a repeating pass writes nothing back.
        let out = ctx.strukt();
        out.put("name", ctx.string("from a repeating pass"))?;
        return Ok(out);
    }
    let joined = PASSES.with(|p| p.borrow_mut().pop().unwrap_or_default()).join("|");
    let summary = format!("{joined}#{}", children.to_vec()?.len());
    if !attributes.has_key("name") {
        ctx.write_output(&summary)?;
    }
    let out = ctx.strukt();
    out.put("name", ctx.string(summary))?;
    Ok(out)
}

/// A handler that asks to repeat although its tag has no body.
fn bad_repeat_tag<'a>(
    ctx: &'a Ctx,
    _attributes: Value<'a>,
    _body: Option<Value<'a>>,
    _children: Value<'a>,
) -> Result<Value<'a>> {
    ctx.repeat_body()?;
    Ok(ctx.null())
}

module! {
    name: "tagtest",
    version: "1.0.0",
    tier: rustcfml_module::abi::tier::EXECUTION,
    tags: {
        "pdf"             => pdf_tag { writeback: ["name"] },
        "pdfparam"        => noop_tag { parent: "pdf", body: None },
        "document"        => document_tag { body: Required, writeback: ["name"] },
        "documentitem"    => noop_tag { parent: "document" },
        "documentsection" => noop_tag { parent: "document", body: Optional },
        "report"          => repeat_tag { writeback: ["name"] },
        "reportparam"     => noop_tag { parent: "report", body: None },
        "pagerepeat"      => repeat_tag { parent: "document" },
        "schedule"        => bad_repeat_tag { body: None },
    },
    tag_starts: {
        "report"     => repeat_start,
        "pagerepeat" => repeat_start,
    },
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
    f
}

fn compile(source: &str) -> BytecodeProgram {
    let ast = cfml_compiler::tag_ast::program_from_source(&source, "index.cfm").unwrap();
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

// ---------------------------------------------------------------------------
// Declaration
// ---------------------------------------------------------------------------

#[test]
fn the_tags_are_adopted_with_their_rules() {
    let m = load();
    assert_eq!(m.tags.len(), 9);
    assert!(m.tags.iter().find(|t| t.name == "report").unwrap().start.is_some());
    assert!(m.tags.iter().find(|t| t.name == "pdf").unwrap().start.is_none());
    let pdf = m.tags.iter().find(|t| t.name == "pdf").unwrap();
    assert_eq!(pdf.body, foreign::TagBody::Optional);
    assert_eq!(pdf.writeback, &["name"]);
    assert!(pdf.parent.is_none());
    let param = m.tags.iter().find(|t| t.name == "pdfparam").unwrap();
    assert_eq!(param.parent, Some("pdf"));
    assert_eq!(param.body, foreign::TagBody::None);
    let doc = m.tags.iter().find(|t| t.name == "document").unwrap();
    assert_eq!(doc.body, foreign::TagBody::Required);
}

// ---------------------------------------------------------------------------
// Children, in every syntax
// ---------------------------------------------------------------------------

#[test]
fn children_inside_loops_and_conditions_are_collected_in_order() {
    let out = run(r##"<cfset files = ["a", "b", "c"]>
<cfpdf action="merge" name="out"><cfloop array="#files#" item="f"><cfif f neq "b"><cfpdfparam source="#f#"></cfif></cfloop></cfpdf>
<cfoutput>#out#</cfoutput>"##);
    assert_eq!(out, "merge:a,c");
}

#[test]
fn the_statement_block_form_lowers_the_same_way() {
    let out = run(r##"<cfscript>
    files = [ "x", "y" ];
    pdf action="merge" name="out" {
        for ( f in files ) { pdfparam source=f; }
    }
    writeOutput( out );
    </cfscript>"##);
    assert_eq!(out, "merge:x,y");
}

#[test]
fn the_cf_prefixed_function_form_lowers_the_same_way() {
    let out = run(r##"<cfscript>
    cfpdf( action="merge", name="out" ) {
        cfpdfparam( source="one" );
        pdfparam source="two";
    }
    writeOutput( out );
    </cfscript>"##);
    assert_eq!(out, "merge:one,two");
}

#[test]
fn a_bodiless_statement_with_no_writeback_target_writes_to_the_page() {
    // No `name`: the handler writes its result, and nothing is assigned.
    let out = run(r##"<cfscript>pdf action="read"; writeOutput( "|" & isDefined( "name" ) );</cfscript>"##);
    assert_eq!(out, "read:|false");
}

// ---------------------------------------------------------------------------
// Body capture and child offsets
// ---------------------------------------------------------------------------

#[test]
fn the_body_is_captured_with_each_child_at_its_offset() {
    let out = run(r##"<cfoutput><cfset who = "W">before|<cfdocument format="pdf" name="doc">A#who#<cfdocumentitem type="header">H</cfdocumentitem>BB<cfdocumentitem type="pagebreak"/>C<cfdocumentsection>S</cfdocumentsection></cfdocument>|after
#doc#</cfoutput>"##);
    // The body's output went to the tag, not the page; the page carries on.
    // Offsets are characters of the parent's body at the point the child
    // started; a child's own body is not part of the parent's.
    assert_eq!(
        out,
        "before||after\nbody=AWBBC;header@2(H);pagebreak@4(-);documentsection@5(S)"
    );
}

#[test]
fn a_child_inside_a_custom_capture_still_reports_its_parents_offset() {
    let out = run(r##"<cfscript>
    document format="pdf" name="doc" {
        writeOutput( "123" );
        savecontent variable="inner" { writeOutput( "zz" ); documentitem type="footer"; }
        writeOutput( inner );
    }
    writeOutput( doc );
    </cfscript>"##);
    assert_eq!(out, "body=123zz;footer@3(-)");
}

// ---------------------------------------------------------------------------
// Write-back
// ---------------------------------------------------------------------------

#[test]
fn writeback_reaches_a_function_local() {
    let out = run(r##"<cfscript>
    function build() {
        var r = "unset";
        pdf action="merge" name="local.r" { pdfparam source="z"; }
        return r;
    }
    writeOutput( build() & "|" & isDefined( "r" ) );
    </cfscript>"##);
    assert_eq!(out, "merge:z|false");
}

#[test]
fn writeback_reaches_a_component_variables_scope() {
    let out = run(r##"<cfscript>
    m = new Merger();
    writeOutput( m.mergeInto( [ "p", "q" ] ) );
    </cfscript>"##);
    assert_eq!(out, "merge:p,q");
}

#[test]
fn a_handler_writing_an_undeclared_attribute_is_refused() {
    let out = catching(r##"pdf action="badwrite" name="x" destination="d"; writeOutput( "no" );"##);
    assert!(out.starts_with("raised|"), "{out}");
    assert!(out.contains("[destination]") && out.contains("not one of its write-back"), "{out}");
}

#[test]
fn a_handler_returning_a_non_struct_is_refused() {
    let out = catching(r##"pdf action="notastruct" name="x"; writeOutput( "no" );"##);
    assert!(out.contains("must return null or a struct"), "{out}");
}

// ---------------------------------------------------------------------------
// Misuse is refused with a message
// ---------------------------------------------------------------------------

#[test]
fn a_bodiless_tag_written_with_a_body_is_refused() {
    let out = run(r##"<cftry><cfpdf action="merge" name="x"><cfpdfparam source="a">oops</cfpdfparam></cfpdf><cfcatch><cfoutput>raised|#cfcatch.message#</cfoutput></cfcatch></cftry>"##);
    assert!(out.contains("raised|Tag <cfpdfparam> does not take a body"), "{out}");
}

#[test]
fn a_required_body_that_is_missing_is_refused() {
    let out = catching(r##"document format="pdf" name="x";"##);
    assert!(out.contains("Tag <cfdocument> requires a body"), "{out}");
}

#[test]
fn a_child_outside_its_parent_is_refused() {
    let out = catching(r##"pdfparam source="a";"##);
    assert_eq!(out, "raised|Tag <cfpdfparam> must be nested inside <cfpdf>.");
}

#[test]
fn a_tag_no_extension_provides_still_refuses() {
    let out = catching(r##"ldap action="query";"##);
    assert_eq!(
        out,
        "raised|Tag <cfldap> is not implemented, and no loaded extension provides it. \
         It is a tag an extension provides: install one with `rustcfml ext install <file.rcx>`."
    );
}

// ---------------------------------------------------------------------------
// Leaving a body early leaves no capture behind
// ---------------------------------------------------------------------------

#[test]
fn break_out_of_a_tag_body_restores_the_page_output() {
    let out = run(r##"<cfloop from="1" to="3" index="i"><cfdocument format="pdf" name="d">x<cfbreak></cfdocument></cfloop><cfoutput>after:#i#:#isDefined("d")#</cfoutput>"##);
    assert_eq!(out, "after:1:false");
}

#[test]
fn return_from_a_tag_body_restores_the_page_output() {
    let out = run(r##"<cfscript>
    function early() {
        document format="pdf" name="d" { writeOutput( "lost" ); return "returned"; }
        return "not reached";
    }
    writeOutput( early() & "|after" );
    </cfscript>"##);
    assert_eq!(out, "returned|after");
}

#[test]
fn a_throw_inside_a_tag_body_restores_the_page_output() {
    let out = run(r##"<cfscript>
    writeOutput( "a" );
    try {
        document format="pdf" name="d" { writeOutput( "lost" ); throw( message = "inner" ); }
    } catch ( any e ) {
        writeOutput( "|caught:" & e.message );
    }
    writeOutput( "|b" );
    // And the next tag still works: no stale entry is left on the tag stack.
    pdf action="merge" name="m" { pdfparam source="ok"; }
    writeOutput( "|" & m );
    </cfscript>"##);
    assert_eq!(out, "a|caught:inner|b|merge:ok");
}

// ---------------------------------------------------------------------------
// Compiled code does not depend on what is loaded
// ---------------------------------------------------------------------------

#[test]
fn bytecode_compiled_without_the_extension_runs_once_it_is_loaded() {
    let source = r##"<cfscript>pdf action="merge" name="out" { pdfparam source="c"; } writeOutput( out );</cfscript>"##;
    // One compilation, as the bytecode cache would keep it.
    let program = compile(source);
    let without = run_program(program.clone(), source, None);
    assert!(without.contains("Tag <cfpdf> is not implemented"), "{without}");
    let m = load();
    assert_eq!(run_program(program, source, Some(&m)), "merge:c");
}

// ---------------------------------------------------------------------------
// Shaping the HTTP response
// ---------------------------------------------------------------------------

/// What a run left on the response: status, headers, content type, body.
struct Sent {
    status: Option<(u16, String)>,
    headers: Vec<(String, String)>,
    content_type: Option<String>,
    body: Option<CfmlValue>,
    output: String,
}

fn send(source: &str) -> Sent {
    let m = load();
    let mut vm = vm_for(compile(source), source, Some(&m));
    let output = match vm.execute_with_lifecycle() {
        Ok(_) => vm.output_buffer.trim().to_string(),
        Err(e) => format!("ERROR: {} || {}", e.message, vm.output_buffer.trim()),
    };
    Sent {
        status: vm.response_status.take(),
        headers: std::mem::take(&mut vm.response_headers),
        content_type: vm.response_content_type.take(),
        body: vm.response_body.take(),
        output,
    }
}

#[test]
fn a_handler_can_replace_the_response_with_a_document() {
    let sent = send(
        r##"<cfoutput>page text<cfdocument format="pdf">A<cfdocumentitem type="pagebreak"/>B</cfdocument></cfoutput><cfheader name="X-After" value="ran">"##,
    );
    // A body ends the request, as `<cfcontent variable=…>` does on Lucee.
    assert!(!sent.headers.iter().any(|(n, _)| n == "X-After"), "{:?}", sent.headers);
    assert!(!sent.output.starts_with("ERROR"), "{}", sent.output);
    assert_eq!(sent.status, Some((201, "Made".to_string())));
    assert_eq!(sent.content_type.as_deref(), Some("application/pdf"));
    assert!(sent
        .headers
        .iter()
        .any(|(n, v)| n == "Content-Disposition" && v == "inline; filename=\"doc.pdf\""));
    match sent.body {
        Some(CfmlValue::Binary(bytes)) => {
            assert_eq!(&bytes[..], b"%PDF-body=AB;pagebreak@1(-)")
        }
        other => panic!("expected a binary body, got {:?}", other),
    }
}

#[test]
fn a_refused_response_header_applies_nothing_and_is_catchable() {
    let sent = send(
        r##"<cfscript>
        try {
            document format="pdf" disposition="inline#chr(13)##chr(10)#X-Injected: 1" { writeOutput( "A" ); }
        } catch ( any e ) {
            writeOutput( "raised|" & e.message );
        }
        </cfscript>"##,
    );
    assert!(sent.output.starts_with("raised|"), "{}", sent.output);
    assert!(sent.output.contains("Content-Disposition"), "{}", sent.output);
    assert_eq!(sent.status, None, "nothing may be applied once one part is refused");
    assert_eq!(sent.content_type, None);
    assert!(sent.body.is_none());
    assert!(sent.headers.is_empty(), "{:?}", sent.headers);
}

// ---------------------------------------------------------------------------
// Start hooks and repeated bodies
// ---------------------------------------------------------------------------

#[test]
fn a_start_hook_sets_what_the_body_reads_and_the_body_repeats() {
    let out = run(r##"<cfreport times="3"><cfoutput>p#cfrepeat.n#</cfoutput></cfreport>
<cfoutput>/starts=#starts#</cfoutput>"##);
    assert_eq!(out, "p1|p2|p3#0\n/starts=1", "the start hook runs once, the body three times");
}

#[test]
fn a_repeated_body_still_sees_its_tag_in_getbasetaglist() {
    // The tag is an ancestor of its body on every pass, not only the first: it
    // leaves the base-tag stack while its handler runs and has to be put back
    // when the handler asks for another pass.
    let out = run(r##"<cfreport times="3"><cfoutput>[#getBaseTagList()#]</cfoutput></cfreport>
<cfoutput>/after=[#getBaseTagList()#]</cfoutput>"##);
    assert_eq!(out, "[CFREPORT]|[CFREPORT]|[CFREPORT]#0\n/after=[]");
}

#[test]
fn every_syntax_repeats_and_writes_back_only_the_last_pass() {
    let out = run(r##"<cfscript>
    report times=2 name="a" { writeOutput( "s" & cfrepeat.n ); }
    cfreport( times=2, name="b" ) { writeOutput( "f" & cfrepeat.n ); }
    writeOutput( a & "/" & b );
    </cfscript>"##);
    assert_eq!(out, "s1|s2#0/f1|f2#0");
}

#[test]
fn locals_written_in_a_repeated_body_carry_across_passes() {
    let out = run(r##"<cfscript>
    function f() {
        var total = 0;
        report times=4 name="local.r" { total += cfrepeat.n; }
        return total & ":" & local.r;
    }
    writeOutput( f() );
    </cfscript>"##);
    assert_eq!(out, "10:|||#0");
}

#[test]
fn each_pass_gets_only_its_own_children() {
    let out = run(r##"<cfreport times="3" name="r"><cfreportparam></cfreport><cfoutput>#r#</cfoutput>"##);
    assert_eq!(out, "||#1", "the last pass saw one child, not three");
}

#[test]
fn a_repeating_child_is_recorded_once_with_its_last_pass() {
    let out = run(r##"<cfdocument name="d">A<cfpagerepeat times="2">h<cfoutput>#cfrepeat.n#</cfoutput></cfpagerepeat>B</cfdocument><cfoutput>#d#</cfoutput>"##);
    // The child writes its passes into the document body where it stands.
    assert_eq!(out, "body=Ah1|h2#0B;pagerepeat@1(h2)");
}

#[test]
fn a_repeating_body_nests_inside_another() {
    let out = run(r##"<cfreport times="2" name="outer"><cfoutput>[</cfoutput><cfreport times="2" name="inner"><cfoutput>#cfrepeat.n#</cfoutput></cfreport><cfoutput>#inner#]</cfoutput></cfreport><cfoutput>#outer#</cfoutput>"##);
    // The inner start hook resets cfrepeat, so the outer reads the inner's n.
    assert_eq!(out, "[1|2#0]|[1|2#0]#0");
}

#[test]
fn break_out_of_a_repeating_body_abandons_the_tag() {
    let out = run(r##"<cfloop from="1" to="1" index="i">before<cfreport times="5"><cfif cfrepeat.n eq 2><cfbreak></cfif>x</cfreport></cfloop>after"##);
    assert_eq!(out, "beforeafter");
}

#[test]
fn a_failing_start_hook_aborts_before_the_body() {
    let out = catching(r##"
        writeOutput( "a" );
        report times=2 fail=true { writeOutput( "never" ); }
    "##);
    assert_eq!(out, "araised|start refused");
}

#[test]
fn repeating_a_bodiless_tag_is_refused() {
    let out = catching(r##"schedule action="run";"##);
    assert!(out.starts_with("raised|") && out.contains("repeat_body()"), "{out}");
}
