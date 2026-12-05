<cfscript>
suiteBegin("XmlSearch XPath 1.0 (GH ##548)");

doc = xmlParse( '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>one</w:t></w:r></w:p><w:p><w:r><w:t>two</w:t></w:r></w:p></w:body></w:document>' );

// --- issue #548 repro ---
assert( "//w:t", arrayLen( xmlSearch( doc, "//w:t" ) ), 2 );
assert( "//*[local-name()='t']", arrayLen( xmlSearch( doc, "//*[local-name()='t']" ) ), 2 );
assert( "//*[name()='w:t']", arrayLen( xmlSearch( doc, "//*[name()='w:t']" ) ), 2 );

// --- positional path ---
second = xmlSearch( doc, "//w:p[2]/w:r/w:t" );
assert( "//w:p[2]/w:r/w:t count", arrayLen( second ), 1 );
assert( "//w:p[2]/w:r/w:t text", second[ 1 ].xmlText, "two" );

// --- attributes ---
attrDoc = xmlParse( '<root><item id="a"/><item id="b"/></root>' );
assert( "//@id count", arrayLen( xmlSearch( attrDoc, "//@id" ) ), 2 );
assert( "//@id first name", xmlSearch( attrDoc, "//@id" )[ 1 ].xmlName, "id" );
assert( "//@id first value", xmlSearch( attrDoc, "//@id" )[ 1 ].xmlText, "a" );

// --- non-node result: count() ---
assert( "count(//w:t)", xmlSearch( doc, "count(//w:t)" ), 2 );
assert( "count(//item)", xmlSearch( attrDoc, "count(//item)" ), 2 );

// --- union ---
assert( "union //w:t | //w:p", arrayLen( xmlSearch( doc, "//w:t | //w:p" ) ), 4 );

// --- boolean / predicate combinations ---
assert(
	"contains/starts-with/text predicates",
	arrayLen( xmlSearch( doc, "//w:t[contains(text(),'o') and starts-with(.,'t') or .='one']" ) ),
	2
);
assert(
	"not(contains)",
	arrayLen( xmlSearch( doc, "//w:t[not(contains(.,'z'))]" ) ),
	2
);
assert(
	"namespace-uri on prefixed element",
	arrayLen( xmlSearch( doc, "//*[namespace-uri()='http://schemas.openxmlformats.org/wordprocessingml/2006/main' and local-name()='t']" ) ),
	2
);

// --- parent axis ---
parents = xmlSearch( doc, "//w:t/.." );
assert( "parent of w:t", arrayLen( parents ), 2 );
assert( "parent is w:r", parents[ 1 ].xmlName, "w:r" );

// --- self / simple absolute path ---
plain = xmlParse( "<root><item>x</item><item>y</item></root>" );
assert( "/root/item", arrayLen( xmlSearch( plain, "/root/item" ) ), 2 );
assert( ".", arrayLen( xmlSearch( plain.xmlRoot, "." ) ), 1 );
assert( ". xmlName", xmlSearch( plain.xmlRoot, "." )[ 1 ].xmlName, "root" );

// --- string / boolean / number expressions ---
assert( "string(//w:t)", xmlSearch( doc, "string(//w:t)" ), "one" );
assertTrue( "boolean(//w:t)", xmlSearch( doc, "boolean(//w:t)" ) );
assertFalse( "boolean(//missing)", xmlSearch( doc, "boolean(//nope)" ) );
assert( "string-length(string(//w:t))", xmlSearch( doc, "string-length(string(//w:t))" ), 3 );

// --- invalid XPath must throw, not return [] ---
assertThrows( "unterminated function throws", function() {
	xmlSearch( doc, "//*[local-name(" );
} );
assertThrows( "unknown axis throws", function() {
	xmlSearch( doc, "//foo[bogus::bar]" );
} );
assertThrows( "axis names are case-sensitive", function() {
	xmlSearch( doc, "//foo[Following::bar]" );
} );

