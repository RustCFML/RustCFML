<cfscript>
suiteBegin("deserializeJSON decimal parse is correctly rounded");

// 0x32fa4be56a33 / 2^48 — a double whose shortest decimal is 0.19913172102878818.
n = inputBaseN("32fa4b", 16) * 16777216 + inputBaseN("e56a33", 16);
x = n / 281474976710656;
y = deserializeJSON("0.19913172102878818");
z = 0.19913172102878818;
assertTrue("JSON decimal equals the same literal", y == z);
assertTrue("JSON decimal equals the computed double", x == y);
// Lucee serializes doubles to 12 significant digits; RustCFML keeps all 17.
if (isRustCFML()) assert("serializeJSON of the parsed value round-trips the digits", serializeJSON(y), "0.19913172102878818");

// Same parse in nested position and through the lenient fallback parser.
assertTrue("decimal inside an object", deserializeJSON('{"v":0.19913172102878818}').v == z);
assertTrue("decimal inside an array", deserializeJSON('[0.19913172102878818]')[1] == z);
assertTrue("decimal via lenient parser", deserializeJSON('{v:0.19913172102878818,}').v == z);

// Exponent forms and sign.
assertTrue("1e-7", deserializeJSON("1e-7") == 0.0000001);
assertTrue("1.5E+3", deserializeJSON("1.5E+3") == 1500);
assertTrue("negative decimal", deserializeJSON("-0.19913172102878818") == -z);

suiteEnd();
</cfscript>
