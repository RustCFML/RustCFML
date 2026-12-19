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
suiteEnd();
</cfscript>
