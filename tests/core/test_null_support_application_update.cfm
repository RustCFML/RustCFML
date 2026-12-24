<cfscript>
suiteBegin( "nullSupport can be switched at runtime: application action=update / <cfapplication>" );

// `application action="update" nullSupport=...` and `<cfapplication nullSupport=...>`
// were accepted and ignored: only this.nullSupport (Application.cfc) took effect.
// Both values apply, from the call to the end of the request.
// Expectations taken from Lucee 7.1.2.191. The probe reports "<isDefined><ske>"
// for a variable assigned a null.

function nsUpdProbe() {
    a = javaCast( "null", "" );
    return ( isDefined( "a" ) ? "T" : "F" ) & ( structKeyExists( variables, "a" ) ? "T" : "F" );
}

// In-process, in the runner's own application (nullSupport false by default).
// Always restored, so the tests that follow run in the mode they expect.
assert( "default: a null assignment is not a defined variable", nsUpdProbe(), "FF" );
try {
    application action="update" nullSupport=true;
    assert( "action=update nullSupport=true applies", nsUpdProbe(), "TT" );
    application action="update" nullSupport=false;
    assert( "action=update nullSupport=false applies", nsUpdProbe(), "FF" );
} finally {
    application action="update" nullSupport=false;
}
assert( "restored", nsUpdProbe(), "FF" );

// Over HTTP, in fixture applications (nullSupport false, and true).
serverPort = structKeyExists( cgi, "server_port" ) ? trim( cgi.server_port ) : "";
if ( serverPort == "" || serverPort == "0" ) {
    assertTrue( "fixture-application cases skipped (no cgi.server_port; run over HTTP)", true );
} else {
    function nsUpdGet( path ) {
        http url="http://127.0.0.1:#serverPort#/tests/core/#path#" method="GET" result="r";
        return trim( r.filecontent );
    }
    assert( "script update to true, default app", nsUpdGet( "null_support_update/script_true.cfm" ), "before=FF after=TT" );
    assert( "<cfapplication nullSupport=true>, default app", nsUpdGet( "null_support_update/tag_true.cfm" ), "before=FF after=TT" );
    assert( "script update to false, nullSupport app", nsUpdGet( "null_support/update_false.cfm" ), "before=TT after=FF" );
    assert( "<cfapplication nullSupport=false>, nullSupport app", nsUpdGet( "null_support/tag_false.cfm" ), "before=TT after=FF" );
}

suiteEnd();
</cfscript>
