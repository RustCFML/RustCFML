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

	// Lucee 7.1.2: files only. A folder is an application error, a missing
	// path an expression error.
	fiErrType = ""; fiErrMsg = "";
	try { fileInfo( getTempDirectory() ); } catch ( any e ) { fiErrType = e.type; fiErrMsg = e.message; }
	assert( "a folder is refused", fiErrType, "application" );
	assertTrue( "…as not a file", findNoCase( "is not a file", fiErrMsg ) > 0 );

	fiErrType = "";
	try { cffile( action="info", file=getTempDirectory(), variable="fiTagDir" ); } catch ( any e ) { fiErrType = e.type; }
	assert( "cffile action=info refuses a folder too", fiErrType, "application" );

	fiErrType = ""; fiErrMsg = "";
	try { fileInfo( fiPath & ".missing" ); } catch ( any e ) { fiErrType = e.type; fiErrMsg = e.message; }
	assert( "a missing file is an expression error", fiErrType, "expression" );
	assertTrue( "…that says it does not exist", findNoCase( "does not exist", fiErrMsg ) > 0 );
} finally {
	fileDelete( fiPath );
}

suiteEnd();
</cfscript>
