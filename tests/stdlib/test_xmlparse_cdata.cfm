<cfscript>
suiteBegin("xmlParse: CDATA sections are element text");

cdataDoc = xmlParse( '<a>pre<![CDATA[x<y & z]]>post</a>' );
assert( "CDATA joins the surrounding text, verbatim", cdataDoc.xmlRoot.xmlText, "prex<y & zpost" );

onlyCdata = xmlParse( '<feed><item><title><![CDATA[Tom & Jerry <b>live</b>]]></title></item></feed>' );
assert( "an element holding only a CDATA section", onlyCdata.xmlRoot.xmlChildren[ 1 ].xmlChildren[ 1 ].xmlText, "Tom & Jerry <b>live</b>" );
assert( "entities are not decoded inside CDATA", xmlParse( '<a><![CDATA[&amp; &lt;]]></a>' ).xmlRoot.xmlText, "&amp; &lt;" );
assert( "several CDATA sections", xmlParse( '<a><![CDATA[one]]>-<![CDATA[two]]></a>' ).xmlRoot.xmlText, "one-two" );
assert( "an empty CDATA section", xmlParse( '<a>x<![CDATA[]]>y</a>' ).xmlRoot.xmlText, "xy" );

// The text survives a serialise / re-parse round trip.
assert( "round trip through toString", xmlParse( toString( cdataDoc ) ).xmlRoot.xmlText, "prex<y & zpost" );

// XmlSearch sees it as the element's string value.
assert( "string() over CDATA", xmlSearch( onlyCdata, "string(//title)" ), "Tom & Jerry <b>live</b>" );
assert( "a predicate over CDATA", arrayLen( xmlSearch( onlyCdata, "//title[contains(.,'Jerry')]" ) ), 1 );

suiteEnd();
</cfscript>
