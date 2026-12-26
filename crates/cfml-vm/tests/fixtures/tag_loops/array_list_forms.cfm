<cfloop array="#arr#" item="it" index="ix">#ix#:#it#</cfloop>
<cfloop array="#arr#" item="it">#it#</cfloop>
<cfloop array="#arr#" index="e">#e#</cfloop>
<cfloop array="#[1,2,3]#" item="v"><cfloop array="#v#" item="w">#w#</cfloop></cfloop>
<cfloop list="a,b,c" item="l">#l#</cfloop>
<cfloop list="a|b|c" index="l" delimiters="|">#l#</cfloop>
<cfloop list="#lst#" item="l" index="p">#p##l#</cfloop>
<cfloop list="#lst#" index="l" delimiters="#d#">#l#</cfloop>
<cfloop list="yyyy-MM-dd HH:mm:ss" item="part" delimiters=" ">#part#</cfloop>
<cfloop list="a,b" item="l"><cfloop list="c,d" item="m">#l##m#</cfloop></cfloop>
<cfloop collection="#st#" item="k">#k#</cfloop>
<cfloop collection="#st#" item="v" key="k">#k#=#v#</cfloop>
<cfloop collection="#st#" item="v" index="k">#k#=#v#</cfloop>
<cfloop collection="#st#">#item#</cfloop>
<cfloop file="#path#" index="line">#line#</cfloop>
<cfloop file="#path#" item="line" from="3" to="5">#line#</cfloop>
<cfloop file="#path#" index="line" startLine="2" endLine="4" charset="iso-8859-1">#line#</cfloop>
<cfloop file="#path#" index="chunk" characters="16" charset="#cs#">#chunk#</cfloop>
