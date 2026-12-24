<cfscript>
// lucee-coverage's test/branches/expressions/run.cfm on the provider API of this engine: the same fixtures
// (src/), the same calls (record.cfm), and the listing of expression decisions in the format of their
// expected.txt (kind, line, reached, arms; the condition and each span with the text under it).
// Sources are exactly Lucee's: this file only replaces the recording and the listing.

rec = createObject( "java", "io.github.xdecock.luceecoverage.Coverage" );
rec.start();
h = new fixture.Hard();
for (args in [[true, true, false], [false, true, true], [true, false, true], [false, false, false]]) {
    for (fn in ["t01", "t02", "t03", "t04", "t05", "t06", "t08", "t09", "t10", "t11", "t12", "t17", "t18", "t20"]) {
        invoke(h, fn, {a: args[1], b: args[2], c: args[3]});
    }
}
h.t07(5); h.t07(20); h.t13(1); h.t14(1); h.t14(3); h.t15(2); h.t15(0); h.t16(1, 2); h.t19(1);
l = new fixture.Lit();
for (v in [1, 0]) { l.n1(v); l.n3(v); l.n4(v); l.n5(v); l.n6(v); l.n7(v); l.n9(v); l.n11(v); l.n12(v); l.n13(v); }
// n2 reads a variable set to the null literal: the engine does not keep it (Application.cfc nullSupport is not honoured), it raises
try { l.n2(1); } catch ( any ignored ) { }
l.n8(1, 1); l.n8(1, 2); l.n10(1); l.n10(0); l.n14(1); l.n15(1); l.n16(1); l.n17(1); l.n18(1);
tr = new fixture.Try();
for (fn in ["t1", "t2", "t3", "t4", "t5", "t6", "t7", "t8", "t9", "t10", "t11", "t12", "t13", "t14", "t15"]) {
    for (args in [[true, false], [false, false], [true, true], [false, true]]) {
        try { invoke(tr, fn, {a: args[1], boom: args[2]}); } catch (any ignored) { }
    }
}
fin = new fixture.Fin();
for (fn in ["f1", "f2", "f3", "f4", "f5", "f6"]) {
    for (args in [[true, false], [false, false], [true, true], [false, true]]) {
        try { invoke(fin, fn, {a: args[1], boom: args[2]}); } catch (any ignored) { }
    }
}
rest = new fixture.Rest();
for (fn in ["r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15", "r16", "r17", "r18", "r19", "r20"]) {
    for (args in [[true, false], [false, false], [true, true], [false, true]]) {
        try { invoke(rest, fn, {a: args[1], boom: args[2]}); } catch (any ignored) { }
    }
}
dw = new fixture.DoWhile(); dw.d1(true); dw.d1(false); dw.w1(true); dw.w1(false);
m = new fixture.Multi();
m.m1(true, 1, 2); m.m1(false, 1, 2); m.m2(true, false); m.m2(true, true);
m.m3(1, 0); m.m3(2, 1); m.m3(2, 0); m.m3(3, 0);
m.m4(1, 0); m.m4(2, 2); m.m4(2, 3); m.m5(1, 0); m.m5(2, 2); m.m5(2, 3);
u = new fixture.Unlogged(); u.inside(1); u.inside(2); u.inside(3);
sp = new fixture.Spread();
for (args in [[1, 1], [2, 1], [3, 0], [3, 1], [0, 2]]) {
    sp.s1(args[1], args[2]); sp.s2(args[1], args[2]); sp.s3(args[1], args[2]); sp.s4(args[1], args[2]); sp.s5(args[1], args[2]);
}
new fixture.Str().s1();
// the expressions of a pseudo-constructor: three instances (request.pcA 1, 1, -1)
for (v in [1, 1, -1]) { request.pcA = v; new fixture.PseudoExpr(); }
// The shapes whose spans are checked: member access, calls, literals, tabs, multi-byte text, CRLF, a byte order mark.
shape = {name: true, k: true, y: true, items: [true], a: {k: true}, f: function(x = 0, y = 0) { return x; }, g: function(x = 0) { return x; }};
for (fixture in ["Odd", "Crlf", "Astral", "Bom"]) {
    object = new "fixture.#fixture#"();
    for (fn in getMetaData(object).functions) {
        if (fn.name == "f") continue;
        for (flag in [true, false, shape]) {
            try { invoke(object, fn.name, {a: flag, s: shape, b: flag}); } catch (any ignored) { }
        }
    }
}
for (fixture in ["Chain", "ChainCrlf", "StaticAccess", "Comments", "CommentsCrlf", "OneLine"]) {
    object = new "fixture.#fixture#"();
    for (fn in getMetaData(object).functions) {
        if (fn.name == "foo") continue;
        // a function the engine cannot run (a static access to a Java class: Lucee 5.3 has none) is not counted: its decisions say reached=0 there
        for (flag in [true, false]) try { invoke(object, fn.name, {a: flag}); } catch (any ignored) { }
    }
}
tn = new fixture.Ternary();
for (args in [[true, true, false], [false, true, true], [true, false, true], [false, false, false]]) {
    for (fn in ["t1", "t2", "t3", "t4", "t5", "t6", "t7", "t8"]) {
        invoke(tn, fn, {c: args[1], a: args[2], b: args[3], d: args[2], e: args[3]});
    }
}
savecontent variable="ignored" {
    url.a = 1; url.b = 0; url.c = 1; include "/fixture/ternary.cfm";
    url.a = 0; url.b = 1; url.c = 0; include "/fixture/ternary.cfm";
    structDelete(url, "c");
    url.a = 1; url.b = 0; include "/fixture/hard.cfm";
    url.a = 0; url.b = 1; include "/fixture/hard.cfm";
    include "/fixture/loops.cfm";
    include "/fixture/str.cfm";
    url.a = 1; include "/fixture/tags.cfm";
    url.a = 0; include "/fixture/tags.cfm";
    url.a = 1; url.e = 1; include "/fixture/chain.cfm"; structDelete(url, "e");
    url.a = 0; include "/fixture/chain.cfm";
    url.a = 1; include "/fixture/comments.cfm";
    url.a = 0; include "/fixture/comments.cfm";
}

