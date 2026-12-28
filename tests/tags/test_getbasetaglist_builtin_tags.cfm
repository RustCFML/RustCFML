<cfscript>
// getBaseTagList() for BUILT-IN tags. Lucee lists a built-in tag while its body
// runs when the tag is a runtime object; tags compiled inline are never listed.
// Every expectation below was probed on Lucee 7.1.2.191 (an own instance, the
// same assertions run against it before they were written down here):
//
//   listed:      CFSAVECONTENT, CFSILENT, CFLOCK, CFTRANSACTION (tag and script form),
//                CFPROCESSINGDIRECTIVE (suppressWhitespace), the body of CFQUERY
//   not listed:  cfoutput, every cfloop form, cfif, cfswitch, cftry/cfcatch/cffinally,
//                cfscript, for, a cffunction body; a cfthread body starts empty
//   scope:       the list belongs to the page context, not the function: a CFC
//                method called inside <cflock> and a <cfinclude> inside
//                <cfsavecontent> both see it
//   cleanup:     a throw out of a body, or a return out of a function holding one,
//                leaves nothing listed
//   data:        getBaseTagData() only finds custom-tag ancestors, so it throws
//                "can't find base tag" for a built-in one
//
// Not pinned (Lucee leaks a `cfbreak` out of <cftransaction> onto the list for the
// rest of the request: a Lucee bug this engine does not copy).
//
// This file itself runs inside cf_runtest, so every list ends in CF_RUNTEST:
// bt() strips it, leaving only what the construct under test contributes.

function bt( delimiter = "," ) {
    var items = listToArray( getBaseTagList( delimiter ), delimiter );
    if ( arrayLen( items ) && items[ arrayLen( items ) ] == "CF_RUNTEST" ) arrayDeleteAt( items, arrayLen( items ) );
    return arrayToList( items, delimiter );
}

suiteBegin("getBaseTagList(): built-in tags");

// ── inline-compiled tags are never listed ──
assert( "no tag open", bt(), "" );
</cfscript>
<cfoutput><cfset r1 = bt()></cfoutput>
<cfloop from="1" to="1" index="i"><cfset r2 = bt()></cfloop>
<cfloop condition="not isDefined('doneOnce')"><cfset doneOnce = 1><cfset r3 = bt()></cfloop>
<cfloop array="#[1]#" item="it"><cfset r4 = bt()></cfloop>
<cfloop list="a" index="it"><cfset r5 = bt()></cfloop>
<cfif true><cfset r6 = bt()></cfif>
<cfswitch expression="1"><cfcase value="1"><cfset r7 = bt()></cfcase></cfswitch>
<cftry><cfthrow message="x"><cfcatch><cfset r8 = bt()></cfcatch><cffinally><cfset r9 = bt()></cffinally></cftry>
<cffunction name="inFn"><cfreturn bt()></cffunction>
<cfscript>
assert( "cfoutput is not listed", r1, "" );
assert( "cfloop index is not listed", r2, "" );
assert( "cfloop condition is not listed", r3, "" );
assert( "cfloop array is not listed", r4, "" );
assert( "cfloop list is not listed", r5, "" );
assert( "cfif is not listed", r6, "" );
assert( "cfswitch is not listed", r7, "" );
assert( "cfcatch is not listed", r8, "" );
assert( "cffinally is not listed", r9, "" );
assert( "a function body is not listed", inFn(), "" );
q = queryNew( "id", "integer", [ [ 1 ] ] );
loop query="q" { r10 = bt(); }
assert( "script loop query is not listed", r10, "" );
for ( z = 1; z <= 1; z++ ) { r11 = bt(); }
assert( "script for is not listed", r11, "" );
</cfscript>

<!--- ── the listed tags, tag form ── --->
<cfsavecontent variable="sc"><cfset t1 = bt()></cfsavecontent>
<cfsilent><cfset t2 = bt()></cfsilent>
<cflock name="bt_l1" timeout="5"><cfset t3 = bt()></cflock>
<cftransaction><cfset t4 = bt()></cftransaction>
<cfprocessingdirective suppresswhitespace="true"><cfset t5 = bt()></cfprocessingdirective>
<cfscript>
assert( "cfsavecontent", t1, "CFSAVECONTENT" );
assert( "cfsilent", t2, "CFSILENT" );
assert( "cflock", t3, "CFLOCK" );
assert( "cftransaction", t4, "CFTRANSACTION" );
assert( "cfprocessingdirective suppressWhitespace", t5, "CFPROCESSINGDIRECTIVE" );
assert( "back to empty after them", bt(), "" );

