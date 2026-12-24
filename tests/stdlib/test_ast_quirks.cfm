<cfscript>
suiteBegin("AST position quirks (contract v2 3.7): the evidence behind capabilities().astQuirks");

// What a node covers, by its own offsets (code points; the probes are ASCII, so mid() agrees).
function txt( src, n ) { return mid( src, n.start.offset + 1, n.end.offset - n.start.offset ); }
function body1( src ) { return astFromString( src, "script" ).body[ 1 ]; }
function hasPos( n ) { return structKeyExists( n, "start" ) && structKeyExists( n, "end" ); }

// The field itself (shape, sorted, contract words only, the verified list) is asserted in test_coverage_provider.cfm,
// where the provider is enabled; this file pins the evidence behind each word, on any run.
// verified list: ast-node-without-position, ast-else-if-spans-chain, ast-update-expression-node and ast-lowered-tag-shares-extent (true, shown below; the last still holds for transaction, mail, query, http, zip, invoke, storedproc and loop);
// the other ten contract words are false, shown below (a unary plus is a node: ast-unary-plus-without-node is false).

// ---- TRUE: ast-node-without-position ----
s = "if ( a ) { b = 1; }";
assertFalse( "if body: a BlockStatement has no start/end", hasPos( body1( s ).consequent ) );
assertFalse( "function body: a BlockStatement has no start/end", hasPos( body1( "function f() { }" ).body ) );
c = body1( "foo.bar( 1 );" );
assertFalse( "foo.bar( 1 ): the callee MemberExpression has no start/end", hasPos( c.callee ) );
assertFalse( "foo.bar( 1 ): the method name Identifier has no start/end", hasPos( c.callee.property ) );
assertFalse( "catch ( any e ): the parameter has no start/end", hasPos( body1( "try { } catch ( any e ) { }" ).handlers[ 1 ].param ) );
assertFalse( "<cfset>: the Attribute has no start/end", hasPos( astFromString( "<cfset a = 1>" ).body[ 1 ].attributes[ 1 ] ) );

// ---- FALSE words: the tree is exact for the same cases (the evidence for leaving them out) ----
// ast-extent-trailing-whitespace
src = "x = 0   ;"; assert( "no trailing blanks: 0   ;", txt( src, body1( src ).right ), "0" );
src = "y = true ;"; assert( "no trailing blanks: true ;", txt( src, body1( src ).right ), "true" );
src = "z = n ;"; assert( "no trailing blanks: n ;", txt( src, body1( src ).right ), "n" );
// ast-call-extent-before-semicolon
src = "foo( 1 ) ;"; assert( "call before ' ;'", txt( src, body1( src ) ), "foo( 1 )" );
// ast-statement-starts-after-keyword
src = "if ( a ) { b = 1; }" & chr( 10 ) & chr( 10 ) & "// c" & chr( 10 ) & "x = 1;";
assert( "if starts at its keyword, ends at its }", txt( src, body1( src ) ), "if ( a ) { b = 1; }" );
src = "for ( i = 0; i < 3; i++ ) { }"; assert( "for starts at its keyword", txt( src, body1( src ) ), src );
src = "while ( x ) { }"; assert( "while starts at its keyword", txt( src, body1( src ) ), src );
src = "switch ( x ) { case 1: y = 1; break; }"; assert( "switch starts at its keyword", txt( src, body1( src ) ), src );
// ast-child-before-parent
src = "while ( i++ < n ) { }"; t = body1( src ).test;
assert( "i++ < n: the binary expression starts at its first child", txt( src, t ), "i++ < n" );
assert( "i++ < n: starts where the postfix operand starts", t.start.offset, t.left.start.offset );
assert( "postfix i++ starts at its operand", txt( src, t.left ), "i++" );
// ast-new-and-closure-span
src = "c = new a.b.X( 1 );"; assert( "new spans the whole expression", txt( src, body1( src ).right ), "new a.b.X( 1 )" );
src = "g = function( a ) { return a; };"; assert( "a closure starts at function", txt( src, body1( src ).right ), "function( a ) { return a; }" );
// ast-member-first-part-only
src = "this.name = 1;"; assert( "this.name spans both parts", txt( src, body1( src ).left ), "this.name" );
src = "a.b.c = 2;"; assert( "a.b.c spans all parts", txt( src, body1( src ).left ), "a.b.c" );
src = "a[ 1 ] = 3;"; assert( "a[ 1 ] spans the bracket", txt( src, body1( src ).left ), "a[ 1 ]" );
src = "foo.bar( 1 );"; assert( "foo.bar( 1 ): the call spans the whole call", txt( src, body1( src ) ), "foo.bar( 1 )" );
// ast-column-base-differs: 0-based on every line
src = "x = 1;" & chr( 10 ) & "  y = 2;" & chr( 10 ) & chr( 9 ) & "z = 3;"; b = astFromString( src, "script" ).body;
assert( "column of the first statement of line 1", b[ 1 ].start.column, 0 );
assert( "column of the first statement of line 2 (2 blanks)", b[ 2 ].start.column, 2 );
assert( "column of the first statement of line 3 (1 tab)", b[ 3 ].start.column, 1 );
// ast-do-while-without-start
src = "do { x++; } while ( x < 3 );"; d = body1( src );
assert( "do-while has a start at its keyword", d.start.offset, 0 );
assert( "do-while ends after its ;", txt( src, d ), src );
// ast-var-children-without-position: the declaration is positioned and has no identifier child to lack one
v = body1( "var z = 1;" );
assert( "var z = 1: the declaration extent", txt( "var z = 1;", v ), "var z = 1" );
assertTrue( "var z = 1: the name is a plain string field, not a node", isSimpleValue( v.name ) );
assertTrue( "var z = 1: the initialiser is positioned", hasPos( v.init ) );

