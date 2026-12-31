<cfprocessingdirective pageencoding="utf-8">
<cfsavecontent variable="request.pua.body">xy</cfsavecontent>
<cfset request.pua.attr = "ab">
<!---  in a tag comment --->
<cfset request.pua.mark = " R1:1:0 ">
<cfset request.pua.afterTag = "reached">
