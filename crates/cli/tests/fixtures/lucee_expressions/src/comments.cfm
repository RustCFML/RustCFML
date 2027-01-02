<!--- Operands with comments in the tag form: a tag comment between the tags does not belong to a span, and a script comment after an operand does not either. --->
<cfset x = url.a && url.a // trailing
	&& url.a /* block */ && len("a") // after the call
>
<!--- a comment before a tag --->
<cfif url.a && /* inside */ len("abc") && // line comment
	len("d") // last
	>
	<cfset y = url.a ? 1 /* c */ : 2>
<cfelseif url.a || /* in a condition */ len("x")>
	<cfset y = 3>
</cfif>
<cfscript>
	z = url.a ?: /* in a cfscript */ len("b") // at the end
		;
</cfscript>
