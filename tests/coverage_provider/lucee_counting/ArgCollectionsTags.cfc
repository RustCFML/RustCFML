<cfcomponent>
	<cffunction name="tarr">
		<cfargument name="x" default="#[]#">
		<cfreturn x>
	</cffunction>
	<cffunction name="tst">
		<cfargument name="x" default="#{}#">
		<cfreturn x>
	</cffunction>
	<cffunction name="tex">
		<cfargument name="x" default="#now()#">
		<cfreturn x>
	</cffunction>
	<cffunction name="tordEmpty">
		<cfargument name="x" default="#[:]#">
		<cfreturn x>
	</cffunction>
	<cffunction name="tordEq">
		<cfargument name="x" default="#[=]#">
		<cfreturn x>
	</cffunction>
	<cffunction name="tordColon">
		<cfargument name="x" default="#[a:1]#">
		<cfreturn x>
	</cffunction>
	<cffunction name="tordAssign">
		<cfargument name="x" default="#[a=1]#">
		<cfreturn x>
	</cffunction>
</cfcomponent>
