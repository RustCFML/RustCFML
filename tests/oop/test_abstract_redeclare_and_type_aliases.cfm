<cfscript>
suiteBegin("abstract re-declaration over an implementation; type aliases in signatures");

function newOf( n ) {
	return createObject( "component", "oop.fixtures.abstract_redeclare." & n );
}
function detailOf( n ) {
	try { newOf( n ); } catch ( any e ) { return e.detail; }
	return "no error";
}

// Twice each: the second construction replays the class from its shared tables.
for ( pass in [ "first", "second" ] ) {
	assert( pass & ": an implementation above the re-declaration counts", newOf( "Kid" ).f( "1" ), "base" );
	assert( pass & ": re-declared abstract twice", newOf( "Kid2" ).f( "1" ), "base" );
	assert( pass & ": super reaches the implementation, not the abstract one", newOf( "KidO" ).f( "1" ), "kid>base" );
	assert( pass & ": an override matching a changed re-declaration", newOf( "KidReBadO" ).f( 1 ), 5 );
}
assertTrue( "the inherited implementation must match the re-declaration",
	findNoCase( "return type [string] does not match", detailOf( "KidReBad" ) ) == 1 );
assertTrue( "a private implementation does not satisfy a public re-declaration",
	findNoCase( "access [private] has to be at least [public]", detailOf( "KidP" ) ) == 1 );

assert( "number/bool/timestamp/object match numeric/boolean/date/any", newOf( "AliasKid" ).f( 1, true, now(), "" ), "alias" );
assert( "aliases match in an interface too", newOf( "AliasFaceKid" ).total( true ), 3 );
assertTrue( "integer is not an alias of numeric here",
	findNoCase( "argument type [integer] does not match", detailOf( "AliasKidInteger" ) ) == 1 );

suiteEnd();
</cfscript>
