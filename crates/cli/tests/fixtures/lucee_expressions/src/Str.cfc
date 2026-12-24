<cfcomponent output="false">
	<cffunction name="s1" returntype="numeric" output="false">
		<cfset var n = 0>
		<cfloop condition="n lt 3 and n gt -1">
			<cfset n++>
		</cfloop>
		<cfloop condition="n lt 6">
			<cfset n++>
		</cfloop>
		<cfreturn n>
	</cffunction>
</cfcomponent>