// ---- documented differences reported by cfernobyl (repros 03, 04): Lucee 7.0.4.18 reads these with trailing blanks ----
src = "while ( i++ < n ) { }"; t = body1( src ).test;
assert( "cfn 03: end of 'i++ < n' is before the blank (Lucee: after it)", t.end.offset, find( "i++ < n", src ) - 1 + len( "i++ < n" ) );
assert( "cfn 03: start is the postfix operand (Lucee: the '++')", t.start.offset, find( "i++ < n", src ) - 1 );
src = "a == true ;"; assert( "cfn 04: 'true ' reads 'true' (Lucee: 'true ')", txt( src, body1( src ).right ), "true" );
src = "foo( true );"; assert( "cfn 04: foo( true ) argument reads 'true'", txt( src, body1( src ).arguments[ 1 ] ), "true" );
// the attribute literal of `component accessors=true {` is a positioned BooleanLiteral inside a positioned Attribute node
// (as on Lucee), with the TIGHT extent: it reads 'true', not 'true ' (Lucee's takes the blank before the brace)
src = "component accessors=true { }"; ast = astFromString( src, "script" ).body[ 1 ];
assertTrue( "cfn 04: accessors=true still sets the boolean field of the ComponentDeclaration", ast.accessors );
assert( "cfn 04: one Attribute node on the ComponentDeclaration", arrayLen( ast.attributes ), 1 );
assert( "cfn 04: the Attribute is named accessors", ast.attributes[ 1 ].name, "accessors" );
assert( "cfn 04: the Attribute covers accessors=true", txt( src, ast.attributes[ 1 ] ), "accessors=true" );
assert( "cfn 04: the value is a BooleanLiteral", ast.attributes[ 1 ].value.type, "BooleanLiteral" );
assert( "cfn 04: the literal reads 'true' (Lucee: 'true ')", txt( src, ast.attributes[ 1 ].value ), "true" );

