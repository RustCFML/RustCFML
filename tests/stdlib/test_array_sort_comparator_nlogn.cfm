<cfscript>
// GH #574: arraySort(arr, closure) / arr.sort(closure) must be O(n log n) in
// comparator calls (was an insertion sort: ~n^2/4), while keeping the
// stable ordering and the TestBox always-negative "reverse" behaviour (#233).
function mkNums( n ) {
    var nums = [];
    for ( var i = 1; i <= n; i++ ) arrayAppend( nums, ( i * 7919 ) mod 10007 );
    return nums;
}
function isAscending( a ) {
    for ( var i = 2; i <= arrayLen( a ); i++ ) if ( a[ i - 1 ] > a[ i ] ) return false;
    return true;
}

suiteBegin( "arraySort comparator is O(n log n) (GH 574)" );

request.sortCalls = 0;
a = mkNums( 4000 );
arraySort( a, function( x, y ) { request.sortCalls++; return x - y; } );
assertTrue( "arraySort(fn) sorted ascending", isAscending( a ) );
assertTrue( "arraySort(fn) calls within n log n bound", request.sortCalls <= 4000 * 12 );

request.sortCalls = 0;
b = mkNums( 4000 );
b.sort( function( x, y ) { request.sortCalls++; return x - y; } );
assertTrue( "arr.sort(fn) sorted ascending", isAscending( b ) );
assertTrue( "arr.sort(fn) calls within n log n bound", request.sortCalls <= 4000 * 12 );

// stability: sort by key only, ties keep input order
recs = [];
for ( i = 1; i <= 50; i++ ) arrayAppend( recs, { k: i mod 3, seq: i } );
arraySort( recs, function( x, y ) { return x.k - y.k; } );
stable = true;
for ( i = 2; i <= 50; i++ ) {
    if ( recs[ i - 1 ].k == recs[ i ].k && recs[ i - 1 ].seq > recs[ i ].seq ) stable = false;
}
assertTrue( "stable for equal keys", stable );

// TestBox reverse idiom: an always-negative comparator reverses the array
r = [ 1, 2, 3, 4, 5, 6, 7 ];
arraySort( r, function() { return -1; } );
assert( "always-negative comparator reverses (BIF)", arrayToList( r ), "7,6,5,4,3,2,1" );
r2 = [ 1, 2, 3, 4, 5, 6, 7 ];
r2.sort( function() { return -1; } );
assert( "always-negative comparator reverses (member)", arrayToList( r2 ), "7,6,5,4,3,2,1" );

suiteEnd();
</cfscript>
