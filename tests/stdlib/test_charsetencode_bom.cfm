<cfscript>
// charsetEncode / toString(binary, charset) are PLAIN decodes: a byte-order mark is
// kept as U+FEFF, never stripped (only the unmarked "utf-16" consumes one to pick the
// byte order). fileRead is the opposite and DOES strip a BOM. Pinned against Lucee 7.1.2.
suiteBegin( "charsetEncode keeps the BOM" );

function csHex( h ) { return binaryDecode( h, "hex" ); }
function csCodes( s ) {
	var a = [];
	for ( var i = 1; i <= len( s ); i++ ) arrayAppend( a, asc( mid( s, i, 1 ) ) );
	return arrayToList( a );
}

// ---- UTF-8 -------------------------------------------------------------------
assert( "utf-8: leading BOM kept (len)", len( charsetEncode( csHex( "EFBBBF616263" ), "utf-8" ) ), 4 );
assert( "utf-8: leading BOM kept (first char)", asc( left( charsetEncode( csHex( "EFBBBF616263" ), "utf-8" ), 1 ) ), 65279 );
assert( "utf8 alias keeps the BOM", csCodes( charsetEncode( csHex( "EFBBBF61" ), "UTF8" ) ), "65279,97" );
assert( "utf-8 without a BOM unchanged", charsetEncode( csHex( "616263" ), "utf-8" ), "abc" );
assert( "toString( bin, utf-8 ) keeps the BOM", len( toString( csHex( "EFBBBF616263" ), "utf-8" ) ), 4 );
assert( "toString( bin ) keeps the BOM", len( toString( csHex( "EFBBBF616263" ) ) ), 4 );
assert( "only the LEADING mark is data, nothing else is touched", csCodes( charsetEncode( csHex( "EFBBBFEFBBBF61" ), "utf-8" ) ), "65279,65279,97" );
assert( "a lone BOM is one character", csCodes( charsetEncode( csHex( "EFBBBF" ), "utf-8" ) ), "65279" );
assert( "empty bytes", len( charsetEncode( csHex( "" ), "utf-8" ) ), 0 );

// ---- UTF-16 ------------------------------------------------------------------
assert( "utf-16le keeps FF FE as U+FEFF", csCodes( charsetEncode( csHex( "FFFE6100" ), "utf-16le" ) ), "65279,97" );
assert( "utf-16le: len", len( charsetEncode( csHex( "FFFE6100" ), "utf-16le" ) ), 2 );
assert( "utf-16be keeps FE FF as U+FEFF", csCodes( charsetEncode( csHex( "FEFF0061" ), "utf-16be" ) ), "65279,97" );
assert( "utf-16le without a BOM", csCodes( charsetEncode( csHex( "61006200" ), "utf-16le" ) ), "97,98" );
assert( "utf-16be without a BOM", csCodes( charsetEncode( csHex( "00610062" ), "utf-16be" ) ), "97,98" );
// The unmarked name consumes a BOM to choose the byte order, and is big-endian without one.
assert( "utf-16 + BE BOM: mark consumed", csCodes( charsetEncode( csHex( "FEFF00610062" ), "utf-16" ) ), "97,98" );
assert( "utf-16 + LE BOM: mark consumed, LE honoured", csCodes( charsetEncode( csHex( "FFFE61006200" ), "utf-16" ) ), "97,98" );
assert( "utf-16 without a BOM is big-endian", csCodes( charsetEncode( csHex( "00610062" ), "utf-16" ) ), "97,98" );
assert( "toString( bin, utf-16le ) keeps the mark", csCodes( toString( csHex( "FFFE6100" ), "utf-16le" ) ), "65279,97" );
assert( "toString( bin, utf-16 ) consumes the mark", csCodes( toString( csHex( "FFFE6100" ), "utf-16" ) ), "97" );
assert( "toString( bin, utf-16be ) honours the charset", toString( csHex( "00610062" ), "utf-16be" ), "ab" );

