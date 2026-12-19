<cfscript>
// Runs the shared cases under this folder's Application.cfc (nullSupport = true)
// and prints one `label => result` line per case, plus the mode that was active.
include "cases.cfm";
writeOutput( "mode => " & ( getApplicationMetadata().nullSupport ? "true" : "false" ) & chr( 10 ) );
r = nullSupportCases( new NullBox() );
for ( k in r ) {
    writeOutput( k & " => " & r[ k ] & chr( 10 ) );
}
</cfscript>
