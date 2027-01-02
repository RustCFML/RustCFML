<cfscript>
// lucee-coverage's test/branches/statements/run.cfm: the same calls on the same fixtures (src/ and extra/src/).
include "listing.cfm";
here = getDirectoryFromPath( getCurrentTemplatePath() );
rec = createObject( "java", "io.github.xdecock.luceecoverage.Coverage" );
rec.start();
c = new src.Calc();  c.sign( 5 ); c.sign( 5 ); c.sign( -3 );
m = new src.Mix();   m.run( "a", 2 ); m.run( "b", 3 ); m.run( "a", 1 );
e = new src.Edge();  e.run( 1 ); e.run( 7 );
d = new src.DoWhile(); d.count( 1 ); d.count( 3 ); d.maybe( false );
g = new extra.src.Engine();  g.run( 1 ); g.run( 3 );
ol = new extra.src.OneLine();
ol.closureCalled( 2 ); ol.closureNeverCalled(); ol.ifElse( true ); ol.ifWithoutElse( false ); ol.tryCatch( false ); ol.tryCatch( true ); ol.loopBody( 0 ); ol.earlyReturn( true ); ol.allRun();
ol.lambdaNeverCalled(); ol.lambdaCalled(); ol.arrowInCall( [ 1, 2 ] ); ol.arrowInCallEmpty( [] );
bom = new extra.src.OneLineBom(); bom.a( true ); bom.b();
ol.switchCases( 2 ); ol.oneRan();
try { ol.thrown(); } catch ( any ignored ) { }
for ( mode in [ 1, 2, 2 ] ) {
    request.pseudoMode = mode;
    savecontent variable="ignored" { new extra.src.PseudoScript(); new extra.src.PseudoTag(); new extra.src.PseudoChild(); new extra.src.PseudoOnly(); }
}
// the property declarations (PseudoProp*): 2 instances of each, url.x is the dynamic default; the getters are called on the instances that have one
url.x = "dyn";
for ( i in [ 1, 2 ] ) {
    savecontent variable="ignored" { // a tag component writes its whitespace
        new extra.src.PseudoPropScript(); new extra.src.PseudoPropTag(); new extra.src.PseudoPropParent(); new extra.src.PseudoPropChild(); new extra.src.PseudoPropTagParent(); new extra.src.PseudoPropTagChild();
        new extra.src.PseudoPropGetter().getLabel();   new extra.src.PseudoPropMixed(); new extra.src.PseudoPropDynamic();
        a = new extra.src.PseudoPropAccessors(); a.setLabel( "q" ); a.getLabel(); a.getSize();
        new extra.src.PseudoPropImpl(); new extra.src.PseudoPropConcrete();
    }
}
savecontent variable="ignored" {
    url.flag = true; url.n = 0; include "extra/src/oneline.cfm";
    url.n = 1; include "src/tags.cfm";
    url.n = 3; include "src/tags.cfm";
    include "src/edge.cfm";
}
rec.stop();
writeOutput( listFiles( [ { dir: here, mapping: "/fixture" }, { dir: here & "extra/", mapping: "/extra" } ], "statements" ) );
</cfscript>
