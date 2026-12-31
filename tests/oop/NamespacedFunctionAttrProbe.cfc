<!--- Fixture for test_function_namespaced_attributes.cfm: <cffunction> attributes
      whose name has a namespace or a hyphen, as REST and API frameworks write them. --->
<cfcomponent>
	<cffunction name="g" access="public" returntype="string" fn:tag="v" hint="h" one:two:three="deep" data-x="2" ns:flag=true output="false">
		<cfargument name="a" type="string" required="false" arg:ns="q">
		<cfreturn "g">
	</cffunction>
	<cffunction name="k" rest:uri="/k/{id}" rest:verb="get" tail="t"><cfreturn "k"></cffunction>
</cfcomponent>
