<cfscript>
suiteBegin("astFromString / astFromPath");

// The part of the contract both engines honour: a Program with positions.
function checkProgram(label, ast, sourceType) {
	assert(label & ": is a struct", isStruct(ast), true);
	assert(label & ": type", ast.type, "Program");
	assert(label & ": sourceType", ast.sourceType, sourceType);
	assert(label & ": body is an array", isArray(ast.body), true);
	assert(label & ": start.line", isNumeric(ast.start.line), true);
	assert(label & ": start.column", isNumeric(ast.start.column), true);
	assert(label & ": start.offset", isNumeric(ast.start.offset), true);
	assert(label & ": end.offset", isNumeric(ast.end.offset), true);
	for (var node in ast.body) {
		assert(label & ": every statement has a type", isSimpleValue(node.type) && len(node.type) > 0, true);
	}
}

script = astFromString("x = 1 + 2; y = x;", "script");
checkProgram("script", script, "script");
assert("script: two statements", arrayLen(script.body), 2);

tpl = astFromString("<cfset x = 1>" & chr(10) & "text");
checkProgram("tag (default mode)", tpl, "tag");

assertThrows("an unknown mode is refused", function() { astFromString("x=1;", "bogus"); });

// ---- tag mode: CFMLTag nodes, probed on Lucee 7.1.2.191 ----
t = astFromString("<cfset a = 1>");
assert("cfset: a CFMLTag", t.body[1].type, "CFMLTag");
assert("cfset: name", t.body[1].name, "set");
assert("cfset: nameSpace", t.body[1].nameSpace, "cf");
assert("cfset: fullname", t.body[1].fullname, "cfset");
assert("cfset: one attribute named noname", t.body[1].attributes[1].name, "noname");
assert("cfset: its value is the assignment", t.body[1].attributes[1].value.type, "AssignmentExpression");

t = astFromString("<cfif a>b<cfelseif c>d<cfelse>e</cfif>");
assert("cfif: a CFMLTag", t.body[1].fullname, "cfif");
assert("cfif: condition attribute", t.body[1].attributes[1].name, "condition");
assert("cfif: body is a block", t.body[1].body.type, "BlockStatement");
assert("cfif: cfelseif and cfelse are siblings inside the body", arrayToList([t.body[1].body.body[2].fullname, t.body[1].body.body[4].fullname]), "cfelseif,cfelse");

t = astFromString("<cfloop from=""1"" to=""3"" index=""i""><cfset b = i></cfloop>");
assert("cfloop: attributes keep source order", arrayToList([t.body[1].attributes[1].name, t.body[1].attributes[2].name, t.body[1].attributes[3].name]), "from,to,index");
assert("cfloop: the body holds the nested tag", t.body[1].body.body[1].fullname, "cfset");

t = astFromString("hi <cfoutput>x ##a## y</cfoutput>");
assert("text before a tag is a StringLiteral statement", t.body[1].expression.type, "StringLiteral");
assert("cfoutput: a CFMLTag", t.body[2].fullname, "cfoutput");
assert("cfoutput: ##a## is a string cast", t.body[2].body.body[2].expression.type, "CastExpression");
t = astFromString("<cfoutput>##arrayLen( items )##</cfoutput>");
istm = t.body[1].body.body[1];
assert("interpolation: the statement spans the text between the hashes", mid("<cfoutput>##arrayLen( items )##</cfoutput>", istm.start.offset + 1, istm.end.offset - istm.start.offset), "arrayLen( items )");
assert("interpolation: the cast spans the same", mid("<cfoutput>##arrayLen( items )##</cfoutput>", istm.expression.start.offset + 1, istm.expression.end.offset - istm.expression.start.offset), "arrayLen( items )");

t = astFromString("<!--- gone ---><cfset a=1>");
assert("comments are dropped", arrayLen(t.body) & "," & t.body[1].fullname, "1,cfset");

t = astFromString("<" & "cfscript>x = 1;" & "<" & "/cfscript>");
assert("cfscript: a CFMLTag whose body holds the statements", t.body[1].body.body[1].type, "AssignmentExpression");

