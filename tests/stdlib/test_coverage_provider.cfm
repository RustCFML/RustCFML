<cfscript>
// The branch-coverage provider contract of lucee-coverage (statement decisions only),
// served by the engine's own recorder: io.github.xdecock.luceecoverage.Coverage start()/stop(),
// and the analysis component at /luceecoverage that TestBox's CoverageGeneratorLuceeCoverage drives.
suiteBegin( "Coverage provider (lucee-coverage contract)" );

// The provider exists only when coverage is enabled by configuration (coverage.enabled in .cfconfig.json,
// or RUSTCFML_COVERAGE). Otherwise the Java class is as unknown as any other, and /luceecoverage does not resolve.
provider = true;
try { createObject( "java", "io.github.xdecock.luceecoverage.Coverage" ); } catch ( any e ) { provider = false; }
request.covProviderState = provider ? "enabled" : "disabled";
// A coverage run in progress (RUSTCFML_COVERAGE) would have its counts cleared by start().
outer = false;
try { outer = structKeyExists( server.system.environment, "RUSTCFML_COVERAGE" ); } catch ( any e ) {}
// (functions are declared here, at page level; the body follows)
function runFile( file, n ) {
    request.covN = n;
    savecontent variable="local.ignored" { include "#variables.dir##file#.cfm"; }
}
function decisionAt( list, line, kind ) {
    for ( var d in list ) { if ( d.line == line && d.kind == kind ) { return d; } }
    return {};
}
function armHits( d ) { var r = []; for ( var a in d.arms ) { r.append( a.hits ); } return r.toList(); }
function sortedKeys( s ) { return structKeyArray( s ).sort( "numeric" ).toList(); }
// The engine recorder profile: slice a source by code-point offsets (`capabilities().offsetUnit` is "codepoint").
// len() / mid() count UTF-16 units, so an offset past a character beyond the BMP (an emoji: one code point, two
// units) is converted to a unit index first. `src` is the text WITHOUT a BOM.
function cpToUnit( src, cp ) {
    var u = 0;
    for ( var i = 0; i < cp; i++ ) { var c = asc( mid( src, u + 1, 1 ) ); u += ( c >= 55296 && c <= 56319 ) ? 2 : 1; }
    return u;
}
function cpLen( text ) {
    var n = 0;
    for ( var i = 1; i <= len( text ); i++ ) { var c = asc( mid( text, i, 1 ) ); if ( !( c >= 56320 && c <= 57343 ) ) { n++; } }
    return n;
}
function cpMid( src, fromCp, toCp ) {
    var a = cpToUnit( src, fromCp );
    return mid( src, a + 1, cpToUnit( src, toCp ) - a );
}
function lineColAt( src, offset ) {
    var head = offset > 0 ? left( src, cpToUnit( src, offset ) ) : "";
    var line = 1; var lastLf = 0;
    for ( var i = 1; i <= len( head ); i++ ) { if ( mid( head, i, 1 ) == chr( 10 ) ) { line++; lastLf = i; } }
    return { line: line, column: cpLen( mid( head, lastLf + 1, len( head ) - lastLf ) ) + 1 };
}
function statementStarts( src, hits, probe = 14 ) {
    var r = [];
    for ( var k in structKeyArray( hits.offsets ).sort( "numeric" ) ) { r.append( mid( src, cpToUnit( src, k ) + 1, probe ) ); }
    return r;
}
function conditionTexts( src, decisions ) {
    var r = [];
    for ( var d in decisions ) {
        if ( !structKeyExists( d, "condition" ) || listFindNoCase( "and,or,ternary,elvis", d.kind ) ) { continue; }
        var c = d.condition;
        var lc = lineColAt( src, c.from.offset );
        // line and column are 1-based and agree with the offset; `to` is exclusive
        if ( lc.line != c.from.line || lc.column != c.from.column ) { r.append( "POSITION MISMATCH #serializeJSON( c.from )# vs #serializeJSON( lc )#" ); }
        r.append( d.kind & ":" & cpMid( src, c.from.offset, c.to.offset ) );
    }
    return r;
}
function writeFixture( file, text, bom = false ) {
    fileWrite( file, ( bom ? chr( 65279 ) : "" ) & text );
}


