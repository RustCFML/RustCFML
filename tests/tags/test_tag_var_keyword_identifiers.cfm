<cfscript>
// Variables named like script-statement keywords (header, location, ...)
// in tag and script components, both EXECUTED (new X().f()) and PARSED to an AST
// (astFromPath). Matrix cells are asserted ONLY where Lucee 7.1.2.191 accepts the name.
// FINDING: the astFromPath failure is NOT about keywords: ANY `<cfset var NAME = ...>` in a
// tag component fails to parse on RustCFML (Part C, non-keyword control names).
suiteBegin( "tag/script variables named like keywords; <cfset var> in astFromPath" );
function chk( label, got, expected ) {
    // execF() can yield null (a function whose `return` did not return its value)
    if ( isNull( arguments.got ) ) arguments.got = "[null]";
    assert( label, serializeJSON( arguments.got ), serializeJSON( expected ) );
}
here = getDirectoryFromPath( getCurrentTemplatePath() );
// RustCFML: an unscoped `request = {}` inside a function REPLACES the request scope (Lucee makes a
// plain variable), which would wipe the harness counters; put the scope back after every call.
function execF( cfc, args = [] ) {
    var keep = structCopy( request );
    try { var o = new "#cfc#"(); return invoke( o, "f", args ); } catch ( any e ) { return "EXC: " & e.message; }
    finally { structClear( request ); structAppend( request, keep ); }
}
function astOk( path ) {
    try { var a = astFromPath( path ); return isStruct( a ) ? "parsed" : "not a struct"; } catch ( any e ) { return "EXC: " & e.message; }
}

// ---- Part A: the consumer's shapes (static fixtures) ----
fx = [
  { n: "TagHeader",          exp: {} },
  { n: "TagNoVar",           exp: {} },
  { n: "TagVarFromHeader",   exp: 1 },
  { n: "TagArgHeader",       exp: true },
  { n: "TagArgHeaderBare",   exp: true },
  { n: "ScriptHeader",       exp: 1 },
  { n: "ScriptArgHeader",    exp: true }
];
for ( f in fx ) {
    chk( "exec  " & f.n, execF( "tags.fixtures.var_identifiers.s2." & f.n, [ {} ] ), f.exp );
    chk( "ast   " & f.n, astOk( here & "fixtures/var_identifiers/s2/" & f.n & ".cfc" ), "parsed" );
}

// ---- Part C: controls with a NON-keyword name (zzz): the astFromPath failure is not keyword related ----
ctl = {
  C1: "<cfset var zzz = {}><cfset zzz.a = 1><cfreturn zzz.a>",
  C3: "<cfset var zzz = 1><cfreturn zzz>",
  C7: "<cfset var zzz = 1><cfset var other = 2><cfreturn 1>",
  C9: "<cfset var zzz = {}><cfset zzz = 2>",
  C10: "<cfscript>var zzz = 1; return zzz;</cfscript>",
  C11: "<cfset local.zzz = 1><cfreturn local.zzz>",
  C12: "<cfset zzz = 1><cfreturn zzz>"
};
for ( k in ctl ) {
    chk( "ast   control #k# <cffunction> body: #ctl[k]#", astOk( here & "fixtures/var_identifiers/s2ctl/" & k & ".cfc" ), "parsed" );
}

// ---- Part B: keyword matrix (generated components) ----
// Words Lucee accepts as local-variable names in ALL four forms:
//   T  = tag   <cfset var W = {}>        N  = tag   <cfset W = {}>
//   S  = script var W = {};              SN = script W = {};
// Lucee rejects `not` everywhere, `return` in S/SN, and `try`/`do` in SN: no asserts there.
words = "header,location,abort,exit,include,param,throw,thread,lock,loop,transaction,setting,content,cookie,flush,dump,log,mail,query,savecontent,silent,file,directory,schedule,wddx,zip,import,property,static,final,abstract,interface,new,default,case,switch,try,catch,finally,return,break,continue,function,var,in,is,eq,mod,and,or,if,else,for,while,do,component,java,private,public,remote,package,rethrow,pageencoding,output,xml,http,ftp,invoke,object,execute,trace,timer,dbinfo,application,assert,echo,sleep,storedproc,htmlhead,url,form,session,request";
notS  = "return";
notSN = "return,try,do";
gen = here & "fixtures/var_identifiers/gen/";
if ( directoryExists( gen ) ) directoryDelete( gen, true );
directoryCreate( gen );
function build( mode, w ) {
    var n = mode & "_" & w;
    switch ( mode ) {
        case "T":  src = '<cfcomponent><cffunction name="f"><cfset var #w# = {}><cfset #w#.a = 1><cfreturn #w#.a></cffunction></cfcomponent>'; break;
        case "N":  src = '<cfcomponent><cffunction name="f"><cfset #w# = {}><cfset #w#.a = 1><cfreturn #w#.a></cffunction></cfcomponent>'; break;
        case "S":  src = 'component { function f() { var #w# = {}; #w#.a = 1; return #w#.a; } }'; break;
        case "SN": src = 'component { function f() { #w# = {}; #w#.a = 1; return #w#.a; } }'; break;
    }
    fileWrite( gen & n & ".cfc", src );
    return n;
}
try {
for ( w in listToArray( words ) ) {
        for ( mode in [ "T", "N", "S", "SN" ] ) {
            skip = ( mode == "S" && listFindNoCase( notS, w ) ) || ( mode == "SN" && listFindNoCase( notSN, w ) );
            if ( !skip ) {
                n = build( mode, w );
                chk( "exec " & mode & " " & w, execF( "tags.fixtures.var_identifiers.gen." & n ), 1 );
                chk( "ast  " & mode & " " & w, astOk( gen & n & ".cfc" ), "parsed" );
            }
        }
    }
} finally {
    directoryDelete( gen, true );
}
suiteEnd();
</cfscript>
