<cfscript>
// Shared by the two drivers: lists what the provider API (luceecoverage.Coverage) answers for every
// source file of `roots` (array of { dir, mapping }), in the format of lucee-coverage's own listings
// (test/branches/statements/run.cfm), so the output can be compared with theirs.
//   mode "statements": one line per decision with its arms, partial lines, pseudo-constructor lines
//   mode "lines":      the hits of every executable line, then the decisions in two-line form
function listFiles( roots, mode ) {
    var out = [];
    for ( var r in roots ) {
        var cov = createObject( "component", "luceecoverage.Coverage" ).init( root = r.dir, mapping = r.mapping, source = "src" );
        for ( var path in directoryList( r.dir & "src", true, "path", "*.cfc|*.cfm" ).sort( "text" ) ) {
            path = replace( path, "\", "/", "all" );
            out.append( "== " & replace( path, r.dir, "" ) );
            var hits = cov.lines( path );
            var decisions = cov.branches( path );
            if ( mode == "lines" ) {
                var parts = [];
                for ( var k in structKeyArray( hits ).sort( "numeric" ) ) { parts.append( k & "=" & hits[ k ] ); }
                out.append( "lines " & parts.toList( " " ) );
            }
            for ( var d in decisions ) {
                var covered = 0; var total = 0; var arms = [];
                for ( var arm in d.arms ) {
                    arms.append( arm.label & ":" & arm.hits );
                    if ( arm.measurable ) { total++; if ( arm.hits > 0 ) { covered++; } }
                }
                if ( mode == "lines" ) {
                    var two = [];
                    for ( var arm in d.arms ) { two.append( arm.label & "=" & ( arm.measurable ? arm.hits : "n/a" ) ); }
                    out.append( d.kind & " line " & d.line );
                    out.append( "  reached=" & ( d.reached >= 0 ? d.reached : "n/a" ) & " " & two.toList( " " ) & " covered " & covered & "/" & total );
                } else {
                    out.append( d.kind & " line " & d.line & " reached=" & d.reached & " " & arms.toList( "," ) & " covered " & covered & "/" & total & ( structKeyExists( hits, d.line ) ? "" : " NOT-A-LINE" ) );
                }
            }
            if ( mode == "statements" ) {
                if ( listFirst( getFileFromPath( path ), "." ) contains "Pseudo" ) {
                    var parts = [];
                    for ( var k in structKeyArray( hits ).sort( "numeric" ) ) { parts.append( k & "=" & hits[ k ] ); }
                    out.append( "lines " & parts.toList( " " ) );
                }
                for ( var p in cov.partialLines( path ) ) { out.append( "partial line " & p.line & " " & p.reason & " statements=" & p.statements & " notRun=" & p.notRun ); }
                for ( var n in cov.getBranchesNotMeasured( path ) ) { out.append( "not measured: line " & n.line & " " & n.reason ); }
            }
        }
    }
    return out.toList( chr( 10 ) ) & chr( 10 );
}
</cfscript>
