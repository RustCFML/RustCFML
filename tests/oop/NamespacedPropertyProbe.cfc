/**
 * Fixture for test_property_namespaced_keys.cfm: property attributes
 * whose name carries a namespace, as Preside's data API extension writes them.
 */
component {
	property name="a" dataApiRenderer:myapi="plaintext";
	property name="b" dataApiEnabled:myapi=true after="x";
	property name="c" one:two:three="deep" plain="p";
	property bare:ns name="d" tail="t";
	property x:y="first" name="e";
	property name="f" type="string" n:count=5 n:rate=1.5 n:word=hello;
	property name="g" type="string" default="last";
}
