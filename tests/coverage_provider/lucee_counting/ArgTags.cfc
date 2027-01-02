<cfcomponent>
	<cffunction name="literalDefault" returntype="any">
		<cfargument name="x" default="lit">
		<cfreturn arguments.x>
	</cffunction>
	<cffunction name="exprDefault" returntype="any">
		<cfargument name="x" default="#now()#">
		<cfreturn isDate(arguments.x)>
	</cffunction>
	<cffunction name="uuidDefault" returntype="any">
		<cfargument name="x" default="#createUUID()#" type="string">
		<cfreturn len(arguments.x)>
	</cffunction>
	<cffunction name="requiredNoDefault" returntype="any">
		<cfargument name="x" required="true">
		<cfreturn arguments.x>
	</cffunction>
	<cffunction name="multiLineDefault" returntype="any">
		<cfargument
			name="x"
			required="false"
			default="multi"
		>
		<cfargument
			name="y"
			default="#1 + 1#"
		>
		<cfreturn arguments.x & arguments.y>
	</cffunction>
	<cffunction name="emptyDefault" returntype="any">
		<cfargument name="x" default="">
		<cfreturn len(arguments.x)>
	</cffunction>
</cfcomponent>