t = astFromString("<cf_foo a=""1"">body</cf_foo>");
assert("custom tag: fullname", t.body[1].fullname, "cf_foo");
assert("custom tag: its attribute", t.body[1].attributes[1].name, "a");

// ---- RustCFML's own node shape (Lucee spells these differently, see known-issues) ----
if (isRustCFML()) {
	ast = astFromString("if (a) { b(); } else if (c) { d(); } else { e(); }", "script");
	node = ast.body[1];
	assert("if: type", node.type, "IfStatement");
	assert("if: the first arm starts at `if`", node.start.offset, 0);
	assert("if: else-if nests as alternate", node.alternate.type, "IfStatement");
	assert("if: the else-if arm is positioned at its `else`", node.alternate.start.offset, 16);
	assert("if: final else is a block", node.alternate.alternate.type, "BlockStatement");

	// columns are 0-based, lines 1-based, like Lucee's
	ast = astFromString("a = 1;" & chr(10) & "  b = 2;", "script");
	assert("second statement line", ast.body[2].start.line, 2);
	assert("second statement column", ast.body[2].start.column, 2);
	assert("second statement offset", ast.body[2].start.offset, 9);

	// tag positions: a tag starts at its `<`
	ast = astFromString("<cfif a>x<cfelse>y</cfif>", "tag");
	assert("tag if: starts at the tag", ast.body[1].start.offset, 0);
	assert("tag if: ends after the closing tag", ast.body[1].end.offset, 25);

	// RustCFML's offsets count code points, the unit of its own mid() and len(): an astral
	// character is one. Lucee counts UTF-16 units, where it is two.
	ast = astFromString("a = '" & chr(128512) & "'; b = 2;", "script");
	assert("astral character: offset of the second statement", ast.body[2].start.offset, isRustCFML() ? 9 : 10);

	// astFromPath reads the file and picks the mode like the engine does
	dir = getTempDirectory();
	f = dir & "ast_fp_" & createUUID() & ".cfm";
	fileWrite(f, "<cfset x = 1>" & chr(10) & "<cfif x>yes</cfif>");
	try {
		ast = astFromPath(f);
		assert("path: a .cfm is a tag template", ast.sourceType, "tag");
		assert("path: its cfif is on line 2", ast.body[3].start.line, 2);
	} finally {
		fileDelete(f);
	}
	g = dir & "ast_fp_" & createUUID() & ".cfc";
	fileWrite(g, "component { function f() { return 1; } }");
	try {
		assert("path: a script .cfc is script", astFromPath(g).sourceType, "script");
	} finally {
		fileDelete(g);
	}
	assertThrows("a missing file is an error", function() { astFromPath(dir & "no_such_file_" & createUUID() & ".cfm"); });
}

