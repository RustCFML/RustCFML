<cfscript>
suiteBegin("contractPath: the inverse of expandPath");

cpHere = getCurrentTemplatePath();
cpVirtual = contractPath( cpHere );
assert( "an existing file contracts to a web path", left( cpVirtual, 1 ), "/" );
assertTrue( "ending with the file's name", cpVirtual.endsWith( "/test_contractpath.cfm" ) );
assert( "and expands back to the same file", expandPath( cpVirtual ), cpHere );

cpDir = contractPath( getDirectoryFromPath( cpHere ) );
assertFalse( "a folder comes back without its trailing slash", cpDir.endsWith( "/" ) );
assertTrue( "and names the folder", cpDir.endsWith( "/stdlib" ) );

assert( "the web root itself is the empty string", contractPath( expandPath( "/" ) ), "" );

cpMissing = getDirectoryFromPath( cpHere ) & "no-such-file-" & createUUID() & ".cfm";
assert( "a path that does not exist comes back unchanged", contractPath( cpMissing ), cpMissing );
assert( "so does a relative path", contractPath( "relative/thing.cfm" ), "relative/thing.cfm" );

suiteEnd();
</cfscript>
