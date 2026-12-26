<cfscript>
// reFind start offsets are UTF-16 units: a start on the LOW half of a surrogate
// pair searches from that half (Lucee 7.0.4: reFind("[^\x20-\x7E]", "a<U+1F600>b", 3) is 3).
// POSIX [[:alpha:]] / [[:alnum:]] are Unicode-aware (Java isLetter / isLetterOrDigit).
suiteBegin("reFind surrogate start offsets and POSIX classes");

e = charsetEncode( binaryDecode( "F09F9880", "hex" ), "utf-8" ); // U+1F600
s = "a" & e & "b";
assert( "len counts units", len( s ), 4 );
assert( "from 1", reFind( "[^\x20-\x7E]", s ), 2 );
assert( "from 2", reFind( "[^\x20-\x7E]", s, 2 ), 2 );
assert( "from 3 (low surrogate)", reFind( "[^\x20-\x7E]", s, 3 ), 3 );
assert( "from 4", reFind( "[^\x20-\x7E]", s, 4 ), 0 );
assert( "noCase from 3", reFindNoCase( "[^\x20-\x7E]", s, 3 ), 3 );
assert( "b after the pair from 3", reFind( "b", s, 3 ), 4 );
assert( "returnsubexpressions from 3", reFind( "([^\x20-\x7E])", s, 3, true ).pos[1], 3 );

out = ""; from = 1; p = reFind( "[^\x20-\x7E]", s );
while ( p > 0 ) {
	out &= mid( s, from, p - from ) & "\u" & right( "0000" & lCase( formatBaseN( asc( mid( s, p, 1 ) ), 16 ) ), 4 );
	from = p + 1;
	p = reFind( "[^\x20-\x7E]", s, from );
}
out &= mid( s, from, len( s ) - from + 1 );
assert( "unit by unit escape", out, "a\ud83d\ude00b" );

// a position after a pair is in units
t = e & "xyz" & e & "q";
assert( "pos after pairs", reFind( "q", t ), 8 );
assert( "pos after pairs from 7", reFind( "q", t, 7 ), 8 );
assert( "scope all positions", arrayToList( reFind( "[xq]", t, 1, false, "all" ) ), "3,8" );

c = chr( 233 );
assert( "[[:alnum:]] e-acute", reFind( "[[:alnum:]]", c ), 1 );
assert( "[[:alpha:]] e-acute", reFind( "[[:alpha:]]", c ), 1 );
assert( "[[:alnum:]] cyrillic", reFind( "[[:alnum:]]", chr( 1076 ) ), 1 );
assert( "[[:alnum:]] space", reFind( "[[:alnum:]]", " " ), 0 );
assert( "[[:alpha:]] digit", reFind( "[[:alpha:]]", "7" ), 0 );
assert( "[[:alnum:]] digit", reFind( "[[:alnum:]]", "7" ), 1 );
assert( "[[:alpha:]]+ run", reReplace( "ab" & c & "d-1", "[[:alpha:]]+", "X" ), "X-1" );
assert( "\w e-acute", reFind( "\w", c ), 1 );

// start offsets in long non-ASCII strings (the position mapping is incremental)
big = repeatString( c & "ab", 400 ) & "Z" & repeatString( c, 5 );
assert( "tail find", reFind( "Z", big ), 1201 );
assert( "tail find from 1200", reFind( "Z", big, 1200 ), 1201 );
assert( "tail find past", reFind( "Z", big, 1202 ), 0 );
assert( "tail from end", reFind( "[[:alpha:]]", big, 1206 ), 1206 );
assert( "start past end", reFind( "x", big, 5000 ), 0 );
assert( "anchor stays at true start", reFind( "^" & c, big, 2 ), 0 );
// a literal hyphen next to a POSIX class is a hyphen, not a range endpoint
assert( "[^[:alnum:]-_] strips punctuation", reReplace( "a-b_c d!e", "[^[:alnum:]-_]", "", "all" ), "a-b_cde" );
assert( "[[:alpha:]-_] matches a hyphen", reFind( "[[:alpha:]-_]", "1-" ), 2 );
assert( "[[:alpha:]-] trailing hyphen", reFind( "[[:alpha:]-]", "1-" ), 2 );
assert( "isValid regex with posix and hyphen", isValid( "regex", "a-b_", "^[[:alnum:]-_]+$" ), true );
assert( "a-z range untouched", reReplace( "a-m5", "[a-m]", "X", "all" ), "X-X5" );
suiteEnd();
</cfscript>
