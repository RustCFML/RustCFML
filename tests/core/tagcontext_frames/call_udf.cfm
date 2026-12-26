<cfscript>
function boom() {
  throw(message="boom");
}
</cfscript>
<cfset r = boom()>