// --- the remaining XPath 1.0 axes ---
// Every element carries an id, so a result reads as the list of ids it holds.
// Document order: L s1 a ta na b m1 s2 c sb d1 m2 e t
axisDoc = xmlParse( '<lib xmlns:x="urn:x" id="L"><shelf id="s1"><book id="a"><title id="ta">TA</title><x:note id="na">NA</x:note></book><book id="b"/><mag id="m1"/></shelf><shelf id="s2"><book id="c"><sub id="sb"><deep id="d1">D</deep></sub></book><mag id="m2"/><book id="e"/></shelf><tail id="t"/></lib>' );
function xpAxisIds( required string xpath ) {
	var ids = [];
	for ( var node in xmlSearch( axisDoc, arguments.xpath ) ) {
		arrayAppend( ids, node.xmlAttributes.id );
	}
	return arrayToList( ids );
}

assert( "following", xpAxisIds( "//book[@id='c']/following::*" ), "m2,e,t" );
assert( "following with a name test", xpAxisIds( "//book[@id='a']/following::book" ), "b,c,e" );
assert( "preceding", xpAxisIds( "//book[@id='c']/preceding::*" ), "s1,a,ta,na,b,m1" );
assert( "preceding leaves out ancestors", xpAxisIds( "//deep/preceding::*" ), "s1,a,ta,na,b,m1" );
assert( "ancestor", xpAxisIds( "//deep/ancestor::*" ), "L,s2,c,sb" );
assert( "ancestor-or-self", xpAxisIds( "//deep/ancestor-or-self::*" ), "L,s2,c,sb,d1" );
assert( "ancestor with a name test", xpAxisIds( "//deep/ancestor::shelf" ), "s2" );
assert( "ancestor::node() reaches the document", xmlSearch( axisDoc, "count(//deep/ancestor::node())" ), 5 );
assert( "following-sibling", xpAxisIds( "//mag[@id='m2']/following-sibling::*" ), "e" );
assert( "preceding-sibling", xpAxisIds( "//book[@id='e']/preceding-sibling::*" ), "c,m2" );
assert( "sibling axes across several context nodes", xpAxisIds( "//book/following-sibling::mag" ), "m1,m2" );
assert( "whitespace around ::", xpAxisIds( "//deep/ancestor :: shelf" ), "s2" );

// A reverse axis counts from the context node outwards.
assert( "ancestor::*[1] is the parent", xpAxisIds( "//deep/ancestor::*[1]" ), "sb" );
assert( "ancestor::*[2]", xpAxisIds( "//deep/ancestor::*[2]" ), "c" );
assert( "ancestor::*[last()] is the root", xpAxisIds( "//deep/ancestor::*[last()]" ), "L" );
assert( "ancestor-or-self::*[1] is the node", xpAxisIds( "//deep/ancestor-or-self::*[1]" ), "d1" );
assert( "preceding-sibling::*[1] is the nearest", xpAxisIds( "//book[@id='e']/preceding-sibling::*[1]" ), "m2" );
assert( "preceding::*[1] is the nearest", xpAxisIds( "//book[@id='e']/preceding::*[1]" ), "m2" );
assert( "preceding::*[2]", xpAxisIds( "//book[@id='e']/preceding::*[2]" ), "d1" );
assert( "preceding::*[position()<3] is returned in document order", xpAxisIds( "//book[@id='e']/preceding::*[position()<3]" ), "d1,m2" );
assert( "a parenthesised step counts in document order", xpAxisIds( "(//book[@id='e']/preceding::book)[1]" ), "a" );
assert( "following::*[1] is the nearest", xpAxisIds( "//book[@id='a']/following::*[1]" ), "b" );
assert( "following::*[last()] is the furthest", xpAxisIds( "//book[@id='a']/following::*[last()]" ), "t" );

