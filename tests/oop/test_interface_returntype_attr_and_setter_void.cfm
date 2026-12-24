<cfscript>
suiteBegin("interface returntype= attribute form; generated setters are void");

// Verified on Lucee 7.1.2.191.
//  * An interface function can declare its return type as an attribute
//    (`function f() returntype="string";`); an implementation with the matching
//    `string function f()` is accepted, one that returns `any` is not.
//  * A generated setter is `void`: it satisfies `abstract void function
//    setTitle(required any title)` and NOT `abstract any function setTitle(...)`.

function errOf( fn ) {
	try {
		fn();
	} catch ( any e ) {
		return { type: e.type, message: e.message, detail: e.detail };
	}
	return { type: "", message: "", detail: "" };
}

assert( "attribute-form interface return type: string implementation accepted",
	new oop.fixtures.abstract_enforcement.ImplRetAttrString().f(), "x" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.ImplRetAttrAny(); } );
assert( "attribute-form interface return type: any implementation rejected : type", e.type, "application" );
assertTrue( "attribute-form interface return type: any implementation rejected : message (" & e.message & ")",
	findNoCase( "does not match the function declaration [f()]", e.message ) > 0 );

o = new oop.fixtures.abstract_enforcement.ChildVoidSetterAccessors();
o.setTitle( "a" );
assert( "accessor satisfies abstract void setter", o.getTitle(), "a" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.ChildAnySetterAccessors(); } );
assert( "accessor does not satisfy abstract any setter : type", e.type, "application" );
assertTrue( "accessor does not satisfy abstract any setter : message (" & e.message & ")",
	findNoCase( "does not match the function declaration [settitle(any title)]", e.message ) > 0 );

suiteEnd();
</cfscript>
