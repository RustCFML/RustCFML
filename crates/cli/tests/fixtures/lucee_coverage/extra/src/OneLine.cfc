component {

	// Lines that hold the assignment of a function and its body, or an if and its arms, or a try and its catch: lines() reads the sum of the
	// statements that start on the line, partialLines() says which lines have a statement that did not run.
	function closureCalled( required numeric calls ) {
		var f = function( x ) { return x + 1; };
		for ( var i = 1; i <= arguments.calls; i++ ) { f( i ); }
		return arguments.calls;
	}

	function closureNeverCalled() {
		var f = function( x ) { return x + 1; }; var g = 2;
		return g;
	}

	function ifElse( required boolean flag ) {
		var a = 0;
		if ( arguments.flag ) { a = 1; } else { a = 2; }
		return a;
	}

	function ifWithoutElse( required boolean flag ) {
		var a = 0;
		if ( arguments.flag ) { a = 1; }
		return a;
	}

	function tryCatch( required boolean boom ) {
		var a = 0;
		try { a = 1; if ( arguments.boom ) { throw( "boom" ); } a = 2; } catch ( any e ) { a = 3; }
		return a;
	}

	function loopBody( required numeric n ) {
		var s = 0;
		for ( var i = 1; i <= arguments.n; i++ ) { s += i; }
		return s;
	}

	function earlyReturn( required boolean flag ) {
		if ( arguments.flag ) { return 1; } return 2;
	}

	function allRun() {
		var a = 1; var b = 2; var c = a + b;
		return c;
	}

	function switchCases( required numeric n ) {
		var r = "";
		switch ( arguments.n ) { case 1: r = "one"; break; case 2: r = "two"; break; default: r = "many"; }
		return r;
	}

	function oneRan() { return 1; } function otherNeverRan() { return 2; }

	function thrown() {
		var a = 1; var b = fail(); var c = 3;
		return c;
	}

	function lambdaNeverCalled() {
		var f = ( x ) => x + 1; var g = 2;
		return g;
	}

	function lambdaCalled() {
		var f = ( x ) => { return x + 1; }; var g = f( 1 );
		return g;
	}

	function arrowInCall( required array items ) {
		return arguments.items.map( ( x ) => x * 2 );
	}

	function arrowInCallEmpty( required array items ) {
		return arguments.items.map( ( x ) => x * 2 );
	}

	function fail() { throw( "thrown" ); }

}
