<cfscript>
// lucee-coverage's test/branches/statements/run.cfm?offsets, the PseudoProp* part: the same instantiations, then the key of every counted
// statement of each property fixture (fileHits: the offset, 0-based, in code points here) with its hits and the 30 characters that start there.
here = getDirectoryFromPath( getCurrentTemplatePath() );
rec = createObject( "java", "io.github.xdecock.luceecoverage.Coverage" );
rec.start();
url.x = "dyn";
for ( i in [ 1, 2 ] ) {
    savecontent variable="ignored" { // a tag component writes its whitespace
        new extra.src.PseudoPropScript(); new extra.src.PseudoPropTag(); new extra.src.PseudoPropParent(); new extra.src.PseudoPropChild(); new extra.src.PseudoPropTagParent(); new extra.src.PseudoPropTagChild();
        new extra.src.PseudoPropGetter().getLabel();   new extra.src.PseudoPropMixed(); new extra.src.PseudoPropDynamic();
        a = new extra.src.PseudoPropAccessors(); a.setLabel( "q" ); a.getLabel(); a.getSize();
        new extra.src.PseudoPropImpl(); new extra.src.PseudoPropConcrete();
    }
}
rec.stop();
cov = createObject( "component", "luceecoverage.Coverage" ).init( root = here & "extra/", mapping = "/extra", source = "src" );
for ( path in directoryList( here & "extra/src", true, "path", "PseudoProp*.cfc" ).sort( "text" ) ) {
    path = replace( path, "\", "/", "all" );
    source = fileRead( path );
    if ( len( source ) && asc( left( source, 1 ) ) == 65279 ) { source = mid( source, 2 ); }
    writeOutput( "== src/" & getFileFromPath( path ) & chr( 10 ) );
    fh = cov.fileHits( path );
    writeOutput( "fileHits instrumented=" & fh.instrumented & chr( 10 ) );
    for ( k in structKeyArray( fh.offsets ).sort( "numeric" ) ) {
        writeOutput( "  @" & k & " hits=" & fh.offsets[ k ] & " [" & replace( replace( mid( source, k + 1, 30 ), chr( 13 ), "", "all" ), chr( 10 ), "⏎", "all" ) & "]" & chr( 10 ) );
    }
}
</cfscript>