// Where a statement ends relative to its `;`, probed per kind on Lucee 7.1.2.191 (a node's `end` is
// exclusive, so `left(src, end)` is its text). An expression statement ends BEFORE the `;` (so it has
// the extent of the call / assignment it holds); a keyword statement keeps it; a block ends at `}`.
// A follower statement (` z();`) keeps the end-of-file out of it. (RustCFML wraps an expression in an
// ExpressionStatement that has the expression's extent; Lucee has the bare expression.)
function astStmtText(src) {
	var full = src & " z();";
	var n = astFromString(full, "script").body[1];
	return left(full, n.end.offset);
}
// expression statements: before the `;`
assert("end: call statement", astStmtText("save( a );"), "save( a )");
assert("end: assignment statement", astStmtText("x = 1;"), "x = 1");
assert("end: member assignment statement", astStmtText("x.y = 2;"), "x.y = 2");
assert("end: var with initialiser", astStmtText("var x = 1;"), "var x = 1");
assert("end: call of a function expression assignment", astStmtText("x = function(){ return 1; };"), "x = function(){ return 1; }");
// the statements that carry their `;`
assert("end: var without initialiser", astStmtText("var x;"), "var x;");
assert("end: return value", astStmtText("return x;"), "return x;");
assert("end: bare return", astStmtText("return;"), "return;");
assert("end: break", astStmtText("break;"), "break;");
assert("end: continue", astStmtText("continue;"), "continue;");
assert("end: throw", astStmtText("throw ""x"";"), "throw ""x"";");
assert("end: throw( ) call ends at the paren", astStmtText("throw( a=1, b=2 );"), "throw( a=1, b=2 )");
// Accepted quirk: Lucee reads cfthrow( ) as a CFMLTag whose extent takes the `;`.
assert("end: cfthrow( ) call extent", astStmtText("cfthrow( message=""m"" );"), "cfthrow( message=""m"" )" & (isRustCFML() ? "" : ";"));
assert("end: include", astStmtText("include ""f"";"), "include ""f"";");
assert("end: abort", astStmtText("abort;"), "abort;");
assert("end: exit", astStmtText("exit;"), "exit;");
assert("end: script-form tag", astStmtText("location url=""x"";"), "location url=""x"";");
// blocks end at their `}`, never at a `;` that follows
assert("end: if", astStmtText("if (a) { b(); };"), "if (a) { b(); }");
assert("end: while", astStmtText("while (a) { b(); };"), "while (a) { b(); }");
assert("end: for", astStmtText("for (i=1;i<2;i++) { b(); };"), "for (i=1;i<2;i++) { b(); }");
assert("end: try", astStmtText("try { a(); } catch (any e) { b(); };"), "try { a(); } catch (any e) { b(); }");
assert("end: switch", astStmtText("switch (a) { case 1: b(); break; };"), "switch (a) { case 1: b(); break; }");
assert("end: function declaration", astStmtText("function f() { return 1; };"), "function f() { return 1; }");
if (isRustCFML()) {
	// a script expression statement is its expression, bare in the body (as Lucee lists it): no ExpressionStatement,
	// and the node is the call's own extent: the property a mutation tester relies on
	n = astFromString("save( a ); b();", "script").body[1];
	assert("script statement is the bare expression", n.type & ":" & n.end.offset & ":" & n.start.offset, "CallExpression:9:0");
	assert("x = 1; is a bare AssignmentExpression", astFromString("x = 1;", "script").body[1].type, "AssignmentExpression");
	assert("x++; is a bare UpdateExpression", astFromString("x++;", "script").body[1].type, "UpdateExpression");
	assert("a parenthesised statement keeps its wider extent", astFromString("(foo());", "script").body[1].statementEnd.offset, 7);
}

