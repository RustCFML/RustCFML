<cfscript>
function tryIt( label, fn ) {
	try { fn(); writeOutput( label & "=OK" & chr(10) ); }
	catch ( any e ) { writeOutput( label & "=ERR:" & e.message & chr(10) ); }
}
tryIt( "abstract", function() { new AbsChildNoImpl(); } );
tryIt( "final", function() { new FinalChild(); } );
tryIt( "invokeAbstract", function() { invoke( "AbsChildNoImpl", "m" ); } );
</cfscript>
