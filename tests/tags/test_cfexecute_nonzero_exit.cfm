<cfscript>
// cfexecute on a failing process. What Lucee 7.1.2.191 does (verified):
//   * It throws (type=application, message="Error invoking external process",
//     detail="<java class>: <stderr text>") when the process exits NON-ZERO *and* wrote to
//     stderr. This happens WITH or WITHOUT errorVariable; the stderr text is in the
//     exception DETAIL, and errorVariable is left "" (variable is empty, not the text).
//   * A non-zero exit with NO stderr output does NOT throw (variable = stdout, may be "").
//   * Exit 0 with stderr never throws; errorVariable then holds the stderr text.
//   * A command that cannot be started throws the same type/message, detail names the program.
//   * A timeout throws application / "timeout [N ms] expired while executing [cmd args]".
// Skipped (one informational pass) when sh or git are missing. Needs GNU-style ls/sleep.
suiteBegin( "cfexecute: non-zero exit, stderr, missing command, timeout" );
function chk( label, got, expected ) { assert( label, serializeJSON( got ), serializeJSON( expected ) ); }
function has( label, haystack, needle ) { assertTrue( label & " (got: " & serializeJSON( haystack ) & ")", findNoCase( needle, haystack ) > 0 ); }
function have( cmd ) {
    try { cfexecute( name=cmd, arguments=["--version"], variable="v", timeout=10 ); return true; } catch ( any e ) { return false; }
}
function missingShell() { return !( fileExists( "/bin/sh" ) || fileExists( "/usr/bin/sh" ) ); }

// script form
function runS( name, args, useErr=false, timeout=30, term=false ) {
    var r = { exc=false, type="", message="", detail="", o="UNSET", er="UNSET" };
    var o = "UNSET"; var er = "UNSET";
    try {
        if ( useErr ) cfexecute( name=name, arguments=args, variable="o", errorVariable="er", timeout=timeout, terminateOnTimeout=term );
        else cfexecute( name=name, arguments=args, variable="o", timeout=timeout, terminateOnTimeout=term );
    } catch ( any e ) { r.exc = true; r.type = e.type; r.message = e.message; r.detail = e.detail; }
    r.o = o; r.er = er;
    return r;
}
// tag form (fixtures/cfexecute_nonzero/exec_tag.cfm)
function runT( name, args, useErr=false, timeout=30, term=false ) {
    request.s3in = { name=name, args=args, errVar=useErr, timeout=timeout, term=term };
    savecontent variable="junk" { include "fixtures/cfexecute_nonzero/exec_tag.cfm"; }
    return request.s3out;
}