// ---- TRUE: ast-else-if-spans-chain, ast-lowered-tag-shares-extent (emitted) ----
src = "if ( a ) { b = 1; } else if ( c ) { d = 2; } else { e = 3; }"; alt = body1( src ).alternate;
assert( "ast-else-if-spans-chain: the else-if arm starts at its else", left( txt( src, alt ), 7 ), "else if" );
assert( "ast-else-if-spans-chain: and ends where the whole chain ends", alt.end.offset, body1( src ).end.offset );
src = "x = +y;"; u = body1( src ).right;
assert( "ast-unary-plus-without-node is FALSE: +y is a UnaryExpression at the plus", txt( src, u ), "+y" );
assert( "unary plus operator spelling (not the binary PLUS)", u.operator, "UNARY_PLUS" );
assert( "unary plus holds its operand", txt( src, u.argument ), "y" );
// ast-update-expression-node (emitted): x++, x--, ++x and --x are all an UpdateExpression (operator, prefix).
src = "x++; x--; ++x; --x;"; up = astFromString( src, "script" ).body;
for ( i = 1; i <= 4; i++ ) assert( "ast-update-expression-node: increment #i# is an UpdateExpression", up[ i ].type, "UpdateExpression" );
assert( "ast-update-expression-node: x++ is postfix", up[ 1 ].prefix, false );
assert( "ast-update-expression-node: --x is prefix", up[ 4 ].prefix, true );
assert( "ast-update-expression-node: --x operator", up[ 4 ].operator, "--" );
assert( "ast-update-expression-node: ++x covers the whole expression", txt( src, up[ 3 ] ), "++x" );
// Still lowered to synthetic nodes (param, lock, savecontent, setting, thread, abort, exit and the other call-shaped
// tag statements are CFMLTag nodes now, see below): transaction, mail, query, http, zip, invoke, storedproc, loop.
src = "transaction { x = 1; }"; tx = body1( src );
assert( "ast-lowered-tag-shares-extent: the lowered statement is the whole tag", txt( src, tx ), src );
assert( "ast-lowered-tag-shares-extent: it is an OutputStatement, not a CFMLTag", tx.type, "OutputStatement" );
assert( "ast-lowered-tag-shares-extent: its synthetic call spans the whole tag too", txt( src, tx.body.body[ 1 ] ), src );
src = "loop times=2 { x = 1; }";
assert( "ast-lowered-tag-shares-extent: a script loop is the lowered for", txt( src, body1( src ) ), src );

// ---- script-form tags that ARE CFMLTag nodes (Lucee's shape): no synthetic node, positioned attributes ----
function tagText( src, n ) { return mid( src, n.start.offset + 1, n.end.offset - n.start.offset ); }
src = "lock name=""a"" { x = 1; }"; lk = body1( src );
assert( "lock is a CFMLTag", lk.type, "CFMLTag" );
assert( "lock name", lk.name, "lock" );
assert( "lock extent: keyword through }", tagText( src, lk ), src );
assert( "lock attribute extent", tagText( src, lk.attributes[ 1 ] ), "name=""a""" );
assert( "lock body keeps its statement, positioned", tagText( src, lk.body.body[ 1 ] ), "x = 1" );
src = "setting requesttimeout=60;"; st = body1( src );
assert( "setting is a CFMLTag with its attribute", st.type & ":" & st.attributes[ 1 ].name & ":" & tagText( src, st.attributes[ 1 ].value ), "CFMLTag:requesttimeout:60" );
src = "thread name=""t"" action=""join"";"; th = body1( src );
assert( "thread keeps its action attribute", th.attributes[ 2 ].name & "=" & th.attributes[ 2 ].value.value, "action=join" );
src = "abort; z();"; ab = body1( src );
assert( "abort is a CFMLTag whose extent is its ;", ab.type & " <" & tagText( src, ab ) & ">", "CFMLTag <;>" );
src = "if ( 1 ) { param name=""p"" default=1; }"; pr = body1( src ).consequent.body[ 1 ];
assert( "param in a block is a CFMLTag, from its first attribute through ;", pr.type & " <" & tagText( src, pr ) & ">", "CFMLTag <name=""p"" default=1;>" );
suiteEnd();
</cfscript>
