<cfscript>
suiteBegin("Script tag forms: attributes without commas");

// Lucee lets a cfTag() call separate its attributes with spaces alone, as in
// tag syntax. cfloop() has its own attribute reader, which needed commas.
stbfOut = "";
cfloop( from = "1" to = "3" index = "stbfI" ) { stbfOut &= stbfI; }
assert( "cfloop( from=… to=… ) without commas runs", stbfOut, "123" );

stbfOut = "";
cfloop( from="1", to="2" index="stbfJ" ) { stbfOut &= stbfJ; }
assert( "commas and spaces can be mixed", stbfOut, "12" );

suiteEnd();
</cfscript>
