<cfscript>
// A lone surrogate (half of an emoji) must reach the client as "?" on every output path.
writeOutput( "A" & mid( chr( 55357 ) & chr( 56832 ), 1, 1 ) & "B" );
cfflush();
writeOutput( "C" );
</cfscript>
