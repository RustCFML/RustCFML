<cfset tagStruct = { a: 1, b: 2 }>
<cfset tagOut = "">
<cfloop struct="#tagStruct#" key="tk" value="tv"><cfset tagOut &= tk & tv></cfloop>
<cfset assert("<cfloop struct=> key and value", uCase(tagOut), "A1B2")>
<cfset tagOut = "">
<cfloop struct="#tagStruct#" index="tk2" item="tv2"><cfset tagOut &= tk2 & tv2></cfloop>
<cfset assert("<cfloop struct=> index and item", uCase(tagOut), "A1B2")>
<cfset tagOut = "">
<cfloop struct="#tagStruct#" item="tk3"><cfset tagOut &= tk3></cfloop>
<cfset assert("<cfloop struct=> item alone takes the keys", uCase(tagOut), "AB")>
<cfset tagOut = "">
<cfloop collection="#tagStruct#" key="tk4" value="tv4"><cfset tagOut &= tk4 & tv4></cfloop>
<cfset assert("<cfloop collection=> accepts value for item", uCase(tagOut), "A1B2")>