// ---- the charset is not guessed from the bytes (a BOM does not override it) ----
assert( "utf-16 BOM bytes read as utf-8 are not re-sniffed", len( charsetEncode( csHex( "FEFF0061" ), "utf-8" ) ), 4 );
assert( "iso-8859-1 keeps EF BB BF as three characters", csCodes( charsetEncode( csHex( "EFBBBF61" ), "iso-8859-1" ) ), "239,187,191,97" );

// ---- round trips ---------------------------------------------------------------
for ( cs in [ "utf-8", "utf-16", "utf-16le", "utf-16be" ] ) {
	assert( cs & " round-trips a string starting with U+FEFF", csCodes( charsetEncode( charsetDecode( chr( 65279 ) & "a", cs ), cs ) ), "65279,97" );
	assert( cs & " round-trips plain text", charsetEncode( charsetDecode( "aé€b", cs ), cs ), "aé€b" );
	assert( cs & " round-trips a lone U+FEFF", csCodes( charsetEncode( charsetDecode( chr( 65279 ), cs ), cs ) ), "65279" );
}
assert( "charsetDecode of U+FEFF+a in utf-8 is 4 bytes", arrayLen( charsetDecode( chr( 65279 ) & "a", "utf-8" ) ), 4 );

// ---- via a real file: fileRead STRIPS, charsetEncode of the same bytes KEEPS ------
p = getTempFile( getTempDirectory(), "bomt" );
try {
	fileWrite( p, chr( 65279 ) & "abc", "utf-8" );
	bin = fileReadBinary( p );
	assert( "fileWrite utf-8 wrote BOM + abc", arrayLen( bin ), 6 );
	assert( "fileReadBinary sees the BOM bytes", binaryEncode( bin, "hex" ), "EFBBBF616263" );
	assert( "charsetEncode( file bytes ) keeps the BOM", len( charsetEncode( bin, "utf-8" ) ), 4 );
	assert( "charsetEncode( file bytes ): first char is U+FEFF", asc( left( charsetEncode( bin, "utf-8" ), 1 ) ), 65279 );
	assert( "toString( file bytes ) keeps the BOM", len( toString( bin, "utf-8" ) ), 4 );
	assert( "fileRead( path, utf-8 ) still strips the BOM", len( fileRead( p, "utf-8" ) ), 3 );
	assert( "fileRead( path ) still strips the BOM", fileRead( p ), "abc" );

	// utf-16 file with a BOM: fileRead strips it, charsetEncode with the exact LE/BE name keeps it
	fileWrite( p, "ab", "utf-16le" );
	assert( "utf-16le file has no BOM", binaryEncode( fileReadBinary( p ), "hex" ), "61006200" );
	assert( "fileRead utf-16le (no BOM)", fileRead( p, "utf-16le" ), "ab" );
	fileWrite( p, binaryDecode( "FFFE61006200", "hex" ) );
	assert( "fileRead strips a utf-16le BOM", fileRead( p, "utf-16le" ), "ab" );
	assert( "charsetEncode of the same bytes keeps it as U+FEFF", csCodes( charsetEncode( fileReadBinary( p ), "utf-16le" ) ), "65279,97,98" );
	assert( "charsetEncode with plain utf-16 consumes it", charsetEncode( fileReadBinary( p ), "utf-16" ), "ab" );
	fileWrite( p, "ab", "utf-16" );
	assert( "fileWrite utf-16 writes a BE BOM", binaryEncode( fileReadBinary( p ), "hex" ), "FEFF00610062" );
	assert( "fileRead utf-16 strips it", fileRead( p, "utf-16" ), "ab" );
	assert( "charsetEncode utf-16 of that file", charsetEncode( fileReadBinary( p ), "utf-16" ), "ab" );
}
finally {
	if ( fileExists( p ) ) fileDelete( p );
}
suiteEnd();
</cfscript>
