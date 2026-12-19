<cfscript>
suiteBegin("Lucee parity: structFindKey paths, arrays of arrays, argument validation");

// Ordered structs make the result order deterministic on both engines (a plain
// Lucee struct literal iterates in hash order). Key case follows the engine's
// general behaviour (Lucee upper-cases literal keys), so paths are folded.
function paths( r ) { return r.map( function( x ){ return lCase( x.path ); } ).toList(); }

s = structNew( "ordered" );
s.a = structNew( "ordered" );
s.a.b = 1;
s.a.c = [ { b: 2 }, { d: { b: 3 } } ];
s.b = 4;
s.c = [ { b: 5 }, [ { b: 6 } ] ];

r = structFindKey( s, "b", "all" );
assert("all: six hits, depth-first", arrayLen( r ), 6);
assert("all: paths start with a dot; arrays add [n]; nested arrays add [n][m]", paths( r ), ".a.b,.a.c[1].b,.a.c[2].d.b,.b,.c[1].b,.c[2][1].b");
assert("all: values", r.map( function( x ){ return x.value; } ).toList(), "1,2,3,4,5,6");
assert("one: first hit only", paths( structFindKey( s, "b", "one" ) ), ".a.b");
assert("default scope is one", paths( structFindKey( s, "b" ) ), ".a.b");
assert("scope is case-insensitive", arrayLen( structFindKey( s, "b", "ALL" ) ), 6);
assert("key is case-insensitive", arrayLen( structFindKey( s, "B", "all" ) ), 6);
assert("member form", paths( s.findKey( "b", "all" ) ), ".a.b,.a.c[1].b,.a.c[2].d.b,.b,.c[1].b,.c[2][1].b");
assert("a struct value is returned as the value", lCase( structFindKey( s, "a", "one" )[ 1 ].path ), ".a");
assert("owner is the containing struct", structKeyExists( r[ 4 ].owner, "a" ), true);
assert("miss", arrayLen( structFindKey( s, "zz", "all" ) ), 0);

aa = structNew( "ordered" );
aa.x = [ [ { k: 1 } ], [ { k: 2 }, [ { k: 3 } ] ] ];
aa.y = { k: 4 };
assert("arrays of arrays", paths( structFindKey( aa, "k", "all" ) ), ".x[1][1].k,.x[2][1].k,.x[2][2][1].k,.y.k");
assert("one stops inside a nested array", paths( structFindKey( aa, "k", "one" ) ), ".x[1][1].k");

assertThrows("array as first argument is a cast error", function(){ structFindKey( [ 1 ], "k", "all" ); });
assertThrows("bogus scope is an error", function(){ structFindKey( s, "b", "bogus" ); });
assertThrows("scope is not trimmed", function(){ structFindKey( s, "b", " all" ); });
assertThrows("complex key is an error", function(){ structFindKey( s, [ 1 ], "all" ); });
suiteEnd();
</cfscript>
