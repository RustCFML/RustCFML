<cfscript>
suiteBegin("java.io.File.getCanonicalPath of missing paths (Lucee parity)");

// The getCanonicalPath() BIF is lexical (test_getcanonicalpath.cfm); the Java
// class also resolves symlinks, in the part of the path that exists.
cpRoot = createObject("java", "java.io.File").init(getTempDirectory() & "/rcfml_canon_" & replace(createUUID(), "-", "", "all")).getCanonicalPath();
directoryCreate(cpRoot & "/real");

function cpNorm(required string p) {
    return replace(createObject("java", "java.io.File").init(p).getCanonicalPath(), "\", "/", "all");
}
cpWant = replace(cpRoot, "\", "/", "all");

assert(".. after a missing directory", cpNorm(cpRoot & "/missing/../other"), cpWant & "/other");
assert(". in the middle", cpNorm(cpRoot & "/./missing"), cpWant & "/missing");

// needs `ln`
if (!findNoCase("windows", server.os.name)) {
    cfexecute(name="ln", arguments=["-s", cpRoot & "/real", cpRoot & "/link"], timeout=30);
    assert("symlinked parent of a missing child is resolved", cpNorm(cpRoot & "/link/./missing"), cpWant & "/real/missing");
    cfexecute(name="rm", arguments=["-f", cpRoot & "/link"], timeout=30);
}

directoryDelete(cpRoot, true);
suiteEnd();
</cfscript>
