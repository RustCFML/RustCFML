<cfscript>
suiteBegin("Strings are UTF-16 code units (len/mid/find/chr/asc/JSON/output)");

// A CFML string is a Java String: positions count UTF-16 code units, so a
// character above U+FFFF is two units (a surrogate pair) and a lone surrogate
// can exist. Expected values were taken from Lucee 7.1.2.
// The emoji is built from its bytes so the file encoding cannot matter; one
// literal-emoji case is kept at the end.
E = charsetEncode( binaryDecode( "F09F9880", "hex" ), "utf-8" );   // U+1F600
t = "a" & E & "b";
hi = chr( 55357 );
lo = chr( 56832 );

assert( "len of an astral char is 2", len( E ), 2 );
assert( "len of a string holding one", len( t ), 4 );
assert( "mid gives the high surrogate alone", asc( mid( t, 2, 1 ) ), 55357 );
assert( "mid gives the low surrogate alone", asc( mid( t, 3, 1 ) ), 56832 );
assert( "mid over both halves is the char", mid( t, 2, 2 ) == E, true );
assert( "a half has length 1", len( mid( t, 2, 1 ) ), 1 );
assert( "find after an astral char", find( "b", t ), 4 );
assert( "find with a start after the high half", find( "b", t, 3 ), 4 );
assert( "findNoCase after an astral char", findNoCase( "B", t ), 4 );
assert( "find the astral char", find( E, t ), 2 );
assert( "find the high half", find( hi, t ), 2 );
assert( "find the low half", find( lo, t ), 3 );
assert( "findOneOf after an astral char", findOneOf( "b", t ), 4 );
assert( "reFind after an astral char", reFind( "b", t ), 4 );
assert( "reFind start inside the pair", reFind( "b", t, 4 ), 4 );
assert( "reFindNoCase after an astral char", reFindNoCase( "B", t ), 4 );
sub = reFind( "a(.*)b", t, 1, true );
assert( "reFind pos of a group", sub.pos[ 2 ], 2 );
assert( "reFind len of a group is in units", sub.len[ 2 ], 2 );
assert( "reFind len of the whole match", sub.len[ 1 ], 4 );
assert( "left cuts through a pair", asc( right( left( t, 2 ), 1 ) ), 55357 );
assert( "right cuts through a pair", asc( left( right( t, 2 ), 1 ) ), 56832 );
assert( "left whole astral char", left( t, 3 ), "a" & E );
assert( "right whole astral char", right( t, 3 ), E & "b" );
assert( "len of reverse", len( reverse( t ) ), 4 );
assert( "len of ucase", len( ucase( t ) ), 4 );
assert( "insert at 2 lands between the halves", asc( mid( insert( "X", t, 2 ), 3, 1 ) ), asc( "X" ) );
assert( "insert after the astral char", insert( "X", t, 3 ), "a" & E & "Xb" );
assert( "removeChars removes one unit", len( removeChars( t, 2, 1 ) ), 3 );
assert( "removeChars removes the pair", removeChars( t, 2, 2 ), "ab" );
assert( "member len", t.len(), 4 );
assert( "member find", t.find( "b" ), 4 );
assert( "member mid", asc( t.mid( 2, 1 ) ), 55357 );
assert( "lJustify counts units", len( lJustify( E, 5 ) ), 5 );

// chr / lone surrogates
assert( "chr of a surrogate half is one unit", len( chr( 55357 ) ), 1 );
assert( "asc of a high surrogate", asc( hi ), 55357 );
assert( "asc of a low surrogate", asc( lo ), 56832 );
assert( "asc of an astral char is its high surrogate", asc( E ), 55357 );
assert( "chr 65535", asc( chr( 65535 ) ), 65535 );
assert( "chr 233", chr( 233 ), "é" );
assert( "a pair built by hand has length 2", len( hi & lo ), 2 );
assert( "a pair built by hand equals the char", ( hi & lo ) == E, true );
assert( "a pair built by hand compares equal", compare( hi & lo, E ), 0 );
assert( "interpolated halves join too", "#hi##lo#" == E, true );
assert( "a pair built by hand has the code unit", asc( mid( hi & lo, 1, 1 ) ), 55357 );
assert( "a lone surrogate survives concatenation", len( "x" & hi & "y" ), 3 );
assert( "a lone surrogate survives mid", asc( mid( "x" & hi & "y", 2, 1 ) ), 55357 );
assert( "lone halves compare equal to themselves", hi == chr( 55357 ), true );
assert( "ucase keeps a lone surrogate", asc( ucase( hi ) ), 55357 );
assert( "halves in order sort by unit", compare( hi, lo ), -1 );
assert( "an astral char sorts below a high BMP char (UTF-16)", compare( E, chr( 65000 ) ), -1 );

