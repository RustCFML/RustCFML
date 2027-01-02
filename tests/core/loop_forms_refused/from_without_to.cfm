<cfscript>
// Must not compile. The cap keeps an engine that accepts it from running for ever.
refusedRuns = 0;
loop from=1 index="i" { if (++refusedRuns > 3) { break; } }
</cfscript>