// In predicates.
assert( "[following-sibling::mag]", xpAxisIds( "//book[following-sibling::mag]" ), "a,b,c" );
assert( "[not(following-sibling::*)]", xpAxisIds( "//book[not(following-sibling::*)]" ), "e" );
assert( "[preceding::mag and following::mag]", xpAxisIds( "//*[preceding::mag and following::mag]" ), "c,sb,d1" );
assert( "[count(preceding::book)=2]", xpAxisIds( "//book[count(preceding::book)=2]" ), "c" );
assert( "[ancestor::shelf[@id='s2']]", xpAxisIds( "//book[ancestor::shelf[@id='s2']]" ), "c,e" );
assert( "ancestor::*[self::shelf or self::lib]", xpAxisIds( "//deep/ancestor::*[self::shelf or self::lib]" ), "L,s2" );

// Chained, and with prefixed names.
assert( "ancestor then sibling", xpAxisIds( "//title/ancestor::shelf/following-sibling::tail" ), "t" );
assert( "sibling steps back and forth", xpAxisIds( "//book[2]/preceding-sibling::*[1]/following-sibling::*[2]" ), "m1" );
assert( "ancestor of a prefixed element", xpAxisIds( "//x:note/ancestor::book" ), "a" );
assert( "prefixed name test on preceding-sibling", xpAxisIds( "//book/preceding-sibling::x:note" ), "" );
assert( "prefixed name test on following", xpAxisIds( "//title/following::x:note" ), "na" );
assert( "name() of the nearest ancestor", xmlSearch( axisDoc, "name(//deep/ancestor::*[1])" ), "sub" );

// At the edges of the tree.
assert( "the root element has no element ancestors", xpAxisIds( "/lib/ancestor::*" ), "" );
assert( "nothing follows the root element", xpAxisIds( "/lib/following::*" ), "" );
assert( "nothing precedes the root element", xpAxisIds( "/lib/preceding::*" ), "" );
assert( "the document has no siblings", xpAxisIds( "/following-sibling::*" ), "" );

// From an attribute: it sits before its element's children and has no siblings.
assert( "following from an attribute", xpAxisIds( "//book[@id='c']/@id/following::*" ), "sb,d1,m2,e,t" );
assert( "preceding from an attribute", xpAxisIds( "//book[@id='c']/@id/preceding::book" ), "a,b" );
assert( "ancestor from an attribute", xpAxisIds( "//book[@id='c']/@id/ancestor::*" ), "L,s2,c" );
assert( "an attribute has no following siblings", xpAxisIds( "//book[@id='c']/@id/following-sibling::*" ), "" );
assert( "an attribute has no preceding siblings", xpAxisIds( "//book[@id='c']/@id/preceding-sibling::*" ), "" );

// --- namespace axis; a namespace declaration is not an attribute ---
nsNodes = xmlSearch( axisDoc, "//book[@id='a']/namespace::*" );
assert( "namespace::* count (x and the implicit xml)", arrayLen( nsNodes ), 2 );
assert( "namespace node xmlName", nsNodes[ 1 ].xmlName, "xmlns:x" );
assert( "namespace node xmlValue", nsNodes[ 1 ].xmlValue, "urn:x" );
assert( "implicit xml namespace node", nsNodes[ 2 ].xmlValue, "http://www.w3.org/XML/1998/namespace" );
assert( "namespace::x", arrayLen( xmlSearch( axisDoc, "//deep/namespace::x" ) ), 1 );
assert( "name() of a namespace node is its prefix", xmlSearch( axisDoc, "name(//deep/namespace::x)" ), "x" );
assert( "string() of a namespace node is its URI", xmlSearch( axisDoc, "string(//deep/namespace::x)" ), "urn:x" );
assert( "@* leaves out namespace declarations", xmlSearch( axisDoc, "count(/lib/@*)" ), 1 );
assert( "@* on the declaring element", xmlSearch( axisDoc, "/lib/@*" )[ 1 ].xmlName, "id" );

