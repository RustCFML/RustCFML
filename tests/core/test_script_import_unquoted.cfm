<cfscript>
// The unquoted script `import java.lang.String;` is the same statement as
// `import "java.lang.String";` on Lucee. Here it failed at runtime with
// "variable [LANG] doesn't exist": `import java` parsed, `.lang.String` did not.
suiteBegin("Script import: unquoted path");

function runUnquoted() {
	import java.lang.String;
	import com.foo.*;
	return "ok";
}
function runQuoted() {
	import "java.lang.String";
	return "ok";
}
assert("unquoted import inside a function does not throw", runUnquoted(), "ok");
assert("quoted import inside a function does not throw", runQuoted(), "ok");

// Page level, statements after the import still run.
import java.lang.String;
import java.util.*;
import "java.lang.Integer";
import java.util.Map
x = 1;
assert("statement after unquoted imports runs", x, 1);

// A page-level import does not leak or break variable scoping.
assert("no variable named java is created", isDefined("java"), false);

// `import` stays usable as an ordinary identifier (a soft keyword).
import = 5;
assert("import as a variable", import, 5);
suiteEnd();
</cfscript>
