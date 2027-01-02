<cfcomponent>
	<!--- pins: a <cfproperty> is one counted statement, once per instance; its key is the `<` --->
	<cfproperty name="a" type="string" default="x">
	<cfproperty name="b">
	<cffunction name="f"><cfreturn 1></cffunction>
</cfcomponent>
