<cfscript>
// cfexecute( arguments = [ ... ] ): each array element is exactly ONE argv
// entry -- no quote processing, no whitespace splitting (Lucee parity, GH #581).
// printf reuses its format, so every argument prints as [entry] and the argv
// boundaries are visible. POSIX-only, like the other cfexecute suites.
suiteBegin("cfexecute arguments: array form passes one argument per element");

a = "";
cfexecute( name = "/usr/bin/printf", arguments = [ "[%s]|", "one", "two words" ], variable = "a", timeout = 10 );
assert( "element with a space stays one argument", a, "[one]|[two words]|" );

q = "";
cfexecute( name = "/usr/bin/printf", arguments = [ "[%s]|", 'say "hi"', "it's" ], variable = "q", timeout = 10 );
assert( "quotes are passed literally", q, '[say "hi"]|[it''s]|' );

e = "";
cfexecute( name = "/usr/bin/printf", arguments = [ "[%s]|", "", "x" ], variable = "e", timeout = 10 );
assert( "empty-string element is an argument", e, "[]|[x]|" );

// Lucee reads stderr on a separate thread and can return before errorVariable is delivered
// (a race: about one call in ten leaves it undefined, in short bursts, so immediate retries
// tend to hit the same burst). On Lucee only the call is repeated, with a growing pause,
// until the variable has its value. RustCFML runs each call once and asserts strictly.
tries = isRustCFML() ? 1 : 8;
r = ""; err = "";
for ( attempt = 1; attempt <= tries; attempt++ ) {
    r = ""; err = "";
    cfexecute( name = "/bin/sh", arguments = [ "-c", "echo out; echo bad >&2" ], variable = "r", errorVariable = "err", timeout = 10 );
    if ( isDefined( "err" ) && len( trim( err ) ) ) break;
    sleep( 50 * attempt );
}
assert( "sh -c command runs", trim( r ), "out" );
assert( "sh -c stderr captured", trim( err ), "bad" );

s = "";
cfexecute( name = "/usr/bin/printf", arguments = "[%s]|[%s]| one two", variable = "s", timeout = 10 );
assert( "string form still tokenizes", s, "[one]|[two]|" );

argArr = [ "[%s]|", "a b" ];
</cfscript>
<cfset t = "" />
<cfexecute name="/usr/bin/printf" arguments="#argArr#" variable="t" timeout="10" />
<cfscript>
assert( "tag form with an array expression", t, "[a b]|" );
// variable= / errorVariable= must land in a function-LOCAL var, not variables
// (the by-name delivery could not see slotted locals).
function execIntoLocals() {
    var lo = "init";
    var le = "init";
    // Same stderr race on Lucee as above: repeat there until errorVariable was written.
    for ( var attempt = 1; attempt <= tries; attempt++ ) {
        lo = "init"; le = "init";
        cfexecute( name = "/bin/sh", arguments = [ "-c", "printf hi; printf x >&2" ], variable = "lo", errorVariable = "le", timeout = 10 );
        // A late errorVariable leaves the variable undefined, not "init": test with isDefined().
        if ( isDefined( "le" ) && le != "init" && len( trim( le ) ) ) break;
        sleep( 50 * attempt );
    }
    return { out: lo, err: le, leaked: structKeyExists( variables, "lo" ) };
}
localRes = execIntoLocals();
assert( "variable= writes a function-local var", localRes.out, "hi" );
assert( "errorVariable= writes a function-local var", localRes.err, "x" );
assertFalse( "nothing leaked into variables", localRes.leaked );
suiteEnd();
</cfscript>
