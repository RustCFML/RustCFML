//! Tag front-end behaviour measured on Lucee 7.1.2 (review findings 23, 24, 26,
//! 27, 29, 30, 31, 33, 34, 35, 91, 92, 97, 98, 100): result variables named at
//! run time, comments closing at `--->`, a bodiless `<cfstoredproc>`, the
//! `<cfscript>` of a tag component read as its body, tag islands where the
//! walker did not look, bracketed loop variables, comments between the elements
//! of a tag, `<cfinvoke>` argument order, and a missing operand.

use std::collections::HashMap;
use std::sync::Arc;

use cfml_codegen::compiler::CfmlCompiler;
use cfml_common::dynamic::{CfmlStruct, CfmlValue, ValueMap};
use cfml_common::vfs::{EmbeddedFs, Vfs};
use cfml_compiler::tag_ast;
use cfml_stdlib::builtins::{get_builtin_functions, get_builtins};
use cfml_vm::{CfmlVirtualMachine, ServerState};

const ROOT: &str = "/app";

/// Run `source` as `/app/index.cfm` and return what it wrote, or the error text.
fn run(source: &str) -> String {
    run_files(source, &[])
}

/// `run`, with more files next to the page (`("c/C.cfc", source)`).
fn run_files(source: &str, more: &[(&str, &str)]) -> String {
    let ast = match tag_ast::program_from_source(source, "index.cfm") {
        Ok(a) => a,
        Err(e) => return format!("COMPILE ERROR: {e}"),
    };
    let program = CfmlCompiler::new().compile(ast);
    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    files.insert("index.cfm".into(), source.as_bytes().to_vec());
    for (path, text) in more {
        files.insert((*path).to_string(), text.as_bytes().to_vec());
    }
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
    vm.server_state = Some(ServerState::with_production(false));
    if let Err(e) = vm.execute_with_lifecycle() {
        return format!("RUNTIME ERROR: {}", e.message);
    }
    vm.output_buffer.split_whitespace().collect::<Vec<_>>().join(" ")
}


// ---- 23, 35, 91: a result variable named at run time -----------------------

#[test]
fn a_result_variable_built_at_run_time_is_assigned_by_name() {
    // Lucee 7.1.2: `r_#i#` is the variable r_3; `#n#` the variable n names.
    assert_eq!(run("<cfset i=3><cfsavecontent variable=\"r_#i#\">zz</cfsavecontent><cfoutput>[#r_3#]</cfoutput>"), "[zz]");
    assert_eq!(
        run("<cfset n='data'><cfsavecontent variable='#n#'>v</cfsavecontent><cfoutput>[#n#][#data#]</cfoutput>"),
        "[data][v]"
    );
    // A struct key built from a variable; a scope path built from one.
    assert_eq!(
        run("<cfset key='a'><cfset parts={}><cfsavecontent variable='parts.#key#'>v</cfsavecontent><cfoutput>#structKeyList(parts)#</cfoutput>"),
        "a"
    );
    assert_eq!(
        run("<cfset x='y'><cfset y=1><cfsavecontent variable='variables.#x#'>v</cfsavecontent><cfoutput>[#x#][#y#]</cfoutput>"),
        "[y][v]"
    );
    // Inside a function, an unscoped name built at run time lands in `variables` (Lucee).
    assert_eq!(
        run("<cffunction name='g'><cfset i=4><cfsavecontent variable='r_#i#'>q</cfsavecontent><cfreturn structKeyExists(variables,'r_4')></cffunction><cfoutput>#g()#</cfoutput>"),
        "true"
    );
}

#[test]
fn a_var_declared_result_variable_still_compiles() {
    // Lucee refuses `variable="var x"`; the older lowering took it as a local declaration.
    assert_eq!(
        run("<cffunction name='f'><cfsavecontent variable='var x'>a</cfsavecontent><cfreturn x></cffunction><cfoutput>[#f()#]</cfoutput>"),
        "[a]"
    );
}

// ---- 24: a comment ends at `--->` -----------------------------------------

