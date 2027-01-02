<cfscript>
suiteBegin("loop forms: struct=, qualifiers without a form, incomplete forms");

function loopForms() {
    var s = { a: 1, b: 2 };
    var r = {};
    var out = "";

    loop struct=s key="k" value="v" { out &= k & v; }
    r.pair = out; out = "";
    loop struct=s index="k2" item="v2" { out &= k2 & v2; }
    r.alias = out; out = "";
    loop struct=s key="k3" { out &= k3; }
    r.keyOnly = out; out = "";
    loop struct=s item="k4" { out &= k4; }
    r.itemOnly = out; out = "";
    loop collection=s key="k5" value="v5" { out &= k5 & v5; }
    r.collectionValue = out; out = "";
    cfloop(struct=s, key="k6") { out &= k6; }
    r.paren = out; out = "";
    loop from=1 to=3 item="i" { out &= i; }
    r.fromToItem = out;

    var n = 0;
    loop label="x" { n++; }
    loop index="i2" item="v7" { n++; }
    loop step=2 { n++; }
    loop delimiters=";" { n++; }
    loop index="i3" { n++; break; }
    r.once = n;
    return r;
}

r = loopForms();
assert("struct= key and value", uCase(r.pair), "A1B2");
assert("struct= index and item", uCase(r.alias), "A1B2");
assert("struct= key alone takes the keys", uCase(r.keyOnly), "AB");
assert("struct= item alone takes the keys", uCase(r.itemOnly), "AB");
assert("collection= accepts value for item", uCase(r.collectionValue), "A1B2");
assert("cfloop(struct=) in script", uCase(r.paren), "AB");
assert("from/to with item counts", r.fromToItem, "123");
assert("qualifiers without a form run the body once", r.once, 5);

include "loop_forms_tags.cfm";

// Each of these ran for ever in script; Lucee refuses them. The refusal is raised
// when the file is compiled, so each is a file of its own.
function refused(name) {
    try {
        include "loop_forms_refused/" & name & ".cfm";
        return false;
    } catch (any e) {
        return true;
    }
}
for (name in ["from_without_to", "from_to_unbound", "list_unbound", "array_unbound", "struct_unbound", "unknown_attribute", "tag_struct_unbound"]) {
    assertTrue("refused: " & replace(name, "_", " ", "all"), refused(name));
}
suiteEnd();
</cfscript>
