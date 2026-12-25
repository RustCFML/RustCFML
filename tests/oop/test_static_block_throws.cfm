<cfscript>
// A `static { }` block that throws. Lucee (measured on 7.1.2.191): the error is
// the blocks own (type/message/detail intact, not wrapped) and it is raised from
// whatever FIRST loads the class (`new`, createObject without init,
// getComponentMetaData, Cls::sf()). The class then counts as initialised: the
// next load succeeds, the block never re-runs, what the block assigned before it
// threw stays in the static scope, and no pseudo-constructor ran for the failed
// load. A child whose parents block throws raises the parents error on its own
// first load; the childs block has not run yet and runs on the next load.
//
// A static scope outlives the request (serve mode keeps it across requests), so
// every run writes its fixtures into a fresh directory: a class that is brand new
// is the only way to see "first load" twice. A fresh directory is not enough on
// Lucee: it remembers a class whose static block failed by its SOURCE and skips
// the block when it sees identical source again, so every fixture also starts
// with a comment holding this run's marker, which makes its source unique.
suiteBegin("static block that throws");

stt_ns = "stthrow" & replace( createUUID(), "-", "", "all" );
stt_dir = getDirectoryFromPath( getCurrentTemplatePath() ) & stt_ns & "/";
stt_dot = "oop." & stt_ns & ".";
directoryCreate( stt_dir );

stt_write = function( required string name, required string body ) {
    var src = replace( replace( body, "@NS@", stt_ns, "all" ), "@DOT@", stt_dot, "all" );
    // A CFC starts with a script comment, a template with a tag comment.
    var marker = ( left( src, 1 ) == "<" ) ? "<!--- run " & stt_ns & " --->" & chr( 10 ) : "// run " & stt_ns & chr( 10 );
    fileWrite( stt_dir & name, marker & src );
};

