<cfscript>
suiteBegin("Script tag forms: a body with no attributes, and cfTag() { body }");

// `documentsection { … }` and `cfdocument( … ) { … }` are valid on Lucee and
// used to be parse errors here, which failed the whole file. Without the PDF
// extension these tags are not implemented, so reaching that error at run
// time is what shows the file parsed. (RustCFML-only: Lucee without its PDF
// extension refuses the file at compile time.)
function stbfMessage( required function f ) {
	try { f(); return "ran"; } catch ( any e ) { return e.message; }
}
assertTrue( "documentsection { … } parses and reaches the tag",
	stbfMessage( function() { documentsection { echo( "a" ); } } ) contains "documentsection" );
assertTrue( "cfdocument( … ) { … } parses and reaches the tag",
	stbfMessage( function() { cfdocument( format="PDF" name="local.x" ) { echo( "z" ); } } ) contains "document" );

suiteEnd();
</cfscript>
