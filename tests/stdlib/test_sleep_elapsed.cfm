<cfscript>
suiteBegin( "sleep() lasts as long as it was asked to" );

// sleep() waits in short slices. Adding up the slices it ASKED for, rather than
// reading the clock, made every late wake-up count: sleep( 2000 ) took 8 seconds
// on a machine with coarse timers. The upper limit is generous, because one late
// wake-up is the operating system's business; forty of them are ours.
function sleepTook( ms ) {
	var started = getTickCount();
	sleep( arguments.ms );
	return getTickCount() - started;
}

took = sleepTook( 1000 );
assertTrue( "sleep( 1000 ) is not cut short (#took# ms)", took >= 995 );
assertTrue( "sleep( 1000 ) does not drift (#took# ms)", took < 1500 );

took = sleepTook( 30 );
assertTrue( "a sleep that is not a whole number of slices is not cut short (#took# ms)", took >= 28 );

took = sleepTook( 0 );
assertTrue( "sleep( 0 ) returns at once (#took# ms)", took < 200 );

suiteEnd();
</cfscript>
