<cfscript>
suiteBegin("getCanonicalPath: lexical, trailing slash for existing dirs (Lucee 7.1.2)");

function gcpNorm(p) { return replace(p, "\", "/", "all"); }

// A throwaway tree under the temp dir: <root>/d/sub (dirs), <root>/f.txt (file).
gcpRoot = gcpNorm(getCanonicalPath(getTempDirectory()));
if (right(gcpRoot, 1) == "/") gcpRoot = left(gcpRoot, len(gcpRoot) - 1);
gcpRoot &= "/rcfml_gcp_" & replace(createUUID(), "-", "", "all");
directoryCreate(gcpRoot & "/d/sub", true);
fileWrite(gcpRoot & "/f.txt", "x");
r = gcpRoot;

try {
    // Missing path: `.` / `..` are still resolved, and nothing is appended.
    assert("missing with dots", gcpNorm(getCanonicalPath(r & "/nope-zz/../r/./x")), r & "/r/x");
    assert("missing leaf", gcpNorm(getCanonicalPath(r & "/missing")), r & "/missing");
    assert("missing trailing /. dropped", gcpNorm(getCanonicalPath(r & "/missing/.")), r & "/missing");
    assert("missing/.. -> parent, no slash", gcpNorm(getCanonicalPath(r & "/missing/..")), r);
    // The caller's own trailing slash survives, even for a missing path or a file.
    assert("missing keeps trailing /", gcpNorm(getCanonicalPath(r & "/missing/")), r & "/missing/");
    assert("file keeps trailing /", gcpNorm(getCanonicalPath(r & "/f.txt/")), r & "/f.txt/");
    assert("missing/../ keeps trailing /", gcpNorm(getCanonicalPath(r & "/missing/../")), r & "/");
    // An existing file gets no slash; an existing directory always gets one.
    assert("existing file", gcpNorm(getCanonicalPath(r & "/f.txt")), r & "/f.txt");
    assert("existing dir gains /", gcpNorm(getCanonicalPath(r & "/d")), r & "/d/");
    assert("existing dir with / unchanged", gcpNorm(getCanonicalPath(r & "/d/")), r & "/d/");
    assert("dir/. ", gcpNorm(getCanonicalPath(r & "/d/.")), r & "/d/");
    assert("dir/..", gcpNorm(getCanonicalPath(r & "/d/..")), r & "/");
    assert("dir/sub/../..", gcpNorm(getCanonicalPath(r & "/d/sub/../..")), r & "/");
    // Whether a slash is added depends on the path as written: a detour through a
    // missing directory does not exist on disk, so the result gets none.
    assert("dotted detour via a missing dir", gcpNorm(getCanonicalPath(r & "/nope/../d")), r & "/d");
    assert("dotted detour via an existing dir", gcpNorm(getCanonicalPath(r & "/d/../d")), r & "/d/");
    assert("file/. stays a file", gcpNorm(getCanonicalPath(r & "/f.txt/.")), r & "/f.txt");
    assert("file/.. is not an existing dir path", gcpNorm(getCanonicalPath(r & "/f.txt/..")), r);
    // Duplicate separators collapse.
    assert("double slashes", gcpNorm(getCanonicalPath(r & "//d//sub")), r & "/d/sub/");
    assert("missing, double slashes", gcpNorm(getCanonicalPath(r & "//a//b")), r & "/a/b");
    // Relative paths resolve against the working directory, dots and all.
    cwd = gcpNorm(getCanonicalPath(""));
    assert("empty string is the cwd dir", right(cwd, 1), "/");
    assert("relative missing", gcpNorm(getCanonicalPath("zz_nope_1/../zz_nope_2/./x")), cwd & "zz_nope_2/x");
    assert("relative with ./", gcpNorm(getCanonicalPath("./zz_nope_3")), cwd & "zz_nope_3");
    // `..` above the root stays at the root.
    if (!findNoCase("windows", server.os.name)) {
        assert("root", getCanonicalPath("/"), "/");
        assert("root //", getCanonicalPath("//"), "/");
        assert("/..", getCanonicalPath("/.."), "/");
        assert("/../../x", getCanonicalPath("/../../x"), "/x");
        assert("climbing out of a missing path", getCanonicalPath(r & "/n" & repeatString("/..", 60)), "/");
    }
} finally {
    try { directoryDelete(gcpRoot, true); } catch (any e) {}
}
suiteEnd();
</cfscript>
