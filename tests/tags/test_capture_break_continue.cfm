<cfscript>
// A `break`/`continue` (or a `return`, or a caught exception) out of the body of a
// <cfsavecontent>, <cfsilent> or other output capture must close the capture:
// the body's text is dropped, its `variable=` is NOT assigned, and everything
// written afterwards reaches the page. A capture left open swallowed the rest of
// the page. Expected values were probed on Lucee 7.1.2.191.
suiteBegin( "Output capture is closed by break/continue/return/exception" );

// Run `body` inside an outer capture and return what reached it, so a capture the
// body left open shows up as lost or garbled output.
function page( body ) {
    var o = "";
    savecontent variable="o" { body(); writeOutput( "|after" ); }
    return o;
}

// --- script savecontent --------------------------------------------------------
assert( "break out of savecontent", page( function() {
    for ( var i = 1; i <= 3; i++ ) { savecontent variable="x" { if ( i == 2 ) break; writeOutput( "a" ); } }
} ), "|after" );

assert( "continue out of savecontent", page( function() {
    for ( var i = 1; i <= 3; i++ ) { savecontent variable="x" { if ( i == 2 ) continue; writeOutput( "a" ); } writeOutput( i ); }
} ), "13|after" );

assert( "break out of savecontent inside for-in", page( function() {
    for ( var v in [ 1, 2, 3 ] ) { savecontent variable="x" { if ( v == 2 ) break; writeOutput( "a" ); } writeOutput( v ); }
} ), "1|after" );

assert( "break out of savecontent inside a while loop", page( function() {
    var i = 0;
    while ( true ) { i++; savecontent variable="x" { if ( i == 2 ) break; writeOutput( "a" ); } writeOutput( i ); }
} ), "1|after" );

// --- the variable of an abandoned capture is not assigned ----------------------
r = "";
x = "init";
for ( i = 1; i <= 3; i++ ) {
    savecontent variable="x" { writeOutput( "in" & i ); if ( i == 2 ) continue; writeOutput( "z" ); }
    r &= "<" & x & ">";
}
assert( "continue leaves the variable at its previous value", r & "[" & x & "]", "<in1z><in3z>[in3z]" );

x = "init";
for ( i = 1; i <= 3; i++ ) { savecontent variable="x" { writeOutput( "in" & i ); break; } }
assert( "break on the first iteration leaves the variable untouched", x, "init" );

// --- nesting -------------------------------------------------------------------
assert( "break out of a capture nested in two others", page( function() {
    for ( var i = 1; i <= 3; i++ ) {
        savecontent variable="o1" { writeOutput( "o" );
            savecontent variable="m" { writeOutput( "m" );
                savecontent variable="i1" { if ( i == 2 ) break; writeOutput( "i" ); }
            }
        }
    }
} ), "|after" );

// --- a switch the capture sits in ---------------------------------------------
// `break` inside a capture inside a switch leaves the switch (and the capture):
// the next iteration's `default` runs.
assert( "break out of a capture inside a switch inside a loop", page( function() {
    for ( var i = 1; i <= 2; i++ ) {
        switch ( i ) {
            case 1: savecontent variable="x" { writeOutput( "a" ); break; }
            default: writeOutput( "d" );
        }
        writeOutput( i );
    }
} ), "1d2|after" );

// --- finally blocks ------------------------------------------------------------
assert( "a finally inside the abandoned capture writes into the dropped body", page( function() {
    for ( var i = 1; i <= 2; i++ ) {
        savecontent variable="x" { try { break; } finally { writeOutput( "F" ); } }
    }
} ), "|after" );

assert( "a finally outside the abandoned capture runs after it, onto the page", page( function() {
    for ( var i = 1; i <= 2; i++ ) {
        try { savecontent variable="x" { writeOutput( "q" ); break; } } finally { writeOutput( "F" ); }
    }
} ), "F|after" );

// --- return and a caught exception (already closed the capture) ---------------
function returnsFromCapture() { savecontent variable="x" { writeOutput( "a" ); return 1; } }
assert( "return out of a savecontent", page( function() { writeOutput( "before|" ); returnsFromCapture(); } ), "before||after" );

assert( "an exception caught outside a savecontent", page( function() {
    writeOutput( "before|" );
    try { savecontent variable="x" { writeOutput( "a" ); throw( message="boom" ); } } catch ( any e ) { writeOutput( "caught" ); }
} ), "before|caught|after" );

suiteEnd();
</cfscript>

<cfscript>
suiteBegin( "Output capture is closed by break/continue (tag form)" );
</cfscript>

<cfsavecontent variable="t1"><cfloop from="1" to="3" index="i"><cfsavecontent variable="x"><cfif i EQ 2><cfbreak></cfif>a</cfsavecontent></cfloop>after</cfsavecontent>
<cfsavecontent variable="t2"><cfloop from="1" to="3" index="i"><cfsilent><cfif i EQ 2><cfcontinue></cfif></cfsilent><cfoutput>#i#</cfoutput></cfloop>after</cfsavecontent>
<cfsavecontent variable="t3"><cfloop from="1" to="3" index="i"><cfsilent><cfif i EQ 2><cfbreak></cfif></cfsilent></cfloop>after</cfsavecontent>
<cfsavecontent variable="t4"><cfloop from="1" to="3" index="i"><cfsavecontent variable="o"><cfsilent><cfsavecontent variable="m">m<cfif i EQ 2><cfbreak></cfif></cfsavecontent></cfsilent>o2</cfsavecontent></cfloop>after</cfsavecontent>
<cfsavecontent variable="t5"><cfloop from="1" to="2" index="i"><cfsavecontent variable="x"><cftry><cfbreak><cffinally>F</cffinally></cftry></cfsavecontent></cfloop>|after</cfsavecontent>
<cfsavecontent variable="t7"><cfloop from="1" to="2" index="i"><cftry><cfsavecontent variable="x">q<cfbreak></cfsavecontent><cffinally>F</cffinally></cftry></cfloop>|after</cfsavecontent>
<cfset x = "init">
<cfsavecontent variable="t6"><cfloop from="1" to="3" index="i"><cfsavecontent variable="x">in<cfoutput>#i#</cfoutput><cfif i EQ 2><cfbreak></cfif></cfsavecontent></cfloop>after</cfsavecontent>

<cfscript>
assert( "cfbreak out of cfsavecontent", t1, "after" );
assert( "cfcontinue out of cfsilent", t2, "13after" );
assert( "cfbreak out of cfsilent", t3, "after" );
assert( "cfbreak out of nested savecontent/silent/savecontent", t4, "after" );
assert( "cfbreak in a try inside a capture: its finally is dropped with the body", t5, "|after" );
assert( "cfbreak out of a capture inside a try: the finally runs after it, onto the page", t7, "F|after" );
assert( "cfbreak leaves the savecontent variable at its previous value", x, "in1" );
assert( "...and later output is kept", t6, "after" );
suiteEnd();
</cfscript>
