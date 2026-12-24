component {
	function literalDefault( x = "lit" ) {
		return x;
	}
	function exprDefault( x = now() ) {
		return isDate( x );
	}
	function twoDefaults(
		a = 1,
		b = createUUID()
	) {
		return a;
	}
}
