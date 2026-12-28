<cfset s = -2>
<cfloop from="1" to="3" index="i">[#i#]</cfloop>
<cfloop from="#a#" to="#b#" step="2" index="j">#j#</cfloop>
<cfloop from="10" to="1" step="-1" index="k">#k#</cfloop>
<cfloop from="10" to="1" step="#s#" index="k2">#k2#</cfloop>
<cfloop from="1" to="3" index="local.n"><cfset x = local.n></cfloop>
<cfloop from="1" to="2" index="i"><cfloop from="1" to="2" index="j">#i##j#</cfloop></cfloop>
<cfloop times="3">x</cfloop>
<cfloop times="#n#"><cfset y = 1></cfloop>
<cfloop times="2"><cfloop times="2">z</cfloop></cfloop>
<cfloop condition="i LT 3"><cfset i = i + 1></cfloop>
<cfloop condition="#x#">.</cfloop>
<cffunction name="f"><cfloop from="1" to="2" index="q"><cfif q EQ 1><cfcontinue><cfelse><cfbreak></cfif></cfloop><cfreturn 1></cffunction>
