<cfscript>
suiteBegin("getFileInfo canRead / canWrite (Lucee parity)");

gaDir = getTempDirectory() & "/rcfml_access_" & replace(createUUID(), "-", "", "all");
directoryCreate(gaDir);

// canRead/canWrite say what the process may do, so compare them with doing it:
// that holds for root too, which may do both whatever the mode.
function gaWorks(required function op) {
    try { op(); return true; } catch (any e) { return false; }
}

if (!findNoCase("windows", server.os.name)) {
    for (gaMode in ["644", "444", "555", "000"]) {
        gaFile = gaDir & "/f" & gaMode;
        fileWrite(gaFile, "x");
        fileSetAccessMode(gaFile, gaMode);
        gaInfo = getFileInfo(gaFile);
        assert("canRead of a " & gaMode & " file", gaInfo.canRead ? "yes" : "no",
            gaWorks(function() { fileRead(gaFile); }) ? "yes" : "no");
        assert("canWrite of a " & gaMode & " file", gaInfo.canWrite ? "yes" : "no",
            gaWorks(function() { fileAppend(gaFile, "y"); }) ? "yes" : "no");
        fileSetAccessMode(gaFile, "644");
    }
    fileSetAccessMode(gaDir & "/f444", "444");
    assertTrue("a read-only file is readable", getFileInfo(gaDir & "/f444").canRead);
    fileSetAccessMode(gaDir & "/f444", "644");
}

directoryDelete(gaDir, true);
suiteEnd();
</cfscript>
