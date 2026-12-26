<cfscript>
// tagContext entries: `type`, `codePrintPlain` / `codePrintHTML`, and one frame per
// template entered by cfinclude / cfmodule / a custom tag (the call site follows the
// callee). The shape was read off Lucee 7.1.2.191 and holds on both engines.
nl = chr(10);

function base( path ) {
    return listLast( replace( path, "\", "/", "all" ), "/" );
}
function newlines( s ) {
    return len( s ) - len( replace( s, nl, "", "all" ) );
}

suiteBegin( "tagContext frames, type and codePrint" );

// --- an error at this template's top level ---
try {
    x = 1 / 0;
} catch ( any e ) {
    tc = e.tagContext;
    assert( "top level: first frame is this template", base( tc[ 1 ].template ), "test_tagcontext_frames.cfm" );
    assert( "type is cfml", tc[ 1 ].type, "cfml" );
    assertTrue( "codePrintPlain shows the failing line", find( tc[ 1 ].line & ": " & "    x = 1 / 0;" & nl, tc[ 1 ].codePrintPlain ) > 0 );
    assert( "codePrintPlain is the line and two either side", newlines( tc[ 1 ].codePrintPlain ), 5 );
    assertTrue( "codePrintHTML bolds the failing line", find( "<b>" & tc[ 1 ].line & ": ", tc[ 1 ].codePrintHTML ) > 0 );
}

// --- cfinclude: the included template, then the call site ---
try {
    include "tagcontext_frames/call_include.cfm";
} catch ( any e ) {
    tc = e.tagContext;
    assert( "include: callee template", base( tc[ 1 ].template ), "fail_line2.cfm" );
    assert( "include: callee line", tc[ 1 ].line, 2 );
    assert( "include: call site template", base( tc[ 2 ].template ), "call_include.cfm" );
    assert( "include: call site line", tc[ 2 ].line, 2 );
    assert( "include: then the including page", base( tc[ 3 ].template ), "test_tagcontext_frames.cfm" );
    assert(
        "include: codePrintPlain of the callee",
        tc[ 1 ].codePrintPlain,
        "1: <cfset ok = 1>" & nl & "2: <cfset bad = 1 / 0>" & nl & "3: <cfset after = 2>" & nl
    );
    assert(
        "include: codePrintHTML of the callee",
        tc[ 1 ].codePrintHTML,
        "1: &lt;cfset&nbsp;ok&nbsp;=&nbsp;1&gt;<br>" & nl
            & "<b>2: &lt;cfset&nbsp;bad&nbsp;=&nbsp;1&nbsp;/&nbsp;0&gt;</b><br>" & nl
            & "3: &lt;cfset&nbsp;after&nbsp;=&nbsp;2&gt;<br>" & nl
    );
    assertTrue( "include: call site excerpt shows the cfinclude", find( '<cfinclude template="fail_line2.cfm">', tc[ 2 ].codePrintPlain ) > 0 );
    assert( "include: type on every frame", tc[ 2 ].type & "," & tc[ 3 ].type, "cfml,cfml" );
}

// --- a custom tag (<cf_boom> runs boom.cfm) ---
try {
    include "tagcontext_frames/call_customtag.cfm";
} catch ( any e ) {
    tc = e.tagContext;
    assert( "custom tag: the tag's template", base( tc[ 1 ].template ), "boom.cfm" );
    assert( "custom tag: its failing line", tc[ 1 ].line, 2 );
    assert( "custom tag: the call site", base( tc[ 2 ].template ), "call_customtag.cfm" );
    assert( "custom tag: call site line", tc[ 2 ].line, 2 );
    assertTrue( "custom tag: call site excerpt shows the tag", find( "<cf_boom>", tc[ 2 ].codePrintPlain ) > 0 );
}

// --- cfmodule ---
try {
    include "tagcontext_frames/call_module.cfm";
} catch ( any e ) {
    tc = e.tagContext;
    assert( "cfmodule: the module's template", base( tc[ 1 ].template ), "boom.cfm" );
    assert( "cfmodule: its failing line", tc[ 1 ].line, 2 );
    assert( "cfmodule: the call site", base( tc[ 2 ].template ), "call_module.cfm" );
    assert( "cfmodule: call site line", tc[ 2 ].line, 2 );
}

// --- a UDF called from a tag template: the function, then its caller, in one file ---
try {
    include "tagcontext_frames/call_udf.cfm";
} catch ( any e ) {
    tc = e.tagContext;
    assert( "udf: throw site", base( tc[ 1 ].template ) & ":" & tc[ 1 ].line, "call_udf.cfm:3" );
    assert( "udf: call site", base( tc[ 2 ].template ) & ":" & tc[ 2 ].line, "call_udf.cfm:6" );
    assert( "udf: then the including page", base( tc[ 3 ].template ), "test_tagcontext_frames.cfm" );
}

// --- a cfinclude made from inside a function: the function's frame is at the include line ---
try {
    include "tagcontext_frames/call_include_in_udf.cfm";
} catch ( any e ) {
    tc = e.tagContext;
    assert( "include in udf: callee", base( tc[ 1 ].template ) & ":" & tc[ 1 ].line, "fail_line2.cfm:2" );
    assert( "include in udf: the function at its include line", base( tc[ 2 ].template ) & ":" & tc[ 2 ].line, "call_include_in_udf.cfm:3" );
    assert( "include in udf: the function's caller", base( tc[ 3 ].template ) & ":" & tc[ 3 ].line, "call_include_in_udf.cfm:6" );
    assert( "include in udf: then the including page", base( tc[ 4 ].template ), "test_tagcontext_frames.cfm" );
}

// --- the frames are the same when the error is read after the stack has unwound ---
function throwsThroughInclude() {
    include "tagcontext_frames/call_include.cfm";
}
try {
    throwsThroughInclude();
} catch ( any e ) {
    tc = e.tagContext;
    assert( "unwound: callee first", base( tc[ 1 ].template ) & ":" & tc[ 1 ].line, "fail_line2.cfm:2" );
    assert( "unwound: call site second", base( tc[ 2 ].template ) & ":" & tc[ 2 ].line, "call_include.cfm:2" );
}

suiteEnd();
</cfscript>
