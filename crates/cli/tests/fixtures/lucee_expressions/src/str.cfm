<cfscript>n = 0; word = "and";</cfscript>
<cfloop condition="n lt 2 and n gt -1"><cfset n++></cfloop>
<cfloop condition="n lt 4 or n gt 9">
<cfset n++>
</cfloop>
<cfloop condition="n lt 6 && n gt -1"><cfset n++></cfloop>
<cfloop condition="n lt 8"><cfset n++></cfloop>
<cfloop condition="n lt 9 and word neq 'a or b'"><cfset n++></cfloop>
<cfset x = n lt 20 and n gt -1>
