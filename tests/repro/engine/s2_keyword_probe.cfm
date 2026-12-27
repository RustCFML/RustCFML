<cfscript>
// INFORMATIONAL (not a pass/fail test): for each script-statement keyword used as
// a variable name, can a generated component compile and run? Prints a table row per
// word:  word | T=tag <cfset var w> | N=tag <cfset w> (no var) | S=script var w | SN=script w (no var)
// AT/AN/AS/ASN = astFromPath() of the same generated file (the tag AST path).
// Generated components live in fixtures/s2gen/ and are deleted afterwards.
words = "header,location,abort,exit,include,param,throw,thread,lock,loop,transaction,setting,content,cookie,flush,dump,log,mail,query,savecontent,silent,file,directory,schedule,wddx,zip,import,property,static,final,abstract,interface,new,default,case,switch,try,catch,finally,return,break,continue,function,var,in,is,eq,mod,and,or,not,if,else,for,while,do,component,java,private,public,remote,package,rethrow,pageencoding,output,xml,http,ftp,mail,invoke,object,execute,trace,timer,dbinfo,application,assert,echo,sleep,storedproc,htmlhead,import,url,form,session,request";
dir = getDirectoryFromPath( getCurrentTemplatePath() ) & "fixtures/s2gen/";
if ( !directoryExists( dir ) ) directoryCreate( dir );
function run( n, src ) {
    fileWrite( dir & n & ".cfc", src );
    try { var o = new "fixtures.s2gen.#n#"(); var r = o.f(); return ( r == 1 ) ? "ok" : "BAD(" & r & ")"; }
    catch ( any e ) { return "ERR"; }
}
function ast( n ) {
    try { astFromPath( dir & n & ".cfc" ); return "ok"; } catch ( any e ) { return "ERR"; }
}
seen = {};
for ( w in listToArray( words ) ) {
    if ( structKeyExists( seen, w ) ) continue; seen[ w ] = 1;
    t  = run( "T_" & w, '<cfcomponent><cffunction name="f"><cfset var #w# = {}><cfset #w#.a = 1><cfreturn #w#.a></cffunction></cfcomponent>' );
    n  = run( "N_" & w, '<cfcomponent><cffunction name="f"><cfset #w# = {}><cfset #w#.a = 1><cfreturn #w#.a></cffunction></cfcomponent>' );
    s  = run( "S_" & w, 'component { function f() { var #w# = {}; #w#.a = 1; return #w#.a; } }' );
    sn = run( "SN_" & w, 'component { function f() { #w# = {}; #w#.a = 1; return #w#.a; } }' );
    writeOutput( w & " | T=" & t & " | N=" & n & " | S=" & s & " | SN=" & sn & " | AT=" & ast( "T_" & w ) & " | AN=" & ast( "N_" & w ) & " | AS=" & ast( "S_" & w ) & " | ASN=" & ast( "SN_" & w ) & chr(10) );
}
directoryDelete( dir, true );
</cfscript>
