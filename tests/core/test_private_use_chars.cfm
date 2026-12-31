<cfprocessingdirective pageencoding="utf-8">
<cfscript>
// U+E000 and U+E001 are private-use characters that real source carries (icon
// font glyphs). They are ordinary text: nothing in the file may be cut, and no
// run of them may be read as something else.
suiteBegin( "private-use characters in source" );

request.pua = {};
include "private_use_chars/script_page.cfm";
assert( "script: string keeps its length", len( request.pua.script ), 10 );
assert( "script: the character is U+E000", asc( mid( request.pua.script, 6, 1 ) ), 57344 );
assert( "script: U+E001 before U+E000", len( request.pua.lone ), 3 );
assert( "script: statements after it run", request.pua.afterScript, "reached" );

include "private_use_chars/tag_page.cfm";
assert( "tag: body text", len( trim( request.pua.body ) ), 3 );
assert( "tag: attribute value", len( request.pua.attr ), 3 );
assert( "tag: text shaped like a position mark stays text", len( request.pua.mark ), 10 );
assert( "tag: statements after it run", request.pua.afterTag, "reached" );

c = new private_use_chars.ScriptComponent();
assert( "component: string keeps its length", len( c.icon() ), 10 );
assert( "component: later methods exist", c.after(), "reached" );

suiteEnd();
</cfscript>
