//! Tag front-end behaviour that was measured on Lucee 7.1.2 and had drifted:
//! the end-tag search ignoring strings, comments and script bodies (25), a
//! `list=` value mixing text and `#expr#` (32), `<cfthread action="terminate">`
//! with no name (36), and a `<cffunction>` declared inside `<cfoutput>` (38).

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
    let ast = match tag_ast::program_from_source(source, "index.cfm") {
        Ok(a) => a,
        Err(e) => return format!("COMPILE ERROR: {e}"),
    };
    let program = CfmlCompiler::new().compile(ast);
    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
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
    vm.server_state = Some(ServerState::with_production(false));
    if let Err(e) = vm.execute_with_lifecycle() {
        return format!("RUNTIME ERROR: {}", e.message);
    }
    vm.output_buffer.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn an_end_tag_search_ignores_tags_inside_strings() {
    assert_eq!(
        run("<cfset s=\"\"><cfloop from='1' to='2' index='i'><cfset s='<cfloop'></cfloop><cfoutput>#htmlEditFormat(s)#</cfoutput>"),
        "&lt;cfloop"
    );
    assert_eq!(
        run("<cfset s=\"\"><cfloop from='1' to='2' index='i'><cfset s='</cfloop>'></cfloop><cfoutput>#htmlEditFormat(s)#</cfoutput>"),
        "&lt;/cfloop&gt;"
    );
    assert_eq!(
        run("<cffunction name=\"g\"><cfset var s = '</cffunction>'><cfreturn s></cffunction><cfoutput>#htmlEditFormat(g())#</cfoutput>"),
        "&lt;/cffunction&gt;"
    );
}

#[test]
fn an_end_tag_search_ignores_tags_in_script_comments_and_strings() {
    assert_eq!(
        run("<cfset n=0><cfloop from='1' to='2' index='i'><cfscript>\n// a comment mentioning </cfloop> and <cfloop\nn++;\n</cfscript></cfloop><cfoutput>n=#n#</cfoutput>"),
        "n=2"
    );
    assert_eq!(
        run("<cfset n=0><cfloop from='1' to='2' index='i'><cfscript>/* </cfloop> */ s = \"</cfloop>\"; n++;</cfscript></cfloop><cfoutput>n=#n#</cfoutput>"),
        "n=2"
    );
    assert_eq!(
        run("<cfscript>function f(){ var s = \"<cffunction\"; return s; } writeOutput(f());</cfscript><cffunction name=\"g\"><cfreturn 1></cffunction><cfoutput>#g()#</cfoutput>"),
        "<cffunction1"
    );
}

#[test]
fn an_end_tag_search_still_ignores_cfml_comments() {
    assert_eq!(
        run("<cfset n=0><cfloop from='1' to='2' index='i'><!--- a comment with <cfloop and </cfloop> ---><cfset n++></cfloop><cfoutput>n=#n#</cfoutput>"),
        "n=2"
    );
}

#[test]
fn a_list_value_mixing_text_and_an_expression_is_interpolated() {
    assert_eq!(
        run("<cfset ids=\"1,2\"><cfoutput><cfloop list='#ids#,0' index='i'>[#i#]</cfloop></cfoutput>"),
        "[1][2][0]"
    );
    assert_eq!(run("<cfset ids=\"1,2\"><cfoutput><cfloop list='#ids#' index='i'>[#i#]</cfloop></cfoutput>"), "[1][2]");
    assert_eq!(run("<cfoutput><cfloop list='a|b' delimiters='|' index='i'>[#i#]</cfloop></cfoutput>"), "[a][b]");
}

#[test]
fn terminating_a_thread_without_a_name_is_an_error() {
    // Lucee 7.1.2; it used to target a thread called thread1.
    let msg = "Attribute [name] for tag [thread] is required if attribute action has the value [terminate]";
    assert_eq!(
        run("<cftry><cfthread action=\"terminate\"><cfoutput>no error</cfoutput><cfcatch><cfoutput>#cfcatch.message#</cfoutput></cfcatch></cftry>"),
        msg
    );
}

#[test]
fn a_function_declared_inside_cfoutput_interpolates_its_body() {
    assert_eq!(run("<cfoutput><cffunction name=\"f\">#1+1#</cffunction>f38 [#f()#]</cfoutput>"), "f38 [2]");
    // An explicit output="false" still suppresses what the body writes.
    assert_eq!(run("<cfoutput><cffunction name=\"f\" output=\"false\">#1+1#</cffunction>f38b [#f()#]</cfoutput>"), "f38b []");
}

/// Lucee skips the body of a `<cfthread action="join">` that has one, and the
/// body's own end tag closes it; a join with no end tag of its own leaves the
/// end tag to the thread around it. Either way the thread that holds the join
/// is built, and what follows it is built where it stands. (Compiled, not run:
/// the test VM has no thread support to join.)
#[test]
fn a_join_inside_a_thread_body_does_not_claim_the_threads_end_tag() {
    let compiled = |src: &str| format!("{:?}", tag_ast::program_from_source(src, "index.cfm").expect("compiles"));
    let runs = |dump: &str| dump.matches("__cfthread_run").count();
    // The join has a body and its own end tag; `after` belongs to the thread.
    let own_end = compiled("<cfthread name=\"a\"><cfset sleep(10)></cfthread><cfthread name=\"t\"><cfthread action=\"join\" name=\"a\"><cfset request.done=1></cfthread><cfset request.after=1></cfthread><cfset request.page=1>");
    assert_eq!(runs(&own_end), 2, "{own_end}");
    assert!(own_end.contains("after") && own_end.contains("page"));
    // The join has no end tag of its own: the one end tag is the thread's.
    let shared_end = compiled("<cfthread name=\"a\"><cfset sleep(10)></cfthread><cfthread name=\"t\"><cfthread action=\"join\" name=\"a\"><cfset request.done=1></cfthread><cfset request.page=1>");
    assert_eq!(runs(&shared_end), 2, "{shared_end}");
    assert!(shared_end.contains("done") && shared_end.contains("page"));
    let self_closed = compiled("<cfthread name=\"a\"><cfset sleep(10)></cfthread><cfthread name=\"t\"><cfthread action=\"join\" name=\"a\"/><cfset request.done=1></cfthread>");
    assert_eq!(runs(&self_closed), 2);
}
