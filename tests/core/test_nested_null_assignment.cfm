<cfscript>
suiteBegin( "Nested null assignment keeps the key (nullSupport false and true)" );

// `s.a.k = null` stores a null-valued key, like `s.k = null`, `s["k"] = null`
// and `{ k: null }`. RustCFML used to DROP the key when the member was nested
// (structCount( s.a ) was 0, structFindKey found nothing, serializeJSON omitted
// it) while Lucee keeps it; only the single-level and bracket forms were right.
// A scope-level target (`variables.x = null`) is another matter and is not
// covered here.
//
// Two modes: the runner's application (nullSupport false) runs the cases
// in-process; the fixture application in nested_null_assignment/ has
// this.nullSupport = true and is called over HTTP, since the runner is a single
// application. Verified against Lucee 7.1.2.191 in both modes.

expected = {
    "control s.k": "1:k",
    "control literal": "1:k",
    "control s.a[k]": "1:k",
    "control arr[1].k": "1:k",
    "s.a.k": "1:k",
    "s.a.b.k": "1:k",
    "s.a.b.c.k": "1:k",
    "overwrite s.a.k": "1:k",
    "sibling": "2:j,k",
    "variables.vs.x.k": "1:k",
    "request.rs.x.k": "1:k",
    "request.rs2.k": "1:k",
    "local.s.x.k": "1:k|2:j,x",
    "var s.x.k": "1:k",
    "arguments.a.x.k": "1:k|2:j,x",
    "ordered nested": "2:j,k",
    "structFindKey": "1",
    "serializeJSON": '{"a":{"k":null}}',
    "for-in": "k;",
    "structEach": "k;",
    "duplicate": "1:k",
    "isNull": "true",
    "structCount root": "1",
    "cfc this/variables": "1:1"
};

include "nested_null_assignment/cases.cfm";
actual = nestedNullCases( createObject( "component", "core.nested_null_assignment.NullBox" ) );
for ( label in expected ) {
    assert( "nullSupport=false: #label#", actual[ label ] ?: "(missing)", expected[ label ] );
}

// nullSupport = true, through the fixture application.
serverPort = structKeyExists( cgi, "server_port" ) ? trim( cgi.server_port ) : "";
if ( serverPort == "" || serverPort == "0" ) {
    assertTrue( "nullSupport=true cases skipped (no cgi.server_port; run over HTTP)", true );
} else {
    http url="http://127.0.0.1:#serverPort#/tests/core/nested_null_assignment/index.cfm" method="GET" result="r";
    assert( "nullSupport=true fixture responds", left( r.statuscode, 3 ), "200" );
    got = {};
    for ( line in listToArray( r.filecontent, chr( 10 ) ) ) {
        line = trim( line );
        if ( find( "=", line ) ) { got[ listFirst( line, "=" ) ] = listRest( line, "=" ); }
    }
    assert( "fixture ran with nullSupport on", got[ "mode" ] ?: "(missing)", "true" );
    for ( label in expected ) {
        assert( "nullSupport=true: #label#", got[ label ] ?: "(missing)", expected[ label ] );
    }
}

suiteEnd();
</cfscript>
