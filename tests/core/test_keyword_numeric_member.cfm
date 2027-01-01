<cfscript>
// A numeric key after a scope keyword: local.5 = x (Wheels' Global.cfc).
suiteBegin("Numeric member name after a keyword");

function knmLocal() {
    local.5 = { minimumMinor = 2 };
    local.12 = "twelve";
    return local.5.minimumMinor & "/" & local["5"].minimumMinor & "/" & local.12;
}
assert("local.5 is the key 5 of local", knmLocal(), "2/2/twelve");

function knmHalf() { return .5; }
assert("return .5 is still a number", knmHalf(), 0.5);

function knmVar() { var a = .25; return a * 2; }
assert("var a = .25 is still a number", knmVar(), 0.5);

knmS = {};
knmS.5 = "five";
assert("s.5 on a plain variable", knmS.5, "five");

suiteEnd();
</cfscript>