rec.stop();
here = getDirectoryFromPath( getCurrentTemplatePath() );
cov = createObject( "component", "luceecoverage.Coverage" ).init( root = here, mapping = "/fixture", source = "src" );
function sourceLines( path ) {
    var source = charsetEncode( fileReadBinary( path ), "utf-8" );
    if ( len( source ) && asc( left( source, 1 ) ) == 65279 ) { source = mid( source, 2, len( source ) ); }
    var lines = [];
    for ( var line in source.split( chr( 10 ), -1 ) ) { lines.append( replace( line, chr( 13 ), "", "all" ) ); }
    return lines;
}
function textUnder( lines, span ) {
    var text = "";
    for ( var l = span.from.line; l <= span.to.line; l++ ) {
        if ( l > arrayLen( lines ) ) { return ""; }
        var from = l == span.from.line ? span.from.column : 1;
        var to = l == span.to.line ? span.to.column - 1 : len( lines[ l ] );
        text &= ( l > span.from.line ? "⏎" : "" ) & mid( lines[ l ], from, max( to - from + 1, 0 ) );
    }
    return text;
}
function rangeText( r ) {
    return r.from.line & ":" & r.from.column & "-" & r.to.line & ":" & r.to.column & " @" & r.from.offset & "-" & r.to.offset;
}
out = [];
kinds = "ternary,and,or,elvis";
for ( path in directoryList( here & "src", true, "path", "*.cfc|*.cfm" ).sort( "text" ) ) {
    path = replace( path, "\", "/", "all" );
    out.append( "== " & replace( path, here, "" ) );
    lines = sourceLines( path );
    for ( decision in cov.branches( path ) ) {
        if ( !listFind( kinds, decision.kind ) ) { continue; }
        parts = [];
        for ( arm in decision.arms ) { parts.append( arm.label & "=" & arm.hits ); }
        out.append( decision.kind & " line " & decision.line & " reached=" & decision.reached & " " & arrayToList( parts, " " ) );
        if ( structKeyExists( decision, "condition" ) ) {
            out.append( "  condition " & rangeText( decision.condition ) & " [" & textUnder( lines, decision.condition ) & "]" );
        }
        for ( span in decision.spans ) {
            out.append( "  span " & rangeText( span ) & " hits=" & span.hits & ( structKeyExists( span, "arm" ) ? " arm=" & span.arm : "" ) & " [" & textUnder( lines, span ) & "]" );
        }
    }
}
writeOutput( out.toList( chr( 10 ) ) & chr( 10 ) );
</cfscript>
