<cfscript>
suiteBegin("directoryCreate / directoryRename / directoryList (Lucee parity)");

deBase = getTempDirectory() & "/rcfml_dirparity_" & replace(createUUID(), "-", "", "all");
directoryCreate(deBase);

deDir = deBase & "/lock";
directoryCreate(deDir);
assertThrows("directoryCreate on an existing directory", function() { directoryCreate(deDir); });
assertThrows("... with createPath=false", function() { directoryCreate(deDir, false); });
assertThrows("... with ignoreExists=false", function() { directoryCreate(deDir, true, false); });
directoryCreate(deDir, true, true);
assertTrue("ignoreExists=true accepts an existing directory", directoryExists(deDir));
directoryCreate(deBase & "/a/b");
assertTrue("createPath defaults to true", directoryExists(deBase & "/a/b"));
assertThrows("createPath=false needs the parent", function() { directoryCreate(deBase & "/x/y", false); });
assertThrows("cfdirectory create on an existing directory", function() {
    cfdirectory(action="create", directory=deDir);
});

directoryCreate(deBase & "/from");
directoryCreate(deBase & "/to");
assertThrows("directoryRename onto an empty directory", function() {
    directoryRename(deBase & "/from", deBase & "/to");
});
assertTrue("the source is still there", directoryExists(deBase & "/from"));
assertThrows("cfdirectory rename onto an existing directory", function() {
    cfdirectory(action="rename", directory=deBase & "/from", newDirectory=deBase & "/to");
});
assertThrows("directoryRename of a missing source", function() {
    directoryRename(deBase & "/missing", deBase & "/other");
});
directoryRename(deBase & "/from", deBase & "/moved");
assertTrue("directoryRename to a free name", directoryExists(deBase & "/moved") && !directoryExists(deBase & "/from"));

// a link that points nowhere (needs `ln`)
if (!findNoCase("windows", server.os.name)) {
    deLinks = deBase & "/links";
    directoryCreate(deLinks);
    cfexecute(name="ln", arguments=["-s", deLinks & "/nowhere", deLinks & "/dangling"], timeout=30);
    assert("a dangling link is listed", arrayToList(directoryList(deLinks, false, "name")), "dangling");
    assert("... but is not a file", arrayLen(directoryList(deLinks, false, "name", "", "", "file")), 0);
    assert("... nor a directory", arrayLen(directoryList(deLinks, false, "name", "", "", "dir")), 0);
    cfexecute(name="rm", arguments=["-f", deLinks & "/dangling"], timeout=30);
}

directoryDelete(deBase, true);
suiteEnd();
</cfscript>
