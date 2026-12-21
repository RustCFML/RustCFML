<cfscript>
suiteBegin( "structSort over a java.util map (CacheBox eviction index)" );

function sortedHits( required string className ) {
	var m = createObject( "java", arguments.className ).init();
	m.put( "a", { hits=3, created=1 } );
	m.put( "b", { hits=1, created=2 } );
	m.put( "c", { hits=2, created=3 } );
	return {
		  byHits    = arrayToList( structSort( m, "numeric", "asc", "hits" ) )
		, byCreated = arrayToList( structSort( m, "numeric", "desc", "created" ) )
		, count     = structCount( m )
	};
}

chm = sortedHits( "java.util.concurrent.ConcurrentHashMap" );
assert( "ConcurrentHashMap sorts by a sub-element, ascending", lCase( chm.byHits ), "b,c,a" );
assert( "ConcurrentHashMap sorts by a sub-element, descending", lCase( chm.byCreated ), "c,b,a" );
assert( "ConcurrentHashMap holds only its own entries", chm.count, 3 );

lhm = sortedHits( "java.util.LinkedHashMap" );
assert( "LinkedHashMap sorts by a sub-element", lCase( lhm.byHits ), "b,c,a" );

hm = sortedHits( "java.util.HashMap" );
assert( "HashMap sorts by a sub-element", lCase( hm.byHits ), "b,c,a" );

flat = createObject( "java", "java.util.concurrent.ConcurrentHashMap" ).init();
flat.put( "x", 30 );
flat.put( "y", 10 );
flat.put( "z", 20 );
assert( "a map of plain numbers sorts without a path", lCase( arrayToList( structSort( flat, "numeric" ) ) ), "y,z,x" );

empty = createObject( "java", "java.util.concurrent.ConcurrentHashMap" ).init();
assert( "an empty map sorts to an empty array", arrayLen( structSort( empty, "numeric", "asc", "hits" ) ), 0 );

suiteEnd();
</cfscript>