nearest = xmlParse( '<r xmlns="urn:d" xmlns:p="urn:outer"><in xmlns:p="urn:inner" id="i"/></r>' );
assert( "the nearest declaration of a prefix wins", xmlSearch( nearest, "string(//*[@id='i']/namespace::p)" ), "urn:inner" );
assert( "inherited and own namespaces", xmlSearch( nearest, "count(//*[@id='i']/namespace::*)" ), 3 );

// --- attribute nodes ---
attrNodes = xmlSearch( xmlParse( '<o zeta="1" beta="2" mid="3"/>' ), "/o/@*" );
assert( "attributes come back in name order", attrNodes[ 1 ].xmlName & "," & attrNodes[ 2 ].xmlName & "," & attrNodes[ 3 ].xmlName, "beta,mid,zeta" );
assert( "attribute node xmlType", attrNodes[ 1 ].xmlType, "ATTRIBUTE" );
assertTrue( "isXmlAttribute on a returned attribute", isXmlAttribute( attrNodes[ 1 ] ) );
assert( "xmlGetNodeType on a returned attribute", xmlGetNodeType( attrNodes[ 1 ] ), "ATTRIBUTE_NODE" );

// --- searching from an element runs in the element's document ---
shelfTwo = axisDoc.xmlRoot.xmlChildren[ 2 ];
function xpFromShelf( required string xpath ) {
	var ids = [];
	for ( var node in xmlSearch( shelfTwo, arguments.xpath ) ) {
		arrayAppend( ids, node.xmlAttributes.id );
	}
	return arrayToList( ids );
}
assert( "from an element: ..", xpFromShelf( ".." ), "L" );
assert( "from an element: ancestor", xpFromShelf( "book/ancestor::*" ), "L,s2" );
assert( "from an element: following-sibling", xpFromShelf( "following-sibling::*" ), "t" );
assert( "from an element: preceding-sibling", xpFromShelf( "preceding-sibling::*" ), "s1" );
assert( "from an element: following", xpFromShelf( "book[1]/following::*" ), "m2,e,t" );
assert( "from an element: preceding", xpFromShelf( "preceding::*" ), "s1,a,ta,na,b,m1" );
assert( "from an element: an absolute path", xpFromShelf( "/lib/shelf" ), "s1,s2" );
assert( "from an element: //", xmlSearch( shelfTwo, "count(//book)" ), 4 );
assert( "from an element: inherited namespaces", xmlSearch( shelfTwo, "string(namespace::x)" ), "urn:x" );
assert( "from an element: a relative path stays inside", xpFromShelf( "book" ), "c,e" );
assert( "from an element: siblings inside", xpFromShelf( "mag/preceding-sibling::*" ), "c" );

// A new element in no document yet is the top of its own tree.
loose = xmlElemNew( axisDoc, "loose" );
assert( "unattached element: ..", arrayLen( xmlSearch( loose, ".." ) ), 0 );
assert( "unattached element: ancestor", arrayLen( xmlSearch( loose, "ancestor::*" ) ), 0 );
assert( "unattached element: .", xmlSearch( loose, "." )[ 1 ].xmlName, "loose" );

// Once attached, it is found in the document.
built = xmlNew();
built.xmlRoot = xmlElemNew( built, "top" );
arrayAppend( built.xmlRoot.xmlChildren, xmlElemNew( built, "kid" ) );
assert( "attached element: ..", xmlSearch( built.xmlRoot.xmlChildren[ 1 ], ".." )[ 1 ].xmlName, "top" );
assert( "attached element: the root's parent is the document", xmlSearch( built.xmlRoot, ".." )[ 1 ].xmlName, "##document" );

// A copy of a document is a document of its own.
copied = duplicate( axisDoc );
assert( "an element of a duplicated document", xmlSearch( copied.xmlRoot.xmlChildren[ 2 ], "count(ancestor::*)" ), 1 );

assertThrows( "a bare / throws, as on Lucee", function() {
	xmlSearch( axisDoc, "/" );
} );
assert( "count(/)", xmlSearch( axisDoc, "count(/)" ), 1 );

suiteEnd();
</cfscript>
