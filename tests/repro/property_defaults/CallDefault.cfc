component {
	property e = lcase( "E" );
	function vals() { return serializeJSON( [ variables.e ?: "-" ] ); }
}
