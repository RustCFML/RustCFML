<cfscript>
suiteBegin("extensionList(): a query of installed extensions");

elQ = extensionList();
assertTrue( "it is a query", isQuery( elQ ) );
for ( elCol in [ "id", "version", "name", "symbolicName", "type", "description", "releaseType", "trial", "tags", "functions" ] ) {
	assertTrue( "with the column " & elCol, listFindNoCase( elQ.columnList, elCol ) > 0 );
}

suiteEnd();
</cfscript>
