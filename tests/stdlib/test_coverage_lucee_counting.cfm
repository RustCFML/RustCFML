<cfscript>
// What counts as a statement: the engine's recorder counts exactly the lines Lucee 7.1.2.195 / 8.0.0.310
// list for five shapes (measured with lucee-coverage's agent; the fixtures are its probe sources):
//   1. argument defaults (<cfargument default=...>, `function f( x = now() )`) are never statements (constant or expression alike, `= []` / `= {}` / `= [:]` included);
//   2. <cfscript> and <cfoutput> opening tags are statements (closing tags are not);
//   3. text in <cfoutput> is recorded as chunks split only at each #expr#, never at an escaped ##;
//   4. statements after return / break / continue in a block are dropped (after throw, or in a constant
//      if (false)/(true), they are kept with 0 hits);
//   5. the statements (and decisions) of a `static { }` block are counted like any other, once per class
//      initialisation (agent 5ef8ffc: Static*.cfc probes, identical on 7.1.2.195 and 8.0.0.310).
suiteBegin( "Coverage counting matches Lucee (args, tags, output chunks, dead code, static)" );

provider = true;
try { createObject( "java", "io.github.xdecock.luceecoverage.Coverage" ); } catch ( any e ) { provider = false; }
outer = false;
try { outer = structKeyExists( server.system.environment, "RUSTCFML_COVERAGE" ); } catch ( any e ) {}

function hitsOf( s ) {
    var r = [];
    for ( var k in structKeyArray( s ).sort( "numeric" ) ) { r.append( k & ":" & s[ k ] ); }
    return r.toList();
}

