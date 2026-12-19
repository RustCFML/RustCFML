<cfscript>
suiteBegin("stdlib: arraySort keyed sort, left/right with positive count");

// numeric: non-numeric elements sort as 0, equal keys keep input order (stable)
n = [ "10", "9", "x", "2.5", "-1", "9" ];
arraySort( n, "numeric" );
assert("numeric asc", n.toList(), "-1,x,2.5,9,9,10");
arraySort( n, "numeric", "desc" );
assert("numeric desc", n.toList(), "10,9,9,2.5,x,-1");

t = [ "b", "B", "a", "C", "A" ];
arraySort( t, "text" );
assert("text asc is case-sensitive", t.toList(), "A,B,C,a,b");
tn = [ "b", "B", "a", "C", "A" ];
arraySort( tn, "textnocase" );
assert("textnocase asc is stable", tn.toList(), "a,A,b,B,C");
arraySort( tn, "textnocase", "desc" );
assert("textnocase desc", tn.toList(), "C,B,b,A,a");

e = [];
arraySort( e, "numeric" );
assert("empty array sorts", arrayLen( e ), 0);

// left/right: positive counts must not need the full length
assert("left basic", left( "abcdef", 3 ), "abc");
assert("left count > len", left( "abc", 10 ), "abc");
assert("left negative", left( "abcdef", -2 ), "abcd");
assert("left negative > len", left( "abc", -10 ), "abc");
assert("right basic", right( "abcdef", 3 ), "def");
assert("right count > len", right( "abc", 10 ), "abc");
assert("right negative", right( "abcdef", -2 ), "cdef");
assert("right negative > len", right( "abc", -10 ), "abc");
u = "h" & chr(233) & "llo w" & chr(246) & "rld";
assert("left multibyte", left( u, 2 ), "h" & chr(233));
assert("right multibyte", right( u, 3 ), "rld");
assert("right multibyte across non-ascii", right( u, 5 ), "w" & chr(246) & "rld");
suiteEnd();
</cfscript>
