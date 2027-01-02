<cfcomponent extends="PseudoPropTagParent">
	<!--- pins: the tag form of PseudoPropChild: a redeclared <cfproperty> is counted, and so are the two of the parent --->
	<cfproperty name="label" type="numeric" default="1" getter="false" setter="false">
	<cffunction name="getLabel"><cfreturn "child"></cffunction>
</cfcomponent>
