component {
	function afterReturn() {
		return 1;
		return 2;
	}
	function afterThrow() {
		try {
			throw( type="x" );
			var dead1 = 1;
		} catch ( any e ) {
			return 1;
		}
	}
	function afterBreak() {
		for ( var i = 1; i <= 3; i++ ) {
			break;
			var dead2 = 2;
		}
		return 1;
	}
	function afterContinue() {
		for ( var i = 1; i <= 3; i++ ) {
			continue;
			var dead3 = 3;
		}
		return 1;
	}
	function constantIf() {
		if ( false ) {
			return 5;
		}
		if ( true ) {
			return 6;
		}
		return 7;
	}
}
