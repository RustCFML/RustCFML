<cfscript>
suiteBegin("imageWrite: a boolean quality casts to a number, as on Lucee");

// imageWrite( name, destination, quality, overwrite ). Old code passes `true`
// third meaning overwrite; Lucee casts it to quality 1 and writes.
iwbqImg = imageNew( "", 4, 4, "rgb", "red" );
iwbqPath = getTempDirectory() & "iwbq_" & createUUID() & ".jpg";
try {
	imageWrite( iwbqImg, iwbqPath, true );
	assertTrue( "imageWrite( img, path, true ) writes the file", fileExists( iwbqPath ) );
	imageWrite( iwbqImg, iwbqPath, true );
	assertTrue( "and writes over it again", fileExists( iwbqPath ) );
	imageWrite( iwbqImg, iwbqPath, "yes" );
	assertTrue( "a yes string casts too", fileExists( iwbqPath ) );
	assertThrows( "a word that is not a number or boolean still fails", function() {
		imageWrite( iwbqImg, iwbqPath, "abc" );
	} );
	assertThrows( "and a quality above 1 still fails", function() {
		imageWrite( iwbqImg, iwbqPath, 2 );
	} );
} finally {
	if ( fileExists( iwbqPath ) ) fileDelete( iwbqPath );
}

suiteEnd();
</cfscript>
