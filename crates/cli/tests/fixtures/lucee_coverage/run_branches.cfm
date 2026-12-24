<cfscript>
// lucee-coverage's test/branches/run.cfm: the same calls on the same fixtures (src/).
include "listing.cfm";
here = getDirectoryFromPath( getCurrentTemplatePath() );
rec = createObject( "java", "io.github.xdecock.luceecoverage.Coverage" );
rec.start();
c = new src.Calc();  c.sign( 5 ); c.sign( 5 ); c.sign( -3 );
m = new src.Mix();   m.run( "a", 2 ); m.run( "b", 3 ); m.run( "a", 1 );
e = new src.Edge();  e.run( 1 ); e.run( 7 );
ei = new src.ElseIf(); for ( n in [ 1, 2, 3, 4, 5, 6, 7, 8, 9 ] ) { ei.run( n ); } ei.run( 2 ); ei.run( 3 ); ei.plain( 2 ); ei.plain( 5 );
d = new src.DoWhile(); d.count( 1 ); d.count( 3 ); d.maybe( false );
savecontent variable="ignored" {
    url.n = 1; include "src/tags.cfm";
    url.n = 3; include "src/tags.cfm";
    include "src/edge.cfm";
}
rec.stop();
writeOutput( listFiles( [ { dir: here, mapping: "/fixture" } ], "lines" ) );
</cfscript>
