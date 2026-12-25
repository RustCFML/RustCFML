<cfscript>
writeOutput( "A" & mid( chr( 55357 ) & chr( 56832 ), 1, 1 ) & "B" );
throw( message = "boom" );
</cfscript>
