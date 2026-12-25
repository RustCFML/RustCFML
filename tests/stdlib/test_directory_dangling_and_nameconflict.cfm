<!---
  cfdirectory action="create" nameconflict="ignore" is the same as "skip" (no
  error on an existing directory), and a dangling symlink is neither a file nor
  a directory: cfdirectory type="file" and directoryList with a closure filter
  must leave it out, type="all" keeps it. Passes on RustCFML + Lucee 7.
--->
<cfscript>
suiteBegin("cfdirectory nameconflict=ignore, dangling symlink with type=file");

base = getTempDirectory() & "/rcfml_dangling_" & getTickCount();
directoryCreate(base, true);

// nameconflict
cfdirectory(action="create", directory=base & "/made");
threw = false;
try { cfdirectory(action="create", directory=base & "/made", nameconflict="ignore"); } catch (any e) { threw = true; }
assertFalse("nameconflict=ignore on an existing directory does not throw", threw);
threw = false;
try { cfdirectory(action="create", directory=base & "/made", nameconflict="skip"); } catch (any e) { threw = true; }
assertFalse("nameconflict=skip on an existing directory does not throw", threw);
threw = false;
try { cfdirectory(action="create", directory=base & "/made"); } catch (any e) { threw = true; }
assertTrue("no nameconflict on an existing directory throws", threw);

// dangling symlink (POSIX only)
if (!findNoCase("windows", server.os.name)) {
    fileWrite(base & "/real.txt", "x");
    createObject("java", "java.lang.ProcessBuilder").init(["ln", "-s", base & "/nowhere", base & "/dang"]).start().waitFor();
    if (fileExists(base & "/dang") || directoryExists(base & "/dang")) {
        // not a dangling link on this engine: nothing to assert
        assertTrue("link creation skipped", true);
    } else {
        cfdirectory(action="list", directory=base, name="qf", type="file");
        assert("cfdirectory type=file leaves the dangling link out", valueList(qf.name), "real.txt");
        cfdirectory(action="list", directory=base, name="qa", type="all");
        assert("cfdirectory type=all lists the dangling link", listSort(valueList(qa.name), "text"), "dang,made,real.txt");
        cfdirectory(action="list", directory=base, name="qd", type="dir");
        assert("cfdirectory type=dir leaves the dangling link out", valueList(qd.name), "made");

        keepAll = function(p) { return true; };
        assert("directoryList closure type=file leaves the dangling link out",
            arrayToList(directoryList(base, false, "name", keepAll, "name", "file")), "real.txt");
        assert("directoryList closure type=all lists the dangling link",
            arrayToList(directoryList(base, false, "name", keepAll, "name", "all")), "dang,made,real.txt");
        assert("directoryList string filter type=file leaves it out",
            arrayToList(directoryList(base, false, "name", "*", "name", "file")), "real.txt");
    }
}

directoryDelete(base, true);
suiteEnd();
</cfscript>
