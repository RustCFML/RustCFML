component extends="PseudoParent" {
	variables.child = request.pseudoMode;
	if ( variables.child == 2 ) {
		variables.own = "second";
	}
}
