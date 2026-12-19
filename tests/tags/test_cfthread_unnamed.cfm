<cfscript>
suiteBegin("cfthread: threads without a name (GH 572)");

// `thread { … }` with no attributes at all was a parse error ("Expected RBrace,
// found Semicolon"): the body was read as a struct literal. And every unnamed
// thread was called `thread1`, so a second one in the same request failed as a
// duplicate name. Lucee generates a name per thread (`thread` + 8 characters).

// Earlier suites in the runner leave their threads in the cfthread scope, so
// only the names that appear during this test are counted.
function threadNames() {
	return isDefined( "cfthread" ) ? structKeyArray( cfthread ) : [];
}
function newThreadNames( before ) {
	var out = [];
	for ( var k in threadNames() ) {
		if ( !arrayFindNoCase( before, k ) ) arrayAppend( out, k );
	}
	return out;
}

before = threadNames();
request.gh572 = [];
thread {
	stamp = "inside " & timeFormat( now(), "hh:mm:ss" );
	arrayAppend( request.gh572, "first" );
}
thread {
	arrayAppend( request.gh572, "second" );
}
thread action="join";

assert( "both bare script-form threads ran", arrayLen( request.gh572 ), 2 );
names = newThreadNames( before );
assert( "each unnamed thread is registered under its own name", arrayLen( names ), 2 );
for ( n in names ) {
	assertTrue( "a generated name starts with 'thread' (" & n & ")", left( n, 6 ) == "thread" && len( n ) > 6 );
}
</cfscript>
<cfset before = threadNames()>
<cfset request.gh572tag = []>
<cfthread><cfset arrayAppend( request.gh572tag, "a" )></cfthread>
<cfthread><cfset arrayAppend( request.gh572tag, "b" )></cfthread>
<cfthread action="join" />
<cfscript>
assert( "two unnamed tag-form threads both ran", arrayLen( request.gh572tag ), 2 );
assert( "and got distinct names", arrayLen( newThreadNames( before ) ), 2 );
suiteEnd();
</cfscript>
