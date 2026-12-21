<cfscript>
// IntStream / LongStream / DoubleStream. Passes on Lucee (real java.util.stream) first.
suiteBegin("java.util.stream primitive streams");

A  = createObject("java", "java.util.Arrays");
IS = createObject("java", "java.util.stream.IntStream");
LS = createObject("java", "java.util.stream.LongStream");
DS = createObject("java", "java.util.stream.DoubleStream");
C  = createObject("java", "java.util.stream.Collectors");

function toL( x ){
	return arrayToList( x );
}
function lsr( a, b ){
	return LS.rangeClosed( javacast( "long", a ), javacast( "long", b ) );
}

// ---- ranges ----
assert( "IntStream.range exclusive", toL( IS.range( 1, 5 ).toArray() ), "1,2,3,4" );
assert( "IntStream.rangeClosed", toL( IS.rangeClosed( 1, 5 ).toArray() ), "1,2,3,4,5" );
assert( "LongStream.range", toL( LS.range( javacast( "long", 3 ), javacast( "long", 6 ) ).toArray() ), "3,4,5" );
assert( "LongStream.rangeClosed", toL( lsr( 1, 4 ).toArray() ), "1,2,3,4" );
assert( "empty range", arrayLen( IS.range( 5, 5 ).toArray() ), 0 );
assert( "range count", lsr( 1, 1000 ).count(), 1000 );

// ---- sum / average / min / max ----
assert( "IntStream.sum", IS.rangeClosed( 1, 100 ).sum(), 5050 );
assert( "LongStream.sum", lsr( 1, 10 ).sum(), 55 );
assert( "empty sum", IS.range( 0, 0 ).sum(), 0 );
assert( "average", lsr( 1, 4 ).average().getAsDouble(), 2.5 );
assertFalse( "average of empty", IS.range( 0, 0 ).average().isPresent() );
assert( "min", IS.of( javacast( "int[]", [ 4, 2, 9 ] ) ).min().getAsInt(), 2 );
assert( "max", IS.of( javacast( "int[]", [ 4, 2, 9 ] ) ).max().getAsInt(), 9 );
assertFalse( "max of empty", IS.range( 0, 0 ).max().isPresent() );
assert( "OptionalDouble toString", lsr( 1, 4 ).average().toString(), "OptionalDouble[2.5]" );
assert( "OptionalInt toString", IS.rangeClosed( 1, 3 ).max().toString(), "OptionalInt[3]" );
assert( "OptionalInt empty toString", IS.range( 0, 0 ).max().toString(), "OptionalInt.empty" );

// ---- IntStream.sum wraps at 32 bits, LongStream does not ----
assert( "int sum overflows like Java int", IS.of( javacast( "int[]", [ 2147483647, 1 ] ) ).sum(), -2147483648 );
assert( "long sum does not overflow", LS.of( javacast( "long[]", [ 2147483647, 1 ] ) ).sum(), 2147483648 );

// ---- map stays primitive; mapToObj / boxed leave it ----
assert( "map", toL( lsr( 1, 3 ).map( ( x ) => x * 2 ).toArray() ), "2,4,6" );
assert( "filter", toL( IS.rangeClosed( 1, 6 ).filter( ( x ) => x % 2 == 0 ).toArray() ), "2,4,6" );
assert( "mapToObj", toL( IS.rangeClosed( 1, 3 ).mapToObj( ( x ) => "n" & x ).toArray() ), "n1,n2,n3" );
assert( "boxed", toL( IS.rangeClosed( 1, 3 ).boxed().collect( C.toList() ) ), "1,2,3" );
assert( "asLongStream sum", IS.rangeClosed( 1, 4 ).asLongStream().sum(), 10 );
assert( "asDoubleStream average", IS.rangeClosed( 1, 4 ).asDoubleStream().average().getAsDouble(), 2.5 );
assert( "mapToInt from object stream", A.stream( javacast( "java.lang.Object[]", [ "a", "bb", "ccc" ] ) ).mapToInt( ( s ) => len( s ) ).sum(), 6 );
assert( "sorted + limit", toL( IS.of( javacast( "int[]", [ 5, 3, 9, 1 ] ) ).sorted().limit( 2 ).toArray() ), "1,3" );
assert( "distinct", toL( IS.of( javacast( "int[]", [ 1, 1, 2, 2, 3 ] ) ).distinct().toArray() ), "1,2,3" );
assert( "reduce identity", lsr( 1, 5 ).reduce( javacast( "long", 1 ), ( a, b ) => a * b ), 120 );
assert( "reduce no identity", lsr( 1, 5 ).reduce( ( a, b ) => a + b ).getAsLong(), 15 );
assertTrue( "anyMatch", IS.rangeClosed( 1, 5 ).anyMatch( ( x ) => x == 3 ) );
assertTrue( "allMatch", IS.rangeClosed( 1, 5 ).allMatch( ( x ) => x > 0 ) );
assertTrue( "noneMatch", IS.rangeClosed( 1, 5 ).noneMatch( ( x ) => x > 5 ) );
assert( "findFirst", lsr( 5, 9 ).findFirst().getAsLong(), 5 );

