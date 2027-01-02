<cfscript>arr = [true, false]; st = {a: true, b: false}; lst = "x,y";</cfscript>
<cfoutput>
<cfloop array="#arr#" item="it">#( it ? "a" : "b" )#</cfloop>
<cfloop array="#arr#" item="it2">
#( it2 ? "a" : "b" )#
</cfloop>
<cfloop from="1" to="2" index="i">#( i eq 1 ? "a" : "b" )#</cfloop>
<cfloop collection="#st#" item="k">#( st[k] ? "a" : "b" )#</cfloop>
<cfloop list="#lst#" item="l">#( l eq "x" ? "a" : "b" )#</cfloop>
<cfloop array="#arr#" index="ix">#( ix ? "a" : "b" )#</cfloop>
<cfloop array="#arr#" item="it3">x</cfloop>
</cfoutput>