// JSON
assert( "serializeJSON escapes an astral char as a pair", serializeJSON( E ), '"\ud83d\ude00"' );
assert( "serializeJSON in a string", serializeJSON( t ), '"a\ud83d\ude00b"' );
assert( "serializeJSON of a lone surrogate", serializeJSON( hi ), '"\ud83d"' );
assert( "serializeJSON keeps BMP text raw", serializeJSON( "caf" & chr( 233 ) ), '"café"' );
assert( "serializeJSON escapes DEL", serializeJSON( "a" & chr( 127 ) ), '"a\u007f"' );
assert( "deserializeJSON joins a pair", len( deserializeJSON( '"\ud83d\ude00"' ) ), 2 );
assert( "deserializeJSON pair is the char", deserializeJSON( '"\ud83d\ude00"' ) == E, true );
assert( "deserializeJSON keeps a lone high half", len( deserializeJSON( '"\ud83d"' ) ), 1 );
assert( "deserializeJSON keeps a lone low half", asc( deserializeJSON( '"\ude00"' ) ), 56832 );
assert( "deserializeJSON lone half value", asc( deserializeJSON( '"\ud83d"' ) ), 55357 );
assert( "deserializeJSON \u00e9", asc( deserializeJSON( '"\u00e9"' ) ), 233 );
assert( "deserializeJSON raw astral char", len( deserializeJSON( '"' & E & '"' ) ), 2 );
assert( "JSON round trip", deserializeJSON( serializeJSON( t ) ) == t, true );
assert( "JSON round trip of a lone surrogate", asc( deserializeJSON( serializeJSON( hi ) ) ), 55357 );

// Output: a lone surrogate is written as ? (Java encoders)
f = getTempFile( getTempDirectory(), "u16" );
fileWrite( f, "a" & hi & "b", "utf-8" );
assert( "fileWrite of a lone surrogate", binaryEncode( fileReadBinary( f ), "hex" ), "613F62" );
fileWrite( f, "a" & hi & lo & "b", "utf-8" );
assert( "fileWrite of a pair", binaryEncode( fileReadBinary( f ), "hex" ), "61F09F988062" );
assert( "fileRead counts units", len( fileRead( f, "utf-8" ) ), 4 );
fileDelete( f );
assert( "charsetDecode of a lone surrogate", binaryEncode( charsetDecode( hi & "x", "utf-8" ), "hex" ), "3F78" );
assert( "urlEncodedFormat of a lone surrogate", urlEncodedFormat( hi ), "%3F" );
assert( "urlEncodedFormat of an astral char", urlEncodedFormat( E ), "%F0%9F%98%80" );
assert( "charsetEncode of astral bytes", len( charsetEncode( binaryDecode( "F09F9880", "hex" ), "utf-8" ) ), 2 );
assert( "charsetEncode of UTF-16 pair", len( charsetEncode( binaryDecode( "3dd800de", "hex" ), "utf-16le" ) ), 2 );
assert( "charsetDecode to UTF-16LE of an astral char", binaryEncode( charsetDecode( E, "utf-16le" ), "hex" ), "3dd800de" );

// One literal emoji (the file is UTF-8)
lit = "😀";
assert( "literal emoji len", len( lit ), 2 );
assert( "literal emoji equals the built one", lit == E, true );
assert( "literal emoji high surrogate", asc( lit ), 55357 );

// java.lang.String members and Matcher offsets count UTF-16 units too (verified vs Lucee 7.1.2)
js = "a" & E & "b";
assert( "String.indexOf after an astral char", js.indexOf( "b" ), 3 );
assert( "String.indexOf with fromIndex", js.indexOf( "b", 2 ), 3 );
assert( "String.lastIndexOf after an astral char", js.lastIndexOf( "b" ), 3 );
assert( "String.charAt is a unit", asc( js.charAt( 1 ) ), 55357 );
assert( "String.charAt after the pair", js.charAt( 3 ), "b" );
assert( "String.substring keeps a whole pair", js.substring( 0, 3 ) == "a" & E, true );
assert( "String.substring half a pair", len( js.substring( 1, 2 ) ), 1 );
assert( "String.len()", js.len(), 4 );
jm = createObject( "java", "java.util.regex.Pattern" ).compile( "b" ).matcher( js );
assert( "Matcher.find", jm.find(), true );
assert( "Matcher.start in units", jm.start(), 3 );
assert( "Matcher.end in units", jm.end(), 4 );
jm2 = createObject( "java", "java.util.regex.Pattern" ).compile( "b" ).matcher( js );
jm2.region( 3, 4 );
assert( "Matcher.region in units", jm2.find() & "," & jm2.start(), "true,3" );

// find( "" ) matches at the start position whether or not the text has astral chars (Lucee: 1, 3, 2)
assert( "find empty needle, astral text", find( "", E ), 1 );
assert( "find empty needle, astral text, start 2", find( "", E, 2 ), 2 );
assert( "find empty needle, plain text", find( "", "abc" ), 1 );
suiteEnd();
</cfscript>
