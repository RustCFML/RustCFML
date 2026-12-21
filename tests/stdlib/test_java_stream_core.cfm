<cfscript>
// java.util.stream.Stream over Arrays.stream: lazy pipeline semantics.
// Written to pass on Lucee (real java.util.stream) first.
suiteBegin("java.util.stream.Stream core");

A = createObject("java", "java.util.Arrays");
S = createObject("java", "java.util.stream.Stream");
C = createObject("java", "java.util.stream.Collectors");

function os( arr ){
	return A.stream( javacast( "java.lang.Object[]", arr ) );
}
function toL( x ){
	return arrayToList( x );
}

// ---- basic pipeline ----
assert( "map/filter/toArray", toL( os( [ 1, 2, 3, 4, 5, 6 ] ).filter( ( x ) => x % 2 == 0 ).map( ( x ) => x * 10 ).toArray() ), "20,40,60" );
assert( "count", os( [ "a", "b", "c" ] ).count(), 3 );
assert( "limit", toL( os( [ 1, 2, 3, 4 ] ).limit( 2 ).toArray() ), "1,2" );
assert( "skip", toL( os( [ 1, 2, 3, 4 ] ).skip( 3 ).toArray() ), "4" );
assert( "skip past end", arrayLen( os( [ 1, 2 ] ).skip( 5 ).toArray() ), 0 );
assert( "distinct keeps first", toL( os( [ 3, 1, 3, 2, 1 ] ).distinct().toArray() ), "3,1,2" );
assert( "sorted natural strings", toL( os( [ "pear", "apple", "fig" ] ).sorted().toArray() ), "apple,fig,pear" );
assert( "sorted comparator", toL( os( [ 3, 1, 2 ] ).sorted( ( a, b ) => b - a ).toArray() ), "3,2,1" );
assert( "sorted comparator is stable", toL( os( [ "bb", "a", "cc", "d" ] ).sorted( ( a, b ) => len( a ) - len( b ) ).toArray() ), "a,d,bb,cc" );
assert( "empty toArray", arrayLen( S.empty().toArray() ), 0 );
assert( "takeWhile", toL( os( [ 1, 2, 5, 1 ] ).takeWhile( ( x ) => x < 4 ).toArray() ), "1,2" );
assert( "dropWhile", toL( os( [ 1, 2, 5, 1 ] ).dropWhile( ( x ) => x < 4 ).toArray() ), "5,1" );
assert( "flatMap", toL( os( [ 1, 2 ] ).flatMap( ( x ) => os( [ x, x * 10 ] ) ).toArray() ), "1,10,2,20" );

// ---- Optional-returning terminals ----
o = os( [ 7, 8 ] ).findFirst();
assertTrue( "findFirst present", o.isPresent() );
assert( "findFirst get", o.get(), 7 );
assertFalse( "findFirst empty", S.empty().findFirst().isPresent() );
assert( "findAny get", os( [ 5 ] ).findAny().get(), 5 );
assert( "max with comparator", os( [ 3, 9, 4 ] ).max( ( a, b ) => a - b ).get(), 9 );
assert( "min with comparator", os( [ 3, 9, 4 ] ).min( ( a, b ) => a - b ).get(), 3 );
assertFalse( "max of empty", S.empty().max( ( a, b ) => a - b ).isPresent() );
assert( "reduce with identity", os( [ 1, 2, 3, 4 ] ).reduce( 0, ( a, b ) => a + b ), 10 );
assert( "reduce without identity", os( [ 1, 2, 3, 4 ] ).reduce( ( a, b ) => a * b ).get(), 24 );
assertFalse( "reduce of empty", S.empty().reduce( ( a, b ) => a + b ).isPresent() );
assert( "orElse on empty", S.empty().findFirst().orElse( "none" ), "none" );

// ---- match short-circuits ----
seen = [];
assertTrue( "anyMatch", os( [ 1, 2, 3, 4 ] ).anyMatch( ( x ) => { arrayAppend( seen, x ); return x == 2; } ) );
assert( "anyMatch stops at first hit", toL( seen ), "1,2" );
seen = [];
assertFalse( "allMatch", os( [ 1, 2, 3 ] ).allMatch( ( x ) => { arrayAppend( seen, x ); return x < 2; } ) );
assert( "allMatch stops at first miss", toL( seen ), "1,2" );
assertTrue( "noneMatch", os( [ 1, 2, 3 ] ).noneMatch( ( x ) => x > 5 ) );
assertTrue( "allMatch on empty", S.empty().allMatch( ( x ) => false ) );
assertFalse( "anyMatch on empty", S.empty().anyMatch( ( x ) => true ) );

// ---- laziness / ordering of side effects ----
log = [];
st = os( [ 1, 2, 3 ] ).peek( ( x ) => arrayAppend( log, "p" & x ) ).map( ( x ) => { arrayAppend( log, "m" & x ); return x; } );
assert( "nothing runs before the terminal op", arrayLen( log ), 0 );
st.toArray();
assert( "elements flow one at a time through the stages", toL( log ), "p1,m1,p2,m2,p3,m3" );

