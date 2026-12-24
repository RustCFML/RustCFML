component {
	property name="a" default="1";
	property name="b" default="test";
	property name="c" default="#url.t#";
	property name="d" default="#lcase( 'E' )#";
	function vals() { return serializeJSON( [ variables.a ?: "-", variables.b ?: "-", variables.c ?: "-", variables.d ?: "-" ] ); }
}
