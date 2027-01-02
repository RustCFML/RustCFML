<cfscript>
// Must not compile. The cap keeps an engine that accepts it from running for ever.
refusedRuns = 0;
loop array=[1,2] { if (++refusedRuns > 3) { break; } }
</cfscript>
