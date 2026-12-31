<cfscript>
suiteBegin( "nullSupport = true keeps a null as a value (and false, the default, does not)" );

// `nullSupport` used to be recorded and reported but read by nothing. With
// this.nullSupport = true a null is a real value: a null assigned to a variable
// keeps the variable (structKeyExists / isDefined are true, reads return null
// instead of throwing), a passed or omitted argument is a defined null, and a
// NULL query cell stays null in a row. With it false (the default) a null
// assignment deletes the variable, as before.
//
// Two modes: the runner's application (nullSupport false) runs the cases
// in-process; the fixture application in null_support/ has this.nullSupport =
// true and is called over HTTP, since the runner is a single application.
// Every expectation was taken from Lucee 7.1.2.191 in the same mode.

expectedTrue = {
    "null element isDefined": "T",
    "null element indexExists": "T",
    "null element read": "Td",
    "null element plain read": "read",
    "query for-in row ske": "T",
    "arguments.k=null ske": "T",
    "query for-in null cell": "T",
    "s.k=null structCount": "1",
    "s.k=null structFind": "[]",
    "var x=null isNull": "T",
    "null var & ''": "[]",
    "s.k=null == ''": "T",
    "serializeJSON struct null": "{""k"":null}",
    "query cell isNull": "T",
    "struct elvis": "d",
    "len(null var)": "0",
    "literal {k:null} ske": "T",
    "cfc this.x=null": "true|true",
    "null var == ''": "T",
    "read null var": "ok",
    "s.k=null isDefined": "T",
    "undefined var elvis": "d",
    "variables.x=null isDefined": "T",
    "queryEach null cell": "N",
    "var x=null isDefined": "T",
    "cfparam on null var": "stayed null",
    "var r=f() null ske(local)": "T",
    "bare x=null isDefined": "T",
    "application.x=null ske": "T",
    "cfc local var x=null": "true|true",
    "local.x=null ske(local)": "T",
    "var x=1; x=null ske(local)": "T",
    "s.k=null ske": "T",
    "null var elvis": "d",
    "var x=null ske(local)": "T",
    "null var + 1": "1",
    "deserializeJSON null key": "kept",
    "undefined var read": "THROW",
    "passed null isNull(a)": "T",
    "passed null isDefined(a)": "T",
    "request.x=null ske": "F",
    "omitted arg read": "ok",
    "read null var isNull(copy)": "T",
    "omitted arg ske(arguments)": "T",
    "passed null ske(arguments)": "T",
    "closure reads captured null": "ok",
    "variables.x=null ske": "T",
    "null var eq 0": "F",
    "omitted arg isDefined(c)": "T",
    "r=f() null isDefined": "T",
    "required arg null": "T",
    "required arg missing": "THROW",
    "required named a=null": "T",
    "required argColl a=null": "T",
    "required 2nd positional null": "T",
    "required 2nd named null": "T",
    "required named null + omitted": "THROW",
    "required named omitted first": "THROW",
    "required argColl null + omitted": "THROW",
    "required gap omitted (a,c named)": "THROW",
    "required cfc positional null": "T",
    "required cfc named null": "T",
    "required cfc missing": "THROW",
    "required cfc 2nd omitted named": "THROW",
    "required invoke struct null": "T",
    "required after named call (no leak)": "THROW"
};

expectedFalse = {
    "null element isDefined": "F",
    "null element indexExists": "F",
    "null element read": "Td",
    "null element plain read": "THROW",
    "query for-in row ske": "T",
    "arguments.k=null ske": "F",
    "query for-in null cell": "F",
    "s.k=null structCount": "1",
    "s.k=null structFind": "THROW",
    "var x=null isNull": "T",
    "null var & ''": "THROW",
    "serializeJSON struct null": "{""k"":null}",
    "query cell isNull": "T",
    "struct elvis": "d",
    "len(null var)": "THROW",
    "literal {k:null} ske": "F",
    "cfc this.x=null": "false|true",
    "null var == ''": "THROW",
    "read null var": "THROW",
    "s.k=null isDefined": "F",
    "undefined var elvis": "d",
    "variables.x=null isDefined": "F",
    "queryEach null cell": "V",
    "var x=null isDefined": "F",
    "cfparam on null var": "dflt",
    "var r=f() null ske(local)": "F",
    "bare x=null isDefined": "F",
    "application.x=null ske": "F",
    "cfc local var x=null": "true|false",
    "local.x=null ske(local)": "F",
    "var x=1; x=null ske(local)": "F",
    "s.k=null ske": "F",
    "null var elvis": "d",
    "var x=null ske(local)": "F",
    "null var + 1": "THROW",
    "deserializeJSON null key": "dropped",
    "undefined var read": "THROW",
    "passed null isNull(a)": "T",
    "passed null isDefined(a)": "F",
    "request.x=null ske": "F",
    "omitted arg read": "THROW",
    "read null var isNull(copy)": "THROW",
    "omitted arg ske(arguments)": "F",
    "passed null ske(arguments)": "F",
    "closure reads captured null": "THROW",
    "variables.x=null ske": "F",
    "null var eq 0": "THROW",
    "omitted arg isDefined(c)": "F",
    "r=f() null isDefined": "F",
    "required arg null": "THROW",
    "required arg missing": "THROW",
    "required named a=null": "THROW",
    "required argColl a=null": "THROW",
    "required 2nd positional null": "THROW",
    "required 2nd named null": "THROW",
    "required named null + omitted": "THROW",
    "required named omitted first": "THROW",
    "required argColl null + omitted": "THROW",
    "required gap omitted (a,c named)": "THROW",
    "required cfc positional null": "THROW",
    "required cfc named null": "THROW",
    "required cfc missing": "THROW",
    "required cfc 2nd omitted named": "THROW",
    "required invoke struct null": "THROW",
    "required after named call (no leak)": "THROW"
};

include "null_support/cases.cfm";
actual = nullSupportCases( createObject( "component", "core.null_support.NullBox" ) );
for ( label in expectedFalse ) {
    assert( "nullSupport=false: #label#", actual[ label ] ?: "(missing)", expectedFalse[ label ] );
}

// nullSupport = true, through the fixture application.
serverPort = structKeyExists( cgi, "server_port" ) ? trim( cgi.server_port ) : "";
if ( serverPort == "" || serverPort == "0" ) {
    assertTrue( "nullSupport=true cases skipped (no cgi.server_port; run over HTTP)", true );
} else {
    http url="http://127.0.0.1:#serverPort#/tests/core/null_support/index.cfm" method="GET" result="r";
    assert( "nullSupport=true fixture responds", left( r.statuscode, 3 ), "200" );
    got = {};
    for ( line in listToArray( r.filecontent, chr( 10 ) ) ) {
        line = trim( line );
        sep = find( " => ", line );
        if ( sep ) { got[ left( line, sep - 1 ) ] = mid( line, sep + 4, len( line ) ); }
    }
    assert( "fixture ran with nullSupport on", got[ "mode" ] ?: "(missing)", "true" );
    for ( label in expectedTrue ) {
        assert( "nullSupport=true: #label#", got[ label ] ?: "(missing)", expectedTrue[ label ] );
    }
}

suiteEnd();
</cfscript>
