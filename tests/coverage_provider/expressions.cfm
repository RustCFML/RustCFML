<cfscript>
n = request.covN;
x = n > 1 && n < 5;
y = n > 3 ? "big" : "small";
z = url.nokey ?: "dflt";
</cfscript>
<cfif n gt 1 and n lt 5>
<cfset t = n gt 2 ? "a" : "b">
</cfif>
