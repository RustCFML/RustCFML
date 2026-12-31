<cfscript>
// A source file with bare carriage returns as line endings: a "//" comment ends
// at the CR, so a closing tag written inside it does not close anything.
// line_endings/CrCommentedCloser.cfc must keep its CR-only endings.
suiteBegin( "bare-CR line endings" );
c = new line_endings.CrCommentedCloser();
assert( "a commented-out closer does not end the function", c.f(), 1 );
assert( "the next function is there", c.g(), 2 );
suiteEnd();
</cfscript>
