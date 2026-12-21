<cfscript>
// java.util.stream.Collectors via Stream.collect. Passes on Lucee (real java.util.stream) first.
suiteBegin("java.util.stream.Collectors");

A = createObject("java", "java.util.Arrays");
S = createObject("java", "java.util.stream.Stream");
IS = createObject("java", "java.util.stream.IntStream");
C = createObject("java", "java.util.stream.Collectors");

function os( arr ){
	return A.stream( javacast( "java.lang.Object[]", arr ) );
}
function toL( x ){
	return arrayToList( x );
}
words = [ "apple", "avocado", "banana", "blueberry", "cherry" ];

// ---- toList / toSet ----
l = os( [ 3, 1, 2 ] ).collect( C.toList() );
assert( "toList keeps encounter order", toL( l ), "3,1,2" );
assert( "toList size()", l.size(), 3 );
assert( "toList get(0)", l.get( 0 ), 3 );
assert( "arraySlice of a collected list", toL( arraySlice( l, 2 ) ), "1,2" );
st = os( [ 1, 2, 2, 3, 3, 3 ] ).collect( C.toSet() );
assert( "toSet drops duplicates", st.size(), 3 );
assertTrue( "toSet contains", st.contains( 2 ) );
assertFalse( "toSet does not contain", st.contains( 9 ) );

// ---- joining / counting ----
assert( "joining plain", os( [ "a", "b", "c" ] ).collect( C.joining() ), "abc" );
assert( "joining separator", os( [ "a", "b", "c" ] ).collect( C.joining( ", " ) ), "a, b, c" );
assert( "joining with prefix/suffix", os( [ "a", "b" ] ).collect( C.joining( "-", "[", "]" ) ), "[a-b]" );
assert( "joining empty", S.empty().collect( C.joining( ",", "<", ">" ) ), "<>" );
assert( "counting", os( words ).collect( C.counting() ), 5 );

// ---- numeric collectors ----
assert( "summingInt", os( words ).collect( C.summingInt( ( w ) => len( w ) ) ), 33 );
assert( "summingLong", os( words ).collect( C.summingLong( ( w ) => len( w ) ) ), 33 );
assert( "summingDouble", os( [ 1.5, 2.5 ] ).collect( C.summingDouble( ( x ) => x ) ), 4 );
assert( "averagingInt", os( [ 1, 2, 3, 4 ] ).collect( C.averagingInt( ( x ) => x ) ), 2.5 );
assert( "averagingDouble", os( [ 1, 2 ] ).collect( C.averagingDouble( ( x ) => x ) ), 1.5 );
assert( "averagingLong", os( [ 2, 4 ] ).collect( C.averagingLong( ( x ) => x ) ), 3 );
assert( "averaging of empty is 0", S.empty().collect( C.averagingInt( ( x ) => x ) ), 0 );
sm = os( [ 4, 8 ] ).collect( C.summarizingInt( ( x ) => x ) );
assert( "summarizingInt count", sm.getCount(), 2 );
assert( "summarizingInt sum", sm.getSum(), 12 );
assert( "summarizingInt min/max", sm.getMin() & "/" & sm.getMax(), "4/8" );
assert( "summarizingInt average", sm.getAverage(), 6 );
sm = os( [ 1.5, 2.5 ] ).collect( C.summarizingDouble( ( x ) => x ) );
assert( "summarizingDouble sum", sm.getSum(), 4 );

// ---- minBy / maxBy / reducing ----
assert( "maxBy", os( words ).collect( C.maxBy( ( a, b ) => len( a ) - len( b ) ) ).get(), "blueberry" );
assert( "minBy", os( words ).collect( C.minBy( ( a, b ) => len( a ) - len( b ) ) ).get(), "apple" );
assertFalse( "maxBy of empty", S.empty().collect( C.maxBy( ( a, b ) => a - b ) ).isPresent() );
assert( "reducing identity", os( [ 1, 2, 3 ] ).collect( C.reducing( 0, ( a, b ) => a + b ) ), 6 );
assert( "reducing identity+mapper", os( words ).collect( C.reducing( 0, ( w ) => len( w ), ( a, b ) => a + b ) ), 33 );
assert( "reducing no identity", os( [ 2, 3 ] ).collect( C.reducing( ( a, b ) => a * b ) ).get(), 6 );