stt_write( "Boom.cfc", 'component {
    request.stlog.append( "Boom pseudo-ctor" );
    static {
        request.stlog.append( "Boom static" );
        static.before1 = 1;
        before2 = 2;
        throw( type = "probe.boom", message = "static block failed", detail = "the detail" );
        after1 = 3;
    }
    function run() { return 1; }
    function peek() {
        return ( structKeyExists( static, "before1" ) ? static.before1 : "-" )
            & "|" & ( structKeyExists( static, "before2" ) ? static.before2 : "-" )
            & "|" & ( structKeyExists( static, "after1" ) ? "A" : "-" );
    }
}' );
stt_write( "Parent.cfc", 'component {
    static {
        request.stlog.append( "Parent static" );
        throw( type = "probe.pboom", message = "parent static failed" );
    }
    function run() { return 1; }
}' );
stt_write( "Meta.cfc", 'component {
    static { request.stlog.append( "Meta static" ); throw( type = "probe.m", message = "meta static failed" ); }
    function run() { return 1; }
}' );
stt_write( "Create.cfc", 'component {
    static { request.stlog.append( "Create static" ); throw( type = "probe.c", message = "create static failed" ); }
    function init() { request.stlog.append( "Create init" ); return this; }
}' );
stt_write( "Sf.cfc", 'component {
    static { request.stlog.append( "Sf static" ); throw( type = "probe.s", message = "sf static failed" ); }
    static function sf() { return "sf"; }
}' );
stt_write( "AfterNew.cfc", 'component {
    static { request.stlog.append( "AfterNew static" ); throw( type = "probe.a", message = "afternew static failed" ); }
    static function sf() { return "sf"; }
}' );
stt_write( "Sf2.cfc", 'component {
    static { request.stlog.append( "Sf2 static" ); throw( type = "probe.s2", message = "sf2 static failed" ); }
    static function sf() { return "sf"; }
}' );
// Cls::m() inside try/catch/finally of the SAME frame: the error must reach that catch.
stt_write( "sftry.cfm", chr( 60 ) & 'cfscript>
request.sfCaught = "none"; request.sfFinally = false; request.sfAfter = false;
try { request.sfVal = @DOT@Sf2::sf(); }
catch ( any e ) { request.sfCaught = e.type & "|" & e.message; }
finally { request.sfFinally = true; }
request.sfAfter = true;
' & chr( 60 ) & '/cfscript>' );
stt_write( "sfdrv.cfm", chr( 60 ) & 'cfset request.sfResult = @DOT@Sf::sf()>' );
stt_write( "sfafter.cfm", chr( 60 ) & 'cfset request.sfResult = @DOT@AfterNew::sf()>' );

request.stlog = [];
// Runs fn; returns "OK" or "type|message|detail" of what it threw.
stt_try = function( required fn ) {
    try { fn(); return "OK"; }
    catch ( any e ) { return e.type & "|" & e.message & "|" & e.detail; }
};
stt_count = function( required string needle ) {
    var n = 0;
    for ( var l in request.stlog ) { if ( l == needle ) n++; }
    return n;
};

try {

// --- new: first throws the own error of the block, the rest succeed -------------
assert( "new ##1: the error of the block, unwrapped", stt_try( function() { new "#stt_dot#Boom"(); } ), "probe.boom|static block failed|the detail" );
assert( "block ran once", stt_count( "Boom static" ), 1 );
assert( "no pseudo-constructor on the failed load", stt_count( "Boom pseudo-ctor" ), 0 );
assert( "new ##2 succeeds", stt_try( function() { new "#stt_dot#Boom"(); } ), "OK" );
assert( "new ##3 succeeds", stt_try( function() { new "#stt_dot#Boom"(); } ), "OK" );
assert( "block did not re-run", stt_count( "Boom static" ), 1 );
assert( "pseudo-constructor ran for each successful new", stt_count( "Boom pseudo-ctor" ), 2 );
stt_b = new "#stt_dot#Boom"();
assert( "instance works", stt_b.run(), 1 );
assert( "static scope keeps what the block set before it threw (scoped, unscoped; not after)", stt_b.peek(), "1|2|-" );

// --- catchable by the declared type ----------------------------------------
stt_caught = "none";
try { new "#stt_dot#Parent"(); } catch ( probe.pboom e ) { stt_caught = "typed:" & e.message; } catch ( any e ) { stt_caught = "any:" & e.type; }
assert( "catch by the error type the block threw", stt_caught, "typed:parent static failed" );

// --- child of a parent whose block throws ----------------------------------
stt_write( "Parent2.cfc", 'component {
    static {
        request.stlog.append( "Parent2 static" );
        throw( type = "probe.pboom", message = "parent2 static failed" );
    }
    function run() { return 1; }
}' );
stt_write( "Child2.cfc", 'component extends="Parent2" {
    static {
        request.stlog.append( "Child2 static" );
        cs = 1;
    }
    function runChild() { return 2; }
}' );
assert( "child ##1 raises the parent's error", stt_try( function() { new "#stt_dot#Child2"(); } ), "probe.pboom|parent2 static failed|" );
assert( "parent's block ran, child's did not (yet)", stt_count( "Parent2 static" ) & "/" & stt_count( "Child2 static" ), "1/0" );
assert( "child ##2 succeeds", stt_try( function() { new "#stt_dot#Child2"(); } ), "OK" );
assert( "child's block ran on the second load, parent's did not re-run", stt_count( "Parent2 static" ) & "/" & stt_count( "Child2 static" ), "1/1" );
assert( "child instance works, inherits the parent", new "#stt_dot#Child2"().run() & new "#stt_dot#Child2"().runChild(), "12" );
assert( "parent itself loads after its child did", stt_try( function() { new "#stt_dot#Parent2"(); } ), "OK" );
assert( "parent's block still ran only once", stt_count( "Parent2 static" ), 1 );

// --- the other things that load a class ------------------------------------
assert( "getComponentMetaData ##1 raises", stt_try( function() { getComponentMetaData( "#stt_dot#Meta" ); } ), "probe.m|meta static failed|" );
assert( "getComponentMetaData ##2 succeeds", stt_try( function() { getComponentMetaData( "#stt_dot#Meta" ); } ), "OK" );
assert( "new after the metadata load succeeds", stt_try( function() { new "#stt_dot#Meta"(); } ), "OK" );
assert( "Meta block ran once", stt_count( "Meta static" ), 1 );

assert( "createObject (no init) ##1 raises", stt_try( function() { createObject( "component", "#stt_dot#Create" ); } ), "probe.c|create static failed|" );
assert( "createObject (no init) ##2 succeeds", stt_try( function() { createObject( "component", "#stt_dot#Create" ); } ), "OK" );
assert( "init() was not called by createObject", stt_count( "Create init" ), 0 );
assert( "createObject().init() works", stt_try( function() { createObject( "component", "#stt_dot#Create" ).init(); } ), "OK" );
assert( "init() ran once", stt_count( "Create init" ), 1 );

assert( "Cls::sf() ##1 raises", stt_try( function() { include "#stt_ns#/sfdrv.cfm"; } ), "probe.s|sf static failed|" );
assert( "Cls::sf() ##2 succeeds", stt_try( function() { include "#stt_ns#/sfdrv.cfm"; } ), "OK" );
assert( "Cls::sf() returns", request.sfResult, "sf" );
assert( "Sf block ran once", stt_count( "Sf static" ), 1 );

assert( "new raises first", stt_try( function() { new "#stt_dot#AfterNew"(); } ), "probe.a|afternew static failed|" );
assert( "Cls::sf() after the failed new succeeds", stt_try( function() { include "#stt_ns#/sfafter.cfm"; } ), "OK" );
assert( "AfterNew block ran once", stt_count( "AfterNew static" ), 1 );

include "#stt_ns#/sftry.cfm";
assert( "Cls::sf() raises into a try/catch in the same frame", request.sfCaught, "probe.s2|sf2 static failed" );
assert( "finally ran for it", request.sfFinally, true );
assert( "execution continued after the try", request.sfAfter, true );

} finally {
    directoryDelete( stt_dir, true );
}
suiteEnd();
</cfscript>
