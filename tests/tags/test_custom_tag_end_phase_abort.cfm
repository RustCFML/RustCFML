<cfscript>
// cfabort in a custom tag's end phase keeps the page, the tag body and what the
// end phase and its captures wrote. Expected values are Lucee's (7.1.2.191).
// An abort ends the request, so each case is its own HTTP request.
suiteBegin("custom tag end phase: cfabort keeps the output");

serverPort = structKeyExists(cgi, "server_port") ? trim(cgi.server_port) : "";
if (serverPort == "" || serverPort == "0") {
    writeOutput(chr(10) & "  skipped (no cgi.server_port — run via rustcfml --serve)" & chr(10));
} else {
    cases = [
        ["paired", "page|S|body|CAPTURED|"],
        ["echo", "page|S|body|E|CAPTURED|"],
        ["silent", "page|S|body|"],
        ["nestedcapture", "page|S|body|CAPTURED|INNER|"],
        ["nocapture", "page|S|body|E|"],
        ["insavecontent", "page|SC|S|body|CAPTURED|"],
        ["selfclosing", "page|S|CAPTURED|"],
        ["inbody", "page|W(|pre|S|body|E|"],
        ["inendphase", "page|obody|O1|S|nbody|E|"],
        ["function", "page|body|FN|"],
        ["rewrite", "page|REWRITTEN|E|"],
        ["deep", "page|A|W(|S|body|E|CAPTURED|"],
        ["module", "page|S|body|E|CAPTURED|"]
    ];
    for (c in cases) {
        http url="http://127.0.0.1:" & serverPort & "/tests/tags/endphase_abort/target.cfm?case=" & c[1] method="GET" result="res";
        assert("end phase abort, " & c[1], reReplace(res.filecontent, "[[:space:]]+", "", "all"), c[2]);
    }
}

suiteEnd();
</cfscript>
