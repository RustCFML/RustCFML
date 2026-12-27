<!---
  A break, continue or return out of <cfprocessingdirective suppresswhitespace="true">
  keeps what the body had written: on Lucee the directive is not an output capture, so
  the text is ordinary page output. (A <cfsavecontent> body left the same way is
  dropped; see test_capture_break_continue.cfm.) Expected values were probed on Lucee
  7.1.2.191.
--->
<cfscript>suiteBegin( "processingdirective suppresswhitespace: break, continue, return" );</cfscript>

<cfsavecontent variable="pdOut"><cfoutput>A|<cfloop from="1" to="3" index="pdI"><cfprocessingdirective suppresswhitespace="true">i#pdI#;<cfif pdI eq 2><cfbreak></cfif>x#pdI#;</cfprocessingdirective></cfloop>|Z</cfoutput></cfsavecontent>
<cfset assert( "break keeps the text written before it", pdOut, "A|i1;x1;i2;|Z" )>

<cfsavecontent variable="pdOut"><cfoutput>A|<cfloop from="1" to="3" index="pdI"><cfprocessingdirective suppresswhitespace="true">i#pdI#;<cfif pdI eq 2><cfcontinue></cfif>x#pdI#;</cfprocessingdirective></cfloop>|Z</cfoutput></cfsavecontent>
<cfset assert( "continue keeps the text written before it", pdOut, "A|i1;x1;i2;i3;x3;|Z" )>

<!--- A savecontent inside the directive is still dropped; the directive's own text is kept. --->
<cfsavecontent variable="pdOut"><cfoutput>A|<cfloop from="1" to="3" index="pdI"><cfprocessingdirective suppresswhitespace="true">i#pdI#;<cfsavecontent variable="pdInner">s#pdI#<cfif pdI eq 2><cfbreak></cfif></cfsavecontent>x#pdI#;</cfprocessingdirective></cfloop>|Z</cfoutput></cfsavecontent>
<cfset assert( "break out of a savecontent inside the directive", pdOut, "A|i1;x1;i2;|Z" )>

<!--- The directive inside a savecontent: the whole savecontent body is dropped. --->
<cfsavecontent variable="pdOut"><cfoutput>A|<cfloop from="1" to="3" index="pdI"><cfsavecontent variable="pdInner">s#pdI#<cfprocessingdirective suppresswhitespace="true">p#pdI#<cfif pdI eq 2><cfbreak></cfif></cfprocessingdirective></cfsavecontent>[#pdInner#]</cfloop>|Z</cfoutput></cfsavecontent>
<cfset assert( "break out of the directive inside a savecontent", pdOut, "A|[s1p1]|Z" )>

<!--- A finally inside the directive runs before the jump and its text is kept too. --->
<cfsavecontent variable="pdOut"><cfoutput>A|<cfloop from="1" to="3" index="pdI"><cfprocessingdirective suppresswhitespace="true">i#pdI#;<cftry><cfif pdI eq 2><cfbreak></cfif><cffinally>f#pdI#;</cffinally></cftry>x#pdI#;</cfprocessingdirective></cfloop>|Z</cfoutput></cfsavecontent>
<cfset assert( "finally inside the directive", pdOut, "A|i1;f1;x1;i2;f2;|Z" )>

<!--- A finally outside the loop runs after the directive's text. --->
<cfsavecontent variable="pdOut"><cfoutput>A|<cftry><cfloop from="1" to="3" index="pdI"><cfprocessingdirective suppresswhitespace="true">i#pdI#;<cfif pdI eq 2><cfbreak></cfif>x#pdI#;</cfprocessingdirective></cfloop><cffinally>F;</cffinally></cftry>|Z</cfoutput></cfsavecontent>
<cfset assert( "finally outside the loop", pdOut, "A|i1;x1;i2;F;|Z" )>

<cffunction name="pdReturns" output="true"><cfprocessingdirective suppresswhitespace="true">r1;<cfreturn 7>r2;</cfprocessingdirective></cffunction>
<cfsavecontent variable="pdOut"><cfoutput>A|</cfoutput><cfset pdRet = pdReturns()><cfoutput>|Z</cfoutput></cfsavecontent>
<cfset assert( "return keeps the text written before it", pdOut, "A|r1;|Z" )>
<cfset assert( "return still returns its value", pdRet, 7 )>

<!--- An exception is the one exit that drops the text, on Lucee as well. --->
<cfsavecontent variable="pdOut"><cfoutput>A|<cftry><cfprocessingdirective suppresswhitespace="true">t1;<cfthrow message="b">t2;</cfprocessingdirective><cfcatch>c;</cfcatch></cftry>|Z</cfoutput></cfsavecontent>
<cfset assert( "an exception drops the directive's text", pdOut, "A|c;|Z" )>

<cfscript>
savecontent variable="pdOut" {
    writeOutput( "A|" );
    for ( pdI = 1; pdI <= 3; pdI++ ) { processingdirective suppresswhitespace=true { writeOutput( "i#pdI#;" ); if ( pdI == 2 ) break; writeOutput( "x#pdI#;" ); } }
    writeOutput( "|Z" );
}
assert( "script form: break", pdOut, "A|i1;x1;i2;|Z" );
savecontent variable="pdOut" {
    writeOutput( "A|" );
    for ( pdI = 1; pdI <= 3; pdI++ ) { processingdirective suppresswhitespace=true { writeOutput( "i#pdI#;" ); if ( pdI == 2 ) continue; writeOutput( "x#pdI#;" ); } }
    writeOutput( "|Z" );
}
assert( "script form: continue", pdOut, "A|i1;x1;i2;i3;x3;|Z" );
// The page is still writing: nothing was left open.
savecontent variable="pdOut" { writeOutput( "still-open-check" ); }
assert( "no capture was left open", pdOut, "still-open-check" );
suiteEnd();
</cfscript>
