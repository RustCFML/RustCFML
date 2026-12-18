/**
 * Control: pure script needs no tag conversion, lines must be exact.
 */
component {

	function run( n ) {
		probe("sc_start");
		if ( n > 0 ) {
			probe("sc_then");
		} else if ( n < 0 ) {
			probe("sc_elseif");
		} else {
			probe("sc_else");
		}
		return probe("sc_end");
	}

}
