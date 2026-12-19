<cfscript>
// Shared by test_nested_null_assignment.cfm (runner's application, nullSupport
// false) and index.cfm (the fixture application, nullSupport true).
//
// A null assigned to a member of a STRUCT keeps the key as an enumerable null,
// however deep the member is and whatever the root: s.a.k = null is
// the same operation as s.k = null, s["k"] = null and { k: null }. Keys are
// compared lower-cased and sorted: Lucee upper-cases dot-assigned keys.
function nnNull() { return javaCast( "null", "" ); }
function nnDesc( s ) { return structCount( s ) & ":" & lCase( listSort( structKeyList( s ), "text" ) ); }

function nestedNullCases( required box ) {
    var r = {};
    var s = {};

    // Controls that were already right.
    s = {}; s.k = nnNull();                 r[ "control s.k" ]       = nnDesc( s );
    s = { x: { k: nnNull() } };             r[ "control literal" ]   = nnDesc( s.x );
    s = {}; s.a = {}; s.a[ "k" ] = nnNull(); r[ "control s.a[k]" ]   = nnDesc( s.a );
    s = { a: [ {} ] }; s.a[ 1 ].k = nnNull(); r[ "control arr[1].k" ] = nnDesc( s.a[ 1 ] );

    // Nested member assignment, 1 / 2 / 3 levels below the root.
    s = {}; s.a = {}; s.a.k = nnNull();                          r[ "s.a.k" ]     = nnDesc( s.a );
    s = {}; s.a = {}; s.a.b = {}; s.a.b.k = nnNull();            r[ "s.a.b.k" ]   = nnDesc( s.a.b );
    s = {}; s.a = { b: { c: {} } }; s.a.b.c.k = nnNull();        r[ "s.a.b.c.k" ] = nnDesc( s.a.b.c );
    s = {}; s.a = { k: 1 }; s.a.k = nnNull();                    r[ "overwrite s.a.k" ] = nnDesc( s.a );
    s = {}; s.a = {}; s.a.k = nnNull(); s.a.j = 1;               r[ "sibling" ]   = nnDesc( s.a );

    // Scope-rooted nested targets.
    variables.nnVs = { x: {} }; variables.nnVs.x.k = nnNull();   r[ "variables.vs.x.k" ] = nnDesc( variables.nnVs.x );
    request.nnRs = { x: {} };   request.nnRs.x.k = nnNull();     r[ "request.rs.x.k" ]   = nnDesc( request.nnRs.x );
    request.nnRs2 = {};         request.nnRs2.k = nnNull();      r[ "request.rs2.k" ]    = nnDesc( request.nnRs2 );
    structDelete( variables, "nnVs" ); structDelete( request, "nnRs" ); structDelete( request, "nnRs2" );

    // Function scopes.
    r[ "local.s.x.k" ]  = ( function() { local.s = { x: {} }; local.s.x.k = nnNull(); local.s.j = nnNull(); return nnDesc( local.s.x ) & "|" & nnDesc( local.s ); } )();
    r[ "var s.x.k" ]    = ( function() { var s = { x: {} }; s.x.k = nnNull(); return nnDesc( s.x ); } )();
    r[ "arguments.a.x.k" ] = ( function( a ) { arguments.a.x.k = nnNull(); arguments.a.j = nnNull(); return nnDesc( arguments.a.x ) & "|" & nnDesc( arguments.a ); } )( { x: {} } );

    // Ordered structs.
    var o = [ k: 1 ]; o.x = [ j: 1 ]; o.x.k = nnNull();          r[ "ordered nested" ] = nnDesc( o.x );

    // What the kept key does downstream.
    s = {}; s.a = {}; s.a.k = nnNull();
    r[ "structFindKey" ] = arrayLen( structFindKey( s, "k", "all" ) );
    r[ "serializeJSON" ] = lCase( serializeJSON( s ) );
    var seen = ""; for ( var key in s.a ) { seen &= lCase( key ) & ";"; }
    r[ "for-in" ] = seen;
    seen = ""; structEach( s.a, function( key ) { seen &= lCase( key ) & ";"; } );
    r[ "structEach" ] = seen;
    r[ "duplicate" ] = nnDesc( duplicate( s.a ) );
    r[ "isNull" ] = isNull( s.a.k );
    r[ "structCount root" ] = structCount( s );

    // A component's `this.` / `variables.` members.
    r[ "cfc this/variables" ] = arguments.box.run();
    return r;
}
</cfscript>