if ( missingShell() || !have( "git" ) ) {
    assertTrue( "SKIP: sh and/or git not available on this machine", true );
} else {
    shErr = [ "-c", "echo out; echo err 1>&2; exit 3" ];
    // ---- script form ----
    for ( kind in [ "script", "tag" ] ) {
        run = ( kind == "script" ) ? runS : runT;
        p = kind & ": ";
        r = run( "sh", shErr );
        chk( p & "sh exit3+stderr, no errorVariable: throws", r.exc, true );
        chk( p & "  type", r.type, "application" );
        chk( p & "  message", r.message, "Error invoking external process" );
        has( p & "  detail carries the stderr text", r.detail, "err" );
        chk( p & "  variable is empty (stdout discarded)", r.o, "" );

        r = run( "sh", shErr, true );
        chk( p & "sh exit3+stderr, WITH errorVariable: still throws", r.exc, true );
        chk( p & "  message", r.message, "Error invoking external process" );
        has( p & "  detail carries the stderr text", r.detail, "err" );
        chk( p & "  variable empty", r.o, "" );
        chk( p & "  errorVariable is empty, NOT the stderr text", r.er, "" );

        r = run( "git", [ "-C", "/tmp", "status" ] );
        chk( p & "git status outside a repo (exit 128): throws", r.exc, true );
        chk( p & "  type", r.type, "application" );
        chk( p & "  message", r.message, "Error invoking external process" );
        has( p & "  detail has git's stderr", r.detail, "not a git repository" );
        chk( p & "  variable empty", r.o, "" );

        r = run( "git", [ "-C", "/tmp", "status" ], true );
        chk( p & "git, WITH errorVariable: throws too", r.exc, true );
        has( p & "  detail has git's stderr", r.detail, "not a git repository" );

        r = run( "ls", [ "/nonexistent" ] );
        chk( p & "ls /nonexistent: throws", r.exc, true );
        has( p & "  detail has ls's stderr", r.detail, "No such file or directory" );

        r = run( "/no/such/command_xyz", [ "x" ] );
        chk( p & "missing command: throws", r.exc, true );
        chk( p & "  type", r.type, "application" );
        chk( p & "  message", r.message, "Error invoking external process" );
        has( p & "  detail names the program", r.detail, "/no/such/command_xyz" );
        has( p & "  detail says why", r.detail, "No such file or directory" );

        r = run( "sh", [ "-c", "echo out; exit 3" ] );
        chk( p & "exit3, stdout only: NO exception", r.exc, false );
        chk( p & "  variable = stdout", r.o, "out" & chr(10) );

        r = run( "sh", [ "-c", "exit 3" ] );
        chk( p & "exit3, no output at all: NO exception", r.exc, false );
        chk( p & "  variable empty", r.o, "" );

        r = run( "sh", [ "-c", "echo out; echo err 1>&2; exit 0" ] );
        chk( p & "exit0 + stderr, no errorVariable: NO exception", r.exc, false );
        chk( p & "  variable = stdout", r.o, "out" & chr(10) );

        r = run( "sh", [ "-c", "echo out; echo err 1>&2; exit 0" ], true );
        chk( p & "exit0 + stderr, errorVariable: NO exception", r.exc, false );
        chk( p & "  variable = stdout", r.o, "out" & chr(10) );
        chk( p & "  errorVariable = stderr", r.er, "err" & chr(10) );

        // a background child of the command keeps the pipe open after the command itself has ended:
        // what the command wrote is returned at once, not after the child (or a 5 s / 10 s cap)
        t0 = getTickCount();
        r = run( "sh", [ "-c", "echo hi; echo oops 1>&2; sleep 6 &" ], true );
        elapsed = getTickCount() - t0;
        chk( p & "background child holding the pipe: NO exception", r.exc, false );
        chk( p & "  variable = what the command wrote", r.o, "hi" & chr(10) );
        chk( p & "  errorVariable = what the command wrote", r.er, "oops" & chr(10) );
        // RustCFML only. Lucee is racy here: the JVM hands over what is in the pipe when the
        // command exits, but a reader already blocked on the pipe stays blocked until the
        // background child writes or ends. Measured on 7.1.2.191: 12 ms on one machine, the
        // child's full 6 s on another (macOS, Java 21), where this assertion failed.
        if ( isRustCFML() ) assertTrue( p & "  returned at the command's exit, not when the child ended (" & elapsed & " ms)", elapsed < 4500 );

        // a failing call overwrites variables that already hold something
        r = run( "sh", shErr, true );
        chk( p & "stale variable overwritten on error", r.o, "" );
        chk( p & "stale errorVariable overwritten on error", r.er, "" );

        r = run( "sleep", [ "5" ], false, 1, false );
        chk( p & "timeout=1 on sleep 5: throws", r.exc, true );
        chk( p & "  type", r.type, "application" );
        chk( p & "  message", r.message, "timeout [1000 ms] expired while executing [sleep 5]" );
        r = run( "sleep", [ "5" ], false, 1, true );
        chk( p & "timeout=1 + terminateOnTimeout: throws the same", r.message, "timeout [1000 ms] expired while executing [sleep 5]" );
    }
}
suiteEnd();
</cfscript>
