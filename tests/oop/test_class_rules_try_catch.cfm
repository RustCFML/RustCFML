<cfscript>
suiteBegin("class-rule errors from new reach a try/catch/finally in the same function");

function probe() {
	var r = { caught: "", fin: false, after: false };
	try {
		new oop.fixtures.abstract_enforcement.ImplTypedBadReturn();
	} catch ( any e ) {
		r.caught = e.message;
	} finally {
		r.fin = true;
	}
	r.after = true;
	return r;
}
r = probe();
assertTrue( "interface signature mismatch is caught in the same frame", len( r.caught ) > 0 );
assertTrue( "finally ran", r.fin );
assertTrue( "execution continued after the try", r.after );

function probeAbs() {
	var r = { caught: "", after: false };
	try {
		new oop.fixtures.abstract_enforcement.AbsChildNoImpl();
	} catch ( any e ) {
		r.caught = e.message;
	}
	r.after = true;
	return r;
}
r = probeAbs();
assertTrue( "unimplemented abstract is caught in the same frame", len( r.caught ) > 0 );
assertTrue( "execution continued", r.after );
suiteEnd();
</cfscript>
