<cfinclude template="../../harness.cfm">
<cfinclude template="../../stdlib/test_coverage_provider.cfm">
<cfscript>
printSummary();
writeOutput( "PROVIDER=" & request.covProviderState & chr( 10 ) );
</cfscript>
