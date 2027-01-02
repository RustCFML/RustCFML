<cfoutput>
plain text line one
text with ## hash escaped
text with #now()# expression
<b>##x</b> and more
last line in output
</cfoutput>
plain text outside cfoutput
<cfscript>
	x = 1;
</cfscript>
<cfset y = 2>
<cfoutput>#y#</cfoutput>
<cfoutput>
	<cfif y eq 2>
two
	</cfif>
</cfoutput>
