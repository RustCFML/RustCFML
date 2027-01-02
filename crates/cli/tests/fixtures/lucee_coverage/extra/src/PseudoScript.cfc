component {
	// every kind of statement outside the functions (the pseudo-constructor): each runs once per instance
	this.name = "pseudo";
	variables.count = 0;
	property name="label" type="string" default="x";
	variables.mode = request.pseudoMode;
	if ( variables.mode == 1 ) {
		variables.count += 1;
	} else {
		variables.count += 2;
	}
	for ( variables.i = 1; variables.i <= 3; variables.i++ ) {
		variables.count += variables.i;
	}
	switch ( variables.mode ) {
		case 1:
			variables.kind = "one";
			break;
		case 2:
			variables.kind = "two";
			break;
		default:
			variables.kind = "other";
	}
	try {
		variables.count += 1;
	} catch ( any e ) {
		variables.count = 0;
	}
	variables.big = variables.count > 5 ? "big" : "small";

	function size() {
		return variables.count;
	}
}
