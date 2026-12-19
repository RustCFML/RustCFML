<cfscript>
suiteBegin("template classes: class / component declared in a script (BoxLang)");

// A class declared among other code — `class Dog { … }`, or `component Dog { … }`
// — is a template class, as on BoxLang. The interactive demo's component
// example relied on this, and it had been broken since v0.114.0: the name was
// read as a boolean attribute (GH #561). Lucee has no such feature.

function errorMessage( fn ) {
	try {
		fn();
	} catch ( any e ) {
		return e.message;
	}
	return "";
}

// --- Naming and hoisting --------------------------------------------------
// Used above their declarations: template classes are hoisted.
rex = new Pet( "Rex" );
assert( "class keyword: named, hoisted, constructor runs", rex.getName(), "Rex" );
assert( "component keyword names a template class too", new LegacyDog().bark(), "woof" );
assert( "getMetadata names the class", getMetadata( rex ).name, "Pet" );
assert( "variables set in init are seen by later methods", rex.greet(), "Hello, Rex" );

// --- Inheritance ----------------------------------------------------------
pup = new Puppy();
assert( "extends a sibling template class", pup.speak(), "says yip" );
assertTrue( "isInstanceOf sees the parent", isInstanceOf( pup, "Animal" ) );
assert( "multi-level inheritance", new Level3().who(), "level1" );
assert( "super.init reaches the parent constructor", new Car( "vw" ).make, "VW" );

// --- Statics, properties --------------------------------------------------
assert( "static block, read with ::", Limits::MAX, 5 );
assert( "each class has its own statics", OtherLimits::MAX, 9 );
assert( "static function", MathUtil::add( 3, 4 ), 7 );
counter = new Counter();
counter.setCount( 4 );
assert( "accessors from properties", counter.getCount(), 4 );

// --- abstract / final -----------------------------------------------------
msg = errorMessage( function() { return new Shape(); } );
assertTrue( "@abstract class cannot be instantiated (" & msg & ")", findNoCase( "abstract", msg ) > 0 );
assert( "but its subclass can", new Square().area(), 4 );
assert( "a final class can be instantiated", new Immutable().v(), 1 );
msg = errorMessage( function() { return new Mutable(); } );
assertTrue( "a final class cannot be extended (" & msg & ")", findNoCase( "final", msg ) > 0 );

// --- Lookup from the class's own code -------------------------------------
assert( "a method can create a sibling class", rex.friend(), "meow" );
assert( "a closure in the file can create one", ( function() { return new Cat().hi(); } )(), "meow" );

// --- Scope: the declaring file only ---------------------------------------
include "template_classes/include_probe.cfm";
assert( "an included file does not see the includer's classes", request.templateClassFromInclude, "not visible" );

// --- `class` stays an ordinary name elsewhere -----------------------------
class = "a variable";
assert( "class as a variable name", class, "a variable" );
s = { class: 1 };
assert( "class as a struct key", s.class, 1 );

// --- A CFC file may use the class keyword ---------------------------------
assert( "a .cfc declared with `class {`", new template_classes.ClassKeywordProbe().kind(), "declared with the class keyword" );

// --- Errors ---------------------------------------------------------------
msg = errorMessage( function() { include "template_classes/duplicate_name.cfm"; } );
assertTrue( "two classes with one name (any case) are an error (" & msg & ")", findNoCase( "Duplicate class name", msg ) > 0 );
msg = errorMessage( function() { include "template_classes/class_in_function.cfm"; } );
assertTrue( "a class inside a function is an error (" & msg & ")", findNoCase( "cannot be declared inside a function", msg ) > 0 );

suiteEnd();

class Pet {
	function init( name ) {
		variables.name = name;
		return this;
	}
	function getName() { return variables.name; }
	function greet() { return "Hello, " & variables.name; }
	function friend() { return new Cat().hi(); }
}
component LegacyDog {
	function bark() { return "woof"; }
}
class Cat {
	function hi() { return "meow"; }
}
class Animal {
	function speak() { return "says " & sound(); }
	function sound() { return "?"; }
}
class Puppy extends="Animal" {
	function sound() { return "yip"; }
}
class Level1 { function who() { return "level1"; } }
class Level2 extends="Level1" {}
class Level3 extends="Level2" {}
class Vehicle {
	function init( make ) { this.make = make; return this; }
}
class Car extends="Vehicle" {
	function init( make ) { super.init( ucase( make ) ); return this; }
}
class Limits { static { static.MAX = 5; } }
class OtherLimits { static { static.MAX = 9; } }
class MathUtil {
	static function add( a, b ) { return a + b; }
}
class Counter accessors="true" {
	property numeric count default=0;
}
@abstract class Shape {
	function area() { return 0; }
}
class Square extends="Shape" {
	function area() { return 4; }
}
final class Immutable {
	function v() { return 1; }
}
class Mutable extends="Immutable" {}
</cfscript>