if ( !provider ) {
    assertTrue( "skipped: coverage is not enabled for this run", true );
} else if ( outer ) {
    assertTrue( "skipped: RUSTCFML_COVERAGE is recording this run", true );
} else {
    fixtures = getDirectoryFromPath( getCurrentTemplatePath() ) & "../coverage_provider/lucee_counting/";
    dir = getTempDirectory() & "covlucee-" & createUUID() & "/";
    directoryCreate( dir );
    for ( f in [ "ArgTags.cfc", "ArgScript.cfc", "ArgCollections.cfc", "ArgCollectionsTags.cfc", "Dead.cfc", "Static.cfc", "Output.cfm", "driver.cfm", "driver2.cfm", "pre.cfm", "StaticA.cfc", "StaticChild.cfc", "StaticP.cfc", "StaticC.cfc", "StaticThrow.cfc", "StaticLoaded1.cfc", "StaticLoaded2.cfc", "StaticLoaded3.cfc", "StaticPre.cfc" ] ) {
        fileCopy( fixtures & f, dir & f );
    }
    rec = createObject( "java", "io.github.xdecock.luceecoverage.Coverage" );
    // (c3) a static block that ran before begin(): its lines are keys with 0 hits
    savecontent variable="local.ignored" { include "#dir#pre.cfm"; }
    rec.start();
    savecontent variable="local.ignored" { include "#dir#driver.cfm"; }
    request.trace = [];
    savecontent variable="local.ignored" { include "#dir#driver2.cfm"; }
    rec.stop();
    analyser = createObject( "component", "luceecoverage.Coverage" ).init(
        root = dir & "../", mapping = "/covlucee", source = listLast( dir, "/" ) );

    // Lucee's lines(), "line:hits" (lucee-8.0.0.310-statements.txt, identical on 7.1.2.195)
    assert( "ArgTags: only the cfreturn tags (no cfargument, cffunction, cfcomponent)", hitsOf( analyser.lines( dir & "ArgTags.cfc" ) ), "4:2,8:1,12:1,16:1,28:1,32:1" );
    assert( "ArgScript: only the function bodies (no parameter default)", hitsOf( analyser.lines( dir & "ArgScript.cfc" ) ), "3:1,6:1,12:1" );
    // Lucee's newer agent logs EXPRESSION defaults (`= []`, `= {}`, `= now()`: one hit per evaluation, on the line where the
    // default starts); the engine counts no default at all, so only the function bodies are keys. The quirk word is
    // `default-arguments-unlogged` (an engine difference, docs/coverage.md rule 1). `[:]`, `[=]`, `[a:1]` are
    // StructExpression nodes in our tree, `[a=1]` an ArrayExpression holding an assignment: none is counted.
    assert( "ArgCollections: `= []`, `= {}`, `= now()`, `= 1`, `= [:]`, `= [=]`, `= [a:1]`, `= [a=1]` and multi-line defaults are no statement", hitsOf( analyser.lines( dir & "ArgCollections.cfc" ) ), "3:1,6:1,9:1,12:1,23:1,26:1,29:1,32:1,35:1" );
    assert( "ArgCollectionsTags: default ##[]##, ##{}##, ##now()##, [:], [=], [a:1], [a=1] are no statement", hitsOf( analyser.lines( dir & "ArgCollectionsTags.cfc" ) ), "4:1,8:1,12:1,16:1,20:1,24:1,28:1" );
    assert( "Output.cfm: cfoutput/cfscript opening tags, chunks split at expressions only", hitsOf( analyser.lines( dir & "Output.cfm" ) ), "1:1,2:1,4:2,8:1,9:1,10:1,12:1,13:2,14:1,15:1,16:1" );
    assert( "Dead: after return/break/continue dropped; after throw and constant if kept", hitsOf( analyser.lines( dir & "Dead.cfc" ) ), "3:1,7:1,8:1,9:0,11:1,15:1,16:1,19:1,22:1,23:3,26:1,29:1,30:0,32:1,33:1,35:0" );
    db = analyser.branches( dir & "Dead.cfc" );
    assert( "Dead: decisions (none registered for dropped statements)", db.map( function( d ){ return d.kind & d.line; } ).toList(), "catch7,loop15,loop22,if29,if32" );
    assert( "Static: block statements are keys (a multi-line assignment at its first line), and the static function body", hitsOf( analyser.lines( dir & "Static.cfc" ) ), "3:1,7:1,10:1,13:1" );
    assert( "Static: no decisions", arrayLen( analyser.branches( dir & "Static.cfc" ) ), 0 );
    // (a) an if in the block is a decision
    assert( "StaticA: block statements, else arm at 0", hitsOf( analyser.lines( dir & "StaticA.cfc" ) ), "3:1,7:1,8:1,9:1,10:1,12:0,13:0,17:1" );
    ab = analyser.branches( dir & "StaticA.cfc" );
    assert( "StaticA: one decision, the if of the block", ab.map( function( d ){ return d.kind & d.line; } ).toList(), "if8" );
    assert( "StaticA: then 1, else 0", arrayLen( ab ) ? ab[ 1 ].arms.map( function( a ){ return a.hits; } ).toList() : "none", "1,0" );
    // (b) per class initialisation, not per instance; a child does not re-run its parent's block
    assert( "StaticChild: two instances, one initialisation", hitsOf( analyser.lines( dir & "StaticChild.cfc" ) ), "3:1,6:1,9:2" );
    assert( "StaticP", hitsOf( analyser.lines( dir & "StaticP.cfc" ) ), "3:1,4:1,7:1" );
    assert( "StaticC", hitsOf( analyser.lines( dir & "StaticC.cfc" ) ), "3:1,4:1,7:1" );
    // (c1) a block that throws runs once: statements up to the throw 1 hit, the next 0; the first new() throws, later ones do not re-run it
    assert( "StaticThrow: block lines (3 new(): the first throws, 2 run())", hitsOf( analyser.lines( dir & "StaticThrow.cfc" ) ), "3:1,4:1,5:1,6:0,9:2" );
    // (c2) loading runs the block; functions not called are keys at 0
    assert( "StaticLoaded1 (getComponentMetaData)", hitsOf( analyser.lines( dir & "StaticLoaded1.cfc" ) ), "3:1,6:1,9:0,12:0" );
    assert( "StaticLoaded2 (createObject, no init)", hitsOf( analyser.lines( dir & "StaticLoaded2.cfc" ) ), "3:1,6:1,9:0,12:0" );
    assert( "StaticLoaded3 (Cls::sf())", hitsOf( analyser.lines( dir & "StaticLoaded3.cfc" ) ), "3:1,6:1,9:1,12:0" );
    // (c3) initialised before begin()
    assert( "StaticPre", hitsOf( analyser.lines( dir & "StaticPre.cfc" ) ), "3:0,6:0,9:1,12:1" );

    directoryDelete( dir, true );
}
suiteEnd();
</cfscript>
