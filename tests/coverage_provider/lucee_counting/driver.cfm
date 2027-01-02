<cfscript>
a = new ArgTags();
a.literalDefault(); a.literalDefault( "given" );
a.exprDefault();
a.uuidDefault();
a.requiredNoDefault( 1 );
a.multiLineDefault();
a.emptyDefault();
s = new ArgScript();
s.literalDefault(); s.exprDefault(); s.twoDefaults();
ac = new ArgCollections(); ac.arr(); ac.st(); ac.ex(); ac.one(); ac.ml(); ac.ordEmpty(); ac.ordEq(); ac.ordColon(); ac.ordAssign();
at = new ArgCollectionsTags(); at.tarr(); at.tst(); at.tex(); at.tordEmpty(); at.tordEq(); at.tordColon(); at.tordAssign();
d = new Dead();
d.afterReturn(); d.afterThrow(); d.afterBreak(); d.afterContinue(); d.constantIf();
st = new Static();
st.run(); Static::sf();
include "Output.cfm";
</cfscript>
