<cfscript>
suiteBegin("Lucee parity: structFindValue paths start with a dot");

// Lucee returns ".A", ".B.C", ".B.D[1].E". Key case follows the engine's general
// struct-key behaviour (Lucee upper-cases literal keys, RustCFML keeps them as
// written), so the paths are folded to lower case; the leading dot is the point.
s = { a: "Hello", b: { c: "hello", d: [ { e: "HELLO" }, { e: "no" } ] }, f: 42 };
r = structFindValue( s, "hello", "all" );
assert("all: three hits", arrayLen( r ), 3);
assert("all: paths start with a dot and nest with dots and [n]", r.map( function( x ){ return lCase( x.path ); } ).toList(), ".a,.b.c,.b.d[1].e");
one = structFindValue( s, "hello", "one" );
assert("one: single hit", arrayLen( one ), 1);
assert("one: path starts with a dot", lCase( one[ 1 ].path ), ".a");
assert("top-level number", lCase( structFindValue( s, "42", "one" )[ 1 ].path ), ".f");
assert("miss", arrayLen( structFindValue( s, "zzz", "all" ) ), 0);

// Arrays of arrays are walked to reach structs, but a simple value sitting
// directly in an array is not a match: Lucee reports struct members only.
n = structNew( "ordered" );
n.a = "x";
n.c = [ [ "x", { b: "x" } ], "x" ];
n.e = { f: [ [ [ "x" ] ] ] };
nested = structFindValue( n, "x", "all" );
assert("arrays of arrays: struct members only", nested.map( function( x ){ return lCase( x.path ); } ).toList(), ".a,.c[1][2].b");
assert("scope is case-insensitive", arrayLen( structFindValue( n, "x", "ALL" ) ), 2);

function sfvError( fn ) {
	try {
		fn();
	} catch ( any e ) {
		return e.message;
	}
	return "";
}
msg = sfvError( function(){ return structFindValue( n, "x", "bogus" ); } );
assertTrue("an invalid scope is an error (" & msg & ")", findNoCase( "invalid scope definition [bogus]", msg ) > 0);
msg = sfvError( function(){ return structFindValue( n, "x", " all" ); } );
assertTrue("the scope is not trimmed (" & msg & ")", findNoCase( "invalid scope definition [ all]", msg ) > 0);
msg = sfvError( function(){ return structFindValue( [ 1 ], "x" ); } );
assertTrue("a non-struct first argument is a cast error (" & msg & ")", findNoCase( "to a value of type [Struct]", msg ) > 0);
msg = sfvError( function(){ return structFindValue( n, [ 1 ] ); } );
assertTrue("a complex search value is a cast error (" & msg & ")", findNoCase( "to String", msg ) > 0);
suiteEnd();
</cfscript>
