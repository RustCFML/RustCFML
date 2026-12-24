<cfscript>
// Stream.concat in a loop must not abort the process. Bare nested concats are
// flattened into one list; a concat whose input carries intermediate operations
// stays a level of the tree, so those nest to a fixed depth (1000) and then
// throw a catchable error instead of overflowing the native stack.
// RustCFML-only: on the JVM a long concat chain overflows the Java stack.
suiteBegin("java.util.stream.Stream.concat depth");

A = createObject("java", "java.util.Arrays");
S = createObject("java", "java.util.stream.Stream");
function one( v ){
	return A.stream( javacast( "java.lang.Object[]", [ v ] ) );
}

// ---- plain concat loop: flattened, any length ----
s = one( 0 );
for ( i = 1; i <= 30000; i++ ) {
	s = S.concat( s, one( i ) );
}
assert( "30000 chained bare concats", arrayLen( s.toArray() ), 30001 );

s = one( 0 );
for ( i = 1; i <= 2000; i++ ) {
	s = S.concat( one( i ), s );
}
assert( "left-nested concat keeps order", s.toArray()[ 1 ], 2000 );

// ---- stages between levels: depth-capped ----
s = one( 0 );
for ( i = 1; i <= 900; i++ ) {
	s = S.concat( s.peek( ( x ) => x ), one( i ) );
}
assert( "900 concat levels with a stage each still run", arrayLen( s.toArray() ), 901 );

threw = false;
msg = "";
try {
	s = one( 0 );
	for ( i = 1; i <= 1200; i++ ) {
		s = S.concat( s.peek( ( x ) => x ), one( i ) );
	}
} catch ( any e ) {
	threw = true;
	msg = e.message;
}
assertTrue( "1200 concat levels with a stage each throw", threw );
assertTrue( "the error names the depth limit", findNoCase( "nested more than 1000", msg ) > 0 );

suiteEnd();
</cfscript>
