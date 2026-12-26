<!--- Tag-form <cfexecute> driver. In: request.s3in = {name, args(array), errVar(bool), timeout, term(bool)}.
      Out: request.s3out = {exc(bool), type, message, detail, o, er, oDefined, erDefined}. --->
<cfset request.s3out = { exc = false, type = "", message = "", detail = "", o = "UNSET", er = "UNSET", oDefined = false, erDefined = false }>
<!--- stale values: a failing call must overwrite them, as Lucee does (a deleted variable would hide that) --->
<cfset o = "UNSET">
<cfset er = "UNSET">
<cftry>
    <cfif request.s3in.errVar>
        <cfexecute name="#request.s3in.name#" arguments="#request.s3in.args#" variable="o" errorVariable="er" timeout="#request.s3in.timeout#" terminateOnTimeout="#request.s3in.term#" />
    <cfelse>
        <cfexecute name="#request.s3in.name#" arguments="#request.s3in.args#" variable="o" timeout="#request.s3in.timeout#" terminateOnTimeout="#request.s3in.term#" />
    </cfif>
    <cfcatch type="any">
        <cfset request.s3out.exc = true>
        <cfset request.s3out.type = cfcatch.type>
        <cfset request.s3out.message = cfcatch.message>
        <cfset request.s3out.detail = cfcatch.detail>
    </cfcatch>
</cftry>
<cfif isDefined( "o" )><cfset request.s3out.oDefined = true><cfset request.s3out.o = o></cfif>
<cfif isDefined( "er" )><cfset request.s3out.erDefined = true><cfset request.s3out.er = er></cfif>
