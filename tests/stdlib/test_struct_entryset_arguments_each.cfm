<cfscript>
// Struct.entrySet() yields java.util.Map.Entry objects, and arguments.each()
// walks only the arguments (cbstreams' Stream.of() relies on both).
suiteBegin("struct.entrySet entries and arguments.each");

es = { a: 1 }.entrySet();
assert( "entrySet size", arrayLen( es ), 1 );
for ( e in es ) {
	assert( "entry getKey", ucase( e.getKey() ), "A" );
	assert( "entry getValue", e.getValue(), 1 );
}

function collectArgs(){
	var seen = [];
	arguments.each( function( k, v ){
		arrayAppend( seen, k & "=" & v );
	} );
	return arrayToList( seen );
}
assert( "arguments.each skips engine markers", collectArgs( "a", "hello" ), "1=a,2=hello" );

suiteEnd();
</cfscript>
