<cfset probe("cs_before")>
<cfscript>
  probe("cs_one");
  if ( true ) {
    probe("cs_two");
  }
</cfscript>
<cfset probe("cs_after")>
