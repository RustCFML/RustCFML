<cfscript>
// Shared by test_null_support.cfm (runner's application, nullSupport false) and
// index.cfm (the fixture application, nullSupport true). Every case reports a
// short string; THROW means the expression raised. Expected values were taken
// from Lucee 7.1.2.191 in both modes.
function nsNull() { return javaCast( "null", "" ); }
function nsB( v ) { return v ? "T" : "F"; }
function nsT( fn ) { try { return fn(); } catch ( any e ) { return "THROW"; } }

function nullSupportCases( required box ) {
    var r = {};
    // ---- scope-level assignment: does the variable survive?
    r[ "var x=null ske(local)" ]       = nsT( function() { var x = nsNull(); return nsB( structKeyExists( local, "x" ) ); } );
    r[ "var x=null isDefined" ]        = nsT( function() { var x = nsNull(); return nsB( isDefined( "x" ) ); } );
    r[ "var x=null isNull" ]           = nsT( function() { var x = nsNull(); return nsB( isNull( x ) ); } );
    r[ "var x=1; x=null ske(local)" ]  = nsT( function() { var x = 1; x = nsNull(); return nsB( structKeyExists( local, "x" ) ); } );
    r[ "local.x=null ske(local)" ]     = nsT( function() { local.x = nsNull(); return nsB( structKeyExists( local, "x" ) ); } );
    r[ "bare x=null isDefined" ]       = nsT( function() { nsBare1 = nsNull(); var d = isDefined( "nsBare1" ); structDelete( variables, "nsBare1" ); return nsB( d ); } );
    r[ "variables.x=null ske" ]        = nsT( function() { variables.nsVar1 = nsNull(); var d = structKeyExists( variables, "nsVar1" ); structDelete( variables, "nsVar1" ); return nsB( d ); } );
    r[ "variables.x=null isDefined" ]  = nsT( function() { variables.nsVar2 = nsNull(); var d = isDefined( "variables.nsVar2" ); structDelete( variables, "nsVar2" ); return nsB( d ); } );
    r[ "arguments.k=null ske" ]        = nsT( function() { return ( function() { arguments.k = nsNull(); return nsB( structKeyExists( arguments, "k" ) ); } )(); } );
    r[ "application.x=null ske" ]      = nsT( function() { application.nsApp1 = nsNull(); var d = structKeyExists( application, "nsApp1" ); structDelete( application, "nsApp1" ); return nsB( d ); } );
    // Lucee drops a null assigned to the request scope even with nullSupport on.
    r[ "request.x=null ske" ]          = nsT( function() { request.nsReq1 = nsNull(); var d = structKeyExists( request, "nsReq1" ); structDelete( request, "nsReq1" ); return nsB( d ); } );
    r[ "cfc this.x=null" ]             = nsT( function() { return box.thisNull(); } );
    r[ "cfc local var x=null" ]        = nsT( function() { return box.localNull(); } );
    // ---- reading a null variable
    r[ "read null var" ]               = nsT( function() { var x = nsNull(); var y = x; return "ok"; } );
    r[ "read null var isNull(copy)" ]  = nsT( function() { var x = nsNull(); var y = x; return nsB( isNull( y ) ); } );
    r[ "null var & ''" ]               = nsT( function() { var x = nsNull(); return "[" & x & "]"; } );
    r[ "len(null var)" ]               = nsT( function() { var x = nsNull(); return len( x ); } );
    r[ "null var == ''" ]              = nsT( function() { var x = nsNull(); return nsB( x == "" ); } );
    r[ "null var eq 0" ]               = nsT( function() { var x = nsNull(); return nsB( x eq 0 ); } );
    r[ "null var + 1" ]                = nsT( function() { var x = nsNull(); return x + 1; } );
    r[ "null var elvis" ]              = nsT( function() { var x = nsNull(); return x ?: "d"; } );
    r[ "closure reads captured null" ] = nsT( function() { var cn = nsNull(); var f = function() { var z = cn; return "ok"; }; return f(); } );
    r[ "cfparam on null var" ]         = nsT( function() { var pv = nsNull(); param name="pv" default="dflt"; return isNull( pv ) ? "stayed null" : pv; } );
    // ---- struct members
    r[ "s.k=null ske" ]                = nsT( function() { var s = {}; s.k = nsNull(); return nsB( structKeyExists( s, "k" ) ); } );
    r[ "s.k=null isDefined" ]          = nsT( function() { var s = {}; s.k = nsNull(); return nsB( isDefined( "s.k" ) ); } );
    r[ "s.k=null structCount" ]        = nsT( function() { var s = {}; s.k = nsNull(); return structCount( s ); } );
    r[ "s.k=null structFind" ]         = nsT( function() { var s = {}; s.k = nsNull(); return "[" & structFind( s, "k" ) & "]"; } );
    r[ "s.k=null == ''" ]              = nsT( function() { var s = {}; s.k = nsNull(); return nsB( s.k == "" ); } );
    r[ "literal {k:null} ske" ]        = nsT( function() { var s = { k: nsNull() }; return nsB( structKeyExists( s, "k" ) ); } );
    // ---- function arguments and return values
    r[ "passed null isDefined(a)" ]    = nsT( function() { return ( function( a ) { return nsB( isDefined( "a" ) ); } )( nsNull() ); } );
    r[ "passed null ske(arguments)" ]  = nsT( function() { return ( function( a ) { return nsB( structKeyExists( arguments, "a" ) ); } )( nsNull() ); } );
    r[ "passed null isNull(a)" ]       = nsT( function() { return ( function( a ) { return nsB( isNull( a ) ); } )( nsNull() ); } );
    r[ "omitted arg isDefined(c)" ]    = nsT( function() { return ( function( a, c ) { return nsB( isDefined( "c" ) ); } )( 1 ); } );
    r[ "omitted arg read" ]            = nsT( function() { return ( function( a, c ) { var z = c; return "ok"; } )( 1 ); } );
    r[ "omitted arg ske(arguments)" ]  = nsT( function() { return ( function( a, c ) { return nsB( structKeyExists( arguments, "c" ) ); } )( 1 ); } );
    r[ "var r=f() null ske(local)" ]   = nsT( function() { var f = function() { return nsNull(); }; var res = f(); return nsB( structKeyExists( local, "res" ) ); } );
    r[ "r=f() null isDefined" ]        = nsT( function() { var f = function() { return nsNull(); }; nsRes1 = f(); var d = isDefined( "nsRes1" ); structDelete( variables, "nsRes1" ); return nsB( d ); } );
    // A null handed to a `required` parameter counts as passed under nullSupport=true.
    r[ "required arg null" ]           = nsT( function() { return ( function( required a ) { return nsB( isNull( a ) ); } )( nsNull() ); } );
    r[ "required arg missing" ]        = nsT( function() { return ( function( required a ) { return "ran"; } )(); } );
    r[ "required named a=null" ] = nsT( function() { return ( function( required a ) { return nsB( isNull( a ) ); } )( a = nsNull() ); } );
    r[ "required argColl a=null" ] = nsT( function() { return ( function( required a ) { return nsB( isNull( a ) ); } )( argumentCollection = { a: nsNull() } ); } );
    r[ "required 2nd positional null" ] = nsT( function() { return ( function( required a, required b ) { return nsB( isNull( b ) ); } )( 1, nsNull() ); } );
    r[ "required 2nd named null" ] = nsT( function() { return ( function( required a, required b ) { return nsB( isNull( b ) ); } )( a = 1, b = nsNull() ); } );
    r[ "required named null + omitted" ] = nsT( function() { return ( function( required a, required b ) { return nsB( isNull( a ) ); } )( a = nsNull() ); } );
    r[ "required named omitted first" ] = nsT( function() { return ( function( required a, required b ) { return nsB( isNull( b ) ); } )( b = nsNull() ); } );
    r[ "required argColl null + omitted" ] = nsT( function() { return ( function( required a, required b ) { return nsB( isNull( a ) ); } )( argumentCollection = { a: nsNull() } ); } );
    r[ "required gap omitted (a,c named)" ] = nsT( function() { return ( function( required a, required b, required c ) { return nsB( isNull( a ) ); } )( a = nsNull(), c = 3 ); } );
    r[ "required cfc positional null" ] = nsT( function() { return nsB( box.reqA( nsNull() ) ); } );
    r[ "required cfc named null" ] = nsT( function() { return nsB( box.reqA( a = nsNull() ) ); } );
    r[ "required cfc missing" ] = nsT( function() { return box.reqA(); } );
    r[ "required cfc 2nd omitted named" ] = nsT( function() { return box.reqAB( b = nsNull() ); } );
    r[ "required invoke struct null" ] = nsT( function() { return nsB( invoke( box, 'reqA', { a: nsNull() } ) ); } );
    r[ "required after named call (no leak)" ] = nsT( function() { try { ( function( required a, required b ) { return 1; } )( a = nsNull(), b = 1 ); } catch ( any e ) {} return ( function( required a, required b ) { return 1; } )( b = 1 ); } );
    // ---- queries
    r[ "query for-in null cell" ]      = nsT( function() { var q = queryNew( "a", "varchar", [ { a: nsNull() } ] ); for ( var row in q ) { return nsB( isNull( row.a ) ); } } );
    r[ "query for-in row ske" ]        = nsT( function() { var q = queryNew( "a", "varchar", [ { a: nsNull() } ] ); for ( var row in q ) { return nsB( structKeyExists( row, "a" ) ); } } );
    r[ "queryEach null cell" ]         = nsT( function() { var q = queryNew( "a", "varchar", [ { a: nsNull() } ] ); var o = ""; queryEach( q, function( row ) { o &= isNull( row.a ) ? "N" : "V"; } ); return o; } );
    r[ "query cell isNull" ]           = nsT( function() { var q = queryNew( "a", "varchar", [ { a: nsNull() } ] ); return nsB( isNull( q.a[ 1 ] ) ); } );
    // ---- null array elements
    r[ "null element isDefined" ]      = nsT( function() { var a = [ 1, 2 ]; a[ 2 ] = nsNull(); return nsB( arrayIsDefined( a, 2 ) ); } );
    r[ "null element indexExists" ]    = nsT( function() { var a = [ 1, nsNull() ]; return nsB( arrayIndexExists( a, 2 ) ); } );
    r[ "null element read" ]           = nsT( function() { var a = [ 1, nsNull() ]; return nsB( isNull( a[ 2 ] ) ) & ( a[ 2 ] ?: "d" ); } );
    r[ "null element plain read" ]     = nsT( function() { var a = [ 1, nsNull() ]; var x = a[ 2 ]; return "read"; } );
    // ---- unchanged by the mode
    r[ "struct elvis" ]                = nsT( function() { var s = {}; s.k = nsNull(); return s.k ?: "d"; } );
    r[ "undefined var elvis" ]         = nsT( function() { return nsNeverDefined ?: "d"; } );
    r[ "serializeJSON struct null" ]   = nsT( function() { var s = {}; s.k = nsNull(); return lCase( serializeJSON( s ) ); } );
    r[ "deserializeJSON null key" ]    = nsT( function() { return structKeyExists( deserializeJSON( '{"a":null}' ), "a" ) ? "kept" : "dropped"; } );
    r[ "undefined var read" ]          = nsT( function() { return nsNeverDefined; } );
    return r;
}
</cfscript>