// Operator and literal shapes, verified against Lucee 7.1.2.191: && / || / and / or / xor /
// eqv / imp are BinaryExpression (no LogicalExpression), `?:` is a BinaryExpression ELVIS,
// operators are spelled MULTIPLY / DIVIDE / MODULUS / EXPONENT / STRICT_EQ / CONTAINS ...
function astExprOf(src) {
	var e = astFromString(src & ";", "script").body[1];
	return structKeyExists(e, "right") && e.type == "AssignmentExpression" ? e.right : e;
}
function astOpOf(src) {
	var e = astExprOf("x = " & src);
	return e.type & ":" & e.operator;
}
assert("a && b", astOpOf("a && b"), "BinaryExpression:AND");
assert("a and b", astOpOf("a and b"), "BinaryExpression:AND");
assert("a || b", astOpOf("a || b"), "BinaryExpression:OR");
assert("a or b", astOpOf("a or b"), "BinaryExpression:OR");
assert("a xor b", astOpOf("a xor b"), "BinaryExpression:XOR");
assert("a eqv b", astOpOf("a eqv b"), "BinaryExpression:EQV");
assert("a imp b", astOpOf("a imp b"), "BinaryExpression:IMP");
assert("a == b", astOpOf("a == b"), "BinaryExpression:EQ");
assert("a eq b", astOpOf("a eq b"), "BinaryExpression:EQ");
assert("a mod b", astOpOf("a mod b"), "BinaryExpression:MODULUS");
assert("a % b", astOpOf("a % b"), "BinaryExpression:MODULUS");
assert("a & b", astOpOf("a & b"), "BinaryExpression:CONCAT");
assert("a ^ b", astOpOf("a ^ b"), "BinaryExpression:EXPONENT");
assert("a * b", astOpOf("a * b"), "BinaryExpression:MULTIPLY");
assert("a / b", astOpOf("a / b"), "BinaryExpression:DIVIDE");
assert("a \ b", astOpOf("a \ b"), "BinaryExpression:INTDIV");
assert("a === b", astOpOf("a === b"), "BinaryExpression:STRICT_EQ");
assert("a !== b", astOpOf("a !== b"), "BinaryExpression:STRICT_NEQ");
assert("a contains b", astOpOf("a contains b"), "BinaryExpression:CONTAINS");
assert("a does not contain b", astOpOf("a does not contain b"), "BinaryExpression:NOT_CONTAINS");
assert("a ?: b", astOpOf("a ?: b"), "BinaryExpression:ELVIS");
assert("a ? b : c", astExprOf("x = a ? b : c").type, "ConditionalExpression");
assert("!a", astExprOf("x = !a").operator, "NOT");
assert("not a", astExprOf("x = not a").operator, "NOT");
assert("-a", astExprOf("x = -a").operator, "NEGATE");
// A minus written against a number is ONE negative NumberLiteral (cfernobyl repro 05), as Lucee reports it.
n = astExprOf("x = -3600");
assert("-3600: type", n.type, "NumberLiteral"); assert("-3600: raw", n.raw, "-3600"); assert("-3600: value", n.value, -3600);
assert("-3600: extent", n.end.offset - n.start.offset, 5);
if (isRustCFML()) {
	n = astExprOf("x = -1.50"); assert("-1.50: raw keeps the digits", n.raw, "-1.50"); assert("-1.50: value", n.value, -1.5);
	assert("2 - -3: right is the literal -3", astExprOf("x = 2 - -3").right.value, -3);
	assert("-(3600) stays a unary minus", astExprOf("x = -(3600)").type, "UnaryExpression");
	assert("-(3600): the literal is positive", astExprOf("x = -(3600)").argument.value, 3600);
	// a blank between the sign and the number is not an adjacent literal (Lucee's answer for it is not probed)
	n = astExprOf("x = - 3600");
	assert("- 3600 stays a unary minus", n.type, "UnaryExpression");
	assert("- 3600: the literal is positive", n.argument.value, 3600);
}
// precedence: (a && b) || c
precE = astExprOf("x = a && b || c");
assert("precedence: top is OR", precE.operator, "OR");
assert("precedence: left is AND", precE.left.operator, "AND");

// Declaration attributes are positioned Attribute nodes (component, property, function) with a positioned literal value.
if (isRustCFML()) {
	src = 'component accessors=true singleton { property name="p" default=0; function f() output=false { } }';
	cd = astFromString(src, "script").body[1];
	assert("component attributes", arrayToList(arrayMap(cd.attributes, function(a) { return a.name; })), "accessors,singleton");
	assert("accessors=true: value type", cd.attributes[1].value.type, "BooleanLiteral");
	assert("accessors=true: literal offsets", cd.attributes[1].value.start.offset, find("true", src) - 1);
	assertTrue("singleton is bare", cd.attributes[2].bare);
	assert("property attributes", arrayToList(arrayMap(cd.properties[1].attributes, function(a) { return a.name; })), "name,default");
	assert("function attributes", cd.functions[1].attributes[1].name, "output");
}

// Literals: NumberLiteral and StringLiteral carry `raw`; BooleanLiteral and NullLiteral do not.
function astLitOf(src) { return astExprOf("x = " & src); }
n = astLitOf("1");     assert("1: type", n.type, "NumberLiteral"); assert("1: raw", n.raw, "1"); assert("1: value", n.value, 1);
n = astLitOf("1.5");   assert("1.5: raw", n.raw, "1.5"); assert("1.5: value", n.value, 1.5);
n = astLitOf("1.50");  assert("1.50: raw keeps the digits", n.raw, "1.50");
n = astLitOf("007");   assert("007: raw keeps the digits", n.raw, "007");
n = astLitOf("1e3");   assert("1e3: raw", n.raw, "1e3"); assert("1e3: value", n.value, 1000);
n = astLitOf("1E3");   assert("1E3: raw is lower-cased", n.raw, "1e3");
n = astLitOf("1e+3");  assert("1e+3: raw", n.raw, "1e+3");
n = astLitOf(".5");    assert(".5: raw gains a leading zero", n.raw, "0.5"); assert(".5: value", n.value, 0.5);
s1 = astLitOf('"s"');  assert("string: type", s1.type, "StringLiteral"); assert("string: value", s1.value, "s");
assert("string: raw", s1.raw, '"s"'); assert("string: quoteChar", s1.quoteChar, '"');
s1 = astLitOf("'s'");  assert("single-quoted: raw is double-quoted", s1.raw, '"s"'); assert("single-quoted: quoteChar", s1.quoteChar, "'");
s1 = astLitOf("'a""b'"); assert("embedded quote is doubled in raw", s1.raw, '"a""b"');
b = astLitOf("true");  assert("true: type", b.type, "BooleanLiteral"); assert("true: value", b.value, true); assert("true: no raw", structKeyExists(b, "raw"), false);
b = astLitOf("null");  assert("null: type", b.type, "NullLiteral");

