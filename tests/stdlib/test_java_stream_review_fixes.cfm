<cfscript>
// java.util.stream: short-circuit scoping, element identity, date ordering,
// primitive flatMap, and error propagation from functional-interface CFCs.
// Written to pass on Lucee (real java.util.stream) first.
suiteBegin("java.util.stream review fixes");

A  = createObject("java", "java.util.Arrays");
S  = createObject("java", "java.util.stream.Stream");
IS = createObject("java", "java.util.stream.IntStream");

function os( arr ){
	return A.stream( javacast( "java.lang.Object[]", arr ) );
}
function pred( f ){
	return createDynamicProxy( new java_shims.StreamFn( f ), [ "java.util.function.Predicate" ] );
}
function fn( f ){
	return createDynamicProxy( new java_shims.StreamFn( f ), [ "java.util.function.Function" ] );
}
function ifn( f ){
	return createDynamicProxy( new java_shims.StreamFn( f ), [ "java.util.function.IntFunction" ] );
}
function toL( x ){
	return arrayToList( x );
}

// ---- an upstream limit/takeWhile must not stop a sorted() barrier from emitting ----
assert( "limit then sorted", toL( os( [ 3, 1, 2, 5, 4 ] ).limit( 3 ).sorted().toArray() ), "1,2,3" );
assert( "takeWhile then sorted", toL( os( [ 3, 1, 2, 9, 0 ] ).takeWhile( pred( ( x ) => x < 5 ) ).sorted().toArray() ), "1,2,3" );
assert( "limit then sorted then limit", toL( os( [ 5, 4, 3, 2, 1 ] ).limit( 4 ).sorted().limit( 2 ).toArray() ), "2,3" );
assert( "limit, sorted, count", os( [ 5, 4, 3, 2, 1 ] ).limit( 2 ).sorted().count(), 2 );

// ---- a limit inside a concat input / flatMap inner stream ends only that stream ----
assert( "concat with a limited first input", toL( S.concat( os( [ 1, 2, 3 ] ).limit( 1 ), os( [ 4, 5 ] ) ).toArray() ), "1,4,5" );
assert( "concat with a takeWhile second input", toL( S.concat( os( [ 1, 2 ] ), os( [ 3, 9, 4 ] ).takeWhile( pred( ( x ) => x < 5 ) ) ).toArray() ), "1,2,3" );
assert( "flatMap with a limited inner stream", toL( os( [ 1, 2, 3 ] ).flatMap( fn( ( x ) => os( [ x, x * 10, x * 100 ] ).limit( 2 )  ) ).toArray() ), "1,10,2,20,3,30" );
assert( "flatMap with a takeWhile inner stream", toL( os( [ 1, 2 ] ).flatMap( fn( ( x ) => os( [ x, 50, x ] ).takeWhile( pred( ( y ) => y < 10 ) )  ) ).toArray() ), "1,2" );
assert( "outer limit still stops through flatMap", toL( os( [ 1, 2, 3 ] ).flatMap( fn( ( x ) => os( [ x, x * 10 ] )  ) ).limit( 3 ).toArray() ), "1,10,2" );
assert( "outer limit still stops through concat", toL( S.concat( os( [ 1, 2 ] ), os( [ 3, 4 ] ) ).limit( 3 ).toArray() ), "1,2,3" );

// ---- element identity ----
LS = createObject("java", "java.util.stream.LongStream");
big = LS.rangeClosed( javacast( "long", "9007199254740992" ), javacast( "long", "9007199254740993" ) );
assert( "distinct keeps large longs apart", big.boxed().distinct().count(), 2 );
d1 = createDateTime( 2020, 1, 1, 0, 0, 0, 0 );
d2 = createDateTime( 2020, 1, 1, 0, 0, 0, 5 );
assert( "distinct keeps dates that differ in milliseconds apart", os( [ d1, d2, d1 ] ).distinct().count(), 2 );
cfcA = new java_shims.StreamFn( ( x ) => x );
cfcB = new java_shims.StreamFn( ( x ) => x );
assert( "distinct keeps distinct component instances apart", os( [ cfcA, cfcB, cfcA ] ).distinct().count(), 2 );

// ---- sorted() on dates ----
d3 = createDateTime( 2019, 6, 1, 0, 0, 0, 0 );
sortedDates = os( [ d1, d3, d2 ] ).sorted().toArray();
assert( "sorted dates, first", sortedDates[ 1 ] == d3, true );
assert( "sorted dates, second", sortedDates[ 2 ] == d1, true );
assert( "sorted dates, third", sortedDates[ 3 ] == d2, true );

// ---- flatMap on a primitive stream ----
assert( "IntStream.flatMap", toL( A.stream( javacast( "int[]", [ 1, 2 ] ) ).flatMap( ifn( ( x ) => A.stream( javacast( "int[]", [ x, x * 10 ] ) )  ) ).toArray() ), "1,10,2,20" );
assert( "IntStream.flatMap then sum", A.stream( javacast( "int[]", [ 1, 2 ] ) ).flatMap( ifn( ( x ) => IS.rangeClosed( 1, x )  ) ).sum(), 4 );
assertThrows( "flatMap whose function returns a non-stream", function(){
	os( [ 1, 2 ] ).flatMap( fn( ( x ) => x  ) ).toArray();
} );
try {
	os( [ 1, 2 ] ).flatMap( fn( ( x ) => x  ) ).toArray();
	notStreamMsg = "";
} catch ( any e ) {
	notStreamMsg = e.message;
}
assert( "a non-stream flatMap result is not reported as an already-used stream", findNoCase( "already been operated", notStreamMsg ), 0 );

// ---- an error raised inside the SAM method must propagate ----
bad = createDynamicProxy( new java_shims.StreamBadFn(), [ "java.util.function.Function" ] );
thrown = "";
try {
	os( [ 1 ] ).map( bad ).toArray();
} catch ( any e ) {
	thrown = e.message;
}
assert( "missing function raised inside apply() propagates", findNoCase( "noSuchHelper", thrown ) > 0, true );

suiteEnd();
</cfscript>
