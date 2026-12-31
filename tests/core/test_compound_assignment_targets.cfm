<cfscript>
// `target OP= value` evaluates the target once: a call or `i++` in it runs one
// time, and before the value. Evaluating it twice read one element and wrote
// another.
suiteBegin( "compound assignment evaluates its target once" );

calls = 0;
function nextIndex() { calls++; return 1; }
a = [ 1 ];
a[ nextIndex() ] += 5;
assert( "call in an array index: result", a[ 1 ], 6 );
assert( "call in an array index: runs once", calls, 1 );

calls = 0;
s = { k1: "a" };
function keyName() { calls++; return "k1"; }
s[ keyName() ] &= "b";
assert( "call in a struct key: result", s.k1, "ab" );
assert( "call in a struct key: runs once", calls, 1 );

calls = 0;
o = { p: { n: 1 } };
function inner() { calls++; return o.p; }
inner().n += 4;
assert( "call as the base: result", o.p.n, 5 );
assert( "call as the base: runs once", calls, 1 );

i = 1;
a = [ 1, 1 ];
a[ i++ ] += 5;
assert( "i++ in the index: writes the element it read", a[ 1 ] & "," & a[ 2 ], "6,1" );
assert( "i++ in the index: increments once", i, 2 );

order = "";
function theIndex() { order &= "index,"; return 1; }
function theValue() { order &= "value,"; return 1; }
a = [ 1 ];
a[ theIndex() ] += theValue();
assert( "the index is evaluated before the value", order, "index,value," );

i = 1;
a = [ 10, 20 ];
a[ i ] += i++;
assert( "a variable index is read before the value changes it", a[ 1 ] & "," & a[ 2 ], "11,20" );

calls = 0;
deep = { list: [ { n: 1 } ] };
deep.list[ nextIndex() ].n += 1;
assert( "call in the middle of a path: result", deep.list[ 1 ].n, 2 );
assert( "call in the middle of a path: runs once", calls, 1 );

calls = 0;
grid = [ [ 1 ] ];
grid[ nextIndex() ][ nextIndex() ] += 1;
assert( "two calls: result", grid[ 1 ][ 1 ], 2 );
assert( "two calls: each runs once", calls, 2 );

function inFunction() {
	var i = 1;
	var a = [ 1, 1 ];
	a[ i++ ] += 5;
	return a[ 1 ] & "," & a[ 2 ] & "," & i;
}
assert( "inside a function", inFunction(), "6,1,2" );
i = 1; a = [ 10, 20, 30 ]; a[ ++i ] += 5;
assert( "++i in the index", arrayToList( a ) & " i=" & i, "10,25,30 i=2" );
i = 2; a = [ 10, 20, 30 ]; a[ --i ] += 5;
assert( "--i in the index", arrayToList( a ) & " i=" & i, "15,20,30 i=1" );
i = 2; a = [ 10, 20, 30 ]; a[ i-- ] += 5;
assert( "i-- in the index", arrayToList( a ) & " i=" & i, "10,25,30 i=1" );

// ++ and -- on an element evaluate it once too
i = 1; a = [ 10, 20, 30 ]; a[ i++ ]++;
assert( "a[i++]++", arrayToList( a ) & " i=" & i, "11,20,30 i=2" );
i = 1; a = [ 10, 20, 30 ]; a[ ++i ]++;
assert( "a[++i]++", arrayToList( a ) & " i=" & i, "10,21,30 i=2" );
i = 1; a = [ 10, 20, 30 ]; x = a[ i++ ]++;
assert( "x = a[i++]++", x & " " & arrayToList( a ) & " i=" & i, "10 11,20,30 i=2" );
i = 1; a = [ 10, 20, 30 ]; x = ++a[ i++ ];
assert( "x = ++a[i++]", x & " " & arrayToList( a ) & " i=" & i, "11 11,20,30 i=2" );
calls = 0; a = [ 1 ]; --a[ nextIndex() ];
assert( "--a[f()]", a[ 1 ] & " calls=" & calls, "0 calls=1" );

// nested: a call, an i++ and a member inside the index
function rows() { request.rowCalls++; return [ { index: 1 }, { index: 2 }, { index: 3 } ]; }

request.rowCalls = 0; i = 1; a = [ 10, 20, 30 ]; a[ rows()[ i++ ].index ]--;
assert( "a[f()[i++].index]--", arrayToList( a ) & " i=" & i & " calls=" & request.rowCalls, "9,20,30 i=2 calls=1" );
request.rowCalls = 0; i = 1; a = [ 10, 20, 30 ]; x = --a[ rows()[ ++i ].index ];
assert( "x = --a[f()[++i].index]", x & " " & arrayToList( a ) & " i=" & i & " calls=" & request.rowCalls, "19 10,19,30 i=2 calls=1" );
request.rowCalls = 0; i = 1; a = [ 10, 20, 30 ]; a[ rows()[ i++ ].index ] -= a[ rows()[ i++ ].index ];
assert( "the same shape on both sides", arrayToList( a ) & " i=" & i & " calls=" & request.rowCalls, "-10,20,30 i=3 calls=2" );
request.rowCalls = 0; i = 1; j = 1; grid = [ [ 1, 2 ], [ 3, 4 ] ]; grid[ rows()[ i++ ].index ][ j++ ] += i * 10;
assert( "two indexes that change variables", serializeJSON( grid ) & " i=" & i & " j=" & j & " calls=" & request.rowCalls, "[[21,2],[3,4]] i=2 j=2 calls=1" );

assert( "the temporary stays out of variables", structKeyList( variables ) contains "__compound", false );
</cfscript>

<cfset calls = 0>
<cfset a = [ 1 ]>
<cfset a[ nextIndex() ] += 5>
<cfset assert( "tag: cfset", a[ 1 ] & "/" & calls, "6/1" )>
<cfset suiteEnd()>
