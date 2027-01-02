<cfscript>
// Not registered in tests/runner.cfm: repros of how property defaults behave. Run: rustcfml run.cfm   (or on Lucee through a webroot)
url.t = "t";
for ( n in [ "ThisDefault", "CallDefault", "LiteralDefaults", "ValidForms" ] ) {
	try { writeOutput( n & ": " & createObject( "component", n ).vals() & chr( 10 ) ); }
	catch ( any e ) { writeOutput( n & ": ERROR " & e.message & chr( 10 ) ); }
}
</cfscript>
