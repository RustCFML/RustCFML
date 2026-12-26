<cfscript>
// pagePoolClear() (Lucee BIF) drops the compiled-page cache so the next
// include / new / createObject re-reads the source. Observable test: a template and two
// components are loaded, REWRITTEN WITH THE SAME LENGTH AND THE SAME mtime (pinned with
// `touch -d`, so a size+mtime freshness check cannot see the change), then
// pagePoolClear() is called and the new content must be served.
//
// Lucee 7.1.2.191 (default inspectTemplate=auto) already serves the new content WITHOUT
// pagePoolClear (printed as `info` lines, not asserted); it cannot be switched to
// `never` per application (Lucee 7.1.2.191: `this.inspectTemplate` is not a recognised setting), so the asserted contract is "after pagePoolClear,
// the rewritten source is what runs". Needs the `touch` binary, else skipped.
suiteBegin( "pagePoolClear()" );
function chk( label, got, expected ) { assert( label, serializeJSON( got ), serializeJSON( expected ) ); }
function safe( fn ) { try { return fn(); } catch ( any e ) { return "EXC: " & e.message; } }

// One fresh folder per run: a long-lived server (Lucee, or a warm --serve) keeps the compiled pages of an
// earlier run of this suite by path, and these files are pinned to one size and one mtime. The folder is
// removed again at the end.
ppNs = "pagepool_tmp_" & replace( createUUID(), "-", "", "all" );
d = getDirectoryFromPath( getCurrentTemplatePath() ) & "fixtures/" & ppNs & "/";
function put( f, txt ) {
    fileWrite( d & f, txt );
    cfexecute( name="touch", arguments=[ "-d", "2020-01-01 00:00:00", d & f ], timeout=10 );
}
// <cfoutput> in the template: an earlier suite in the full runner can leave enableCFOutputOnly on.
function inc() { savecontent variable="local.r" { include "fixtures/#ppNs#/inc.cfm"; } return trim( local.r ); }
function lateInc() { savecontent variable="local.r" { include "fixtures/#ppNs#/late.cfm"; } return trim( local.r ); }
function staticSrc( v ) { return 'component { static { static.x = "#v#"; } public string function sv() { return static.x; } }'; }
function cfcSrc( v ) { return 'component { public string function v() { return "#v#"; } }'; }

hasTouch = true;
try { cfexecute( name="touch", arguments=[ "--version" ], variable="tv", timeout=10 ); } catch ( any e ) { hasTouch = false; }
if ( !hasTouch ) {
    assertTrue( "SKIP: the touch binary is not available", true );
} else {
    if ( directoryExists( d ) ) directoryDelete( d, true );
    directoryCreate( d );
    // The files below are pinned to one size and one mtime, which the freshness check cannot tell apart from
    // the previous request's copies: in a long-lived server (warm `--serve`) the pool still holds what an earlier
    // run of this suite left, so start from an empty one.
    pagePoolClear();
    try {
        // --- the function exists and returns without error
        put( "inc.cfm", "<cfoutput>v1</cfoutput>" );
        chk( "include loads v1", safe( inc ), "v1" );
        chk( "include (cached) v1 again", safe( inc ), "v1" );
        put( "C.cfc", cfcSrc( "v1" ) );
        put( "D.cfc", cfcSrc( "v1" ) );
        chk( "new C() v1", safe( function() { return createObject( "component", "fixtures." & ppNs & ".C" ).v(); } ), "v1" );
        chk( "createObject D v1", safe( function() { return createObject( "component", "fixtures." & ppNs & ".D" ).v(); } ), "v1" );

        // --- rewrite: same length, same mtime
        put( "inc.cfm", "<cfoutput>v2</cfoutput>" );
        put( "C.cfc", cfcSrc( "v2" ) );
        put( "D.cfc", cfcSrc( "v2" ) );
        writeOutput( "info include WITHOUT pagePoolClear: " & safe( inc ) & chr(10) );
        writeOutput( "info new C() WITHOUT pagePoolClear: " & safe( function() { return createObject( "component", "fixtures." & ppNs & ".C" ).v(); } ) & chr(10) );

        // Lucee returns true
        chk( "pagePoolClear() returns true", safe( function() { return pagePoolClear(); } ), true );

        chk( "include serves v2 after pagePoolClear", safe( inc ), "v2" );
        chk( "new C() serves v2 after pagePoolClear", safe( function() { return createObject( "component", "fixtures." & ppNs & ".C" ).v(); } ), "v2" );
        chk( "createObject D serves v2 after pagePoolClear", safe( function() { return createObject( "component", "fixtures." & ppNs & ".D" ).v(); } ), "v2" );

        // --- a second rewrite + clear cycle
        put( "inc.cfm", "<cfoutput>v3</cfoutput>" );
        put( "C.cfc", cfcSrc( "v3" ) );
        safe( function() { return pagePoolClear(); } );
        chk( "second cycle: include v3", safe( inc ), "v3" );
        chk( "second cycle: new C() v3", safe( function() { return createObject( "component", "fixtures." & ppNs & ".C" ).v(); } ), "v3" );

        // --- a path that was missing when it was first probed is found after the clear (--production keeps a
        // cached "absent" answer for an include / cfmodule path until something retires it)
        chk( "late.cfm is missing at first", safe( function() { return "ok:" & lateInc(); } ) contains "EXC:", true );
        put( "late.cfm", "<cfoutput>late</cfoutput>" );
        safe( function() { return pagePoolClear(); } );
        chk( "include of a file created after a failed include finds it after pagePoolClear", safe( lateInc ), "late" );

        // --- a component's static scope is rebuilt from the new source, not kept from the old one
        put( "S.cfc", staticSrc( "s1" ) );
        chk( "static value s1", safe( function() { return createObject( "component", "fixtures." & ppNs & ".S" ).sv(); } ), "s1" );
        put( "S.cfc", staticSrc( "s2" ) );
        safe( function() { return pagePoolClear(); } );
        chk( "new S() sees the new static block after pagePoolClear", safe( function() { return createObject( "component", "fixtures." & ppNs & ".S" ).sv(); } ), "s2" );
        chk( "a second fresh instance sees it too", safe( function() { return new "fixtures.#ppNs#.S"().sv(); } ), "s2" );
    } finally {
        directoryDelete( d, true );
        pagePoolClear(); // leave no pinned-mtime page behind for the next request of this server
    }
}
suiteEnd();
</cfscript>
