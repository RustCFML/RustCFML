<cfscript>
suiteBegin("Type Checking Functions");

// --- isNull ---
assertTrue("isNull(nullValue())", isNull(nullValue()));
assertFalse("isNull('hi')", isNull("hi"));

// --- isNumeric ---
assertTrue("isNumeric(42)", isNumeric(42));
assertTrue("isNumeric('42')", isNumeric("42"));
assertFalse("isNumeric('abc')", isNumeric("abc"));

// --- isBoolean ---
assertTrue("isBoolean(true)", isBoolean(true));
assertTrue("isBoolean('yes')", isBoolean("yes"));
assertFalse("isBoolean('maybe')", isBoolean("maybe"));

// --- isArray ---
assertTrue("isArray([1,2])", isArray([1, 2]));
assertFalse("isArray('nope')", isArray("nope"));

// --- isStruct ---
assertTrue("isStruct({a:1})", isStruct({a: 1}));
assertFalse("isStruct('nope')", isStruct("nope"));

// --- isQuery ---
assertTrue("isQuery(queryNew('a'))", isQuery(queryNew("a")));

// --- isSimpleValue ---
assertTrue("isSimpleValue('hello')", isSimpleValue("hello"));
assertTrue("isSimpleValue(42)", isSimpleValue(42));
assertFalse("isSimpleValue([1])", isSimpleValue([1]));
assertFalse("isSimpleValue({a:1})", isSimpleValue({a: 1}));

// --- isDefined ---
assertFalse("isDefined undefinedVar", isDefined("variables.undefinedVar123"));

// --- isCustomFunction ---
myFn = function() { return 1; };
assertTrue("isCustomFunction(fn)", isCustomFunction(myFn));
assertFalse("isCustomFunction('nope')", isCustomFunction("nope"));

// --- GH #576: boolean literals are NOT trimmed (Lucee parity) ---
assertFalse("isBoolean('true ')", isBoolean("true "));
assertFalse("isBoolean(' true')", isBoolean(" true"));
assertTrue("isBoolean('true')", isBoolean("true"));
assertTrue("isBoolean('12 ') numeric still trims", isBoolean("12 "));
assertFalse("'true  ' == 'true'", "true  " == "true");
assertFalse("' true' == 'true'", " true" == "true");
assertFalse("'yes ' == 'yes'", "yes " == "yes");
assertFalse("'false ' == 'false'", "false " == "false");
assertFalse("'true ' == 'TRUE'", "true " == "TRUE");
assertFalse("'true  ' eq 'true'", "true  " eq "true");
assertFalse("'true ' == true", "true " == true);
assertTrue("'TRUE' == 'true'", "TRUE" == "true");
assertTrue("'yes' == 'true'", "yes" == "true");
assertFalse("'abc ' == 'abc'", "abc " == "abc");
assertTrue("'12 ' == '12'", "12 " == "12");
assertEquals_576 = "yes " + 1;
assert("'yes ' + 1 trims in arithmetic", assertEquals_576, 2);

suiteEnd();
</cfscript>