// ---- groupingBy ----
g = os( words ).collect( C.groupingBy( ( w ) => left( w, 1 ) ) );
assert( "groupingBy size", g.size(), 3 );
assert( "groupingBy a", toL( g.get( "a" ) ), "apple,avocado" );
assert( "groupingBy b", toL( g.get( "b" ) ), "banana,blueberry" );
assert( "groupingBy c", toL( g.get( "c" ) ), "cherry" );
assertTrue( "groupingBy containsKey", g.containsKey( "a" ) );
g = os( words ).collect( C.groupingBy( ( w ) => left( w, 1 ), C.counting() ) );
assert( "groupingBy + counting", g.get( "a" ) & "," & g.get( "b" ) & "," & g.get( "c" ), "2,2,1" );
g = os( words ).collect( C.groupingBy( ( w ) => left( w, 1 ), C.mapping( ( w ) => len( w ), C.toList() ) ) );
assert( "groupingBy + mapping", toL( g.get( "b" ) ), "6,9" );
g = os( words ).collect( C.groupingBy( ( w ) => left( w, 1 ), C.joining( "|" ) ) );
assert( "groupingBy + joining", g.get( "a" ), "apple|avocado" );
g = os( words ).collect( C.groupingBy( ( w ) => left( w, 1 ), C.summingInt( ( w ) => len( w ) ) ) );
assert( "groupingBy + summingInt", g.get( "a" ), 12 );
g = os( words ).collect( C.groupingBy( ( w ) => len( w ) > 5 ? "long" : "short" ) );
assert( "groupingBy long/short", toL( g.get( "short" ) ) & ";" & toL( g.get( "long" ) ), "apple;avocado,banana,blueberry,cherry" );

// ---- partitioningBy ----
p = os( [ 1, 2, 3, 4, 5 ] ).collect( C.partitioningBy( ( x ) => x > 2 ) );
assert( "partitioningBy true", toL( p.get( true ) ), "3,4,5" );
assert( "partitioningBy false", toL( p.get( false ) ), "1,2" );
p = os( [ 1, 2, 3, 4, 5 ] ).collect( C.partitioningBy( ( x ) => x > 2, C.counting() ) );
assert( "partitioningBy + counting", p.get( true ) & "," & p.get( false ), "3,2" );

// ---- toMap ----
m = os( words ).collect( C.toMap( ( w ) => w, ( w ) => len( w ) ) );
assert( "toMap size", m.size(), 5 );
assert( "toMap get", m.get( "banana" ), 6 );
m = os( words ).collect( C.toMap( ( w ) => left( w, 1 ), ( w ) => len( w ), ( a, b ) => a + b ) );
assert( "toMap merge", m.get( "a" ) & "," & m.get( "b" ) & "," & m.get( "c" ), "12,15,6" );
try {
	os( words ).collect( C.toMap( ( w ) => left( w, 1 ), ( w ) => len( w ) ) );
	threw = "";
} catch ( any e ) {
	threw = e.type;
}
assert( "toMap duplicate key throws IllegalStateException", threw, "java.lang.IllegalStateException" );

// ---- collectingAndThen / filtering / flatMapping ----
assert( "collectingAndThen", os( [ 1, 2, 3 ] ).collect( C.collectingAndThen( C.toList(), ( l ) => l.size() ) ), 3 );
assert( "filtering", toL( os( [ 1, 2, 3, 4 ] ).collect( C.filtering( ( x ) => x > 2, C.toList() ) ) ), "3,4" );
assert( "mapping to joining", os( words ).collect( C.mapping( ( w ) => ucase( left( w, 1 ) ), C.joining() ) ), "AABBC" );

// ---- the 3-argument collect ----
acc = os( [ 1, 2, 3 ] ).collect( () => [], ( l, x ) => arrayAppend( l, x * 2 ), ( a, b ) => arrayAppend( a, b, true ) );
assert( "collect(supplier, accumulator, combiner)", toL( acc ), "2,4,6" );

// ---- peek order inside a collector pipeline ----
log = [];
os( [ 1, 2 ] ).peek( ( x ) => arrayAppend( log, "p" & x ) ).collect( C.groupingBy( ( x ) => { arrayAppend( log, "k" & x ); return "g"; } ) );
assert( "classifier runs per element, interleaved with peek", toL( log ), "p1,k1,p2,k2" );

suiteEnd();
</cfscript>
