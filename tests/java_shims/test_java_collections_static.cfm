<cfscript>
suiteBegin( "java.util.Collections sort/reverse and javaCast to primitive arrays" );
jcs = createObject( "java", "java.util.Collections" );
function jcsList( items, cls = "ArrayList" ) {
	var l = createObject( "java", "java.util." & cls ).init();
	for ( var x in items ) { l.add( x ); }
	return l;
}
for ( jcsClass in [ "ArrayList", "LinkedList" ] ) {
	jcsL = jcsList( [ "c", "a", "B" ], jcsClass );
	jcs.sort( jcsL );
	assert( "sort #jcsClass# in place, natural order", jcsL.toString(), "[B, a, c]" );
	jcs.reverse( jcsL );
	assert( "reverse #jcsClass# in place", jcsL.toString(), "[c, a, B]" );
}
jcsL = jcsList( [ "10", "9", "2" ] );
jcs.sort( jcsL );
assert( "numeric strings sort as strings", jcsL.toString(), "[10, 2, 9]" );
jcsA = [ "c", "a", "b" ];
jcs.sort( jcsA );
assert( "a CFML array still sorts", arrayToList( jcsA ), "a,b,c" );
assertThrows( "elements of different types", function() { jcs.sort( jcsList( [ 1, "a" ] ) ); } );
assertThrows( "elements with no order", function() { jcs.sort( jcsList( [ { a : 1 }, { b : 1 } ] ) ); } );
assertThrows( "sort of a Set", function() { jcs.sort( jcsList( [ "b", "a" ], "HashSet" ) ); } );
assertThrows( "sort of a struct", function() { jcs.sort( { a : 1 } ); } );
assertThrows( "sort of a read-only view", function() { jcs.sort( jcs.unmodifiableList( jcsList( [ "b", "a" ] ) ) ); } );
assertThrows( "reverse of a read-only view", function() { jcs.reverse( jcs.unmodifiableList( jcsList( [ "b", "a" ] ) ) ); } );

for ( jcsType in [ "int[]", "short[]", "byte[]", "long[]", "double[]", "float[]" ] ) {
	assert( "#jcsType# converts", arrayToList( javaCast( jcsType, [ "12", true, 7 ] ) ), "12,1,7" );
	for ( jcsBad in [ "x", "", {}, [] ] ) {
		assertThrows( "#jcsType# refuses #serializeJSON( jcsBad )#", function() { javaCast( jcsType, [ jcsBad ] ); } );
	}
	assertThrows( "#jcsType# refuses a non-array", function() { javaCast( jcsType, "x" ); } );
}
assert( "int[] truncates", arrayToList( javaCast( "int[]", [ 1.9, -1.9 ] ) ), "1,-1" );
assertThrows( "int[] range", function() { javaCast( "int[]", [ 3000000000 ] ); } );
assertThrows( "short[] range", function() { javaCast( "short[]", [ 40000 ] ); } );
assertThrows( "byte[] range", function() { javaCast( "byte[]", [ 200 ] ); } );
assert( "long[] holds more than an int", javaCast( "long[]", [ 3000000000 ] )[ 1 ], 3000000000 );

if ( isRustCFML() ) {
	// Java keeps these two groups apart; the map shim cannot, and must say so.
	jcsArrays = createObject( "java", "java.util.Arrays" );
	jcsColl   = createObject( "java", "java.util.stream.Collectors" );
	assertThrows( "groupingBy keys that differ only in case", function() {
		jcsArrays.stream( [ "a", "A" ] ).collect( jcsColl.groupingBy( function( v ) { return v; } ) );
	} );
}
suiteEnd();
</cfscript>
