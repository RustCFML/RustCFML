<cfscript>
suiteBegin("java.util List: a caller-given index cannot grow the list without bound");

// `list[url.i] = v` pads the list with null holes up to i. Unchecked, a huge i
// aborted the whole process on allocation failure (uncatchable). CFML arrays
// refuse growth past MAX_GROW_PER_CALL; a list does the same.

l = createObject( "java", "java.util.ArrayList" ).init();
l[3] = "c";
assert( "a small gap still pads with null holes", l.size(), 3 );
assert( "the written element lands at its position", l[3], "c" );

if ( isRustCFML() ) {
	// Lucee would try to allocate this and die with an OutOfMemoryError; the
	// cap is a RustCFML safety limit, hence the guard.
	for ( kind in [ "java.util.ArrayList", "java.util.LinkedList" ] ) {
		big = createObject( "java", kind ).init();
		big.add( "x" );
		for ( idx in [ 1000000000000000, 4000000000, 9223372036854775807 ] ) {
			threw = false;
			try {
				big[ idx ] = 1;
			} catch ( any e ) {
				threw = true;
				msg = e.message;
			}
			assertTrue( kind & " : l[" & idx & "] is a catchable error", threw );
			assertTrue( kind & " : l[" & idx & "] message names the cap (" & msg & ")", findNoCase( "maximum", msg ) > 0 );
			assert( kind & " : l[" & idx & "] left the list unchanged", big.size(), 1 );
		}
	}
	// arrayResize/arraySet on a list reach the array caps.
	big = createObject( "java", "java.util.ArrayList" ).init();
	threw = false;
	try { arrayResize( big, 4000000000 ); } catch ( any e ) { threw = true; }
	assertTrue( "arrayResize(list, 4e9) is a catchable error", threw );
	assert( "list unchanged after refused arrayResize", big.size(), 0 );
	// A HashSet with an absurd initial capacity must not overflow its growth step.
	hs = createObject( "java", "java.util.HashSet" ).init( 4611686018427387904 );
	for ( i = 1; i <= 50; i++ ) hs.add( i );
	assert( "HashSet(1<<62) works", hs.size(), 50 );
}

suiteEnd();
</cfscript>
