component {
	property e = this.getE();
	function getE() { return "E"; }
	function vals() { return serializeJSON( [ variables.e ?: "-" ] ); }
}
