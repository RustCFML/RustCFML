<!--- Requested by test_custom_tag_end_phase_abort.cfm: each case ends in an abort, so each is its own request. ---><cfparam name="url.case" default="1"><cfoutput>page|</cfoutput><cfswitch expression="#url.case#">
<cfcase value="paired"><cf_ep_capture>body|</cf_ep_capture></cfcase>
<cfcase value="echo"><cf_ep_echo_capture>body|</cf_ep_echo_capture></cfcase>
<cfcase value="silent"><cf_ep_silent>body|</cf_ep_silent></cfcase>
<cfcase value="nestedcapture"><cf_ep_nested>body|</cf_ep_nested></cfcase>
<cfcase value="nocapture"><cf_ep_echo>body|</cf_ep_echo></cfcase>
<cfcase value="insavecontent"><cfsavecontent variable="v">SC|<cf_ep_capture>body|</cf_ep_capture></cfsavecontent></cfcase>
<cfcase value="selfclosing"><cf_ep_capture /></cfcase>
<cfcase value="inbody"><cf_ep_wrap>pre|<cf_ep_echo>body|</cf_ep_echo>post|</cf_ep_wrap></cfcase>
<cfcase value="inendphase"><cf_ep_outer>obody|</cf_ep_outer></cfcase>
<cfcase value="function"><cf_ep_function>body|</cf_ep_function></cfcase>
<cfcase value="rewrite"><cf_ep_rewrite>body|</cf_ep_rewrite></cfcase>
<cfcase value="deep"><cfsavecontent variable="a">A|<cf_ep_wrap><cf_ep_echo_capture>body|</cf_ep_echo_capture></cf_ep_wrap></cfsavecontent></cfcase>
<cfcase value="module"><cfmodule template="ep_echo_capture.cfm">body|</cfmodule></cfcase>
</cfswitch><cfoutput>after</cfoutput>
