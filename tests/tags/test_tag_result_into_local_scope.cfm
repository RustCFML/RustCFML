<cfscript>
suiteBegin("script tags deliver name=""local.x"" to the function's local scope");

dir_trl = getTempDirectory() & "/trl_" & createUUID();
directoryCreate( dir_trl );
fileWrite( dir_trl & "/a.txt", "x" );
cfzip( action="zip", file=dir_trl & "/a.zip", source=dir_trl & "/a.txt", overwrite=true );

// The parameter is read without `arguments.`, which is the shape that failed.
function trlZip( d ) {
	cfzip( action="list", name="local.q", file=d & "/a.zip" );
	return local.q.recordCount;
}
function trlZipStatement( d ) {
	zip action="list" name="local.q" file=d & "/a.zip";
	return local.q.recordCount;
}
function trlDirectory( d ) {
	directory action="list" name="local.q" directory=d filter="*.txt";
	return local.q.recordCount;
}
function trlKeys( d ) {
	cfdirectory( action="list", name="local.q", directory=d );
	return structKeyExists( local, "q" );
}
function trlLoop( d ) {
	var seen = 0;
	cfzip( action="list", name="local.q", file=d & "/a.zip" );
	for ( var row in local.q ) { seen++; }
	return seen;
}
function trlOuter( d ) {
	var q = "mine";
	trlZip( d );
	return q;
}
assert( "cfzip()", trlZip( dir_trl ), 1 );
assert( "zip statement", trlZipStatement( dir_trl ), 1 );
assert( "directory statement", trlDirectory( dir_trl ), 1 );
assertTrue( "the key is in the local scope", trlKeys( dir_trl ) );
assert( "looping over the result", trlLoop( dir_trl ), 1 );
assert( "the caller's own local of that name is untouched", trlOuter( dir_trl ), "mine" );
assertFalse( "nothing leaks into variables", structKeyExists( variables, "q" ) );

directoryDelete( dir_trl, true );
suiteEnd();
</cfscript>
