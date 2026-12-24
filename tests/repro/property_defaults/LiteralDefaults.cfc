component {
	property b = "test";
	property e = true;
	property a = 1;
	function vals() { return serializeJSON( [ variables.a ?: "-", variables.b ?: "-", variables.e ?: "-" ] ); }
}
