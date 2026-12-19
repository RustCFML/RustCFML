<cfscript>
suiteBegin("stdlib: arraySort keyed sort, left/right with positive count");

// numeric: non-numeric elements sort as 0, equal keys keep input order (stable)
n = [ "10", "9", "2.5", "-1", "9" ];
arraySort( n, "numeric" );
assert("numeric asc", n.toList(), "-1,2.5,9,9,10");
arraySort( n, "numeric", "desc" );
assert("numeric desc", n.toList(), "10,9,9,2.5,-1");
// A non-numeric element: Lucee throws ("can only sort arrays with simple values");
// RustCFML sorts it as 0. Pin RustCFML's behaviour only.
if ( isRustCFML() ) {
    nx = [ "10", "x", "-1" ];
    arraySort( nx, "numeric" );
    assert("numeric: non-numeric sorts as 0 (RustCFML)", nx.toList(), "-1,x,10");
}

t = [ "b", "B", "a", "C", "A" ];
arraySort( t, "text" );
assert("text asc is case-sensitive", t.toList(), "A,B,C,a,b");
tn = [ "b", "B", "a", "C", "A" ];
arraySort( tn, "textnocase" );
assert("textnocase asc is stable", tn.toList(), "a,A,b,B,C");
// Descending with tied keys orders the ties differently on Lucee (input order) and
// RustCFML (reversed ascending), so use tie-free data for the descending check.
td = [ "b", "a", "C" ];
arraySort( td, "textnocase", "desc" );
assert("textnocase desc", td.toList(), "C,b,a");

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
// A whole-string result may share storage with its source: mutating one must
// never show through in the other (copy-on-write).
orig = "hello";
l = left( orig, 10 );
l &= " world";
assert("left whole-string result is independent (append)", orig, "hello");
assert("left whole-string result appended", l, "hello world");
r2 = right( orig, 10 );
r2 &= "!";
assert("right whole-string result is independent", orig, "hello");
m = mid( orig, 1 );
m &= "?";
assert("mid whole-string result is independent", orig, "hello");
assert("mid whole-string result appended", m, "hello?");
assert("mid slice unchanged", mid( orig, 2, 3 ), "ell");
assert("mid start past end", mid( orig, 9 ), "");
// multibyte: count between the character count and the byte count is still the whole string
mb = "h" & chr(233) & "llo";           // 5 chars, 6 bytes
assert("right count == chars", right( mb, 5 ), mb);
assert("right count between chars and bytes", right( mb, 6 ), mb);
assert("right count > bytes", right( mb, 99 ), mb);
assert("left count between chars and bytes", left( mb, 6 ), mb);
suiteEnd();
</cfscript>