log = [];
os( [ 1, 2, 3 ] ).peek( ( x ) => arrayAppend( log, "a" & x ) ).filter( ( x ) => x > 1 ).findFirst();
assert( "findFirst short-circuits the pipeline", toL( log ), "a1,a2" );

log = [];
os( [ 1, 2, 3 ] ).peek( ( x ) => arrayAppend( log, "a" & x ) ).sorted( ( a, b ) => b - a ).peek( ( x ) => arrayAppend( log, "b" & x ) ).toArray();
assert( "sorted is a barrier", toL( log ), "a1,a2,a3,b3,b2,b1" );

n = 0;
r = S.generate( () => { n++; return n; } ).limit( 3 ).toArray();
assert( "generate+limit values", toL( r ), "1,2,3" );
assert( "generate supplier runs exactly limit times", n, 3 );
assert( "iterate+limit", toL( S.iterate( 1, ( x ) => x * 2 ).limit( 5 ).toArray() ), "1,2,4,8,16" );
assert( "iterate with hasNext", toL( S.iterate( 1, ( x ) => x < 40, ( x ) => x * 3 ).toArray() ), "1,3,9,27" );

// count() of a sized pipeline does not run peek (JDK 9+); a filtered one does
log = [];
cnt = os( [ 1, 2, 3 ] ).peek( ( x ) => arrayAppend( log, x ) ).count();
assert( "sized count value", cnt, 3 );
assert( "sized count skips peek", arrayLen( log ), 0 );
log = [];
cnt = os( [ 1, 2, 3 ] ).peek( ( x ) => arrayAppend( log, x ) ).filter( ( x ) => true ).count();
assert( "filtered count value", cnt, 3 );
assert( "filtered count runs peek", arrayLen( log ), 3 );

// ---- single use ----
st = os( [ 1, 2 ] );
st.count();
try {
	st.count();
	threw = "";
} catch ( any e ) {
	threw = e.type & "|" & e.message;
}
assert( "reuse after terminal op throws IllegalStateException", threw, "java.lang.IllegalStateException|stream has already been operated upon or closed" );

st = os( [ 1, 2 ] );
st.map( ( x ) => x );
try {
	st.filter( ( x ) => true );
	threw = "";
} catch ( any e ) {
	threw = e.type;
}
assert( "reuse after an intermediate op throws", threw, "java.lang.IllegalStateException" );

// ---- concat / builder ----
assert( "concat", toL( S.concat( os( [ 1, 2 ] ), os( [ 3 ] ) ).toArray() ), "1,2,3" );
b = S.builder();
b.add( "x" ).add( "y" );
assert( "builder", toL( b.build().toArray() ), "x,y" );
try {
	b.add( "z" );
	threw = "";
} catch ( any e ) {
	threw = e.type;
}
assert( "builder add after build throws", threw, "java.lang.IllegalStateException" );

// ---- parallel() runs, isParallel reports what was asked ----
p = os( [ 1, 2, 3, 4 ] ).parallel();
assertTrue( "isParallel after parallel()", p.isParallel() );
assert( "parallel results are the ordered results", toL( p.map( ( x ) => x + 1 ).toArray() ), "2,3,4,5" );
assertFalse( "sequential() resets", os( [ 1 ] ).parallel().sequential().isParallel() );
assertFalse( "default not parallel", os( [ 1 ] ).isParallel() );

// ---- onClose ----
closed = [];
st = os( [ 1, 2 ] ).onClose( () => arrayAppend( closed, "closed" ) );
st.toArray();
assert( "terminal op does not run close handlers", arrayLen( closed ), 0 );
st.close();
assert( "close() runs them", toL( closed ), "closed" );

// ---- forEach ----
acc = [];
os( [ "a", "b" ] ).forEach( ( x ) => arrayAppend( acc, ucase( x ) ) );
assert( "forEach", toL( acc ), "A,B" );
acc = [];
os( [ "a", "b" ] ).forEachOrdered( ( x ) => arrayAppend( acc, x ) );
assert( "forEachOrdered", toL( acc ), "a,b" );

// ---- iterator ----
it = os( [ 1, 2 ] ).iterator();
out = [];
while ( it.hasNext() ) {
	arrayAppend( out, it.next() );
}
assert( "iterator", toL( out ), "1,2" );

// ---- Arrays.stream(array, from, to) ----
assert( "Arrays.stream range", toL( A.stream( javacast( "java.lang.Object[]", [ 1, 2, 3, 4 ] ), javacast( "int", 1 ), javacast( "int", 3 ) ).toArray() ), "2,3" );

// ---- element exceptions propagate ----
try {
	os( [ 1 ] ).map( ( x ) => { throw( type = "custom.boom", message = "boom" ); } ).toArray();
	threw = "";
} catch ( any e ) {
	threw = e.message;
}
assert( "exception from a lambda propagates", threw, "boom" );

suiteEnd();
</cfscript>
