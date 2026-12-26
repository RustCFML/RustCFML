<cfoutput>plain #x#</cfoutput>
<cfoutput encodeFor="html">#x#<cfoutput encodeFor="url">#y#</cfoutput></cfoutput>
<cfoutput query="q">#name#</cfoutput>
<cfoutput query="#q#" startrow="2" maxrows="3">#currentRow#: #name#</cfoutput>
<cfoutput query="q" startrow="#a#" maxrows="#m#">#name#</cfoutput>
<cfoutput query="q">#name#<cfoutput query="q2">#b#</cfoutput></cfoutput>
<cfoutput query="q" group="dept">
<h1>#dept#</h1>
<cfoutput>#name#</cfoutput>
footer #dept#
</cfoutput>
<cfoutput query="q" group="dept" groupCaseSensitive="true">
#dept#<cfoutput group="team">#team#<cfoutput>#name#</cfoutput></cfoutput>after
</cfoutput>
<cfoutput query="q" group="dept">header only</cfoutput>
<cfoutput query="q" group="dept"><cfloop from="1" to="2" index="i">#i#</cfloop><cfoutput>#name#</cfoutput></cfoutput>
<cfoutput maxrows="3">no query</cfoutput>
<cfoutput group="dept">no query grouped</cfoutput>
<cffunction name="g"><cfsavecontent variable="r"><cfoutput query="q">#name#</cfoutput></cfsavecontent><cfreturn r></cffunction>
<cfscript>
  x = 1;
</cfscript>
<cfloop from="1" to="2" index="i"><cfoutput>#i#</cfoutput></cfloop>
<cfoutput query="q"><cfloop from="1" to="2" index="i">#name##i#</cfloop></cfoutput>