// A script-form tag is the CFMLTag Lucee reports, not the if / try / __cf* call it is lowered to (cfernobyl repro 07:
// `<cfscript> param name="url.page" default="1";`: extent from the first attribute through the `;`, two Attributes
// with positioned StringLiterals, no IfStatement). Lucee 7.0.4: extent 18-46 in that sample.
function astTagNodes(root, type) {
	var out = []; var stack = [root];
	while (arrayLen(stack)) {
		var v = stack[arrayLen(stack)]; arrayDeleteAt(stack, arrayLen(stack));
		if (isArray(v)) { for (var i = arrayLen(v); i >= 1; i--) arrayAppend(stack, v[i]); }
		else if (isStruct(v)) {
			if (structKeyExists(v, "type") && isSimpleValue(v.type) && v.type == type) arrayAppend(out, v);
			for (var k in v) if (isStruct(v[k]) || isArray(v[k])) arrayAppend(stack, v[k]);
		}
	}
	return out;
}
function astTagText(src, n) { return mid(src, n.start.offset + 1, n.end.offset - n.start.offset); }
tsrc = "<cfscript>" & chr(10) & chr(9) & "param name=""url.page"" default=""1"";" & chr(10) & chr(9) & "n = 2;" & chr(10) & "</cfscript>";
tast = astFromString(tsrc, "tag");
tparams = astTagNodes(tast, "CFMLTag").filter(function(n) { return n.name == "param"; });
assert("07: one CFMLTag named param", arrayLen(tparams), 1);
assert("07: no IfStatement in the file", arrayLen(astTagNodes(tast, "IfStatement")), 0);
assert("07: no UnaryExpression (no lowered !isDefined)", arrayLen(astTagNodes(tast, "UnaryExpression")), 0);
assert("07: extent from the first attribute through the semicolon", astTagText(tsrc, tparams[1]), "name=""url.page"" default=""1"";");
tlits = astTagNodes(tparams[1], "StringLiteral");
assert("07: two StringLiteral values under the tag", arrayLen(tlits), 2);
// Lucee lists a tag's attributes in its own order, so the order is not asserted.
assert("07: their extents are the two quoted strings", listSort(astTagText(tsrc, tlits[1]) & "," & astTagText(tsrc, tlits[2]), "text"), """1"",""url.page""");
// Lucee's Attribute nodes carry no start/end.
if (isRustCFML()) {
	assert("07: Attribute children are positioned", astTagText(tsrc, tparams[1].attributes[2]), "default=""1""");
}
// script mode: lock keeps its body, thread keeps action=, setting / abort / exit / location are tags
function astTagOf(src) { return astFromString(src, "script").body[1]; }
t1 = astTagOf("lock name=""l"" timeout=5 { x = 1; }");
assert("lock: CFMLTag with its attributes in source order", t1.type & ":" & t1.attributes[1].name & "," & t1.attributes[2].name, "CFMLTag:name,timeout");
assert("lock: body is a BlockStatement holding the statement", t1.body.type & ":" & arrayLen(t1.body.body) & ":" & t1.body.body[1].type, "BlockStatement:1:AssignmentExpression");
t1 = astTagOf("thread name=""t"" action=""run"" { x = 1; }");
assert("thread: action= is kept", t1.attributes[2].name & "=" & t1.attributes[2].value.value, "action=run");
assert("thread: body", t1.body.body[1].type, "AssignmentExpression");
assert("setting: CFMLTag", astTagOf("setting requesttimeout=60;").name, "setting");
assert("abort: CFMLTag", astTagOf("abort;").name, "abort");
assert("exit: CFMLTag", astTagOf("exit;").name, "exit");
assert("location: CFMLTag", astTagOf("location url=""x"";").name, "location");
assert("savecontent: CFMLTag", astTagOf("savecontent variable=""s"" { x = 1; }").name, "savecontent");

