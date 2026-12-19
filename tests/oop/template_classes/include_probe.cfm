<cfscript>
request.templateClassFromInclude = "";
try {
	new Pet( "x" );
	request.templateClassFromInclude = "visible";
} catch ( any e ) {
	request.templateClassFromInclude = "not visible";
}
</cfscript>
