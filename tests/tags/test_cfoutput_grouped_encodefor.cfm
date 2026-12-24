<cfscript>
suiteBegin("Tags: encodeFor on a grouped <cfoutput query group=> and its nested detail block");

// The detail <cfoutput> nested in a grouped <cfoutput query group=> is lowered
// together with its parent, so its own encodeFor was dropped and the values went
// out raw (XSS). Behaviour pinned on Lucee 7.1.2:
//   outer encodeFor, plain detail        -> the detail inherits the outer encoding
//   plain outer, detail encodeFor        -> the detail is encoded
//   outer html, detail encodeFor=url     -> the detail's own encoding wins
// `url` is byte-identical across engines so it pins exact output; for html the
// assertions pin the security property (no raw `<`).

q = queryNew( "g,name", "varchar,varchar", [ [ "a", "<b>x" ], [ "a", "<i>y" ], [ "b", "<u>z" ] ] );
</cfscript>

<cfsavecontent variable="outerOnly"><cfoutput query="q" group="g" encodefor="html">#g#:<cfoutput>#name#;</cfoutput>|</cfoutput></cfsavecontent>
<cfsavecontent variable="detailOnly"><cfoutput query="q" group="g"><cfoutput encodefor="html">#name#;</cfoutput></cfoutput></cfsavecontent>
<cfsavecontent variable="detailUrl"><cfoutput query="q" group="g"><cfoutput encodefor="url">#name#;</cfoutput></cfoutput></cfsavecontent>
<cfsavecontent variable="detailWins"><cfoutput query="q" group="g" encodefor="html">#g#<cfoutput encodefor="url">#name#;</cfoutput></cfoutput></cfsavecontent>
<cfsavecontent variable="twoLevel"><cfoutput query="q" group="g" encodefor="html">#g#<cfoutput group="name"><cfoutput encodefor="url">#name#;</cfoutput></cfoutput></cfoutput></cfsavecontent>
<cfsavecontent variable="afterwards"><cfoutput query="q" group="g"><cfoutput encodefor="html">#name#</cfoutput>|#name#;</cfoutput></cfsavecontent>
<cfsavecontent variable="viaIf"><cfoutput query="q" group="g" encodefor="html">#g#<cfoutput><cfif true>#name#</cfif></cfoutput></cfoutput></cfsavecontent>

<cfscript>
assertFalse( "outer encodeFor reaches the detail block", find( "<", outerOnly ) > 0 );
assertTrue( "outer encodeFor still encodes (values present)", len( outerOnly ) > 10 && findNoCase( "b", outerOnly ) > 0 );
assertFalse( "detail encodeFor=html is applied", find( "<", detailOnly ) > 0 );
assert( "detail encodeFor=url is applied (exact)", detailUrl, "%3Cb%3Ex;%3Ci%3Ey;%3Cu%3Ez;" );
assert( "the detail's own encodeFor wins over the outer", detailWins, "a%3Cb%3Ex;%3Ci%3Ey;b%3Cu%3Ez;" );
assert( "two-level grouping: innermost encodeFor applies", twoLevel, "a%3Cb%3Ex;%3Ci%3Ey;b%3Cu%3Ez;" );
assertFalse( "nested cfif inside the detail inherits the outer encoding", find( "<", viaIf ) > 0 );
// The detail's encoding must not leak to output outside the detail block.
assertTrue( "detail encodeFor does not leak to the group's trailing text", find( "|<", afterwards ) > 0 );
suiteEnd();
</cfscript>
