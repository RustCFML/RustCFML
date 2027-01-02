<cfcomponent>
	<!--- pins: in a tag pseudo-constructor each statement is counted on its own, in source order (a <cfscript> island is a statement and so is each statement in it) --->
	<cfproperty name="a" default="1">
	<cfset variables.v = 1>
	<cfscript>
		variables.w = 2;
	</cfscript>
	<cfproperty name="d" default="4">
	<cffunction name="f"><cfreturn 1></cffunction>
</cfcomponent>
