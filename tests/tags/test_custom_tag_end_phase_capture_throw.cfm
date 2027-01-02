<!--- An error raised inside a capture in a custom tag's end phase must not cost the page its earlier output. --->
<cfscript>suiteBegin("custom tag end phase: error inside a capture");</cfscript>

<cfsavecontent variable="epPaired"><cfoutput>before|</cfoutput><cftry><cf_endphase_capture_throw></cf_endphase_capture_throw><cfcatch><cfoutput>caught:#cfcatch.message#</cfoutput></cfcatch></cftry><cfoutput>|after</cfoutput></cfsavecontent>
<cfsavecontent variable="epSelfClosing"><cfoutput>before|</cfoutput><cftry><cf_endphase_capture_throw /><cfcatch><cfoutput>caught:#cfcatch.message#</cfoutput></cfcatch></cftry><cfoutput>|after</cfoutput></cfsavecontent>
<cfsavecontent variable="epModule"><cfoutput>before|</cfoutput><cftry><cfmodule template="endphase_capture_throw.cfm"></cfmodule><cfcatch><cfoutput>caught:#cfcatch.message#</cfoutput></cfcatch></cftry><cfoutput>|after</cfoutput></cfsavecontent>

<cfscript>
assert("paired tag: page output kept", reReplace(epPaired, "[[:space:]]+", "", "all"), "before|caught:endphaseboom|after");
assert("self-closing tag: page output kept", reReplace(epSelfClosing, "[[:space:]]+", "", "all"), "before|caught:endphaseboom|after");
assert("cfmodule: page output kept", reReplace(epModule, "[[:space:]]+", "", "all"), "before|caught:endphaseboom|after");
suiteEnd();
</cfscript>
