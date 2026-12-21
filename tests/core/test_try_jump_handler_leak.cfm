<cfscript>
// `continue` / `break` out of the BODY of a try must unregister that try's handler.
// Before the fix the jump ran the finally inline but never emitted TryEnd, so the handler
// stayed on the VM's try stack and a LATER, unrelated exception was routed to the stale
// handler: its finally/catch ran a second time (and the code after that try re-executed)
// instead of reaching the real enclosing catch. `return` and a jump from a catch/finally
// block were never affected (controls at the end).
// Every case: a loop whose try body jumps on iteration 1, then L("after"), then a throw
// that an OUTER try must catch.
suiteBegin("try handler released by break/continue out of a try body");
function chk( label, got, expected ) { assert( label, got, expected ); }
// log helper shared by all cases (a plain array in request scope)
function L( s ) { arrayAppend( request.s5log, s ); }
function thrower() { throw "boom"; }
function run( fn ) { request.s5log = []; fn(); return arrayToList( request.s5log, "," ); }

// ---- continue out of a try body ----
chk( "for      continue try/finally",       run( function() { try { for ( var i = 1; i <= 2; i++ ) { try { if ( i == 1 ) continue; L("b"&i); } finally { L("fin"&i); } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "fin1,b2,fin2,after,outer" );
chk( "for      continue try/catch",         run( function() { try { for ( var i = 1; i <= 2; i++ ) { try { if ( i == 1 ) continue; L("b"&i); } catch ( any e ) { L("inner-catch"); } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "b2,after,outer" );
chk( "for      continue try/catch/finally", run( function() { try { for ( var i = 1; i <= 2; i++ ) { try { if ( i == 1 ) continue; L("b"&i); } catch ( any e ) { L("inner-catch"); } finally { L("fin"&i); } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "fin1,b2,fin2,after,outer" );
chk( "for      continue nested try/finally", run( function() { try { for ( var i = 1; i <= 2; i++ ) { try { try { if ( i == 1 ) continue; L("b"&i); } finally { L("in"&i); } } finally { L("out"&i); } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "in1,out1,b2,in2,out2,after,outer" );
chk( "while    continue try/finally",       run( function() { try { var i = 0; while ( i < 2 ) { i++; try { if ( i == 1 ) continue; L("b"&i); } finally { L("fin"&i); } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "fin1,b2,fin2,after,outer" );
chk( "do-while continue try/finally",       run( function() { try { var i = 0; do { i++; try { if ( i == 1 ) continue; L("b"&i); } finally { L("fin"&i); } } while ( i < 2 ); L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "fin1,b2,fin2,after,outer" );
chk( "for-in   continue try/finally",       run( function() { try { for ( var i in [1,2] ) { try { if ( i == 1 ) continue; L("b"&i); } finally { L("fin"&i); } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "fin1,b2,fin2,after,outer" );
chk( "nested   continue inner loop",        run( function() { try { for ( var o = 1; o <= 1; o++ ) { for ( var i = 1; i <= 2; i++ ) { try { if ( i == 1 ) continue; L("b"&i); } finally { L("fin"&i); } } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "fin1,b2,fin2,after,outer" );

// ---- break out of a try body ----
chk( "for      break try/finally",          run( function() { try { for ( var i = 1; i <= 2; i++ ) { try { if ( i == 1 ) break; L("b"&i); } finally { L("fin"&i); } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "fin1,after,outer" );
chk( "for      break try/catch",            run( function() { try { for ( var i = 1; i <= 2; i++ ) { try { if ( i == 1 ) break; } catch ( any e ) { L("inner-catch"); } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "after,outer" );
chk( "for      break try/catch/finally",    run( function() { try { for ( var i = 1; i <= 2; i++ ) { try { if ( i == 1 ) break; } catch ( any e ) { L("inner-catch"); } finally { L("fin"&i); } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "fin1,after,outer" );
chk( "for      break nested try/finally",   run( function() { try { for ( var i = 1; i <= 2; i++ ) { try { try { if ( i == 1 ) break; } finally { L("in"&i); } } finally { L("out"&i); } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "in1,out1,after,outer" );

// ---- the same, in a closure, a component method and at page level ----
function pageRun() {
    request.s5log = [];
    try { for ( i = 1; i <= 2; i++ ) { try { if ( i == 1 ) continue; L("b"&i); } finally { L("fin"&i); } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); }
    return arrayToList( request.s5log, "," );
}
chk( "unscoped-i continue try/finally", pageRun(), "fin1,b2,fin2,after,outer" );
cl = function() { request.s5log = []; try { for ( var i = 1; i <= 2; i++ ) { try { if ( i == 1 ) continue; L("b"&i); } finally { L("fin"&i); } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } return arrayToList( request.s5log, "," ); };
chk( "closure  continue try/finally", cl(), "fin1,b2,fin2,after,outer" );
chk( "component method continue try/finally", new TryJumpLeakFixture().run(), "fin1,b2,fin2,after,outer" );

// ---- controls: these already agree on both engines ----
chk( "control: return in try/finally",          run( function() { try { ( function() { for ( var i = 1; i <= 2; i++ ) { try { if ( i == 1 ) return; } finally { L("fin"&i); } } } )(); L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "fin1,after,outer" );
chk( "control: continue from a catch block",    run( function() { try { for ( var i = 1; i <= 2; i++ ) { try { throw "t"; } catch ( any e ) { if ( i == 1 ) continue; } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "after,outer" );
chk( "control: break from a finally block",     run( function() { try { for ( var i = 1; i <= 2; i++ ) { try { L("b"&i); } finally { if ( i == 1 ) break; } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "b1,after,outer" );
chk( "control: no jump, loop completes",        run( function() { try { for ( var i = 1; i <= 2; i++ ) { try { L("b"&i); } finally { L("fin"&i); } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "b1,fin1,b2,fin2,after,outer" );

// ---- more jump shapes ----
chk( "switch   break inside try body only leaves the switch", run( function() { try { for ( var i = 1; i <= 2; i++ ) { switch ( i ) { case 1: try { break; } finally { L("fin"&i); } default: L("d"&i); } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "fin1,d2,after,outer" );
chk( "switch   continue out of try in a case", run( function() { try { for ( var i = 1; i <= 2; i++ ) { switch ( i ) { case 1: try { continue; } finally { L("fin"&i); } default: L("d"&i); } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "fin1,d2,after,outer" );
chk( "for      continue from try body inside a catch body", run( function() { try { for ( var i = 1; i <= 2; i++ ) { try { throw "t"; } catch ( any e ) { try { if ( i == 1 ) continue; L("b"&i); } finally { L("fin"&i); } } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "fin1,b2,fin2,after,outer" );
chk( "for      break from a try nested in an outer try inside the loop", run( function() { try { for ( var i = 1; i <= 2; i++ ) { try { try { if ( i == 1 ) break; } catch ( any e ) { L("c-in"); } } catch ( any e ) { L("c-out"); } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "after,outer" );
chk( "for      break; a throw in the inner finally reaches the outer try, not the left one", run( function() { try { for ( var i = 1; i <= 1; i++ ) { try { try { break; } finally { throw "inner-fin"; } } catch ( any e ) { L("mid:"&e.message); } } L("after"); thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "mid:inner-fin,after,outer" );
chk( "loop     handler outside the loop survives a jump inside it", run( function() { try { for ( var i = 1; i <= 2; i++ ) { try { continue; } catch ( any e ) { L("inner"); } } thrower(); L("NOT"); } catch ( any e ) { L("outer:"&e.message); } } ), "outer:boom" );
chk( "loop     many iterations do not accumulate handlers", run( function() { try { for ( var i = 1; i <= 50; i++ ) { try { continue; } catch ( any e ) { L("inner"); } } thrower(); L("NOT"); } catch ( any e ) { L("outer"); } } ), "outer" );
</cfscript>

<cfscript>
request.s5log = [];
include "try_jump_leak_tags.cfm";
assert( "tag form cfcontinue/cfbreak inside cftry", arrayToList( request.s5log, "," ), "fin1,b2,fin2,after,outer" );
suiteEnd();
</cfscript>
