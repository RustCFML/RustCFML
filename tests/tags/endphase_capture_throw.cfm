<!--- Throws inside a capture opened by the END phase. Used by test_custom_tag_end_phase_capture_throw.cfm. --->
<cfif thistag.executionMode eq "end"><cfsavecontent variable="endPhaseCapture">half<cfthrow message="end phase boom"></cfsavecontent></cfif>
