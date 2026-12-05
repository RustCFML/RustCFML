<cfscript>
suiteBegin("XML child-node order: text runs, comments, processing instructions (xmlNodes)");

src = '<!--top--><?tp tdata?><r a="1">x &amp; <!--c1-->y<b>B</b>z<?pi pdata?><![CDATA[cd<]]>w<!--c2--></r><!--after-->';
doc = xmlParse( src );
r = doc.xmlRoot;

// --- what xmlParse records ---
assert( "xmlText is the direct character data", r.xmlText, "x & yzcd<w" );
assert( "xmlComment concatenates the direct comments", r.xmlComment, "c1c2" );
assert( "xmlChildren holds the elements only", arrayLen( r.xmlChildren ), 1 );
assert( "xmlNodes holds every child node", arrayLen( r.xmlNodes ), 9 );
kinds = [];
for ( n in r.xmlNodes ) arrayAppend( kinds, n.xmlType );
assert( "xmlNodes kinds in document order", arrayToList( kinds ), "TEXT,COMMENT,TEXT,ELEMENT,TEXT,PROCESSING_INSTRUCTION,CDATA_SECTION,TEXT,COMMENT" );
assert( "an entity reference is part of its text node", r.xmlNodes[ 1 ].xmlValue, "x & " );
assert( "a comment node", r.xmlNodes[ 2 ].xmlName & "=" & r.xmlNodes[ 2 ].xmlValue, "##comment=c1" );
assert( "a processing-instruction node", r.xmlNodes[ 6 ].xmlName & "=" & r.xmlNodes[ 6 ].xmlValue, "pi=pdata" );
assert( "a CDATA node", r.xmlNodes[ 7 ].xmlName & "=" & r.xmlNodes[ 7 ].xmlValue, "##cdata-section=cd<" );
assert( "the element in xmlNodes is the child element", r.xmlNodes[ 4 ].xmlText, "B" );
assert( "the document's own nodes", arrayLen( doc.xmlNodes ), 4 );
assert( "document node name", doc.xmlName, "##document" );

// --- XPath sees them in order ---
assert( "string() of mixed content is in document order", xmlSearch( doc, "string(/r)" ), "x & yBzcd<w" );
assert( "text() nodes", xmlSearch( doc, "count(/r/text())" ), 4 );
assert( "text()[2]", xmlSearch( doc, "/r/text()" )[ 2 ].xmlValue, "y" );
assert( "node() count", xmlSearch( doc, "count(/r/node())" ), 8 );
assert( "comment()", xmlSearch( doc, "count(//comment())" ), 4 );
assert( "comment() at the top level", xmlSearch( doc, "count(/comment())" ), 2 );
assert( "processing-instruction()", xmlSearch( doc, "count(//processing-instruction())" ), 2 );
assert( "processing-instruction('pi')", arrayLen( xmlSearch( doc, "/r/processing-instruction('pi')" ) ), 1 );
assert( "processing-instruction('zz')", arrayLen( xmlSearch( doc, "/r/processing-instruction('zz')" ) ), 0 );
assert( "name() of a processing instruction is its target", xmlSearch( doc, "name(/r/processing-instruction())" ), "pi" );
assert( "string() of a processing instruction is its data", xmlSearch( doc, "string(/r/processing-instruction())" ), "pdata" );
assert( "name() of a comment is empty", xmlSearch( doc, "name(//comment()[1])" ), "" );
assert( "name() of a text node is empty", xmlSearch( doc, "name(/r/text()[1])" ), "" );
assert( "string() of a comment", xmlSearch( doc, "string(//comment()[1])" ), "top" );
assert( "following-sibling::node()", xmlSearch( doc, "count(/r/b/following-sibling::node())" ), 4 );
assert( "preceding-sibling::node()", xmlSearch( doc, "count(/r/b/preceding-sibling::node())" ), 3 );
assert( "following reaches the top-level comment", xmlSearch( doc, "count(/r/b/following::comment())" ), 2 );
// Lucee: the preceding axis never includes the document's own children.
assert( "preceding stops inside the root element", xmlSearch( doc, "count(/r/comment()[2]/preceding::node())" ), 8 );
assert( "nothing precedes the root element", xmlSearch( doc, "count(/r/preceding::node())" ), 0 );

// Adjacent text and CDATA form one text node.
runs = xmlParse( '<r><b/>t1<![CDATA[c1]]>t2<i/>t3</r>' );
assert( "a text/CDATA run is one node", xmlSearch( runs, "count(/r/text())" ), 2 );
assert( "its string value is the whole run", xmlSearch( runs, "string(/r/text()[1])" ), "t1c1t2" );
assert( "the node returned is the run's first", xmlSearch( runs, "/r/text()" )[ 1 ].xmlValue, "t1" );

