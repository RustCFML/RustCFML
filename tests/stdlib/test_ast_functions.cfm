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

	// offsets count UTF-16 units: an astral character is two
	ast = astFromString("a = '" & chr(128512) & "'; b = 2;", "script");
	assert("astral character: offset of the second statement", ast.body[2].start.offset, 10);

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

suiteEnd();
</cfscript>
