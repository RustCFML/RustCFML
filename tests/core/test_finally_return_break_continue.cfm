<cfscript>
suiteBegin("finally with return/break/continue while an error propagates; finally runs when a catch throws");

// Expectations from Lucee 7.1.2.191.
//  * `return` / `break` / `continue` in a finally SWALLOWS the error in flight
//    (also one thrown from a catch body), as it does in Java.
//  * A finally runs when the catch body throws.
//  * A `break` / `continue` out of a try must not leave its catch registered:
//    a later throw elsewhere in the function is not caught by it.

function fRet()       { try { throw("x"); } finally { return 1; } }
function fRetCatch()  { try { throw("x"); } catch (any e) { throw("y"); } finally { return 2; } }
function fBreak()     { for (var i = 1; i <= 3; i++) { try { throw("x"); } finally { break; } } return "after-break i=" & i; }
function fContinue()  { for (var i = 1; i <= 3; i++) { try { throw("x"); } finally { continue; } } return "after-continue i=" & i; }
function fNormal()    { try { return 5; } finally { return 6; } }
function fCatchRet()  { try { throw("x"); } catch (any e) { return "c"; } finally { return "f"; } }
function fNested()    { try { try { throw("x"); } finally { return "inner"; } } catch (any e) { return "outer-caught"; } }

assert("finally return swallows the error", fRet(), 1);
assert("finally return swallows an error thrown from the catch body", fRetCatch(), 2);
assert("finally break swallows the error", fBreak(), "after-break i=1");
assert("finally continue swallows the error", fContinue(), "after-continue i=4");
assert("finally return overrides a try return", fNormal(), 6);
assert("finally return overrides a catch return", fCatchRet(), "f");
assert("finally return in an inner try: the outer catch sees nothing", fNested(), "inner");

// Repeated calls must not leak state (the in-flight error used to stay on the stack).
total = 0;
for (i = 1; i <= 2000; i++) { total += fRet(); }
assert("2000 calls of finally-return", total, 2000);

// The finally runs when the catch body throws, and the error still propagates.
function fCatchThrows(log) {
    try { throw("x"); } catch (any e) { throw("y"); } finally { arrayAppend(log, "fin"); }
}
log = [];
msg = "";
try { fCatchThrows(log); } catch (any e) { msg = e.message; }
assert("catch body throw: finally ran", arrayToList(log), "fin");
assert("catch body throw: the new error propagates", msg, "y");

// rethrow in a catch runs the finally exactly once.
function fRethrow(log) {
    try { throw("x"); } catch (any e) { rethrow; } finally { arrayAppend(log, "fin"); }
}
log = [];
msg = "";
try { fRethrow(log); } catch (any e) { msg = e.message; }
assert("rethrow: finally ran once", arrayToList(log), "fin");
assert("rethrow: the original error propagates", msg, "x");

// A catch-less try/finally still re-raises.
function fNoCatch(log) { try { throw("z"); } finally { arrayAppend(log, "fin"); } }
log = [];
msg = "";
try { fNoCatch(log); } catch (any e) { msg = e.message; }
assert("try/finally: finally ran once", arrayToList(log), "fin");
assert("try/finally: error propagates", msg, "z");

// break / continue out of a try leave no stale handler behind.
function fStale() {
    var out = "";
    for (var i = 1; i <= 2; i++) { try { break; } catch (any e) { out &= "[stale-break]"; } }
    for (var j = 1; j <= 2; j++) { try { continue; } catch (any e) { out &= "[stale-continue]"; } }
    for (var k = 1; k <= 2; k++) { try { throw("a"); } catch (any e) { break; } finally { out &= "f"; } }
    try { throw("later"); } catch (any e) { out &= "[" & e.message & "]"; }
    throw("outside");
}
msg = "";
try { fStale(); } catch (any e) { msg = e.message; }
assert("no stale catch after break/continue: the later throw reaches the caller", msg, "outside");

suiteEnd();
</cfscript>
