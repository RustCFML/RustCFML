<cfscript>
// fileRead / fileReadBinary / <cffile action="read|readBinary"> on an http(s)
// URL fetch it, as Lucee and BoxLang do. Writes to a URL are refused as a
// read-only resource. Targets this server's own page, so no network is needed.
suiteBegin("Stdlib: fileRead on a URL");

serverPort = structKeyExists(cgi, "server_port") ? trim(cgi.server_port) : "";

if (serverPort == "" || serverPort == "0") {
	assertTrue("fileRead on a URL skipped (no cgi.server_port)", true);
} else {
	base = "http://127.0.0.1:" & serverPort & "/tests/tags/http_statements_target.cfm";

	assert("fileRead returns the body", trim(fileRead(base & "?test=echo")), "echo-ok");
	assert("an upper-case scheme is a URL too", trim(fileRead(replace(base, "http://", "HTTP://") & "?test=echo")), "echo-ok");
	assert("fileRead decodes UTF-8", trim(fileRead(base & "?test=url-echo&probe=caf%C3%A9", "utf-8")), "caf" & chr(233));

	bin = fileReadBinary(base & "?test=echo");
	assertTrue("fileReadBinary returns binary", isBinary(bin));
	assert("fileReadBinary returns the bytes", trim(charsetEncode(bin, "utf-8")), "echo-ok");

	cffile(action="read", file=base & "?test=echo", variable="tagText");
	assert("cffile read on a URL", trim(tagText), "echo-ok");
	cffile(action="readBinary", file=base & "?test=echo", variable="tagBin");
	assertTrue("cffile readBinary on a URL", isBinary(tagBin));

	missing = "http://127.0.0.1:" & serverPort & "/tests/no-such-page-for-fileread.cfm";
	errType = ""; errMsg = "";
	try { fileRead(missing); } catch (any e) { errType = e.type; errMsg = e.message; }
	assert("fileRead of a 404 is an expression error", errType, "expression");
	assertTrue("fileRead of a 404 says the file does not exist", findNoCase("does not exist", errMsg) > 0);

	// Lucee 7.1 is inconsistent here: it threw "HTTP request [...] returned
	// [404]" for a remote 404 but returned the error page for one from its own
	// server. RustCFML always throws, as fileRead does.
	if (isRustCFML()) {
		errMsg = "";
		try { fileReadBinary(missing); } catch (any e) { errMsg = e.message; }
		assertTrue("fileReadBinary of a 404 names the status", findNoCase("returned [404]", errMsg) > 0);
	}

	errMsg = "";
	try { fileWrite(base, "x"); } catch (any e) { errMsg = e.message; }
	assertTrue("fileWrite to a URL is refused", findNoCase("read-only resource", errMsg) > 0);

	errMsg = "";
	try { fileAppend(base, "x"); } catch (any e) { errMsg = e.message; }
	assertTrue("fileAppend to a URL is refused", findNoCase("read-only resource", errMsg) > 0);
}

suiteEnd();
</cfscript>
