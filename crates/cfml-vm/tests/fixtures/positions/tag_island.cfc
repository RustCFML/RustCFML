component {

	function render() {
		probe("ti_before");
		```
		<cfset probe("ti_island")>
		<cfif true>
			<cfset probe("ti_island_if")>
		</cfif>
		```
		probe("ti_after");
	}

}
