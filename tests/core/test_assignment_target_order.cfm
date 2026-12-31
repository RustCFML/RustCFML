<cfscript>
// In `target = value` the target (its base and indexes) is evaluated before the
// value, as on Lucee.
suiteBegin( "assignment evaluates its target before the value" );

order = "";
function step( name, result ) { order &= name & ","; return result; }

a = [ [ 1 ] ];
a[ step( "i", 1 ) ][ step( "j", 1 ) ] = step( "v", 9 );
assert( "two indexes, then the value", order & a[ 1 ][ 1 ], "i,j,v,9" );

order = ""; o = { x: 1 };
step( "base", o ).x = step( "v", 2 );
assert( "a call as the base", order & o.x, "base,v,2" );

order = ""; s = {};
s[ step( "k", "q" ) ].y = step( "v", 2 );
assert( "a container that does not exist yet", order & s.q.y, "k,v,2" );

i = 1; a = [ 10, 20 ];
a[ i ] = i++;
assert( "a[i] = i++", arrayToList( a ) & " i=" & i, "1,20 i=2" );
i = 1; a = [ 10, 20 ];
a[ i ] = ++i;
assert( "a[i] = ++i", arrayToList( a ) & " i=" & i, "2,20 i=2" );
i = 1; a = [ 10, 20, 30 ];
a[ i++ ] = i++;
assert( "a[i++] = i++", arrayToList( a ) & " i=" & i, "2,20,30 i=3" );
i = 1; a = [ 10, 20, 30 ];
a[ ++i ] = ++i;
assert( "a[++i] = ++i", arrayToList( a ) & " i=" & i, "10,3,30 i=3" );
i = 1; a = [ 10, 20, 30 ];
a[ i++ ] = i;
assert( "a[i++] = i", arrayToList( a ) & " i=" & i, "2,20,30 i=2" );
i = 1; grid = [ [ 0, 0 ], [ 0, 0 ] ];
grid[ i ][ i ] = i++;
assert( "a[i][i] = i++", serializeJSON( grid ), "[[1,0],[0,0]]" );

k = "one"; s = {};
function changeKey() { k = "two"; return 1; }
s[ k ] = changeKey();
assert( "the key is read before the value changes it", structKeyList( s ), "one" );
k = "one"; s = {};
s[ "x_#k#" ] = changeKey();
assert( "an interpolated key too", structKeyList( s ), "x_one" );

function inFunction() {
	var i = 1;
	var a = [ 10, 20 ];
	a[ i ] = i++;
	return arrayToList( a ) & " " & i;
}
assert( "inside a function", inFunction(), "1,20 2" );
assert( "the temporary stays out of variables", structKeyList( variables ) contains "__compound", false );
</cfscript>

<cfset i = 1>
<cfset a = [10, 20]>
<cfset a[i] = i++>
<cfset assert( "tag: cfset a[i] = i++", arrayToList(a) & " i=" & i, "1,20 i=2" )>
<cfset order = "">
<cfset a = [1]>
<cfset a[step("i", 1)] = step("v", 2)>
<cfset assert( "tag: cfset order", order, "i,v," )>
<cfset suiteEnd()>
