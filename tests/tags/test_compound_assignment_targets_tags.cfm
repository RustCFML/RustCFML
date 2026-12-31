<cfscript>
suiteBegin( "tags: a compound assignment or ++/-- evaluates its target once" );
</cfscript>

<cfset calls = 0>
<cffunction name="tagIndex">
	<cfset calls++>
	<cfreturn 1>
</cffunction>
<cffunction name="shape" output="false">
	<cfargument name="a">
	<cfargument name="i">
	<cfreturn arrayToList(arguments.a) & " i=" & arguments.i>
</cffunction>

<cfset a = [1]>
<cfset a[tagIndex()] += 5>
<cfset assert("cfset: call in the index", a[1] & " calls=" & calls, "6 calls=1")>

<cfset calls = 0>
<cfset s = {k1: "a"}>
<cfset s["k#tagIndex()#"] &= "b">
<cfset assert("cfset: interpolated key with a call", s.k1 & " calls=" & calls, "ab calls=1")>

<cfset i = 1>
<cfset a = [10, 20, 30]>
<cfset a[i++] += 5>
<cfset assert("cfset: i++", arrayToList(a) & " i=" & i, "15,20,30 i=2")>

<cfset i = 1>
<cfset a = [10, 20, 30]>
<cfset a[++i] += 5>
<cfset assert("cfset: ++i", arrayToList(a) & " i=" & i, "10,25,30 i=2")>

<cfset i = 2>
<cfset a = [10, 20, 30]>
<cfset a[--i] -= 5>
<cfset assert("cfset: --i", arrayToList(a) & " i=" & i, "5,20,30 i=1")>

<cfset i = 1>
<cfset a = [10, 20, 30]>
<cfset a[i++]++>
<cfset assert("cfset: a[i++]++", arrayToList(a) & " i=" & i, "11,20,30 i=2")>

<cfset i = 1>
<cfset a = [10, 20, 30]>
<cfset x = a[i++]++>
<cfset assert("cfset: x = a[i++]++", x & " " & arrayToList(a) & " i=" & i, "10 11,20,30 i=2")>

<cfset i = 1>
<cfset a = [10, 20, 30]>
<cfsavecontent variable="out"><cfoutput>#a[i++]++#</cfoutput></cfsavecontent>
<cfset assert("cfoutput: #chr(35)#a[i++]++#chr(35)#", trim(out) & " " & arrayToList(a) & " i=" & i, "10 11,20,30 i=2")>

<cfset i = 1>
<cfset a = [10, 20, 30]>
<cfset hit = false>
<cfif a[i++]++ eq 10><cfset hit = true></cfif>
<cfset assert("cfif: a[i++]++", hit & " " & arrayToList(a) & " i=" & i, "true 11,20,30 i=2")>

<cffunction name="tagReturn" output="false">
	<cfset var a = [10, 20, 30]>
	<cfset var i = 1>
	<cfset a[i++] += 5>
	<cfreturn shape(a, i)>
</cffunction>
<cfset assert("inside a tag function", tagReturn(), "15,20,30 i=2")>

<cfset a = [0, 0, 0]>
<cfset i = 1>
<cfloop condition="i lte 3">
	<cfset a[i++] += i>
</cfloop>
<cfset assert("cfloop: a[i++] += i", arrayToList(a) & " i=" & i, "2,3,4 i=4")>

<!--- nested: a call, an i++ and a member inside the index --->
<cffunction name="tagRows" output="false">
	<cfset request.tagRowCalls++>
	<cfreturn [ {index: 1}, {index: 2} ]>
</cffunction>
<cfset request.tagRowCalls = 0>
<cfset i = 1>
<cfset a = [10, 20]>
<cfset a[tagRows()[i++].index]-->
<cfset assert("cfset: a[f()[i++].index]--", arrayToList(a) & " i=" & i & " calls=" & request.tagRowCalls, "9,20 i=2 calls=1")>

<cfset request.tagRowCalls = 0>
<cfset i = 1>
<cfset j = 1>
<cfset grid = [ [1, 2], [3, 4] ]>
<cfset grid[tagRows()[i++].index][j++] += i * 10>
<cfset assert("cfset: two indexes that change variables", serializeJSON(grid) & " i=" & i & " j=" & j, "[[21,2],[3,4]] i=2 j=2")>

<cfset suiteEnd()>
