<cfscript>
suiteBegin("java.util collections: cycles and wrong arity are catchable errors, never a crash (PR 597)");

// ---- toString of collections that reach each other -------------------------
// The JVM answers StackOverflowError for a and b; a list holding ITSELF prints
// "(this Collection)". Both used to abort the process (stack overflow).
a = createObject( "java", "java.util.ArrayList" ).init();
b = createObject( "java", "java.util.ArrayList" ).init();
a.add( b );
b.add( a );
threw = "";
try { a.toString(); } catch ( any e ) { threw = e.type; }
assert( "toString of two lists containing each other throws StackOverflowError", threw, "java.lang.StackOverflowError" );

self = createObject( "java", "java.util.ArrayList" ).init();
self.add( self );
assert( "a list containing itself prints (this Collection)", self.toString(), "[(this Collection)]" );


// ---- hashing a cyclic element ---------------------------------------------
// HashSet.add(cyclicStruct) overflowed the native stack and aborted the server.
s = createObject( "java", "java.util.HashSet" ).init();
cyc = {};
cyc.me = cyc;
threw = "";
try { s.add( cyc ); } catch ( any e ) { threw = e.type; }
assert( "adding a self-referencing struct to a HashSet throws StackOverflowError", threw, "java.lang.StackOverflowError" );
assert( "the failed add left the set unchanged", s.size(), 0 );

holder = {};
holder.set = s;
assertTrue( "adding a struct that holds the set is fine", s.add( holder ) );
assert( "and it is stored once", s.size(), 1 );
selfSet = createObject( "java", "java.util.HashSet" ).init();
assertTrue( "a set may contain itself (first add)", selfSet.add( selfSet ) );
assert( "and holds exactly it", selfSet.size(), 1 );

// ---- arity: a CFML error, not a Rust panic ----------------------------------
// Lucee answers each of these with "The function [x] does not exist in the Array".
for ( kind in [ "java.util.ArrayList", "java.util.LinkedList" ] ) {
	l = createObject( "java", kind ).init();
	l.add( "x" );
	calls = {
		"subList()": () => l.subList(),
		"subList(1)": () => l.subList( 1 ),
		"subList(0,1,2)": () => l.subList( 0, 1, 2 ),
		"removeLastOccurrence()": () => l.removeLastOccurrence(),
		"removeFirstOccurrence()": () => l.removeFirstOccurrence()
	};
	for ( label in calls ) {
		msg = "";
		try { calls[ label ](); } catch ( any e ) { msg = e.message; }
		assertTrue( kind & "." & label & " is a catchable error (" & msg & ")", findNoCase( "does not exist in the Array", msg ) > 0 );
		assert( kind & "." & label & " left the list unchanged", l.size(), 1 );
	}
}
ll = createObject( "java", "java.util.LinkedList" ).init();
ll.add( 1 ); ll.add( 2 ); ll.add( 1 );
assertTrue( "removeLastOccurrence(1) still works", ll.removeLastOccurrence( 1 ) );
assert( "removeLastOccurrence took the LAST one", ll.toString(), "[1, 2]" );
sl = createObject( "java", "java.util.ArrayList" ).init();
sl.add( "a" ); sl.add( "b" ); sl.add( "c" );
assert( "subList(1, 3) still works", sl.subList( 1, 3 ).toString(), "[b, c]" );

if ( isRustCFML() ) {
	// ---- duplicate() of a cycle -------------------------------------------------
	// Lucee throws StackOverflowError here; RustCFML builds the copy, keeping the
	// aliasing: the copy's element 0 IS the copy, not the original and not a
	// third object. (Superset, hence the guard.)
	l = createObject( "java", "java.util.ArrayList" ).init();
	l.add( l );
	d = duplicate( l );
	assert( "duplicate of a self-containing list has one element", d.size(), 1 );
	d.add( "marker" );
	assert( "the copy's element is the copy itself", d.get( 0 ).size(), 2 );
	assert( "the original is untouched", l.size(), 1 );

	// Many back-references used to run exponentially (each one a fresh copy).
	p = createObject( "java", "java.util.ArrayList" ).init();
	q = createObject( "java", "java.util.ArrayList" ).init();
	for ( i = 1; i <= 25; i++ ) { p.add( q ); p.add( p ); q.add( p ); q.add( q ); }
	t0 = getTickCount();
	pc = duplicate( p );
	assertTrue( "duplicate of a densely cyclic pair finishes promptly", getTickCount() - t0 < 5000 );
	assert( "copied p has all its elements", pc.size(), 50 );
	qc = pc.get( 0 );
	assertTrue( "the copy of q is not the original q", qc.size() == 50 );
	qc.add( "m" );
	assert( "every reference to q in the copy is one object", pc.get( 2 ).size(), 51 );
	assert( "the original q is untouched", q.size(), 50 );

	// A struct on the cycle, and a set.
	h = createObject( "java", "java.util.ArrayList" ).init();
	hs = { items: h };
	h.add( hs );
	hd = duplicate( h );
	hd.get( 0 ).items.add( "x" );
	assert( "a list-struct cycle keeps its aliasing in the copy", hd.size(), 2 );
	assert( "and leaves the source alone", h.size(), 1 );
	set = createObject( "java", "java.util.LinkedHashSet" ).init();
	set.add( "k" );
	setCopy = duplicate( set );
	setCopy.add( "j" );
	assert( "a plain set copy is independent", set.size(), 1 );
}

suiteEnd();
</cfscript>