#[test]
fn a_cfml_comment_ends_at_three_dashes_and_a_bracket() {
    assert_eq!(
        run("<cffunction name='f'><!--- <!-- c --> </cffunction> ---><cfreturn 1></cffunction><cfoutput>[#f()#]</cfoutput>"),
        "[1]"
    );
    // The code after a `-->` inside the comment is still comment.
    assert_eq!(run("<!--- <!-- old --> <cfset leaked=1> ---><cfoutput>#isDefined('leaked')#</cfoutput>"), "false");
    for tag in ["cfloop from='1' to='1' index='i'", "cfsilent", "cflock name='l' timeout='1'", "cfsavecontent variable='s'"] {
        let name = tag.split(' ').next().unwrap();
        let src = format!("<{tag}><!--- <!-- c --> </{name}> ---><cfset request.k=1></{name}><cfoutput>#request.k#</cfoutput>");
        assert_eq!(run(&src), "1", "{src}");
    }
}

// ---- 26: <cfstoredproc> needs no end tag ----------------------------------

#[test]
fn a_bodiless_cfstoredproc_compiles() {
    assert_eq!(run("<cfif false><cfstoredproc procedure='p' datasource='d'/></cfif><cfoutput>ok</cfoutput>"), "ok");
    assert_eq!(run("<cfif false><cfstoredproc procedure='p' datasource='d'></cfif><cfoutput>ok</cfoutput>"), "ok");
}

// ---- 27: <cfscript> in a tag component is the component's body -------------

#[test]
fn a_cfscript_in_a_tag_component_declares_members() {
    let cfc = "<cfcomponent accessors=\"true\"><cfscript>\nproperty name='x';\nstatic { s = 7; }\n/** my hint */\nfunction f(){ return 1; }\n</cfscript></cfcomponent>";
    let page = "<cfscript>o = new C(); o.setX(5); h = ''; for (fn in getMetaData(o).functions) { if (fn.name == 'f') h = fn.hint; } writeOutput(o.getX() & '|' & arrayLen(getMetaData(o).properties) & '|' & h);</cfscript>";
    assert_eq!(run_files(page, &[("C.cfc", cfc)]), "5|1|my hint");
}

#[test]
fn a_final_function_in_a_tag_component_script_is_enforced() {
    let parent = "<cfcomponent><cfscript>final function g(){ return 1; }</cfscript></cfcomponent>";
    let child = "<cfcomponent extends=\"P\"><cfscript>function g(){ return 2; }</cfscript></cfcomponent>";
    let out = run_files("<cfscript>try { new K(); writeOutput('created'); } catch (any e) { writeOutput('refused'); }</cfscript>", &[("P.cfc", parent), ("K.cfc", child)]);
    assert_eq!(out, "refused");
}

// ---- 29, 30: tag islands ---------------------------------------------------

#[test]
fn a_tag_island_in_a_script_block_and_a_closure_argument_compiles() {
    assert_eq!(
        run("<cfscript>savecontent variable='x' {\n```\n<cfoutput>a</cfoutput>\n```\n}\nwriteOutput(x);</cfscript>"),
        "a"
    );
    assert_eq!(
        run("<cfscript>writeOutput(arrayMap([1], function(i){\n```<cfoutput>c</cfoutput>```\n}).len());</cfscript>"),
        "c1"
    );
    assert_eq!(
        run("<cfscript>f = (true) ? function(){\n```<cfoutput>t</cfoutput>```\n} : function(){}; f(); lock name='l' timeout='1' {\n```<cfoutput>l</cfoutput>```\n}</cfscript>"),
        "tl"
    );
    assert_eq!(
        run("<cfscript>(function(){\n```<cfoutput>i</cfoutput>```\n})();</cfscript>"),
        "i"
    );
}

#[test]
fn a_function_tag_island_in_a_script_interface_declares_the_function() {
    let iface = "interface {\n```\n<cffunction name='f'></cffunction>\n```\n}";
    let impl_ok = "component implements=\"I\" { function f(){ return 'f'; } }";
    let impl_bad = "component implements=\"I\" { function g(){ return 'g'; } }";
    assert_eq!(run_files("<cfscript>writeOutput(new C().f());</cfscript>", &[("I.cfc", iface), ("C.cfc", impl_ok)]), "f");
    // The interface declares f(): an implementer without it is refused.
    let out = run_files("<cfscript>new C();</cfscript>", &[("I.cfc", iface), ("C.cfc", impl_bad)]);
    assert!(out.contains("does not implement the function [f()]"), "{out}");
}

// ---- 31: a bracketed loop variable ----------------------------------------

