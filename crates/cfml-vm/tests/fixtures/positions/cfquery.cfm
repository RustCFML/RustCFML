<cfset probe("qu_before")>
<cfquery name="r" datasource="x">
  SELECT 1
  WHERE a = <cfqueryparam value="1" cfsqltype="cf_sql_integer">
</cfquery>
<cfset probe("qu_after")>
