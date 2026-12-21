<cfscript>
// createDynamicProxy()'d functional interfaces handed to java.util.stream — the
// way ColdBox's cbstreams/cbproxies drive it, including the pipeline TestBox's
// CodeBrowser runs (LongStream.rangeClosed -> map -> peek -> toArray, and
// Arrays.stream(Object[]) -> forEach). Passes on Lucee first.
suiteBegin("java.util.stream with createDynamicProxy lambdas");

A  = createObject("java", "java.util.Arrays");
LS = createObject("java", "java.util.stream.LongStream");
IS = createObject("java", "java.util.stream.IntStream");
S  = createObject("java", "java.util.stream.Stream");
C  = createObject("java", "java.util.stream.Collectors");

function px( f, iface ){
	return createDynamicProxy( new java_shims.StreamFn( f ), [ iface ] );
}
function toL( x ){
	return arrayToList( x );
}

// ---- the CodeBrowser pipeline ----
seen = [];
result = LS.rangeClosed( javacast( "long", 1 ), javacast( "long", 5 ) )
	.map( px( ( x ) => x * 2, "java.util.function.LongUnaryOperator" ) )
	.peek( px( ( x ) => arrayAppend( seen, x ), "java.util.function.LongConsumer" ) )
	.toArray();
assert( "rangeClosed.map.peek.toArray", toL( result ), "2,4,6,8,10" );
assert( "peek saw each element", toL( seen ), "2,4,6,8,10" );

// cbstreams declares Function for every primitive map; a CFC proxy bridges it.
result = LS.rangeClosed( javacast( "long", 1 ), javacast( "long", 3 ) )
	.mapToObj( px( ( x ) => "n" & x, "java.util.function.LongFunction" ) )
	.toArray();
assert( "LongStream.mapToObj via LongFunction proxy", toL( result ), "n1,n2,n3" );

// ---- Arrays.stream(Object[]) -> forEach with a Consumer proxy ----
out = [];
A.stream( javacast( "java.lang.Object[]", [ "a", "b", "c" ] ) ).forEach( px( ( x ) => arrayAppend( out, ucase( x ) ), "java.util.function.Consumer" ) );
assert( "forEach Consumer proxy", toL( out ), "A,B,C" );

// ---- Object streams: Function / Predicate / Comparator / BinaryOperator / Supplier ----
st = function(){ return A.stream( javacast( "java.lang.Object[]", [ 5, 3, 8, 1 ] ) ); };
assert( "map Function proxy", toL( st().map( px( ( x ) => x + 1, "java.util.function.Function" ) ).toArray() ), "6,4,9,2" );
assert( "filter Predicate proxy", toL( st().filter( px( ( x ) => x > 2, "java.util.function.Predicate" ) ).toArray() ), "5,3,8" );
assert( "sorted Comparator proxy", toL( st().sorted( px( ( a, b ) => a - b, "java.util.Comparator" ) ).toArray() ), "1,3,5,8" );
assert( "max Comparator proxy", st().max( px( ( a, b ) => a - b, "java.util.Comparator" ) ).get(), 8 );
assert( "min Comparator proxy", st().min( px( ( a, b ) => a - b, "java.util.Comparator" ) ).get(), 1 );
assert( "reduce BinaryOperator proxy", st().reduce( 0, px( ( a, b ) => a + b, "java.util.function.BinaryOperator" ) ), 17 );
assert( "reduce BinaryOperator proxy (Optional)", st().reduce( px( ( a, b ) => a + b, "java.util.function.BinaryOperator" ) ).get(), 17 );
assertTrue( "anyMatch Predicate proxy", st().anyMatch( px( ( x ) => x == 8, "java.util.function.Predicate" ) ) );
assertTrue( "allMatch Predicate proxy", st().allMatch( px( ( x ) => x > 0, "java.util.function.Predicate" ) ) );
assertTrue( "noneMatch Predicate proxy", st().noneMatch( px( ( x ) => x > 100, "java.util.function.Predicate" ) ) );
n = 0;
gen = S.generate( px( () => { n++; return n; }, "java.util.function.Supplier" ) ).limit( 3 ).toArray();
assert( "generate Supplier proxy", toL( gen ), "1,2,3" );
assert( "mapToInt ToIntFunction proxy", st().mapToInt( px( ( x ) => x * 2, "java.util.function.ToIntFunction" ) ).sum(), 34 );

// ---- collectors with proxies ----
g = st().collect( C.groupingBy( px( ( x ) => x > 4 ? "big" : "small", "java.util.function.Function" ) ) );
assert( "groupingBy Function proxy", toL( g.get( "big" ) ) & ";" & toL( g.get( "small" ) ), "5,8;3,1" );
assert( "summingInt ToIntFunction proxy", st().collect( C.summingInt( px( ( x ) => x, "java.util.function.ToIntFunction" ) ) ), 17 );
assert( "averagingDouble ToDoubleFunction proxy", st().collect( C.averagingDouble( px( ( x ) => x, "java.util.function.ToDoubleFunction" ) ) ), 4.25 );
m = st().collect( C.toMap( px( ( x ) => "k" & x, "java.util.function.Function" ), px( ( x ) => x * 2, "java.util.function.Function" ) ) );
assert( "toMap Function proxies", m.get( "k8" ), 16 );
p = st().collect( C.partitioningBy( px( ( x ) => x > 4, "java.util.function.Predicate" ) ) );
assert( "partitioningBy Predicate proxy", toL( p.get( true ) ), "5,8" );

// ---- onClose with a Runnable proxy ----
closed = [];
s2 = st().onClose( px( () => arrayAppend( closed, "x" ), "java.lang.Runnable" ) );
s2.close();
assert( "onClose Runnable proxy runs on close", toL( closed ), "x" );

// ---- Optional from a stream, wrapped the cbproxies way ----
opt = st().max( px( ( a, b ) => a - b, "java.util.Comparator" ) );
assertTrue( "Optional isPresent", opt.isPresent() );
assert( "Optional map via Function proxy", opt.map( px( ( x ) => x * 10, "java.util.function.Function" ) ).get(), 80 );
seenOpt = [];
opt.ifPresent( px( ( x ) => arrayAppend( seenOpt, x ), "java.util.function.Consumer" ) );
assert( "Optional ifPresent via Consumer proxy", toL( seenOpt ), "8" );

suiteEnd();
</cfscript>
