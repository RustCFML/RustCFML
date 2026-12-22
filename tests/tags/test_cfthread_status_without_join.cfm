<cfscript>
suiteBegin("cfthread: status is live, no join needed");

// A thread that has finished reports COMPLETED / TERMINATED on the cfthread
// scope without being joined (Lucee reads the live thread). Poll, never assume
// a duration: the thread bodies are instantaneous, the wait is only a bound.
function waitForStatus( name, wanted ) {
	for ( var i = 1; i <= 100; i++ ) {
		if ( cfthread[ arguments.name ].status == arguments.wanted ) return true;
		sleep( 50 );
	}
	return false;
}

thread name="swjOk" {
	thread.answer = 7;
	writeOutput( "hello" );
}
assertTrue( "a finished thread becomes COMPLETED without a join", waitForStatus( "swjOk", "COMPLETED" ) );
assert( "dot access", cfthread.swjOk.status, "COMPLETED" );
assert( "thread.* values are visible without a join", cfthread.swjOk.answer, 7 );
assert( "output is visible without a join", cfthread.swjOk.output, "hello" );
assertFalse( "no error key after success", structKeyExists( cfthread.swjOk, "error" ) );
assertTrue( "elapsedTime is a number", isNumeric( cfthread.swjOk.elapsedTime ) );

thread name="swjBad" {
	throw( message="swjBoom", type="SwjType" );
}
assertTrue( "a thread that threw becomes TERMINATED without a join", waitForStatus( "swjBad", "TERMINATED" ) );
assertTrue( "error is visible without a join", structKeyExists( cfthread.swjBad, "error" ) );
assert( "error.message", cfthread.swjBad.error.message, "swjBoom" );

// threadData() agrees.
assert( "threadData status", threadData().swjOk.status, "COMPLETED" );

// A running thread stays RUNNING, and a join after the refresh is harmless.
thread name="swjSlow" {
	sleep( 1500 );
}
assert( "a running thread is RUNNING", cfthread.swjSlow.status, "RUNNING" );
thread action="join" name="swjSlow";
assert( "joined thread is COMPLETED", cfthread.swjSlow.status, "COMPLETED" );
thread action="join" name="swjOk,swjBad";
assert( "join after refresh keeps COMPLETED", cfthread.swjOk.status, "COMPLETED" );
assert( "join after refresh keeps the value", cfthread.swjOk.answer, 7 );

suiteEnd();
</cfscript>