// Whitespace between elements is text.
ws = xmlParse( '<a>' & chr(10) & '  <b/>' & chr(10) & '</a>' );
assert( "whitespace text nodes", xmlSearch( ws, "count(/a/text())" ), 2 );

// --- edits after parsing ---
edited = xmlParse( src );
arrayAppend( edited.xmlRoot.xmlChildren, xmlElemNew( edited, "added" ) );
assert( "an appended element comes after the recorded nodes", xmlSearch( edited, "name(/r/node()[last()])" ), "added" );
assert( "and the rest keep their places", xmlSearch( edited, "count(/r/node())" ), 9 );
edited.xmlRoot.xmlText = "T";
// Lucee's xmlText setter drops the text, CDATA and comment nodes and appends
// the new text at the end; processing instructions stay.
assert( "after assigning xmlText: string()", xmlSearch( edited, "string(/r)" ), "BT" );
assert( "after assigning xmlText: nodes", xmlSearch( edited, "count(/r/node())" ), 4 );
assert( "after assigning xmlText: toString", toString( edited.xmlRoot ), '<?xml version="1.0" encoding="UTF-8"?><r a="1"><b>B</b><?pi pdata?><added/>T</r>' );

// --- edits between searches of a large document ---
// A document this size is big enough for a search to keep its tree for the
// next one; every edit below must still be seen by the search after it.
bigSrc = "<cat>";
for ( bi = 1; bi <= 300; bi++ ) bigSrc &= '<item id="#bi#"><name>n#bi#</name></item>';
big = xmlParse( bigSrc & "</cat>" );
assert( "big: first search", arrayLen( xmlSearch( big, "/cat/item" ) ), 300 );
big.xmlRoot.xmlChildren[ 7 ].xmlAttributes.id = "seven";
assert( "big: an edited attribute is seen", arrayLen( xmlSearch( big, "/cat/item[@id='seven']" ) ), 1 );
assert( "big: the old value is gone", arrayLen( xmlSearch( big, "/cat/item[@id='7']" ) ), 0 );
arrayAppend( big.xmlRoot.xmlChildren, xmlElemNew( big, "extra" ) );
assert( "big: an appended element is seen", arrayLen( xmlSearch( big, "/cat/extra" ) ), 1 );
arrayDeleteAt( big.xmlRoot.xmlChildren, 1 );
assert( "big: a removed element is gone", arrayLen( xmlSearch( big, "/cat/item[@id='1']" ) ), 0 );
assert( "big: and the count follows", xmlSearch( big, "count(/cat/item)" ), 299 );
bigItem = big.xmlRoot.xmlChildren[ 10 ];
bigItem.xmlChildren[ 1 ].xmlText = "renamed";
assert( "big: edited text is seen", arrayLen( xmlSearch( big, "/cat/item[name='renamed']" ) ), 1 );
assert( "big: from an element after edits", xmlSearch( bigItem, "string(../item[1]/@id)" ), "2" );
assert( "big: following from an element", xmlSearch( bigItem, "count(following-sibling::item)" ), 289 );
bigSub = xmlElemNew( big, "sub" );
arrayAppend( bigItem.xmlChildren, bigSub );
assert( "big: an element appended to an element is seen", arrayLen( xmlSearch( big, "//sub" ) ), 1 );
assert( "big: and searched from", xmlSearch( xmlSearch( big, "//sub" )[ 1 ], "string(../name)" ), "renamed" );
big2 = duplicate( big );
big2.xmlRoot.xmlChildren[ 1 ].xmlAttributes.id = "copy";
assert( "big: a copy is searched as itself", arrayLen( xmlSearch( big2, "/cat/item[@id='copy']" ) ), 1 );
assert( "big: and the original is untouched", arrayLen( xmlSearch( big, "/cat/item[@id='copy']" ) ), 0 );
// Lucee's attribute nodes are live (an edit writes through to the element);
// RustCFML's are copies. Either way the next search agrees with the document.
bigHit = xmlSearch( big, "/cat/item[1]/@id" );
bigHit[ 1 ].xmlValue = "changed";
assert( "big: a search after editing a returned attribute agrees with the document", xmlSearch( big, "string(/cat/item[1]/@id)" ), big.xmlRoot.xmlChildren[ 1 ].xmlAttributes.id );

// --- toString keeps every node ---
assert( "toString of the document", toString( doc ), '<?xml version="1.0" encoding="UTF-8" standalone="no"?><!--top--><?tp tdata?><r a="1">x &amp; <!--c1-->y<b>B</b>z<?pi pdata?><![CDATA[cd<]]>w<!--c2--></r><!--after-->' );
assert( "toString round trip", toString( xmlParse( toString( doc ) ) ), toString( doc ) );

suiteEnd();
</cfscript>
