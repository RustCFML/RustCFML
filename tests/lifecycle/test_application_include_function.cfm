<cfscript>
suiteBegin("Lifecycle: a function an include declares in the Application.cfc body");

// A function declared by a template the Application.cfc body includes is
// callable from the lifecycle handlers, whether a handler is written in the
// body (onRequest) or itself comes from an include (onApplicationStart, which
// calls it from a further include). Masa CMS declares getINIProperty this way
// and calls it from onApplicationStart; it stopped booting when such functions
// lost their by-name registration.

serverPort = structKeyExists(cgi, "server_port") ? trim(cgi.server_port) : "";

if (serverPort == "" || serverPort == "0") {
    assertTrue("included-function lifecycle skipped (no cgi.server_port)", true);
} else {
    http url="http://127.0.0.1:#serverPort#/tests/lifecycle/application_include_function/page.cfm" method="GET" result="aifResult";
    assert("included-function request status", aifResult.statuscode, "200 OK");
    assert("handlers call the function the include declared",
        trim(aifResult.filecontent), "start=h-start;request=h-req;defined=true");
}

suiteEnd();
</cfscript>
