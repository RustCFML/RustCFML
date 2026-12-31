<cfscript>
suiteBegin("Property attributes with a namespaced name (key:ns=value)");

// Lucee keeps the whole `key:ns` spelling as the attribute name. RustCFML used
// to keep `key` with an empty value and drop every attribute after it.
function nsPropByName( required string cfc, required string name ) {
	for ( var p in getComponentMetadata( arguments.cfc ).properties ) {
		if ( p.name == arguments.name ) {
			return p;
		}
	}
	return {};
}

props = getComponentMetadata( "oop.NamespacedPropertyProbe" ).properties;
assert( "every property is declared", arrayLen( props ), 7 );

p = nsPropByName( "oop.NamespacedPropertyProbe", "a" );
assertTrue( "quoted value: the namespaced key exists", structKeyExists( p, "dataApiRenderer:myapi" ) );
assert( "quoted value", p[ "dataApiRenderer:myapi" ], "plaintext" );
assertFalse( "the bare prefix is not an attribute", structKeyExists( p, "dataApiRenderer" ) );

p = nsPropByName( "oop.NamespacedPropertyProbe", "b" );
assert( "unquoted boolean value", toString( p[ "dataApiEnabled:myapi" ] ), "true" );
assert( "an attribute after a namespaced one is kept", p.after, "x" );

p = nsPropByName( "oop.NamespacedPropertyProbe", "c" );
assert( "several namespace parts", p[ "one:two:three" ], "deep" );
assert( "attribute after a three-part key", p.plain, "p" );

p = nsPropByName( "oop.NamespacedPropertyProbe", "d" );
assertTrue( "a namespaced key without a value exists", structKeyExists( p, "bare:ns" ) );
assert( "a namespaced key without a value is empty", p[ "bare:ns" ], "" );
assert( "name after a leading bare namespaced key", p.name, "d" );
assert( "attribute after a leading bare namespaced key", p.tail, "t" );

p = nsPropByName( "oop.NamespacedPropertyProbe", "e" );
assert( "a namespaced key before name=", p[ "x:y" ], "first" );

p = nsPropByName( "oop.NamespacedPropertyProbe", "f" );
assert( "unquoted integer value", toString( p[ "n:count" ] ), "5" );
assert( "unquoted decimal value", toString( p[ "n:rate" ] ), "1.5" );
assert( "unquoted word value", p[ "n:word" ], "hello" );
assert( "type next to namespaced keys", p.type, "string" );

p = nsPropByName( "oop.NamespacedPropertyProbe", "g" );
assert( "the property after them is intact", p.default, "last" );

// The same attribute on a <cfproperty> tag.
p = nsPropByName( "oop.NamespacedTagPropertyProbe", "a" );
assert( "cfproperty: namespaced key", p[ "dataApiRenderer:myapi" ], "plaintext" );
assert( "cfproperty: attribute after it", p.after, "x" );
assert( "cfproperty: next property", nsPropByName( "oop.NamespacedTagPropertyProbe", "b" ).type, "string" );

suiteEnd();
</cfscript>
