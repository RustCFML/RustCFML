<cfscript>
// An upload's temp file stays until the request ends, as on Lucee, so the same
// upload can be saved more than once: fileUpload(), then fileUploadAll().
dest = getTempDirectory() & "upload_twice_" & createUUID();
directoryCreate( dest );

first = fileUpload( dest, "doc", "", "makeunique" );
writeOutput( "firstSaved=" & first.fileWasSaved & ";" );
writeOutput( "tempKept=" & fileExists( form.doc ) & ";" );

all = fileUploadAll( dest, "", "makeunique" );
writeOutput( "allCount=" & arrayLen( all ) & ";" );
writeOutput( "allSaved=" & ( arrayLen( all ) ? all[ 1 ].fileWasSaved : false ) & ";" );
writeOutput( "savedFiles=" & arrayLen( directoryList( dest ) ) & ";" );
directoryDelete( dest, true );
</cfscript>
