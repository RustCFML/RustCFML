<cfloop query="q">#q.name#</cfloop>
<cfloop query="#q#">#name#</cfloop>
<cfloop query="q" startrow="2" endrow="4">#name#</cfloop>
<cfloop query="q" startrow="#a#" maxrows="#m#">#name#</cfloop>
<cfloop query="q" endrow="3" maxrows="2"><cfif currentRow EQ 1><cfcontinue></cfif>#name#</cfloop>
<cfloop query="q" index="row">#row.name#</cfloop>
<cfloop query="q" item="row">#row.name#</cfloop>
<cfloop query="q"><cfloop query="q2">#q.a##q2.b#</cfloop></cfloop>
<cfloop query="q" group="dept">
<h1>#dept#</h1>
<cfloop>#name#</cfloop>
done
</cfloop>
<cfloop query="q" group="dept" groupCaseSensitive="true" startrow="2">
<cfloop group="team"><b>#team#</b><cfloop>#name#</cfloop></cfloop>
</cfloop>
<cfoutput><cfloop query="q" group="dept">#dept#<cfloop>#name#</cfloop></cfloop></cfoutput>
<cfoutput><cfloop query="q">#name#</cfloop></cfoutput>
<cfloop query="q" group="dept">just a header</cfloop>