#[test]
fn a_loop_variable_written_with_brackets_is_assigned_each_pass() {
    assert_eq!(
        run("<cfset request.k=''><cfloop list='a,b' index=\"request['k']\"><cfset request.z=request.k></cfloop><cfoutput>#request.k#</cfoutput>"),
        "b"
    );
    assert_eq!(
        run("<cfloop array='#[1,2]#' item=\"variables['y']\"></cfloop><cfoutput>#y#</cfoutput>"),
        "2"
    );
    assert_eq!(
        run("<cfset s={a=1,b=2}><cfset r=''><cfloop collection='#s#' item=\"variables['v']\" index=\"variables['k']\"><cfset r&=k&v></cfloop><cfoutput>#r#</cfoutput>"),
        "a1b2"
    );
    assert_eq!(
        run("<cfset q=queryNew('a','varchar',[['x'],['y']])><cfset r=''><cfloop query='q' index=\"request['row']\"><cfset r&=request.row.a></cfloop><cfoutput>#r#</cfoutput>"),
        "xy"
    );
}

// ---- 33, 92, 97: comments between the elements of a tag -------------------

#[test]
fn comments_are_skipped_where_the_tag_walker_looks_for_elements() {
    // 33: a commented-out nested <cfoutput> of a grouped tag.
    assert_eq!(
        run("<cfset q=queryNew('a','varchar',[['x'],['x'],['y']])><cfoutput query='q' group='a'><!--- <cfoutput>OLD</cfoutput> ---><cfoutput>#a#</cfoutput></cfoutput>"),
        "xxy"
    );
    // 92: a commented-out case, default case and argument are not declared.
    assert_eq!(
        run("<cfset a='a'><cfswitch expression='#a#'><!--- <cfcase value='a'>x</cfcase> ---><cfdefaultcase>D</cfdefaultcase></cfswitch>"),
        "D"
    );
    assert_eq!(
        run("<cfset a='b'><cfswitch expression='#a#'><cfcase value='a'>x</cfcase><!--- <cfdefaultcase>NO</cfdefaultcase> ---></cfswitch><cfoutput>-</cfoutput>"),
        "-"
    );
    assert_eq!(run("<cffunction name='g'><!--- <cfargument name='q' required='true'> ---><cfreturn 1></cffunction><cfoutput>#g()#</cfoutput>"), "1");
    // 97: a comment after whitespace between </cfcatch> and <cffinally>.
    assert_eq!(
        run("<cftry><cfset x=1><cfcatch type='any'>c</cfcatch> <!--- note ---> <cffinally><cfoutput>fin</cfoutput></cffinally></cftry>"),
        "fin"
    );
    assert_eq!(
        run("<cftry><cfthrow message='m'><cfcatch type='any'>c</cfcatch>\n<!--- one ---> <!--- two ---><cfcatch type='x'>d</cfcatch></cftry>"),
        "c"
    );
}

// ---- 98: the output context of <cflock> and <cfsilent> ----------------------

#[test]
fn cflock_and_cfsilent_inherit_the_output_context() {
    assert_eq!(run("<cfset x=5><cfoutput><cflock name='l' timeout='1'>#x#</cflock></cfoutput>"), "5");
    assert_eq!(run("<cfset x=5><cfoutput><cfsilent>#x#</cfsilent>[#x#]</cfoutput>"), "[5]");
}

// ---- 100: <cfinvoke> arguments in the order written ---------------------

#[test]
fn inline_cfinvoke_arguments_arrive_in_written_order() {
    let src = "<cffunction name='m'><cfreturn structKeyList(arguments)></cffunction><cfinvoke method='m' returnvariable='r' zeta='1' alpha='2' mid='3' beta='4' omega='5'><cfoutput>#r#</cfoutput>";
    for _ in 0..5 {
        assert_eq!(run(src).to_lowercase(), "zeta,alpha,mid,beta,omega");
    }
}

// ---- 34: a missing operand ---------------------------------------------

#[test]
fn a_missing_operand_does_not_compile() {
    for src in [
        "<cfset a=1><cfif a GT 0 &&>X<cfelse>Y</cfif>",
        "<cfif !>X</cfif>",
        "<cfset a=1><cfdump var='#a ||#'>",
        "<cfset a=1><cfset b = a + >",
        "<cfset a=1><cfoutput>#a +#</cfoutput>",
        "<cfscript>a = 1; b = a * ;</cfscript>",
    ] {
        let out = run(src);
        assert!(out.starts_with("COMPILE ERROR"), "{src} -> {out}");
    }
}
