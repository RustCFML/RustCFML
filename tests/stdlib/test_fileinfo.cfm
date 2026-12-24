<cfscript>
suiteBegin("fileInfo() and cffile action=info");

fiPath = getTempDirectory() & "fi_" & createUUID() & ".txt";
fileWrite( fiPath, "abc" );
try {
	fi = fileInfo( fiPath );
	for ( fiKey in [ "path", "name", "size", "type", "read", "write", "execute", "dateLastModified", "attributes", "checksum" ] ) {
		assertTrue( "fileInfo has " & fiKey, structKeyExists( fi, fiKey ) );
	}
	assert( "name", fi.name, getFileFromPath( fiPath ) );
	assert( "size", fi.size, 3 );
	assert( "type", fi.type, "File" );
	assertTrue( "read", fi.read );
	assert( "checksum is the content's MD5", lCase( fi.checksum ), lCase( hash( "abc", "MD5" ) ) );
	assertTrue( "dateLastModified is a date", isDate( fi.dateLastModified ) );

	cffile( action="info", file=fiPath, variable="fiTag" );
	assert( "cffile action=info gives the same struct", fiTag.checksum, fi.checksum );
	assert( "…with the size", fiTag.size, 3 );

	fiDir = fileInfo( getTempDirectory() );
	assert( "a folder's type is Dir", fiDir.type, "Dir" );

	assertThrows( "a missing file throws", function() {
		fileInfo( fiPath & ".missing" );
	} );
} finally {
	fileDelete( fiPath );
}

suiteEnd();
</cfscript>