// ── script forms ──
savecontent variable="sc2" { s1 = bt(); }
lock name="bt_l2" timeout="5" { s2 = bt(); }
transaction { s3 = bt(); }
assert( "script savecontent", s1, "CFSAVECONTENT" );
assert( "script lock", s2, "CFLOCK" );
assert( "script transaction", s3, "CFTRANSACTION" );
assert( "back to empty after the script forms", bt(), "" );

// ── nesting: innermost first, comma or the given delimiter ──
n1 = "";
n2 = "";
</cfscript>
<cflock name="bt_l3" timeout="5"><cfsavecontent variable="sc3"><cftransaction><cfsilent><cfset n1 = bt()><cfset n2 = bt( ";" )></cfsilent></cftransaction></cfsavecontent></cflock>
<cfscript>
assert( "nested, innermost first", n1, "CFSILENT,CFTRANSACTION,CFSAVECONTENT,CFLOCK" );
assert( "nested with a delimiter", n2, "CFSILENT;CFTRANSACTION;CFSAVECONTENT;CFLOCK" );
assert( "nothing left after the nest", bt(), "" );

// ── the list belongs to the page context, not to the function ──
o = createObject( "component", "tags.BasetagBuiltinProbe" );
inLock = "";
lock name="bt_l4" timeout="5" { inLock = o.list(); }
assert( "a CFC method called inside cflock sees CFLOCK", inLock, "CFLOCK" );
assert( "and nothing after it", o.list(), "" );
</cfscript>
<cfsavecontent variable="sc4"><cfinclude template="basetag_builtin_inc.cfm"></cfsavecontent>
<cfscript>
assert( "an include inside cfsavecontent sees CFSAVECONTENT", request.btIncList, "CFSAVECONTENT" );

// ── a thread body starts with an empty list ──
</cfscript>
<cfsavecontent variable="sc5"><cfthread name="btT1" action="run"><cfset thread.l = bt()></cfthread><cfthread action="join" name="btT1"></cfsavecontent>
<cfscript>
assert( "a cfthread body inside cfsavecontent starts empty", cfthread.btT1.l, "" );
</cfscript>
<cfthread name="btT2" action="run" v="7"><cflock name="bt_l9" timeout="5"><cfsilent><cfset thread.r = attributes.v & "|" & getBaseTagList()></cfsilent></cflock></cfthread><cfthread action="join" name="btT2">
<cfscript>
// A built-in tag carries no `attributes` scope: inside one, a thread still reads its own.
assert( "a thread reads its own attributes inside built-in tags", cfthread.btT2.r, "7|CFSILENT,CFLOCK" );

// ── cleanup ──
function throwsInLock() {
    try { lock name="bt_l5" timeout="5" { throw( message = "boom" ); } }
    catch ( any e ) { return bt(); }
}
assert( "after a throw out of cflock", throwsInLock(), "" );
function returnsInSave() {
    savecontent variable="inner" { return 1; }
}
returnsInSave();
assert( "after a return out of a savecontent body", bt(), "" );
function returnsInLock() {
    lock name="bt_l6" timeout="5" { return 1; }
}
returnsInLock();
assert( "after a return out of a lock body", bt(), "" );
function returnsInTxn() {
    transaction { return 1; }
}
returnsInTxn();
assert( "after a return out of a transaction body", bt(), "" );

// ── getBaseTagData finds custom-tag ancestors only ──
msg = "";
lock name="bt_l7" timeout="5" {
    try { getBaseTagData( "cflock" ); msg = "found"; }
    catch ( any e ) { msg = e.message; }
}
assert( "getBaseTagData of a built-in tag throws", msg, "can't find base tag with name [cflock]" );
</cfscript>

<!--- ── a custom tag and cfmodule inside built-in tags ── --->
<cfsavecontent variable="sc6"><cf_basetag_builtin_probe label="ct" /></cfsavecontent>
<cflock name="bt_l8" timeout="5"><cfmodule template="basetag_builtin_probe.cfm" label="cm"></cflock>
<cfscript>
assert( "a cf_ tag inside cfsavecontent", request.btProbe.ct, "CF_BASETAG_BUILTIN_PROBE,CFSAVECONTENT" );
assert( "cfmodule inside cflock", request.btProbe.cm, "CFMODULE,CFLOCK" );

// ── the body of a dynamic cfquery ──
q2 = queryNew( "id", "integer", [ [ 1 ] ] );
</cfscript>
<cfquery name="qq" dbtype="query">SELECT id FROM q2 <cfif true>WHERE id = 1</cfif><cfset request.btQuery = bt()></cfquery>
<cfscript>
assert( "the body of a dynamic cfquery", request.btQuery, "CFQUERY" );
assert( "nothing after the query", bt(), "" );

suiteEnd();
</cfscript>
