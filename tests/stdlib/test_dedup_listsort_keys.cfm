<cfscript>
suiteBegin("stdlib: removeDuplicates / listRemoveDuplicates / listSort / structToSorted keep semantics");

// arr.removeDuplicates(): keeps first occurrence, order, returns a NEW array
a = [ "b", "a", "B", "a", "c", "b" ];
r = a.removeDuplicates();
assert("array removeDuplicates case-sensitive", r.toList(), "b,a,B,c");
assert("array removeDuplicates leaves receiver alone", a.len(), 6);
assert("array removeDuplicates nocase", [ "b", "a", "B", "A", "c" ].removeDuplicates( true ).toList(), "b,a,c");
assert("array removeDuplicates numbers as strings", [ 1, "1", 2, 1.0, 2 ].removeDuplicates().len(), 2);
assert("array removeDuplicates empty", [].removeDuplicates().len(), 0);
assert("array removeDuplicates one", [ "x" ].removeDuplicates().toList(), "x");

// listRemoveDuplicates
assert("list dedup", listRemoveDuplicates( "a,b,a,c,b" ), "a,b,c");
assert("list dedup case-sensitive by default", listRemoveDuplicates( "a,A,a" ), "a,A");
assert("list dedup nocase", listRemoveDuplicates( "a,A,b,B", ",", true ), "a,b");
assert("list dedup custom delimiter", listRemoveDuplicates( "x|y|x", "|" ), "x|y");
assert("list dedup empty", listRemoveDuplicates( "" ), "");

// listSort
assert("listSort numeric asc", listSort( "10,9,2.5,-1,9", "numeric" ), "-1,2.5,9,9,10");
assert("listSort numeric desc", listSort( "10,9,2.5,-1,9", "numeric", "desc" ), "10,9,9,2.5,-1");
// A non-numeric item: Lucee throws; RustCFML sorts it as 0. Pin RustCFML only.
if ( isRustCFML() ) assert("listSort numeric: non-numeric sorts as 0 (RustCFML)", listSort( "10,x,-1", "numeric" ), "-1,x,10");
assert("listSort textnocase asc is stable", listSort( "b,B,a,C,A", "textnocase" ), "a,A,b,B,C");
// Tied keys come out in a different order on Lucee in descending sorts; use tie-free data.
assert("listSort textnocase desc", listSort( "b,a,C", "textnocase", "desc" ), "C,b,a");
assert("listSort text", listSort( "b,B,a,C,A", "text" ), "A,B,C,a,b");
assert("listSort one element", listSort( "z", "numeric" ), "z");
assert("listSort empty", listSort( "", "textnocase" ), "");

// structToSorted keys
s = { b: 1, B2: 2, a: 3, C: 4 };
// Key case is the engine's general struct-key behaviour (Lucee upper-cases literal keys).
assert("structToSorted textnocase", lCase( structKeyList( structToSorted( s, "textnocase" ) ) ), "a,b,b2,c");
if ( isRustCFML() ) assert("structToSorted text (RustCFML key case)", structKeyList( structToSorted( s, "text" ) ), "B2,C,a,b");
suiteEnd();
</cfscript>
