<!---
  Query.toString() is Lucee's fixed-width table dump, not "<Query>". Expected
  strings below were captured from Lucee 7.1.2.191. Only the MEMBER form does
  this: Lucee throws on toString(q) and on implicit string conversion.
--->
<cfscript>
suiteBegin("Query.toString() table dump");

function qtsRule(ch, n) {
    var r = "+";
    for (var i = 1; i <= n; i++) r &= repeatString(ch, 21) & "+";
    return r & chr(10);
}
function qtsPad(s) { return left(s & repeatString(" ", 21), 21); }

q = queryNew("a,b", "integer,varchar", [[1, "x"]]);
expected = "| Query: query" & chr(9) & "RecordCount: 1" & chr(10)
    & qtsRule("-", 2)
    & "|" & qtsPad("a") & "|" & qtsPad("b") & "|" & chr(10)
    & qtsRule("=", 2)
    & "|" & qtsPad("1") & "|" & qtsPad("x") & "|" & chr(10)
    & qtsRule("-", 2);
assert("one row", q.toString(), expected);
assert("length", len(q.toString()), 260);
assert("isSimpleValue(query) is false", isSimpleValue(q), false);

// no rows: header, rule, names, "=" rule, nothing else
z = queryNew("a,b");
assert("zero rows", z.toString(),
    "| Query: query" & chr(9) & "RecordCount: 0" & chr(10) & qtsRule("-", 2)
    & "|" & qtsPad("a") & "|" & qtsPad("b") & "|" & chr(10) & qtsRule("=", 2));

// no columns
assert("zero columns", queryNew("").toString(),
    "| Query: query" & chr(9) & "RecordCount: 0" & chr(10) & "+" & chr(10) & "|" & chr(10) & "+" & chr(10));

// not truncated by row count
m = queryNew("n", "integer");
for (i = 1; i <= 30; i++) queryAddRow(m, {n: i * 1000});
mt = m.toString();
assert("30 rows: all present", listLen(mt, chr(10)), 4 + 2 * 30);
assert("30 rows: last row", find("|" & qtsPad("30000") & "|", mt) gt 0, true);

// cells: truncation at 21 chars, null blank, booleans, doubles, multi-line kept raw
t = queryNew("averyveryverylongcolumnnamehere,bo,db,nl,sp", "varchar,bit,double,integer,varchar");
queryAddRow(t, {averyveryverylongcolumnnamehere: "v", bo: true, db: 1.5, nl: javacast("null", ""), sp: "exactly21chars_here__"});
queryAddRow(t, {averyveryverylongcolumnnamehere: "", bo: false, db: 100000000000, nl: 5, sp: "exactly22chars_here___"});
tt = t.toString();
assert("long column name cut", find("|averyveryverylongc...|", tt) gt 0, true);
assert("21 chars kept", find("|exactly21chars_here__|", tt) gt 0, true);
assert("22 chars cut", find("|exactly22chars_her...|", tt) gt 0, true);
assert("boolean", find("|" & qtsPad("true") & "|", tt) gt 0, true);
assert("double", find("|" & qtsPad("1.5") & "|", tt) gt 0, true);
assert("null is blank", find("|" & qtsPad("1.5") & "|" & qtsPad("") & "|", tt) gt 0, true);

// complex cells
x = queryNew("s,t,u", "varchar,varchar,varchar");
queryAddRow(x, {s: {a: 1}, t: [1, 2], u: {}});
xt = x.toString();
assert("struct cell", find("|" & qtsPad("{A={1}}") & "|", xt) gt 0, true);
assert("array cell", find("|" & qtsPad("[1, 2]") & "|", xt) gt 0, true);
assert("empty struct cell", find("|" & qtsPad("{}") & "|", xt) gt 0, true);
d = queryNew("d", "date");
queryAddRow(d, {d: createDate(2020, 1, 2)});
assert("date cell cut", find("|{ts '2020-01-02 00...|", d.toString()) gt 0, true);

if ( isRustCFML() ) {
// a query that holds itself (directly, in an array, in a struct, or via another
// query) terminates: it used to recurse until the process ran out of memory
selfQ = queryNew("a", "object", [[1]]);
selfQ.a[1] = selfQ;
assertTrue("self-holding query renders", find("| Query: query", selfQ.toString()) gt 0);
inArr = queryNew("a", "object", [[1]]);
inArr.a[1] = [inArr];
assertTrue("query holding an array holding itself renders", find("| Query: query", inArr.toString()) gt 0);
qa = queryNew("a", "object", [[1]]);
qb = queryNew("b", "object", [[1]]);
qa.a[1] = {k: qb};
qb.b[1] = qa;
assertTrue("two queries holding each other render", find("| Query: query", qa.toString()) gt 0);
assertTrue("... from either side", find("| Query: query", qb.toString()) gt 0);
// a plain nested query cell is still the (cut) header of the inner table
outer = queryNew("o", "object", [[1]]);
outer.o[1] = queryNew("z", "varchar", [["zz"]]);
assertTrue("nested query cell shows the inner header", find("| Query: query", outer.toString()) gt 0);
}

suiteEnd();
</cfscript>
