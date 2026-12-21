<cfscript>
suiteBegin("deserializeJSON / serializeJSON: out-of-range and tiny doubles");

// A number beyond the double range is Infinity, not an error (Lucee 7.1.2.191).
// Compare numerically: the printed text differs between engines.
inf = deserializeJSON("1E400");
assertTrue("1E400 is an infinite double", inf > 1.7976931348623157e308);
assertTrue("-1E400 is a negative infinite double", deserializeJSON("-1E400") < -1.7976931348623157e308);
assertTrue("1e400 in an array", deserializeJSON("[1,1e400,2]")[2] > 1.7976931348623157e308);
assertTrue("1e400 in an object", deserializeJSON('{"a":1e400}').a > 1.7976931348623157e308);
assert("neighbours of the array element are untouched", deserializeJSON("[1,1e400,2]")[3], 2);
assertTrue("in range exponent is unchanged", deserializeJSON("1e308") == 1e308);

// serializeJSON writes a fractional double like Lucee's number-to-string rule:
// 12 fractional digits at most, and anything below that is 0.
assert("5e-324 serializes as 0", serializeJSON(deserializeJSON("5e-324")), "0");
assert("1e-320 serializes as 0", serializeJSON(1e-320), "0");
assert("1e-13 serializes as 0", serializeJSON(1e-13), "0");
assert("1e-7 keeps its digits", serializeJSON(1e-7), "0.0000001");
assert("1/3 is cut to 12 fractional digits", serializeJSON(1 / 3), "0.333333333333");
assert("0.1 is unchanged", serializeJSON(0.1), "0.1");
assert("a short decimal in an array", serializeJSON([ 1.5, 2.25, -0.5 ]), "[1.5,2.25,-0.5]");
assert("an integral double keeps its digits", serializeJSON(1e22), "10000000000000000000000");

suiteEnd();
</cfscript>