// Review findings: named arguments, bare cfreturn, cfimport as text, where #..# interpolates,
// `-->` inside a comment, script throw's named arguments. (Checked against Lucee 7.1.2.191.)
assert("astFromString binds mode= and cfmlCode= by name", astFromString(mode="script", cfmlCode="x=1;").sourceType, "script");
assert("astFromString cfmlCode= alone", astFromString(cfmlCode="<cfset x=1>").sourceType, "tag");
assert("a bare cfreturn is a return of null", astFromString("<cffunction name=""f""><cfreturn></cffunction>").body[1].body.body[1].attributes[1].value.type, "NullLiteral");
assert("cfimport in a comment is not an import", astFromString("<!--- <cfimport> --->x").body[1].expression.value, "x");
assert("cfimport in a string is not an import", astFromString("<cfset s=""<cfimport>"">").body[1].attributes[1].value.right.value, "<cfimport>");
q = astFromString("<cfquery name=""q"">select ##x##</cfquery>").body[1].body.body;
assert("cfquery body text", q[1].expression.value, "select ");
assert("cfquery body interpolates", q[2].expression.type, "CastExpression");
assert("function output=true interpolates", astFromString("<cffunction name=""f"" output=""true"">a ##x##</cffunction>").body[1].body.body[2].expression.type, "CastExpression");
assert("function without output= does not interpolate", astFromString("<cffunction name=""f"">a ##x##</cffunction>").body[1].body.body[1].expression.value, "a ##x##");
assert("## in a quoted attribute is one hash", astFromString("<cfdump var=""a####b"">").body[1].attributes[1].value.value, "a##b");
assert("a comment ends at --->, not -->", arrayLen(astFromString("<!--- <!-- old --> <cfset leaked=1> --->").body), 0);
assert("script throw keeps its named arguments", arrayLen(astFromString("throw(message='m', type='t');", "script").body[1].arguments), 2);
assert("script throw: first argument is named", astFromString("throw(message='m', type='t');", "script").body[1].arguments[1].type, "NamedArgument");

// A tag island (the triple-backtick tag block inside script) is a TagIsland node whose body holds the
// tags written in it as CFMLTag nodes, not the runtime calls it lowers to. It starts just after the
// opening fence and ends just after the closing one.
fence = repeatString("`", 3);
isl = astFromString("x = 1; " & fence & "<cfset y = 2>" & fence & " z = 3;", "script");
assert("an island sits among the script statements", arrayLen(isl.body), 3);
assert("an island is a TagIsland", isl.body[2].type, "TagIsland");
assert("the statement before the island", isl.body[1].type, "AssignmentExpression");
assert("the statement after the island", isl.body[3].type, "AssignmentExpression");
assert("an island starts after its opening fence", isl.body[2].start.offset, 10);
assert("an island ends after its closing fence", isl.body[2].end.offset, 26);
assert("an island holds its tag as a CFMLTag", isl.body[2].body[1].type, "CFMLTag");
assert("the tag in an island: name", isl.body[2].body[1].name, "set");
assert("the tag in an island: extent", astTagText("x = 1; " & fence & "<cfset y = 2>" & fence & " z = 3;", isl.body[2].body[1]), "<cfset y = 2>");
assert("a cfset in an island carries its expression", isl.body[2].body[1].attributes[1].value.type, "AssignmentExpression");

isl = astFromString(fence & "a <cfif b>c</cfif>" & fence, "script");
assert("an island holds text and tags in order: text", isl.body[1].body[1].expression.value, "a ");
assert("an island holds text and tags in order: tag", isl.body[1].body[2].name, "if");
assert("a body tag in an island has its body", isl.body[1].body[2].body.body[1].expression.value, "c");

