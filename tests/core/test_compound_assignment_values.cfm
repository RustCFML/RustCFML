<cfscript>
// A compound assignment (`&=`, `+=`, ...) is an expression: its value is the new
// value of the target, wherever it stands. An index or a call in the target runs
// once. `len( s = "abc" )` stays a named argument.
suiteBegin( "compound assignment used as a value" );

function retConcat() { var s = "a"; return s &= "b"; }
function retSub() { var n = 10; return n -= 4; }
function retMul() { var n = 3; return n *= 4; }
function retDiv() { var n = 12; return n /= 4; }
function retMod() { var n = 12; return n %= 5; }
function parens() { var n = 1; var m = ( n += 4 ); return m & "/" & n; }
function chain() { var a = 1; var b = 2; var c = ( a += b += 3 ); return c & "/" & a & "/" & b; }
function identity( v ) { return v; }

assert( "return &=", retConcat(), "ab" );
assert( "return -=", retSub(), 6 );
assert( "return *=", retMul(), 12 );
assert( "return /=", retDiv(), 3 );
assert( "return %=", retMod(), 2 );
assert( "in parentheses", parens(), "5/5" );
assert( "chained", chain(), "6/6/5" );

n = 1;
assert( "function argument", abs( n += 4 ), 5 );
assert( "argument side effect", n, 5 );

s = { a: { b: 1 } };
k = "b";
x = ( s.a[ k ] += 2 );
assert( "struct member", x & "/" & s.a.b, "3/3" );

arr = [ 1 ];
assert( "array element", ( arr[ 1 ] += 1 ), 2 );
assert( "array element stored", arr[ 1 ], 2 );

calls = 0;
function nextIndex() { calls++; return 1; }
arr = [ 1 ];
x = ( arr[ nextIndex() ] += 5 );
assert( "call in the index: result", x & "/" & arr[ 1 ], "6/6" );
assert( "call in the index: runs once", calls, 1 );

function inFunction() {
	var arr = [ 1, 1 ];
	var i = 1;
	var x = ( arr[ i++ ] += 5 );
	return x & "/" & arr[ 1 ] & "/" & arr[ 2 ] & "/" & i;
}
assert( "increment in the index: runs once", inFunction(), "6/6/1/2" );

n = 0; hit = false;
if ( ( n += 1 ) == 1 ) hit = true;
assert( "condition", hit, true );

n = 0;
assert( "ternary branch", true ? n += 3 : 0, 3 );

n = 1; st = { v: n += 1 };
assert( "struct literal", st.v & n, "22" );
n = 1; st = [ n += 1 ];
assert( "array literal", st[ 1 ] & n, "22" );
n = 1;
assert( "interpolation", "#n += 1#/#n#", "2/2" );
n = 1;
x = identity( v = n += 1 );
assert( "after a named argument's =", x & n, "22" );
assert( "= in an argument is still a name", identity( v = "abc" ), "abc" );

// the index is read before the value can change it
i = 1; a = [ 10, 20 ]; x = ( a[ i ] += i++ );
assert( "a variable index and i++ in the value", x & " " & arrayToList( a ) & " i=" & i, "11 11,20 i=2" );
i = 1; a = [ 10, 20 ]; x = ( a[ i ] += ++i );
assert( "a variable index and ++i in the value", x & " " & arrayToList( a ) & " i=" & i, "12 12,20 i=2" );
i = 1; a = [ 10, 20, 30 ]; x = ( a[ i++ ] += i++ );
assert( "i++ on both sides", x & " " & arrayToList( a ) & " i=" & i, "12 12,20,30 i=3" );
i = 1; a = [ 10, 20, 30 ]; x = ( a[ ++i ] += ++i );
assert( "++i on both sides", x & " " & arrayToList( a ) & " i=" & i, "23 10,23,30 i=3" );
</cfscript>

<cfset n = 1>
<cfset m = (n += 4)>
<cfset assert( "tag: cfset value", m & "/" & n, "5/5" )>
<cffunction name="tagReturn">
	<cfset var s = "a">
	<cfreturn s &= "b">
</cffunction>
<cfset assert( "tag: cfreturn", tagReturn(), "ab" )>
<cfset n = 0>
<cfset hit = false>
<cfif (n += 1) eq 1><cfset hit = true></cfif>
<cfset assert( "tag: cfif", hit, true )>
<cfset i = 1>
<cfset a = [10, 20]>
<cfset x = (a[i] += i++)>
<cfset assert( "tag: a variable index and i++ in the value", x & " " & arrayToList(a) & " i=" & i, "11 11,20 i=2" )>
<cfset suiteEnd()>