if ( !provider ) {
    caught = "";
    try { createObject( "java", "io.github.xdecock.luceecoverage.Coverage" ); } catch ( any e ) { caught = e.message; }
    assertTrue( "disabled: the class is unknown (message: #caught#)", len( caught ) > 0 );
    caught = "";
    try { createObject( "component", "luceecoverage.Coverage" ); } catch ( any e ) { caught = e.message; }
    assertTrue( "disabled: /luceecoverage does not resolve (message: #caught#)", len( caught ) > 0 );
    // Unknown, exactly as any other Java class the engine has no shim for.
    other = "";
    try { createObject( "java", "io.github.xdecock.luceecoverage.NoSuchThing" ); } catch ( any e ) { other = e.message; }
    caught = "";
    try { createObject( "java", "io.github.xdecock.luceecoverage.Coverage" ); } catch ( any e ) { caught = e.message; }
    if ( findNoCase( "built without the `coverage` cargo feature", caught ) ) {
        // A binary built without the `coverage` feature (cli/tests/coverage_absent.rs): the class
        // is not "unknown", it is a feature this binary was built without, and says so.
        assert( "no feature: the error names the feature", findNoCase( "lucee-coverage provider is not available", caught ) > 0, true );
    } else {
        assert( "disabled: same error as an unknown class", replace( caught, "Coverage", "NoSuchThing", "all" ), other );
    }
} else if ( outer ) {
    assert( "skipped: RUSTCFML_COVERAGE is recording this run", true, true );
} else {
fixtures = getDirectoryFromPath( getCurrentTemplatePath() ) & "../coverage_provider/";
// A fresh folder per run: a file compiled before start() has no probes, and a serve-mode bytecode
// cache would keep such a compile across runs of this suite.
dir = getTempDirectory() & "covprov-" & createUUID() & "/";
directoryCreate( dir );
for ( f in [ "script", "tags", "never", "broken", "empty_arms", "pre", "late", "counted", "partial", "expressions", "perreq" ] ) {
    fileCopy( fixtures & f & ".cfm", dir & f & ".cfm" );
}
fileCopy( fixtures & "props.cfm", dir & "props.cfm" );
fileCopy( fixtures & "propdyn.cfm", dir & "propdyn.cfm" );
for ( f in [ "PropScript", "PropChild", "PropTag", "PropDyn", "PropDynChild" ] ) { fileCopy( fixtures & f & ".cfc", dir & f & ".cfc" ); }

rec = createObject( "java", "io.github.xdecock.luceecoverage.Coverage" );

// A file compiled BEFORE start() has no probes: it is "not instrumented", never "0 of 0".
runFile( "pre", 1 );

rec.start();
for ( n in [ -1, 0, 1, 2, 7 ] ) { runFile( "script", n ); }
for ( n in [ 1, 4 ] ) { runFile( "tags", n ); }
runFile( "empty_arms", 3 );
runFile( "counted", 3 );
runFile( "partial", 1 );
for ( n in [ 1, 4 ] ) { runFile( "expressions", n ); }
rec.stop();

// Exactly the calls TestBox's provider makes.
analyser = createObject( "component", "luceecoverage.Coverage" ).init(
    root    = dir & "../",
    mapping = "/covprov",
    source  = listLast( dir, "/" )
);
caps = analyser.capabilities();

// ---- capabilities(): honest ----
assert( "caps apiVersion", caps.apiVersion, 1 );
assertTrue( "caps branches", caps.branches );
assertTrue( "caps expressions (and/or/ternary/elvis are decisions)", caps.expressions );
assertFalse( "caps expressionsReason is absent when expressions is true", structKeyExists( caps, "expressionsReason" ) );
assertTrue( "caps spans", caps.spans );
assertTrue( "caps offsets (the engine recorder profile)", caps.offsets );
assert( "caps offsetUnit", caps.offsetUnit, "codepoint" );
assert( "caps recorderProfile", caps.recorderProfile, "engine" );
assertTrue( "caps fileHits", caps.fileHits );
assertTrue( "caps recompile", caps.recompile );
assertTrue( "caps partialLines (statement counts only: verified on script and tag fixtures against Lucee's listings)", caps.partialLines );
assertTrue( "caps exactCounts", caps.exactCounts );
assert( "caps recorder", caps.recorder, "ok" );
assert( "caps limits", arrayLen( caps.limits ), 0 );
assert( "caps quirks (sorted words of 10.7 / 10.8 P4)", arrayToList( caps.quirks ), "default-arguments-unlogged,do-while-not-a-decision,import-unlogged" );
// astQuirks (contract v2 3.7): the position quirks of THIS engine's AST. The evidence per word is in test_ast_quirks.cfm.
assertTrue( "caps astQuirks is an array", isArray( caps.astQuirks ) );
astQuirkWords = [ "ast-call-extent-before-semicolon", "ast-child-before-parent", "ast-column-base-differs", "ast-do-while-without-start",
    "ast-extent-trailing-whitespace", "ast-member-first-part-only", "ast-new-and-closure-span", "ast-node-without-position",
    "ast-statement-starts-after-keyword", "ast-var-children-without-position", "ast-else-if-spans-chain", "ast-unary-plus-without-node",
    "ast-lowered-tag-shares-extent", "ast-update-expression-node" ];
sortedQuirks = duplicate( caps.astQuirks ); arraySort( sortedQuirks, "text" );
assert( "caps astQuirks is sorted", arrayToList( caps.astQuirks ), arrayToList( sortedQuirks ) );
seenQuirks = {};
for ( w in caps.astQuirks ) { seenQuirks[ w ] = true; assertTrue( "caps astQuirks word [#w#] is a contract word", arrayFindNoCase( astQuirkWords, w ) > 0 ); }
assert( "caps astQuirks has no duplicates", structCount( seenQuirks ), arrayLen( caps.astQuirks ) );
assert( "caps astQuirks is the verified list", arrayToList( caps.astQuirks ), "ast-else-if-spans-chain,ast-lowered-tag-shares-extent,ast-node-without-position,ast-update-expression-node" );
assertFalse( "caps astQuirks: a unary plus is a node, so ast-unary-plus-without-node is not reported", arrayFindNoCase( caps.astQuirks, "ast-unary-plus-without-node" ) > 0 );
assert( "caps analysis", caps.analysis, "native" );
assert( "caps parser", caps.parser, "engine" );
assertTrue( "caps version", len( caps.version ) > 0 );

// ---- script: if / else if / else, switch, loop, try / catch ----
sf = dir & "script.cfm";
lines = analyser.lines( sf );
assertTrue( "lines is a struct", isStruct( lines ) );
// The <cfscript> tag is a statement of line 1 (Lucee counts it). 5 runs: n = -1, 0, 1, 2, 7. Keys are strings; executable lines only.
assert( "script executable lines", sortedKeys( lines ), "1,2,3,4,5,6,7,9,11,13,14,16,17,19,21,22,24,25,26,29,31" );
assert( "if line", lines[ "4" ], 5 );
assert( "else-if line (a decision on its own line)", lines[ "6" ], 4 );
assert( "line of the then body", lines[ "5" ], 1 );
assert( "else body", lines[ "9" ], 3 );
assert( "never ran: throw", lines[ "26" ], 0 );
assert( "never ran: catch body", lines[ "29" ], 0 );
assertFalse( "a closing brace is not executable", structKeyExists( lines, "10" ) );
assertFalse( "a case label is not executable", structKeyExists( lines, "12" ) );

b = analyser.branches( sf );
assert( "decisions of script.cfm", arrayLen( b ), 6 );
assert( "ordered by line", b.map( function( d ){ return d.line; } ).toList(), "4,6,11,21,24,25" );
assert( "decision keys (an if has the extent of its condition)", structKeyList( b[ 1 ] ).listSort( "text" ), "arms,condition,kind,line,reached,spans" );
assert( "condition keys", structKeyList( b[ 1 ].condition ).listSort( "text" ), "from,to" );
assert( "condition position keys", structKeyList( b[ 1 ].condition.from ).listSort( "text" ), "column,line,offset" );
assertFalse( "a catch has no condition", structKeyExists( decisionAt( b, 24, "catch" ), "condition" ) );
assert( "arm keys", structKeyList( b[ 1 ].arms[ 1 ] ).listSort( "text" ), "hits,label,measurable" );
assert( "a statement decision has no spans", arrayLen( b[ 1 ].spans ), 0 );
d = decisionAt( b, 4, "if" );
assert( "if: arms then/else", d.arms.map( function( a ){ return a.label; } ).toList(), "then,else" );
assert( "if: hits", armHits( d ), "1,4" );
assert( "if: reached", d.reached, 5 );
d = decisionAt( b, 6, "if" );
assert( "else-if is its own decision: hits", armHits( d ), "1,3" );
assert( "else-if: reached = times the if before was false", d.reached, 4 );
d = decisionAt( b, 11, "switch" );
assert( "switch: an arm per case and default", d.arms.map( function( a ){ return a.label; } ).toList(), "case,case,default" );
assert( "switch: hits", armHits( d ), "1,1,3" );
assert( "switch: reached", d.reached, 5 );
d = decisionAt( b, 21, "loop" );
assert( "loop: one body arm", d.arms.map( function( a ){ return a.label; } ).toList(), "body" );
assert( "loop: iterations", armHits( d ), "10" );
d = decisionAt( b, 24, "catch" );
assert( "catch: one arm per catch", d.arms.map( function( a ){ return a.label; } ).toList(), "catch" );
assert( "catch: never entered", armHits( d ), "0" );
assert( "if inside try", armHits( decisionAt( b, 25, "if" ) ), "0,5" );
for ( dd in b ) { for ( a in dd.arms ) { assertTrue( "measurable is a boolean (#dd.line#)", isBoolean( a.measurable ) ); } }
assert( "nothing is withheld", arrayLen( analyser.getBranchesNotMeasured( sf ) ), 0 );

// ---- tag template: cfif / cfelseif / cfelse and cfloop ----
tf = dir & "tags.cfm";
tl = analyser.lines( tf );
// Text between tags counts where its first visible character is; whitespace alone is not a statement.
assert( "tag lines", sortedKeys( tl ), "1,2,3,4,5,7,9,10" );
assert( "cfset line", tl[ "1" ], 2 );
assert( "text in the cfif arm that never ran", tl[ "3" ], 0 );
assert( "cfelseif text", tl[ "5" ], 1 );
assert( "cfelse text", tl[ "7" ], 1 );
tb = analyser.branches( tf );
assert( "tag decisions", tb.map( function( d ){ return d.kind & d.line; } ).toList(), "if2,if4,loop9" );
assert( "cfif arms", armHits( decisionAt( tb, 2, "if" ) ), "0,2" );
assert( "cfelseif is its own decision", armHits( decisionAt( tb, 4, "if" ) ), "1,1" );
assert( "cfloop iterations", armHits( decisionAt( tb, 9, "loop" ) ), "5" );

// ---- empty arms are marked, never invented ----
ef = dir & "empty_arms.cfm";
eb = analyser.branches( ef );
assert( "empty then: arm kept but not measurable", eb[ 1 ].arms[ 1 ].measurable, false );
assertTrue( "else beside it is measurable", eb[ 1 ].arms[ 2 ].measurable );
assert( "empty else: not measurable", eb[ 2 ].arms[ 2 ].measurable, false );
assertTrue( "then beside it is measurable", eb[ 2 ].arms[ 1 ].measurable );
assert( "reached is the entries of the if statement itself, even when an arm cannot be counted", eb[ 1 ].reached, 1 );
assert( "...and of the second if", eb[ 2 ].reached, 1 );

// ---- a counted while / do-while keeps its stride statement as a line of its own ----
// (the engine fuses `while ( i < n ) { ...; i++ }` into a counted loop outside coverage runs: the hoisted `i++`
// must still be an executable line, counted once per iteration)
cf = dir & "counted.cfm";
cl = analyser.lines( cf );
assert( "counted: executable lines (the `do` keyword and the closing `while ( ... )` are not statements)", sortedKeys( cl ), "1,2,3,4,5,7,9,11,12" );
assert( "counted while: body stride counted per iteration", cl[ "5" ], 3 );
assert( "counted do-while: body stride counted per iteration", cl[ "9" ], 3 );
assert( "counted for: body", cl[ "12" ], 3 );
cb = analyser.branches( cf );
assert( "counted while: body arm", armHits( decisionAt( cb, 4, "loop" ) ), "3" );

// ---- partialLines: two or more statements START on the line, some ran and some never did ----
pl = dir & "partial.cfm";
pp = analyser.partialLines( pl );
assert( "partial lines", pp.map( function( p ){ return p.line; } ).toList(), "3,4,7" );
assert( "partial: an if / else on one line (the if, then and else statements; the else never ran)", pp[ 1 ].line & "/" & pp[ 1 ].reason & "/" & pp[ 1 ].statements & "/" & pp[ 1 ].notRun, "3/statements-not-run/3/1" );
assert( "partial: a closure that was never called (its assignment ran, its body did not)", pp[ 2 ].statements & "/" & pp[ 2 ].notRun, "2/1" );
assert( "partial: <cfif>x<cfelse>y</cfif> on one line", pp[ 3 ].statements & "/" & pp[ 3 ].notRun, "3/1" );
assert( "partial: shape of an entry", structKeyList( pp[ 1 ] ).listSort( "text" ), "line,notRun,reason,statements" );
assertFalse( "not partial: two statements that both ran", arrayFind( pp.map( function( p ){ return p.line; } ), 5 ) > 0 );
assertFalse( "not partial: two tags that both ran", arrayFind( pp.map( function( p ){ return p.line; } ), 8 ) > 0 );
pline = analyser.lines( pl );
assert( "partial: lines() still sums the statements of the line", pline[ "3" ], 2 );
assert( "partial: a file whose statements never ran lists nothing", arrayLen( analyser.partialLines( dir & "never.cfm" ) ), 0 );
assert( "partial: a script with a single statement per line lists nothing", arrayLen( analyser.partialLines( dir & "counted.cfm" ) ), 0 );
assert( "partial: [] for a file that does not compile", arrayLen( analyser.partialLines( dir & "broken.cfm" ) ), 0 );
assert( "partial: [] for a missing file", arrayLen( analyser.partialLines( dir & "nope.cfm" ) ), 0 );

// ---- a file that never ran: executable lines with 0 hits (never 0 of 0) ----
nf = dir & "never.cfm";
nl = analyser.lines( nf );
assert( "never-run lines", sortedKeys( nl ), "1,2,3,4,6" );
assert( "never-run hits", nl.reduce( function( acc, k, v ){ return acc + v; }, 0 ), 0 );
nb = analyser.branches( nf );
assert( "never-run decision", nb[ 1 ].kind & nb[ 1 ].line & armHits( nb[ 1 ] ), "if30,0" );
assert( "never-run reached", nb[ 1 ].reached, 0 );

// ---- a file that does not compile ----
bf = dir & "broken.cfm";
errType = "";
try { analyser.lines( bf ); } catch ( any e ) { errType = e.type; }
assert( "lines() throws lucee.coverage.page", errType, "lucee.coverage.page" );
caught = false;
try { analyser.lines( bf ); } catch ( "lucee.coverage.page" e ) { caught = true; }
assertTrue( "catchable by type, as TestBox does", caught );
assert( "branches() is []", arrayLen( analyser.branches( bf ) ), 0 );
nm = analyser.getBranchesNotMeasured( bf );
assert( "not measured: compile-error on line 1", nm[ 1 ].reason & nm[ 1 ].line, "compile-error1" );

// ---- a missing path ----
missing = dir & "nope.cfm";
assertThrows( "lines() of a missing path throws", function(){ analyser.lines( missing ); } );
assert( "branches() of a missing path is []", arrayLen( analyser.branches( missing ) ), 0 );

// ---- compiled before start(): the process was configured for coverage, so it carries probes ----
// Its run happened before start(), whose clearing took the counts away: the lines are there, with 0 hits.
pf = dir & "pre.cfm";
assert( "before start(): executable lines, 0 hits", serializeJSON( analyser.lines( pf ) ), '{"1":0,"2":0}' );
assert( "before start(): nothing withheld", arrayLen( analyser.getBranchesNotMeasured( pf ) ), 0 );

// ---- expression decisions (&&, ?:, ?:) with spans: script and tag forms ----
ef = dir & "expressions.cfm";
esrc = fileRead( ef );
eb = analyser.branches( ef );
function textOf( src, p ) { return cpMid( src, p.from.offset, p.to.offset ); }
function spanTexts( src, d ) { var r = []; for ( var s in d.spans ) { r.append( textOf( src, s ) & "=" & s.hits & ( structKeyExists( s, "arm" ) ? "/" & s.arm : "" ) ); } return r.toList( "|" ); }
// n = 1 and n = 4. One && is TWO decisions: the left operand, then the right one.
el = decisionAt( eb, 3, "and" );
assert( "script &&: left decision arms", el.arms[ 1 ].label & "=" & el.arms[ 1 ].hits & "," & el.arms[ 2 ].label & "=" & el.arms[ 2 ].hits, "left true=1,left false=1" );
assert( "script &&: left reached", el.reached, 2 );
assert( "script &&: left span is the operand tested, no arm", spanTexts( esrc, el ), "n > 1=2" );
assert( "script &&: condition is the whole expression", textOf( esrc, el.condition ), "n > 1 && n < 5" );
rd = [];
for ( d in eb ) { if ( d.line == 3 && d.kind == "and" ) { rd.append( d ); } }
assert( "script &&: two decisions on the line", arrayLen( rd ), 2 );
assert( "script &&: right decision arms and reached", rd[ 2 ].arms[ 1 ].label & "=" & rd[ 2 ].arms[ 1 ].hits & "," & rd[ 2 ].arms[ 2 ].label & "=" & rd[ 2 ].arms[ 2 ].hits & "/" & rd[ 2 ].reached, "right true=1,right false=0/1" );
assert( "script &&: right span", spanTexts( esrc, rd[ 2 ] ), "n < 5=1" );
tn = decisionAt( eb, 4, "ternary" );
assert( "ternary arms", armHits( tn ) & "/" & tn.reached, "1,1/2" );
assert( "ternary spans carry their arm", spanTexts( esrc, tn ), '"big"=1/then|"small"=1/else' );
assert( "ternary condition", textOf( esrc, tn.condition ), 'n > 3 ? "big" : "small"' );
ev = decisionAt( eb, 5, "elvis" );
assert( "elvis arms: the default ran twice", ev.arms[ 1 ].label & "=" & ev.arms[ 1 ].hits & "," & ev.arms[ 2 ].label & "=" & ev.arms[ 2 ].hits, "left=0,right=2" );
assert( "elvis spans: left evaluated every time, right is the right arm", spanTexts( esrc, ev ), 'url.nokey=2|"dflt"=2/right' );
// the same in tags: <cfif a and b>, <cfset x = a ? b : c>
cl = decisionAt( eb, 7, "and" );
assert( "tag <cfif and>: left decision", cl.arms[ 1 ].hits & "," & cl.arms[ 2 ].hits & "/" & spanTexts( esrc, cl ), "1,1/n gt 1=2" );
assert( "tag <cfif and>: condition", textOf( esrc, cl.condition ), "n gt 1 and n lt 5" );
ct = decisionAt( eb, 8, "ternary" );
assert( "tag <cfset ?:>: arms and spans (only n = 4 got here)", armHits( ct ) & "/" & spanTexts( esrc, ct ), '1,0/"a"=1/then|"b"=0/else' );
// statement decisions have no spans
assert( "an if has no spans", arrayLen( decisionAt( analyser.branches( sf ), 4, "if" ).spans ), 0 );
// ordered by line, then by where the first span starts
lns = []; for ( d in eb ) { lns.append( d.line ); }
assert( "decisions are in line order", lns.toList(), lns.sort( "numeric" ).toList() );

// ---- stop() keeps what was recorded and stops counting ----
before = serializeJSON( analyser.lines( sf ) );
runFile( "script", 5 );
assert( "stop(): counting is off, the figures do not move", serializeJSON( analyser.lines( sf ) ), before );
runFile( "late", 1 );
assert( "compiled after stop(): its lines, uncounted", serializeJSON( analyser.lines( dir & "late.cfm" ) ), '{"1":0,"2":0}' );

// ---- start() clears every count, keeps the sites ----
rec.start();
cleared = analyser.lines( sf );
assert( "start(): same executable lines", sortedKeys( cleared ), sortedKeys( lines ) );
assert( "start(): all counts cleared", cleared.reduce( function( acc, k, v ){ return acc + v; }, 0 ), 0 );
runFile( "script", 1 );
rec.stop();
assert( "start(): counting again", analyser.lines( sf )[ "4" ], 1 );
assert( "start(): decision counts follow", armHits( decisionAt( analyser.branches( sf ), 4, "if" ) ), "0,1" );


// ---- fileHits(): the counts by statement START offset (the engine recorder profile) ----
fh = analyser.fileHits( sf );
assert( "fileHits keys", structKeyList( fh ).listSort( "text" ), "crc32,instrumented,lines,offsets" );
assertTrue( "fileHits instrumented", fh.instrumented );
assertTrue( "fileHits crc32 is 8 lower-case hex digits", reFind( "^[0-9a-f]{8}$", fh.crc32 ) > 0 );
// Each statement is one key; the keys of a line add up to lines()'s figure for that line.
srcScript = fileRead( sf );
perLine = {};
for ( k in fh.offsets ) {
    ln = lineColAt( srcScript, k ).line & "";
    perLine[ ln ] = ( perLine[ ln ] ?: 0 ) + fh.offsets[ k ];
}
fresh = analyser.lines( sf );
for ( ln in perLine ) { assert( "fileHits sums to lines() on line #ln#", perLine[ ln ], fresh[ ln ] ); }
// `lines` is the engine's own per-line figure (contract 6): it IS lines() as far as lines() has entries.
for ( ln in fresh ) { assert( "fileHits.lines on line #ln# equals lines()", fh.lines[ ln ], fresh[ ln ] ); }
assert( "fileHits.lines has the same lines as lines()", structCount( fh.lines ), structCount( fresh ) );
assertTrue( "every key is a statement start (a statement, not a decision)", structCount( fh.offsets ) >= structCount( perLine ) );
// crc32 is the standard CRC-32 of the raw bytes
crcFile = dir & "crc.cfm";
fileWrite( crcFile, "123456789" );
assert( "fileHits crc32 of '123456789'", analyser.fileHits( crcFile ).crc32, "cbf43926" );
assert( "...a file with no statement of its own but text is one statement", structCount( analyser.fileHits( crcFile ).offsets ), 1 );

// An output interpolation is keyed at its expression, not at the `##` (Lucee's agent does the same): in
// `<cfoutput>a ##y## b</cfoutput>` the `##` is code point 12, `y` is 13. The extra offset moves only the key: the lines are unchanged.
hashFile = dir & "interp_key.cfm";
fileWrite( hashFile, "<cfoutput>a ##y## b</cfoutput>" );
hashKeys = structKeyList( analyser.fileHits( hashFile ).offsets ).listToArray().sort( "numeric" ).toList();
assertTrue( "fileHits: an interpolation is keyed at the expression (13), not the hash (12)", listFind( hashKeys, "13" ) > 0 && !listFind( hashKeys, "12" ) );
assert( "fileHits: the interpolation's line is still one line", structKeyList( analyser.fileHits( hashFile ).lines ), "1" );

// a file that does not compile, and one that does not exist, throw lucee.coverage.page
assertThrows( "fileHits of a file that does not compile throws", function(){ analyser.fileHits( bf ); } );
errType = ""; try { analyser.fileHits( bf ); } catch ( any e ) { errType = e.type; }
assert( "...with the page error type", errType, "lucee.coverage.page" );
errType = ""; try { analyser.fileHits( missing ); } catch ( any e ) { errType = e.type; }
assert( "fileHits of a missing path", errType, "lucee.coverage.page" );

// an empty file has nothing to log: instrumented = false, offsets {}, not an error
emptyFile = dir & "nothing.cfm";
fileWrite( emptyFile, "" );
fe = analyser.fileHits( emptyFile );
assertFalse( "fileHits of an empty file is not instrumented", fe.instrumented );
assert( "...it has no offsets", structCount( fe.offsets ), 0 );
assert( "...and no lines", structCount( fe.lines ), 0 );
assert( "...and the crc32 of nothing", fe.crc32, "00000000" );
assertTrue( "unmeasuredFiles() lists it", arrayFindNoCase( analyser.unmeasuredFiles(), emptyFile ) > 0 );
assertFalse( "unmeasuredFiles() does not list a file with statements", arrayFindNoCase( analyser.unmeasuredFiles(), crcFile ) > 0 );


// ---- staleness: the file changed since it was measured ----
fileWrite( sf, fileRead( sf ) & chr( 10 ) & "// changed" & chr( 10 ) );
assert( "stale: branches() is []", arrayLen( analyser.branches( sf ) ), 0 );
caught = false;
try { analyser.lines( sf ); } catch ( "lucee.coverage.page" e ) { caught = true; }
assertTrue( "stale: lines() says the page cannot be measured, not zeros", caught );
assert( "stale: partialLines() is []", arrayLen( analyser.partialLines( sf ) ), 0 );
nmStale = analyser.getBranchesNotMeasured( sf );
assert( "stale: getBranchesNotMeasured() lists the file as stale-source (line 1 = the file)", arrayLen( nmStale ) & nmStale[ 1 ].reason & nmStale[ 1 ].line, "1stale-source1" );

// a STALE file does not throw: the current source's offsets and its crc32 (the consumer compares)
staleHits = analyser.fileHits( sf );
assertFalse( "stale: the crc32 is the current one", staleHits.crc32 == fh.crc32 );
assert( "stale: it is the current compile (the appended text is one more statement)", structCount( staleHits.offsets ), structCount( fh.offsets ) + 1 );
assert( "stale: the current compile has not run: zeros", arraySum( structKeyArray( staleHits.offsets ).map( function( k ){ return staleHits.offsets[ k ]; } ) ), 0 );
assert( "stale: asking again does not pile up compiles", serializeJSON( analyser.fileHits( sf ) ), serializeJSON( staleHits ) );

// ---- slicing the source by fileHits offsets and by condition (code points) ----
scriptText = '<cfscript>' & chr( 10 ) & 'e = "' & chr( 128512 ) & '";' & chr( 10 )
    & 'if ( e == "x" && true ) { a = 1; } else if ( ( e == "y" ) ) { a = 2; }' & chr( 10 )
    & 'while ( a < 3 ) { a++; }' & chr( 10 )
    & 'for ( i = 0; i < 2; i++ ) { b = i; }' & chr( 10 )
    & 'for ( k in [ 1 ] ) { b = k; }' & chr( 10 )
    & 'switch ( a + 0 ) { case 1: b = 1; break; default: b = 2; }' & chr( 10 )
    & '</cfscript>' & chr( 10 );
wantStarts = [ '<cfscript>', 'e = "' & chr( 128512 ), 'if ( e == "x" ', 'a = 1; } else ', 'a = 2; }' & chr( 10 ) & 'wh', 'while ( a < 3 )', 'a++; }' & chr( 10 ) & 'for ( i', 'for ( i = 0; i ', 'b = i; }' & chr( 10 ) & 'for', 'for ( k in [ 1', 'b = k; }' & chr( 10 ) & 'swi', 'switch ( a + 0 ', 'b = 1; break; d', 'break; default', 'b = 2; }' & chr( 10 ) & '</c' ];
wantConds = [ 'if:e == "x" && true', 'if:e == "y"', 'loop:a < 3', 'loop:i < 2', 'switch:a + 0' ];
variants = [
    { name: "slice_lf.cfm",   text: scriptText, bom: false },
    { name: "slice_crlf.cfm", text: replace( scriptText, chr( 10 ), chr( 13 ) & chr( 10 ), "all" ), bom: false },
    { name: "slice_bom.cfm",  text: replace( scriptText, chr( 10 ), chr( 13 ) & chr( 10 ), "all" ), bom: true }
];
for ( v in variants ) {
    writeFixture( dir & v.name, v.text, v.bom );
    sh = analyser.fileHits( dir & v.name );
    starts = statementStarts( v.text, sh, 24 );
    assert( "#v.name#: one key per statement", arrayLen( starts ), arrayLen( wantStarts ) );
    for ( n = 1; n <= arrayLen( wantStarts ); n++ ) {
        want = v.name == "slice_lf.cfm" ? wantStarts[ n ] : replace( wantStarts[ n ], chr( 10 ), chr( 13 ) & chr( 10 ), "all" );
        assert( "#v.name#: statement #n# starts at [#reReplace( want, '[\r\n]', '~', 'all' )#]", left( starts[ n ], len( want ) ), want );
    }
    assert( "#v.name#: conditions are the tested expressions", conditionTexts( v.text, analyser.branches( dir & v.name ) ).toList( "|" ), wantConds.toList( "|" ) );
    assertTrue( "#v.name#: crc32 is 8 hex digits", reFind( "^[0-9a-f]{8}$", sh.crc32 ) > 0 );
}
assertFalse( "the BOM changes the crc32 and not the offsets", analyser.fileHits( dir & "slice_crlf.cfm" ).crc32 == analyser.fileHits( dir & "slice_bom.cfm" ).crc32 );
assert( "...offsets with and without a BOM are the same", serializeJSON( analyser.fileHits( dir & "slice_crlf.cfm" ).offsets ), serializeJSON( analyser.fileHits( dir & "slice_bom.cfm" ).offsets ) );
assert( "...a column counts code points: the emoji is one", conditionTexts( variants[ 1 ].text, analyser.branches( dir & "slice_lf.cfm" ) )[ 1 ], wantConds[ 1 ] );

// a tag template: <cfif> / <cfelseif> / a loop's condition / <cfswitch>, and a <cfscript> island
tagText = '<cfset t = 3><cfset j = 0>' & chr( 10 )
    & '<cfif t gt 5 and t lt 9>big<cfelseif ( t gt 2 )>medium<cfelse>small</cfif>' & chr( 10 )
    & '<cfloop from="1" to="##t##" index="i">x</cfloop>' & chr( 10 )
    & '<cfloop condition="j lt 2"><cfset j++></cfloop>' & chr( 10 )
    & '<cfswitch expression="##t##"><cfcase value="3">three</cfcase></cfswitch>' & chr( 10 )
    & '<cfif ##t## gt 1>y</cfif>' & chr( 10 )
    & '<cfscript>' & chr( 10 ) & '  if ( t == 3 ) { u = 1; }' & chr( 10 ) & '</cfscript>' & chr( 10 );
writeFixture( dir & "slice_tags.cfm", tagText );
th = analyser.fileHits( dir & "slice_tags.cfm" );
tstarts = statementStarts( tagText, th, 24 );
assert( "tags: first statements are the two cfsets", left( tstarts[ 1 ], 13 ) & "|" & left( tstarts[ 2 ], 13 ), "<cfset t = 3>|<cfset j = 0>" );
startsWith = function( list, prefix ){ return list.filter( function( x ){ return left( x, len( prefix ) ) == prefix; } ).len() > 0; };
assertTrue( "tags: a statement starts at the <cfif>", startsWith( tstarts, "<cfif t gt 5 and" ) );
assertTrue( "tags: ...at the <cfswitch>", startsWith( tstarts, "<cfswitch expression" ) );
assertTrue( "tags: ...at the text of the <cfelse>", startsWith( tstarts, "small</cfif>" ) );
assertTrue( "tags: ...at a <cfloop>", startsWith( tstarts, "<cfloop condition" ) );
assertTrue( "tags: ...inside the cfscript island", startsWith( tstarts, "if ( t == 3 ) {" ) );
assert( "tags: conditions are the tested expressions (not the tag; none where the test is generated or has hashes)", conditionTexts( tagText, analyser.branches( dir & "slice_tags.cfm" ) ).toList( "|" ),
    "if:t gt 5 and t lt 9|if:t gt 2|loop:j lt 2|switch:t|if:t == 3" );

// a script component, with BOM, CRLF and an emoji before the conditions
compText = 'component {' & chr( 13 ) & chr( 10 ) & chr( 9 ) & 'function f( n ) {' & chr( 13 ) & chr( 10 )
    & chr( 9 ) & chr( 9 ) & 'var e = "' & chr( 128512 ) & '";' & chr( 13 ) & chr( 10 )
    & chr( 9 ) & chr( 9 ) & 'if ( n > 1 && n < 10 ) { return "a"; } else if ( ( n == 0 ) ) { return "b"; }' & chr( 13 ) & chr( 10 )
    & chr( 9 ) & chr( 9 ) & 'while ( n < 3 ) { n++; }' & chr( 13 ) & chr( 10 )
    & chr( 9 ) & chr( 9 ) & 'do { n--; } while ( n > 10 );' & chr( 13 ) & chr( 10 )
    & chr( 9 ) & chr( 9 ) & 'switch ( n + 0 ) { case 1: return 1; default: return 2; }' & chr( 13 ) & chr( 10 )
    & chr( 9 ) & '}' & chr( 13 ) & chr( 10 ) & '}' & chr( 13 ) & chr( 10 );
writeFixture( dir & "Slice.cfc", compText, true );
ch = analyser.fileHits( dir & "Slice.cfc" );
cstarts = statementStarts( compText, ch, 9 );
assert( "component: statements", cstarts.map( function( x ){ return left( x, 6 ); } ).toList( "|" ),
    'var e |if ( n|return|return|while |n++; }|n--; }|switch|return|return' );
assert( "component: conditions", conditionTexts( compText, analyser.branches( dir & "Slice.cfc" ) ).toList( "|" ), "if:n > 1 && n < 10|if:n == 0|loop:n < 3|switch:n + 0" );
compDecisions = 0;
for ( d in analyser.branches( dir & "Slice.cfc" ) ) { if ( !listFindNoCase( "and,or,ternary,elvis", d.kind ) ) { compDecisions++; } }
assertTrue( "component: a do/while is not a decision", compDecisions == 4 );

// ---- recompile(): forget a file's recording, and the next load reads the disk ----
// Two sources of one length and (forced) one modification time, differing in layout only: what an
// mtime-based freshness check cannot tell apart.
rcFile = dir & "rc.cfm";
rcMtime = createDateTime( 2020, 1, 1, 0, 0, 0 );
rcA = "<cfset a=1> <cfset b=2>";
rcB = "<cfset a=1>" & chr( 10 ) & "<cfset b=2>";
assert( "same length", len( rcA ), len( rcB ) );
fileWrite( rcFile, rcA ); fileSetLastModified( rcFile, rcMtime );
rec.start();
runFile( "rc", 1 );
runFile( "rc", 1 );
rec.stop();
assert( "recompile: the first source, counted twice", serializeJSON( analyser.lines( rcFile ) ), '{"1":4}' );
fileWrite( rcFile, rcB ); fileSetLastModified( rcFile, rcMtime );
caught = false;
try { analyser.lines( rcFile ); } catch ( "lucee.coverage.page" e ) { caught = true; }
assertTrue( "recompile: rewritten, lines() is stale", caught );
assert( "recompile: a file that was measured is one file flushed", analyser.recompile( rcFile ), 1 );
assert( "recompile: the new source, no counts carried over", serializeJSON( analyser.lines( rcFile ) ), '{"1":0,"2":0}' );
rcHits = analyser.fileHits( rcFile );
assert( "recompile: fileHits follows the new source", serializeJSON( rcHits.offsets ), '{"0":0,"12":0}' );
rec.start();
runFile( "rc", 1 );
rec.stop();
assert( "recompile: and counts the run of it", serializeJSON( analyser.lines( rcFile ) ), '{"1":1,"2":1}' );
// back to the first source within the same second and mtime
fileWrite( rcFile, rcA ); fileSetLastModified( rcFile, rcMtime );
assert( "recompile: again", analyser.recompile( rcFile ), 1 );
assert( "recompile: ...the old layout", serializeJSON( analyser.lines( rcFile ) ), '{"1":0}' );
// several files at once; an unknown path flushes nothing
rcOther = dir & "rc2.cfm";
fileWrite( rcOther, "<cfset c=3>" );
analyser.fileHits( rcOther );
assert( "recompile( array ): the number of files flushed", analyser.recompile( [ rcFile, rcOther, dir & "never-seen.cfm" ] ), 2 );
assert( "recompile( array ): a repeated path counts once", analyser.recompile( [ rcOther, rcOther ] ), 0 );
analyser.fileHits( rcOther );
assert( "recompile( array ): a repeated path counts once, loaded", analyser.recompile( [ rcOther, rcOther ] ), 1 );
assert( "recompile: nothing to flush", analyser.recompile( dir & "never-seen.cfm" ), 0 );
analyser.recompile( emptyFile );
assertFalse( "recompile: forgets an unmeasured file too", arrayFindNoCase( analyser.unmeasuredFiles(), emptyFile ) > 0 );

// ---- `property` declarations are statements of the pseudo-constructor (as lucee-coverage's agent counts them) ----
// One hit per property per instance created, at the `property` / `<cfproperty` text; accessors add none; a child that
// extends a parent runs the parent's pseudo-constructor too. 3 loop rounds: 3 PropScript + 3 PropTag, then 1 PropChild.
rec.start();
runFile( "props", 3 );
rec.stop();
psf = dir & "PropScript.cfc";
pl = analyser.lines( psf );
assert( "property: script component lines (property lines, this.n, the function body)", sortedKeys( pl ), "2,3,4,5,8" );
assert( "property: a property line runs once per instance, the extending child's included", pl[ "2" ] & "," & pl[ "3" ] & "," & pl[ "5" ], "4,4,4" );
assert( "property: statements around it run as often", pl[ "4" ], 4 );
assert( "property: the function body never ran", pl[ "8" ], 0 );
psrc = fileRead( psf );
ph = analyser.fileHits( psf );
assert( "property: a script property is keyed at the first token after the keyword (as Lucee 7.1 logs it)", structKeyArray( ph.offsets ).sort( "numeric" ).toList(),
    [ 'name="a"', "string b", "this.n = 1", 'name="c"', "return 1;" ].map( function( t ) { return find( t, psrc ) - 1; } ).toList() );
assert( "property: hits at the offsets (code points)", ph.offsets[ find( 'name="a"', psrc ) - 1 ] & "," & ph.offsets[ find( "string b", psrc ) - 1 ], "4,4" );
assert( "property: the child's own accessor-bearing property line", serializeJSON( analyser.lines( dir & "PropChild.cfc" ) ), '{"2":1}' );
tf = dir & "PropTag.cfc";
tl = analyser.lines( tf );
assert( "property: tag component lines", sortedKeys( tl ), "2,3,4,6" );
assert( "property: <cfproperty> runs once per instance", tl[ "2" ] & "," & tl[ "3" ] & "," & tl[ "4" ], "3,3,3" );
tsrc = fileRead( tf );
assert( "property: <cfproperty> statement starts at the tag", structKeyArray( analyser.fileHits( tf ).offsets ).sort( "numeric" ).toList(),
    [ '<cfproperty name="p"', '<cfproperty name="q"', "<cfset this.n", "<cfreturn 1>" ].map( function( t ) { return find( t, tsrc ) - 1; } ).toList() );

// Constant, interpolated, inlined and computed defaults alike: every property line is hit once per instantiation (2 + 1 PropDyn, plus 1 child
// instance runs its parent's too: 3 `new PropDyn()` + 1 `new PropDynChild()` = 4), and the values are the same as with coverage off.
rec.start();
runFile( "propdyn", 1 );
rec.stop();
dl = analyser.lines( dir & "PropDyn.cfc" );
assert( "property: static, interpolated, inlinable, computed and defaulted properties all count per instance", dl[ "2" ] & "," & dl[ "3" ] & "," & dl[ "4" ] & "," & dl[ "5" ] & "," & dl[ "6" ] & "," & dl[ "7" ] & "," & dl[ "8" ], "4,4,4,4,4,4,4" );
dv = request.covDyn;
assert( "property: defaults are applied as without coverage", dv.vals(), "[1,""-"",""t"",4,""-"",6,""y""]" );

// ---- per-request coverage (contract 10.6): what did THIS request run? ----
caps = analyser.capabilities();
assertTrue( "capabilities: perRequest", caps.perRequest );
assertTrue( "capabilities: perRequestAuto", caps.perRequestAuto );
pf = dir & "perreq.cfm";
function lineHits( list, n ) { return structKeyExists( list, n ) ? list[ n ] : "-"; }
rec.start();
assert( "no request running at first", analyser.requestsRunning(), 0 );
assert( "currentRequest outside a request", analyser.currentRequest(), "" );
analyser.beginRequest( "a" );
assert( "currentRequest inside the request", analyser.currentRequest(), "a" );
assert( "requestsRunning counts it", analyser.requestsRunning(), 1 );
runFile( "perreq", 5 );
// a running request is readable: what it has run so far; the global report leaves it out
assert( "a running request reads its own counts", lineHits( analyser.lines( pf, "a" ), 4 ), 1 );
assert( "a global read excludes the running request", lineHits( analyser.lines( pf ), 4 ), 0 );
repA = analyser.endRequest( "a" );
assert( "ended: requestsRunning back to 0", analyser.requestsRunning(), 0 );
assert( "endRequest returns a Coverage for the request", repA.getRequestId(), "a" );
assert( "the global report has it now (folded)", lineHits( analyser.lines( pf ), 4 ), 1 );
analyser.beginRequest( "b" );
runFile( "perreq", 0 );
analyser.endRequest( "b" );
runFile( "perreq", 5 ); // outside a request: global only
rec.stop();
la = repA.lines( pf );
lb = analyser.forRequest( "b" ).lines( pf );
assert( "request a: statements", lineHits( la, 2 ) & "," & lineHits( la, 4 ) & "," & lineHits( la, 6 ), "1,1,0" );
assert( "request b: statements", lineHits( lb, 2 ) & "," & lineHits( lb, 4 ) & "," & lineHits( lb, 6 ), "1,0,1" );
lg = analyser.lines( pf );
assert( "global: both requests and the run outside", lineHits( lg, 2 ) & "," & lineHits( lg, 4 ) & "," & lineHits( lg, 6 ), "3,2,1" );
assert( "the id as the last argument is the same as forRequest", serializeJSON( analyser.lines( pf, "b" ) ), serializeJSON( lb ) );
assert( "request a: the if decision", armHits( decisionAt( repA.branches( pf ), 3, "if" ) ), "1,0" );
assert( "request b: the if decision", armHits( decisionAt( analyser.branches( pf, "b" ), 3, "if" ) ), "0,1" );
assert( "global: the if decision", armHits( decisionAt( analyser.branches( pf ), 3, "if" ) ), "2,1" );
assert( "partialLines and getBranchesNotMeasured take the id", arrayLen( analyser.partialLines( pf, "a" ) ) & arrayLen( analyser.getBranchesNotMeasured( pf, "a" ) ), "00" );
assert( "requestIds lists the finished reports", arrayToList( analyser.requestIds() ), "a,b" );
// an unknown or released id is a request that ran nothing, never an error
assert( "unknown id: zeros", lineHits( analyser.lines( pf, "nope" ), 4 ) & lineHits( analyser.lines( pf, "nope" ), 2 ), "00" );
analyser.releaseRequest( "a" );
analyser.releaseRequest( "a" );
analyser.releaseRequest( "never-existed" );
assert( "released: zeros", lineHits( analyser.lines( pf, "a" ), 2 ), 0 );
assert( "released: the others stay", arrayToList( analyser.requestIds() ), "b" );
assert( "released: the global report keeps what it folded", lineHits( analyser.lines( pf ), 2 ), 3 );
analyser.releaseRequest( "b" );

// a request that begins twice on one thread, or on an id still running, is refused
rec.start();
analyser.beginRequest( "c" );
caught = false;
try { analyser.beginRequest( "d" ); } catch ( any e ) { caught = true; }
assertTrue( "a thread is in one request at a time", caught );

// the cfthreads a request starts are credited to it
request.covN = 5;
request.covDir = dir;
thread name="covTask" action="run" {
    include "#request.covDir#perreq.cfm";
}
thread action="join" name="covTask";
assert( "the thread ran without error", cfthread.covTask.status, "COMPLETED" );
analyser.endRequest( "c" );
assert( "a cfthread of the request is credited to it", lineHits( analyser.lines( pf, "c" ), 4 ), 1 );
assert( "...and the request ended", analyser.requestsRunning(), 0 );
analyser.releaseRequest( "c" );
rec.stop();

// a request still running at stop() is added to the global report once; its end adds nothing more
rec.start();
before = lineHits( analyser.lines( pf ), 2 );
analyser.beginRequest( "s" );
runFile( "perreq", 1 );
rec.stop();
assert( "stop(): the running request is in the global report", lineHits( analyser.lines( pf ), 2 ), 1 );
analyser.endRequest( "s" );
assert( "...and its end does not add it again", lineHits( analyser.lines( pf ), 2 ), 1 );
assert( "...it keeps its own report", lineHits( analyser.lines( pf, "s" ), 2 ), 1 );
analyser.releaseRequest( "s" );

// the live global read adds the running requests (off by default)
rec.start();
analyser.beginRequest( "l" );
runFile( "perreq", 1 );
analyser.liveGlobalRead( true );
assert( "liveGlobalRead: the running request is included", lineHits( analyser.lines( pf ), 2 ), 1 );
analyser.liveGlobalRead( false );
assert( "...and excluded again", lineHits( analyser.lines( pf ), 2 ), 0 );
analyser.endRequest( "l" );
analyser.releaseRequest( "l" );
rec.stop();

directoryDelete( dir, true );
}
suiteEnd();
</cfscript>