// ---- laziness on primitive streams ----
n = 0;
r = LS.iterate( javacast( "long", 1 ), ( x ) => x + 1 ).peek( ( x ) => n++ ).limit( 4 ).toArray();
assert( "iterate+peek+limit", toL( r ), "1,2,3,4" );
assert( "peek ran for the 4 elements taken", n, 4 );

// ---- DoubleStream ----
assert( "double sum", DS.of( javacast( "double[]", [ 1.5, 2.5, 3 ] ) ).sum(), 7 );
assert( "double average", DS.of( javacast( "double[]", [ 1, 2 ] ) ).average().getAsDouble(), 1.5 );
assert( "double compensated sum", DS.of( javacast( "double[]", [ 0.1, 0.2, 0.3 ] ) ).sum(), 0.6 );
assert( "double max", DS.of( javacast( "double[]", [ 1.5, 9.25, 3 ] ) ).max().getAsDouble(), 9.25 );
assert( "double map", toL( DS.of( javacast( "double[]", [ 1, 2 ] ) ).map( ( x ) => x / 2 ).toArray() ), "0.5,1" );

// ---- summaryStatistics ----
st = IS.rangeClosed( 1, 4 ).summaryStatistics();
assert( "stats count", st.getCount(), 4 );
assert( "stats sum", st.getSum(), 10 );
assert( "stats min", st.getMin(), 1 );
assert( "stats max", st.getMax(), 4 );
assert( "stats average", st.getAverage(), 2.5 );
assert( "IntSummaryStatistics toString", st.toString(), "IntSummaryStatistics{count=4, sum=10, min=1, average=2.500000, max=4}" );
st = lsr( 1, 4 ).summaryStatistics();
assert( "LongSummaryStatistics toString", st.toString(), "LongSummaryStatistics{count=4, sum=10, min=1, average=2.500000, max=4}" );
st = DS.of( javacast( "double[]", [ 1.5, 2.5 ] ) ).summaryStatistics();
assert( "DoubleSummaryStatistics toString", st.toString(), "DoubleSummaryStatistics{count=2, sum=4.000000, min=1.500000, average=2.000000, max=2.500000}" );
st = IS.range( 0, 0 ).summaryStatistics();
assert( "empty IntSummaryStatistics min", st.getMin(), 2147483647 );
assert( "empty IntSummaryStatistics max", st.getMax(), -2147483648 );
assert( "empty average", st.getAverage(), 0 );

// ---- Arrays.stream(typed array) picks the primitive stream ----
assert( "Arrays.stream(int[]) sum", A.stream( javacast( "int[]", [ 1, 2, 3 ] ) ).sum(), 6 );
assert( "Arrays.stream(long[]) average", A.stream( javacast( "long[]", [ 1, 2 ] ) ).average().getAsDouble(), 1.5 );
assert( "Arrays.stream(double[]) max", A.stream( javacast( "double[]", [ 1.5, 0.5 ] ) ).max().getAsDouble(), 1.5 );
assert( "Arrays.stream(int[], from, to)", toL( A.stream( javacast( "int[]", [ 1, 2, 3, 4 ] ), javacast( "int", 1 ), javacast( "int", 3 ) ).toArray() ), "2,3" );

suiteEnd();
</cfscript>
