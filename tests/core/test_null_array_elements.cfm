<cfscript>
// With nullSupport off a null element is not defined, however it got there,
// and reading it throws. The array keeps its length. As on Lucee.
suiteBegin( "a null array element is not defined" );

function nothing() {}
function defined( a ) {
	var out = "";
	for ( var i = 1; i <= arrayLen( a ); i++ ) out &= arrayIsDefined( a, i ) ? "y" : "n";
	return out;
}
function reads( a, i ) {
	try { var x = a[ i ]; return "read"; } catch ( any e ) { return "threw"; }
}

a = [ 1, 2, 3 ]; a[ 2 ] = nothing();
assert( "assigning a void result", defined( a ), "yny" );
b = [ 1, 2, 3 ]; b[ 2 ] = javacast( "null", "" );
assert( "assigning javacast null", defined( b ), "yny" );
assert( "a literal", defined( [ 1, nothing(), 3 ] ), "yny" );
d = [ 1 ]; arrayAppend( d, nothing() );
assert( "arrayAppend", defined( d ), "yn" );
e = []; e[ 3 ] = 1;
assert( "a gap", defined( e ), "nny" );
f = [ 1, 2 ]; arraySet( f, 1, 1, nothing() );
assert( "arraySet", defined( f ), "ny" );

assert( "the length is unchanged", arrayLen( a ), 3 );
assert( "reading it throws", reads( a, 2 ), "threw" );
assert( "reading a defined one does not", reads( a, 3 ), "read" );
assertTrue( "isNull still asks", isNull( a[ 2 ] ) );
assert( "elvis falls back", a[ 2 ] ?: "none", "none" );
assertFalse( "arrayIndexExists", arrayIndexExists( a, 2 ) );
assertFalse( "the isDefined member", a.isDefined( 2 ) );
assert( "serializeJSON keeps the position", serializeJSON( a ), "[1,null,3]" );
assert( "arrayToList", arrayToList( a ), "1,,3" );
seen = 0;
for ( v in a ) seen++;
assert( "for-in still visits it", seen, 3 );
g = [ 1, 2 ]; g[ 1 ] = nothing(); g[ 1 ] = 5;
assert( "it can be set again", defined( g ) & g[ 1 ], "yy5" );
</cfscript>

<cfset a = [1, 2]>
<cfset a[1] = nothing()>
<cfset assert( "tag: cfset", defined(a), "ny" )>
<cfset suiteEnd()>
