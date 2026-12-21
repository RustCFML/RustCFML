<cfscript>
// Repro cases for number handling that still DIFFERS from Lucee. Not registered in
// tests/runner.cfm on purpose: they are red on RustCFML today.
// Run:  rustcfml tests/repro/deserializejson/adjacent_numbers.cfm
// Expected values are the ones measured on Lucee 7.1.2.191 (the pin in server.json).
//
// Both engines parse a JSON integer beyond i64 / 2^53 as a double, so digits are lost on
// both. Only the TEXT of that lossy double differs, because the number-to-string rule
// for large integral doubles differs:
//   Lucee      prints the shortest round-trip digits, padded with zeros;
//   RustCFML   prints the exact decimal expansion of the double.
// (Lucee does not return a BigDecimal on 7.1.2.191, unlike older engines.)

function show( label, expected, fn ) {
	var actual = "";
	try { actual = fn(); } catch ( any e ) { actual = "THROWS: " & e.message; }
	writeOutput( ( compare( actual, expected ) == 0 ? "ok   " : "DIFF " ) & label
		& " | this engine: " & actual & " | Lucee 7.1.2.191: " & expected & chr( 10 ) );
}

show( "30-digit integer printed", "123456789012345680000000000000",
	function() { return numberFormat( deserializeJSON( "123456789012345678901234567890" ), "9" ); } );
show( "30-digit integer toString", "123456789012345680000000000000",
	function() { return toString( deserializeJSON( "123456789012345678901234567890" ) ); } );

// Lucee clamps a double above 2^63 to Long.MAX_VALUE when it prints it as an integer.
show( "i64 max + 2 toString", "9223372036854775807",
	function() { return toString( deserializeJSON( "9223372036854775809" ) ); } );

// 2^53 + 1 is NOT a difference to fix: RustCFML keeps it exactly (an i64), Lucee rounds
// it to 9007199254740992. Listed so nobody "fixes" RustCFML down to Lucee's loss.
show( "2^53 + 1 (RustCFML is exact, Lucee is not)", "9007199254740992",
	function() { return toString( deserializeJSON( "9007199254740993" ) ); } );
</cfscript>
