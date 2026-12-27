<cfscript>
// A command that ends while a background child it started is still WRITING to the
// inherited pipe. Lucee returns what the command itself wrote as soon as it ends
// (probed on 7.1.2.191: about 10 ms, "hi" plus whatever the child had written by
// then). The call must not wait for the child to go quiet, which for a child that
// never does (`yes &`) would never return.
suiteBegin( "cfexecute: a background child that keeps writing does not hold the call" );

if ( !fileExists( "/bin/sh" ) ) {
    assertTrue( "no /bin/sh here: skipped", true );
} else {
    // The child writes a line every 20 ms for about 3 s.
    bgCmd = "(i=0; while [ $i -lt 150 ]; do echo x; sleep 0.02; i=$((i+1)); done) & echo hi";
    bgOut = "";
    bgStart = getTickCount();
    cfexecute( name = "/bin/sh", arguments = [ "-c", bgCmd ], variable = "bgOut", timeout = 10 );
    bgElapsed = getTickCount() - bgStart;
    assertTrue( "returned long before the child finished (" & bgElapsed & " ms)", bgElapsed < 1500 );
    assert( "the command's own output is there", left( bgOut, 2 ), "hi" );
    assertTrue( "the child's later output is not waited for (" & len( bgOut ) & " chars)", len( bgOut ) < 200 );

    // Nothing is lost when there is no background child: a large output arrives whole.
    bigOut = "";
    cfexecute( name = "/bin/sh", arguments = [ "-c", "head -c 300000 /dev/zero | tr '\0' 'a'" ], variable = "bigOut", timeout = 10 );
    assert( "a large output arrives whole", len( bigOut ), 300000 );

    // Nor when the command wrote a lot and left a quiet background child behind.
    bigOut = "";
    cfexecute( name = "/bin/sh", arguments = [ "-c", "head -c 60000 /dev/zero | tr '\0' 'a'; sleep 2 &" ], variable = "bigOut", timeout = 10 );
    assert( "output written before a quiet background child arrives whole", len( bigOut ), 60000 );
}
suiteEnd();
</cfscript>
