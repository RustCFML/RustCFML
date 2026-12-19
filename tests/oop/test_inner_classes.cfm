<cfscript>
suiteBegin("inner classes: class declared inside a class (BoxLang)");

// `class Inner { … }` inside a class body is an inner class, as on BoxLang. It
// is visible inside the outer class (and to its siblings and their inner
// classes), and from outside by the `$` path, `path.to.Outer$Inner`.

function errorMessage( fn ) {
	try {
		fn();
	} catch ( any e ) {
		return e.message;
	}
	return "";
}

outer = new template_classes.InnerOuter();

// --- From inside the outer class ------------------------------------------
w = outer.getWidget( "w1" );
assert( "the outer class creates an inner class", w.getLabel(), "w1" );
assert( "an inner class creates a sibling", w.helperName(), "helper" );
assert( "an inner class extends a sibling", outer.dogSays(), "says woof" );
assert( "inner classes nest", outer.deep(), "second" );
assert( "a nested class's code sees the outer class's other inner classes", outer.viaFirst(), "helper" );
assert( "the outer class reads an inner class's static", outer.widgetType(), "gadget" );

// --- From outside, by $ path ----------------------------------------------
assert( "new by $ path", new template_classes.InnerOuter$Widget( "ext" ).getLabel(), "ext" );
assert( "createObject by $ path", createObject( "component", "template_classes.InnerOuter$Widget" ).init( "co" ).getLabel(), "co" );
assert( "a nested $ path", new template_classes.InnerOuter$First$Second().deep(), "second" );
assert( "a static by $ path", template_classes.InnerOuter$Widget::WIDGET_TYPE, "gadget" );
msg = errorMessage( function() { return new Helper(); } );
assertTrue( "an inner class is not visible by its bare name outside (" & msg & ")", len( msg ) > 0 );

// --- Metadata and type checks ---------------------------------------------
md = getMetadata( w );
assertTrue( "name is the outer class's name $ the inner's (" & md.name & ")", md.name.endsWith( "template_classes.InnerOuter$Widget" ) );
assert( "simpleName", md.simpleName, "Widget" );
assertTrue( "enclosingClass (" & md.enclosingClass & ")", md.enclosingClass.endsWith( "template_classes.InnerOuter" ) );
nested = getMetadata( new template_classes.InnerOuter$First$Second() );
assertTrue( "a nested class's enclosingClass is its outer inner class (" & nested.enclosingClass & ")", nested.enclosingClass.endsWith( "InnerOuter$First" ) );
assertFalse( "a top-level class carries no simpleName", structKeyExists( getMetadata( outer ), "simpleName" ) );
assertTrue( "isInstanceOf the simple name", isInstanceOf( w, "Widget" ) );
assertTrue( "isInstanceOf the full name", isInstanceOf( w, md.name ) );
assertFalse( "not an instance of the outer class", isInstanceOf( w, "InnerOuter" ) );

// --- Inside a template class ----------------------------------------------
assert( "a template class's inner class, from the outer", new Box().lid(), "lid open" );
assert( "and by $ path from the page", new Box$Lid().open(), "lid open" );

// --- Errors ---------------------------------------------------------------
msg = errorMessage( function() { include "template_classes/duplicate_inner.cfm"; } );
assertTrue( "two inner classes with one name are an error (" & msg & ")", findNoCase( "Duplicate class name", msg ) > 0 );

suiteEnd();

class Box {
	class Lid {
		function open() { return "lid open"; }
	}
	function lid() { return new Lid().open(); }
}
</cfscript>
