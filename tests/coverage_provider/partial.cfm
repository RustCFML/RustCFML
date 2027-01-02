<cfscript>
n = request.covN;
if ( n > 0 ) { a = 1; } else { a = 2; }
f = function( x ) { return x + 1; };
b = 1; c = 2;
</cfscript>
<cfif n gt 0>yes<cfelse>no</cfif>
<cfset d = 1><cfset e = 2>
