component {
	property a = 1;
	property b = "test";
	property c = "#url.test#";
	property d = 1 + 3;
	property e = true;
	property f = 2 * 3;
	property name="x" type="string" default="y";
	function vals() { return serializeJSON( [ variables.a ?: "-", variables.b ?: "-", variables.c ?: "-", variables.d ?: "-", variables.e ?: "-", variables.f ?: "-", variables.x ?: "-" ] ); }
	function getE() { return this.c; }
}
