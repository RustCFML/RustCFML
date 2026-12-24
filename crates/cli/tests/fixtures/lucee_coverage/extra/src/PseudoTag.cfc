<cfcomponent>
	<cfset this.name = "pseudo">
	<cfset variables.mode = request.pseudoMode>
	<cfif variables.mode EQ 1>
		<cfset variables.kind = "one">
	<cfelse>
		<cfset variables.kind = "other">
	</cfif>
	<cffunction name="kind">
		<cfreturn variables.kind>
	</cffunction>
</cfcomponent>
