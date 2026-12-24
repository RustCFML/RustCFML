<cfinclude template="../../harness.cfm">
<cfinclude template="../../stdlib/test_coverage_provider.cfm">
<cfinclude template="../../stdlib/test_coverage_lucee_counting.cfm">
<cfscript>
printSummary();
writeOutput( "PROVIDER=" & request.covProviderState & chr( 10 ) );
</cfscript>
