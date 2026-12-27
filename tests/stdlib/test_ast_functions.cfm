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
	// the statement node itself is the call's extent: the property a mutation tester relies on
	n = astFromString("save( a ); b();", "script").body[1];
	assert("ExpressionStatement extent == its expression's", n.type & ":" & n.end.offset & ":" & n.start.offset, "ExpressionStatement:9:0");
	assert("ExpressionStatement extent == its expression's (expression)", n.expression.end.offset & ":" & n.expression.start.offset, "9:0");
}

// Operator and literal shapes, verified against Lucee 7.1.2.191: && / || / and / or / xor /
// eqv / imp are BinaryExpression (no LogicalExpression), `?:` is a BinaryExpression ELVIS,
// operators are spelled MULTIPLY / DIVIDE / MODULUS / EXPONENT / STRICT_EQ / CONTAINS ...
function astExprOf(src) {
	var e = astFromString(src & ";", "script").body[1];
	// RustCFML wraps an expression statement in ExpressionStatement; Lucee does not.
	if (e.type == "ExpressionStatement") e = e.expression;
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
// precedence: (a && b) || c
precE = astExprOf("x = a && b || c");
assert("precedence: top is OR", precE.operator, "OR");
assert("precedence: left is AND", precE.left.operator, "AND");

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

suiteEnd();
</cfscript>
