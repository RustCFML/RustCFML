<cfscript>
suiteBegin("stdlib: arrayDelete / arrayDeleteNoCase / listFindNoCase / listContainsNoCase / structFindValue keep semantics");

// ---- arrayDelete: case-sensitive, first match only, in place
a = [ "b", "B", "a", "b" ];
assert("arrayDelete returns true when found", arrayDelete( a, "b" ), true);
assert("arrayDelete removes first match only", a.toList(), "B,a,b");
assert("arrayDelete is case-sensitive", arrayDelete( a, "A" ), false);
assert("arrayDelete leaves array alone on miss", a.toList(), "B,a,b");
n = [ 1, 2, 3, 2 ];
assert("arrayDelete number against string form", arrayDelete( n, "2" ), true);
assert("arrayDelete number removes first", n.toList(), "1,3,2");
assert("arrayDelete empty array", arrayDelete( [], "x" ), false);
m = [ "x", "y" ];
m.delete( "x" );
assert("member delete", m.toList(), "y");

// ---- arrayDeleteNoCase
b = [ "b", "B", "a" ];
assert("arrayDeleteNoCase found", arrayDeleteNoCase( b, "B" ), true);
assert("arrayDeleteNoCase removes first case-insensitive match", b.toList(), "B,a");
assert("arrayDeleteNoCase miss", arrayDeleteNoCase( b, "z" ), false);
kel = chr( 8490 );   // KELVIN SIGN: lowercases to ASCII "k"
k = [ kel, "x" ];
assert("arrayDeleteNoCase non-ASCII element vs ASCII needle", arrayDeleteNoCase( k, "k" ), true);
assert("kelvin element removed", k.toList(), "x");
k2 = [ "k", "x" ];
assert("arrayDeleteNoCase ASCII element vs non-ASCII needle", arrayDeleteNoCase( k2, kel ), true);
assert("ascii k removed", k2.toList(), "x");
assert("arrayDeleteNoCase booleans via string form", arrayDeleteNoCase( [ true, "x" ], "TRUE" ), true);

// ---- listFindNoCase / listContainsNoCase (untrimmed items are covered by test_lucee_list_untrimmed.cfm)
assert("listFindNoCase", listFindNoCase( "a,B,c", "b" ), 2);
assert("listFindNoCase miss", listFindNoCase( "a,b", "z" ), 0);
assert("listFindNoCase custom delimiter", listFindNoCase( "A|b|C", "c", "|" ), 3);
assert("listFindNoCase kelvin", listFindNoCase( "x," & kel, "k" ), 2);
assert("listFindNoCase empty list", listFindNoCase( "", "a" ), 0);
assert("listContainsNoCase substring", listContainsNoCase( "apple,Banana,cherry", "NAN" ), 2);
assert("listContainsNoCase miss", listContainsNoCase( "apple,pear", "zzz" ), 0);
assert("listContainsNoCase kelvin", listContainsNoCase( "abc," & kel & "ey", "KEY" ), 2);
assert("listFind stays case-sensitive", listFind( "a,B", "b" ), 0);

// ---- structFindValue (recursive, case-insensitive on the value)
s = { a: "Hello", b: { c: "hello", d: [ { e: "HELLO" }, { e: "no" } ] }, f: 42 };
r = structFindValue( s, "hello", "all" );
assert("structFindValue all: count", arrayLen( r ), 3);
// Key case and the leading dot of the path are covered by test_lucee_structfindvalue_paths.cfm;
// compare engine-neutrally here.
assert("structFindValue paths", r.map( function( x ){ return reReplace( lCase( x.path ), "^\.", "" ); } ).toList(), "a,b.c,b.d[1].e");
assert("structFindValue one", arrayLen( structFindValue( s, "HELLO", "one" ) ), 1);
assert("structFindValue number", structFindValue( s, "42", "one" )[ 1 ].key, "f");
assert("structFindValue miss", arrayLen( structFindValue( s, "zzz", "all" ) ), 0);
suiteEnd();
</cfscript>