isl = astFromString("x = 1; " & fence & fence & " z = 3;", "script");
assert("an empty island is a TagIsland", isl.body[2].type, "TagIsland");
assert("an empty island has an empty body", arrayLen(isl.body[2].body), 0);

isl = astFromString("function f() { " & fence & "<cfset q = 1>" & fence & " return 1; }", "script");
assert("an island in a function body", isl.body[1].body.body[1].type, "TagIsland");
assert("a statement after it in the function body", isl.body[1].body.body[2].type, "ReturnStatement");
isl = astFromString("if (a) { " & fence & "<cfset q = 1>" & fence & " }", "script");
assert("an island in an if block", isl.body[1].consequent.body[1].type, "TagIsland");
isl = astFromString("try { " & fence & "<cfset q = 1>" & fence & " } catch (any e) { " & fence & "<cfset r = 1>" & fence & " }", "script");
assert("an island in a try block", isl.body[1].body.body[1].type, "TagIsland");
assert("an island in a catch block", isl.body[1].handlers[1].body.body[1].type, "TagIsland");

// In a tag template, the island is in a <cfscript> body.
isrc = "<" & "cfscript>x = 1; " & fence & "<cfset y = 2>" & fence & " z = 3;<" & "/cfscript>";
isl = astFromString(isrc, "tag");
assert("an island in a cfscript body of a template", isl.body[1].body.body[2].type, "TagIsland");
assert("an island in a cfscript body holds its tag", isl.body[1].body.body[2].body[1].name, "set");
assert("the statement after an island in a cfscript body", isl.body[1].body.body[3].type, "AssignmentExpression");

// Islands nest: a script in a tag in an island holds another island.
isl = astFromString(fence & "<" & "cfscript>a = 1; " & fence & "<cfset q = 1>" & fence & " b = 2;<" & "/cfscript>" & fence, "script");
inner = isl.body[1].body[1].body.body;
assert("a nested island: the outer", isl.body[1].type, "TagIsland");
assert("a nested island: the script tag it holds", isl.body[1].body[1].name, "script");
assert("a nested island: the inner is a TagIsland", inner[2].type, "TagIsland");
assert("a nested island: the inner holds its tag", inner[2].body[1].name, "set");
assert("a nested island: the statements around the inner", inner[1].type & "," & inner[3].type, "AssignmentExpression,AssignmentExpression");

if (isRustCFML()) {
	// The inner tags are what the front end reads: an extension tag carries the extension that provides it.
	isl = astFromString(fence & "<cfset v = 1>" & fence, "script");
	assert("a CFMLTag in an island is built in", isl.body[1].body[1].isBuiltIn, true);
	assert("no runtime call of the lowering is in an island", findNoCase("__WRITETEXT", serializeJson(isl)), 0);
	assert("no tag call of the lowering is in an island", findNoCase("__CFTAG", serializeJson(isl)), 0);
	// A function an island declares in a script component is the island's, a TagIsland in the component's body
	// (Lucee reports the component itself as a CFMLTag; here it stays a ComponentDeclaration).
	comp = astFromString("component { " & fence & "<cffunction name=""f""><cfreturn 1></cffunction>" & fence & " function g() {} }", "script").body[1];
	assert("an island declaring a function is in the component body", comp.body.body[1].type, "TagIsland");
	assert("the island holds the cffunction", comp.body.body[1].body[1].name, "function");
	assert("the island's function is not also listed", arrayLen(comp.functions), 1);
	assert("the component's own function is", comp.functions[1].name, "g");
}

// A long operator chain (`1 + 1 + ... `) is a left-deep tree; building its AST value
// used to recurse once per operand and abort the process around 9,000 terms.
// Lucee itself overflows its stack building the AST of a 15000-term chain, so only RustCFML runs this block.
if (isRustCFML()) {
	deepSrc = "x = " & repeatString("1 + ", 14999) & "1;";
	deepAst = astFromString(deepSrc, "script");
	node = deepAst.body[1].right;
	terms = 1;
	while (node.type == "BinaryExpression") { terms++; node = node.left; }
	assert("a 15000-term chain keeps every operand in the AST", terms, 15000);
	assert("the innermost operand of the chain", node.type, "NumberLiteral");
	deepAst = "";
	node = "";
}

suiteEnd();
</cfscript>
