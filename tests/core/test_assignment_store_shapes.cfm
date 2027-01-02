<cfscript>
// Every shape a store can take, written as a script statement and as <cfset>, at page level and in a
// function. Each expected value is what Lucee 7.1.2.191 gives; "ERR" is a statement that throws.
suiteBegin("Core: the target shapes of script and cfset assignments");

function shapeCheck(label, actual, wanted) {
    assert(label, lCase(toString(actual)), lCase(wanted));
}
</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    a = [1,2];
    a[1.5] = 9;
    shapeResult = serializeJSON(a);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("array float index: script at page level", shapeResult, "[9,2]");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_array_float_index() {
    try {
        a = [1,2];
        a[1.5] = 9;
        return serializeJSON(a);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("array float index: script in a function", shape_script_array_float_index(), "[9,2]");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>a = [1,2];</cfscript>
<cfset a[1.5] = 9>
<cfset shapeResult = serializeJSON(a)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("array float index: tag at page level", shapeResult, "[9,2]");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_array_float_index">
    <cftry>
    <cfscript>a = [1,2];</cfscript>
    <cfset a[1.5] = 9>
    <cfreturn serializeJSON(a)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("array float index: tag in a function", shape_tag_array_float_index(), "[9,2]");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    a = [];
    a[3] = 1;
    shapeResult = serializeJSON(arrayLen(a) & ":" & a[3]);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("array gap: script at page level", shapeResult, """3:1""");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_array_gap() {
    try {
        a = [];
        a[3] = 1;
        return serializeJSON(arrayLen(a) & ":" & a[3]);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("array gap: script in a function", shape_script_array_gap(), """3:1""");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>a = [];</cfscript>
<cfset a[3] = 1>
<cfset shapeResult = serializeJSON(arrayLen(a) & ":" & a[3])>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("array gap: tag at page level", shapeResult, """3:1""");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_array_gap">
    <cftry>
    <cfscript>a = [];</cfscript>
    <cfset a[3] = 1>
    <cfreturn serializeJSON(arrayLen(a) & ":" & a[3])>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("array gap: tag in a function", shape_tag_array_gap(), """3:1""");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    a = [];
    a[2].b = 1;
    shapeResult = serializeJSON(arrayLen(a) & ":" & a[2].b);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("array member autocreate: script at page level", shapeResult, """2:1""");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_array_member_autocreate() {
    try {
        a = [];
        a[2].b = 1;
        return serializeJSON(arrayLen(a) & ":" & a[2].b);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("array member autocreate: script in a function", shape_script_array_member_autocreate(), """2:1""");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>a = [];</cfscript>
<cfset a[2].b = 1>
<cfset shapeResult = serializeJSON(arrayLen(a) & ":" & a[2].b)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("array member autocreate: tag at page level", shapeResult, """2:1""");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_array_member_autocreate">
    <cftry>
    <cfscript>a = [];</cfscript>
    <cfset a[2].b = 1>
    <cfreturn serializeJSON(arrayLen(a) & ":" & a[2].b)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("array member autocreate: tag in a function", shape_tag_array_member_autocreate(), """2:1""");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    a[2] = 5;
    shapeResult = serializeJSON(isArray(a) & ":" & isStruct(a));
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("array missing root: script at page level", shapeResult, """false:true""");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_array_missing_root() {
    try {
        a[2] = 5;
        return serializeJSON(isArray(a) & ":" & isStruct(a));
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("array missing root: script in a function", shape_script_array_missing_root(), """false:true""");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfset a[2] = 5>
<cfset shapeResult = serializeJSON(isArray(a) & ":" & isStruct(a))>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("array missing root: tag at page level", shapeResult, """false:true""");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_array_missing_root">
    <cftry>
    <cfset a[2] = 5>
    <cfreturn serializeJSON(isArray(a) & ":" & isStruct(a))>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("array missing root: tag in a function", shape_tag_array_missing_root(), """false:true""");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    a = [1,2];
    a[-1] = 5;
    shapeResult = serializeJSON(a);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("array negative: script at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_array_negative() {
    try {
        a = [1,2];
        a[-1] = 5;
        return serializeJSON(a);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("array negative: script in a function", shape_script_array_negative(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>a = [1,2];</cfscript>
<cfset a[-1] = 5>
<cfset shapeResult = serializeJSON(a)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("array negative: tag at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_array_negative">
    <cftry>
    <cfscript>a = [1,2];</cfscript>
    <cfset a[-1] = 5>
    <cfreturn serializeJSON(a)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("array negative: tag in a function", shape_tag_array_negative(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    a = [1,2];
    a["2"] = 9;
    shapeResult = serializeJSON(a);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("array str index: script at page level", shapeResult, "[1,9]");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_array_str_index() {
    try {
        a = [1,2];
        a["2"] = 9;
        return serializeJSON(a);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("array str index: script in a function", shape_script_array_str_index(), "[1,9]");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>a = [1,2];</cfscript>
<cfset a["2"] = 9>
<cfset shapeResult = serializeJSON(a)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("array str index: tag at page level", shapeResult, "[1,9]");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_array_str_index">
    <cftry>
    <cfscript>a = [1,2];</cfscript>
    <cfset a["2"] = 9>
    <cfreturn serializeJSON(a)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("array str index: tag in a function", shape_tag_array_str_index(), "[1,9]");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    a = [1,2];
    a["k"] = 9;
    shapeResult = serializeJSON(a);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("array word index: script at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_array_word_index() {
    try {
        a = [1,2];
        a["k"] = 9;
        return serializeJSON(a);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("array word index: script in a function", shape_script_array_word_index(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>a = [1,2];</cfscript>
<cfset a["k"] = 9>
<cfset shapeResult = serializeJSON(a)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("array word index: tag at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_array_word_index">
    <cftry>
    <cfscript>a = [1,2];</cfscript>
    <cfset a["k"] = 9>
    <cfreturn serializeJSON(a)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("array word index: tag in a function", shape_tag_array_word_index(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    a = [1];
    a[0] = 5;
    shapeResult = serializeJSON(a);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("array zero: script at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_array_zero() {
    try {
        a = [1];
        a[0] = 5;
        return serializeJSON(a);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("array zero: script in a function", shape_script_array_zero(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>a = [1];</cfscript>
<cfset a[0] = 5>
<cfset shapeResult = serializeJSON(a)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("array zero: tag at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_array_zero">
    <cftry>
    <cfscript>a = [1];</cfscript>
    <cfset a[0] = 5>
    <cfreturn serializeJSON(a)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("array zero: tag in a function", shape_tag_array_zero(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    s["a"]["b"] = 1;
    shapeResult = serializeJSON(s);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("bracket autocreate: script at page level", shapeResult, "{""a"":{""b"":1}}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_bracket_autocreate() {
    try {
        s["a"]["b"] = 1;
        return serializeJSON(s);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("bracket autocreate: script in a function", shape_script_bracket_autocreate(), "{""a"":{""b"":1}}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfset s["a"]["b"] = 1>
<cfset shapeResult = serializeJSON(s)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("bracket autocreate: tag at page level", shapeResult, "{""a"":{""b"":1}}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_bracket_autocreate">
    <cftry>
    <cfset s["a"]["b"] = 1>
    <cfreturn serializeJSON(s)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("bracket autocreate: tag in a function", shape_tag_bracket_autocreate(), "{""a"":{""b"":1}}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    s["a"] = 1;
    shapeResult = serializeJSON(s);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("bracket missing root: script at page level", shapeResult, "{""a"":1}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_bracket_missing_root() {
    try {
        s["a"] = 1;
        return serializeJSON(s);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("bracket missing root: script in a function", shape_script_bracket_missing_root(), "{""a"":1}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfset s["a"] = 1>
<cfset shapeResult = serializeJSON(s)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("bracket missing root: tag at page level", shapeResult, "{""a"":1}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_bracket_missing_root">
    <cftry>
    <cfset s["a"] = 1>
    <cfreturn serializeJSON(s)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("bracket missing root: tag in a function", shape_tag_bracket_missing_root(), "{""a"":1}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    s = {a:{}}; function g_call_target_script() { return s.a; };
    g_call_target_script().k = 1;
    shapeResult = serializeJSON(s);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("call target: script at page level", shapeResult, "{""A"":{""K"":1}}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_call_target() {
    try {
        s = {a:{}}; function g_call_target_fnscript() { return s.a; };
        g_call_target_fnscript().k = 1;
        return serializeJSON(s);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("call target: script in a function", shape_script_call_target(), "{""A"":{""K"":1}}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>s = {a:{}}; function g_call_target_tag() { return s.a; };</cfscript>
<cfset g_call_target_tag().k = 1>
<cfset shapeResult = serializeJSON(s)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("call target: tag at page level", shapeResult, "{""A"":{""K"":1}}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_call_target">
    <cftry>
    <cfscript>s = {a:{}}; function g_call_target_fntag() { return s.a; };</cfscript>
    <cfset g_call_target_fntag().k = 1>
    <cfreturn serializeJSON(s)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("call target: tag in a function", shape_tag_call_target(), "{""A"":{""K"":1}}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    x = y = 3;
    shapeResult = serializeJSON(x & "," & y);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("chain: script at page level", shapeResult, """3,3""");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_chain() {
    try {
        x = y = 3;
        return serializeJSON(x & "," & y);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("chain: script in a function", shape_script_chain(), """3,3""");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfset x = y = 3>
<cfset shapeResult = serializeJSON(x & "," & y)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("chain: tag at page level", shapeResult, """3,3""");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_chain">
    <cftry>
    <cfset x = y = 3>
    <cfreturn serializeJSON(x & "," & y)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("chain: tag in a function", shape_tag_chain(), """3,3""");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    s = {n:1};
    s.n &= 2;
    shapeResult = serializeJSON(s);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("compound concat number: script at page level", shapeResult, "{""N"":""12""}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_compound_concat_number() {
    try {
        s = {n:1};
        s.n &= 2;
        return serializeJSON(s);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("compound concat number: script in a function", shape_script_compound_concat_number(), "{""N"":""12""}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>s = {n:1};</cfscript>
<cfset s.n &= 2>
<cfset shapeResult = serializeJSON(s)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("compound concat number: tag at page level", shapeResult, "{""N"":""12""}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_compound_concat_number">
    <cftry>
    <cfscript>s = {n:1};</cfscript>
    <cfset s.n &= 2>
    <cfreturn serializeJSON(s)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("compound concat number: tag in a function", shape_tag_compound_concat_number(), "{""N"":""12""}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    s.a.b += 1;
    shapeResult = serializeJSON(s);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("compound deep missing: script at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_compound_deep_missing() {
    try {
        s.a.b += 1;
        return serializeJSON(s);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("compound deep missing: script in a function", shape_script_compound_deep_missing(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfset s.a.b += 1>
<cfset shapeResult = serializeJSON(s)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("compound deep missing: tag at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_compound_deep_missing">
    <cftry>
    <cfset s.a.b += 1>
    <cfreturn serializeJSON(s)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("compound deep missing: tag in a function", shape_tag_compound_deep_missing(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    a = [];
    a[2] += 1;
    shapeResult = serializeJSON(arrayLen(a));
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("compound element gap: script at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_compound_element_gap() {
    try {
        a = [];
        a[2] += 1;
        return serializeJSON(arrayLen(a));
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("compound element gap: script in a function", shape_script_compound_element_gap(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>a = [];</cfscript>
<cfset a[2] += 1>
<cfset shapeResult = serializeJSON(arrayLen(a))>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("compound element gap: tag at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_compound_element_gap">
    <cftry>
    <cfscript>a = [];</cfscript>
    <cfset a[2] += 1>
    <cfreturn serializeJSON(arrayLen(a))>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("compound element gap: tag in a function", shape_tag_compound_element_gap(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    s = {};
    s.n += 1;
    shapeResult = serializeJSON(s);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("compound missing member: script at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_compound_missing_member() {
    try {
        s = {};
        s.n += 1;
        return serializeJSON(s);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("compound missing member: script in a function", shape_script_compound_missing_member(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>s = {};</cfscript>
<cfset s.n += 1>
<cfset shapeResult = serializeJSON(s)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("compound missing member: tag at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_compound_missing_member">
    <cftry>
    <cfscript>s = {};</cfscript>
    <cfset s.n += 1>
    <cfreturn serializeJSON(s)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("compound missing member: tag in a function", shape_tag_compound_missing_member(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    s = {n:"q"};
    s.n += 1;
    shapeResult = serializeJSON(s);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("compound nonnumeric: script at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_compound_nonnumeric() {
    try {
        s = {n:"q"};
        s.n += 1;
        return serializeJSON(s);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("compound nonnumeric: script in a function", shape_script_compound_nonnumeric(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>s = {n:"q"};</cfscript>
<cfset s.n += 1>
<cfset shapeResult = serializeJSON(s)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("compound nonnumeric: tag at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_compound_nonnumeric">
    <cftry>
    <cfscript>s = {n:"q"};</cfscript>
    <cfset s.n += 1>
    <cfreturn serializeJSON(s)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("compound nonnumeric: tag in a function", shape_tag_compound_nonnumeric(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    a = [1]; s = {a: a};
    s.a[2] = 2;
    shapeResult = serializeJSON(arrayLen(a));
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("copy semantics: script at page level", shapeResult, "2");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_copy_semantics() {
    try {
        a = [1]; s = {a: a};
        s.a[2] = 2;
        return serializeJSON(arrayLen(a));
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("copy semantics: script in a function", shape_script_copy_semantics(), "2");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>a = [1]; s = {a: a};</cfscript>
<cfset s.a[2] = 2>
<cfset shapeResult = serializeJSON(arrayLen(a))>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("copy semantics: tag at page level", shapeResult, "2");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_copy_semantics">
    <cftry>
    <cfscript>a = [1]; s = {a: a};</cfscript>
    <cfset s.a[2] = 2>
    <cfreturn serializeJSON(arrayLen(a))>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("copy semantics: tag in a function", shape_tag_copy_semantics(), "2");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    s.a.b.c = 1;
    shapeResult = serializeJSON(s);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("dotted autocreate: script at page level", shapeResult, "{""A"":{""B"":{""C"":1}}}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_dotted_autocreate() {
    try {
        s.a.b.c = 1;
        return serializeJSON(s);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("dotted autocreate: script in a function", shape_script_dotted_autocreate(), "{""A"":{""B"":{""C"":1}}}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfset s.a.b.c = 1>
<cfset shapeResult = serializeJSON(s)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("dotted autocreate: tag at page level", shapeResult, "{""A"":{""B"":{""C"":1}}}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_dotted_autocreate">
    <cftry>
    <cfset s.a.b.c = 1>
    <cfreturn serializeJSON(s)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("dotted autocreate: tag in a function", shape_tag_dotted_autocreate(), "{""A"":{""B"":{""C"":1}}}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    n = "dyn";
    "#n#_1" = 4;
    shapeResult = serializeJSON(dyn_1);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("dynamic lhs: script at page level", shapeResult, "4");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_dynamic_lhs() {
    try {
        n = "dyn";
        "#n#_1" = 4;
        return serializeJSON(dyn_1);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("dynamic lhs: script in a function", shape_script_dynamic_lhs(), "4");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>n = "dyn";</cfscript>
<cfset "#n#_1" = 4>
<cfset shapeResult = serializeJSON(dyn_1)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("dynamic lhs: tag at page level", shapeResult, "4");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_dynamic_lhs">
    <cftry>
    <cfscript>n = "dyn";</cfscript>
    <cfset "#n#_1" = 4>
    <cfreturn serializeJSON(dyn_1)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("dynamic lhs: tag in a function", shape_tag_dynamic_lhs(), "4");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    a = [1,2];
    a[2]++;
    shapeResult = serializeJSON(a);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("incr element: script at page level", shapeResult, "[1,3]");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_incr_element() {
    try {
        a = [1,2];
        a[2]++;
        return serializeJSON(a);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("incr element: script in a function", shape_script_incr_element(), "[1,3]");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>a = [1,2];</cfscript>
<cfset a[2]++>
<cfset shapeResult = serializeJSON(a)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("incr element: tag at page level", shapeResult, "[1,3]");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_incr_element">
    <cftry>
    <cfscript>a = [1,2];</cfscript>
    <cfset a[2]++>
    <cfreturn serializeJSON(a)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("incr element: tag in a function", shape_tag_incr_element(), "[1,3]");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    s = {n:1};
    s.n++;
    shapeResult = serializeJSON(s);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("incr member: script at page level", shapeResult, "{""N"":2}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_incr_member() {
    try {
        s = {n:1};
        s.n++;
        return serializeJSON(s);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("incr member: script in a function", shape_script_incr_member(), "{""N"":2}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>s = {n:1};</cfscript>
<cfset s.n++>
<cfset shapeResult = serializeJSON(s)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("incr member: tag at page level", shapeResult, "{""N"":2}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_incr_member">
    <cftry>
    <cfscript>s = {n:1};</cfscript>
    <cfset s.n++>
    <cfreturn serializeJSON(s)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("incr member: tag in a function", shape_tag_incr_member(), "{""N"":2}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    s = {};
    s.n++;
    shapeResult = serializeJSON(s);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("incr missing member: script at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_incr_missing_member() {
    try {
        s = {};
        s.n++;
        return serializeJSON(s);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("incr missing member: script in a function", shape_script_incr_missing_member(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>s = {};</cfscript>
<cfset s.n++>
<cfset shapeResult = serializeJSON(s)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("incr missing member: tag at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_incr_missing_member">
    <cftry>
    <cfscript>s = {};</cfscript>
    <cfset s.n++>
    <cfreturn serializeJSON(s)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("incr missing member: tag in a function", shape_tag_incr_missing_member(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    s = {};
    s["a.b"] = 1;
    shapeResult = serializeJSON(s);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("literal key dotted: script at page level", shapeResult, "{""a.b"":1}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_literal_key_dotted() {
    try {
        s = {};
        s["a.b"] = 1;
        return serializeJSON(s);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("literal key dotted: script in a function", shape_script_literal_key_dotted(), "{""a.b"":1}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>s = {};</cfscript>
<cfset s["a.b"] = 1>
<cfset shapeResult = serializeJSON(s)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("literal key dotted: tag at page level", shapeResult, "{""a.b"":1}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_literal_key_dotted">
    <cftry>
    <cfscript>s = {};</cfscript>
    <cfset s["a.b"] = 1>
    <cfreturn serializeJSON(s)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("literal key dotted: tag in a function", shape_tag_literal_key_dotted(), "{""a.b"":1}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    x = 7;
    x %= 4;
    shapeResult = serializeJSON(x);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("mod compound: script at page level", shapeResult, "3");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_mod_compound() {
    try {
        x = 7;
        x %= 4;
        return serializeJSON(x);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("mod compound: script in a function", shape_script_mod_compound(), "3");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>x = 7;</cfscript>
<cfset x %= 4>
<cfset shapeResult = serializeJSON(x)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("mod compound: tag at page level", shapeResult, "3");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_mod_compound">
    <cftry>
    <cfscript>x = 7;</cfscript>
    <cfset x %= 4>
    <cfreturn serializeJSON(x)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("mod compound: tag in a function", shape_tag_mod_compound(), "3");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    a = [1,2,3];
    a[2] = javaCast("null","");
    shapeResult = serializeJSON(arrayLen(a) & ":" & arrayIsDefined(a,2));
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("null element: script at page level", shapeResult, """3:false""");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_null_element() {
    try {
        a = [1,2,3];
        a[2] = javaCast("null","");
        return serializeJSON(arrayLen(a) & ":" & arrayIsDefined(a,2));
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("null element: script in a function", shape_script_null_element(), """3:false""");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>a = [1,2,3];</cfscript>
<cfset a[2] = javaCast("null","")>
<cfset shapeResult = serializeJSON(arrayLen(a) & ":" & arrayIsDefined(a,2))>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("null element: tag at page level", shapeResult, """3:false""");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_null_element">
    <cftry>
    <cfscript>a = [1,2,3];</cfscript>
    <cfset a[2] = javaCast("null","")>
    <cfreturn serializeJSON(arrayLen(a) & ":" & arrayIsDefined(a,2))>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("null element: tag in a function", shape_tag_null_element(), """3:false""");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    s = {a:1};
    s.a = javaCast("null","");
    shapeResult = serializeJSON(structKeyExists(s,"a") & ":" & structCount(s));
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("null member: script at page level", shapeResult, """false:1""");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_null_member() {
    try {
        s = {a:1};
        s.a = javaCast("null","");
        return serializeJSON(structKeyExists(s,"a") & ":" & structCount(s));
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("null member: script in a function", shape_script_null_member(), """false:1""");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>s = {a:1};</cfscript>
<cfset s.a = javaCast("null","")>
<cfset shapeResult = serializeJSON(structKeyExists(s,"a") & ":" & structCount(s))>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("null member: tag at page level", shapeResult, """false:1""");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_null_member">
    <cftry>
    <cfscript>s = {a:1};</cfscript>
    <cfset s.a = javaCast("null","")>
    <cfreturn serializeJSON(structKeyExists(s,"a") & ":" & structCount(s))>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("null member: tag in a function", shape_tag_null_member(), """false:1""");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    s = {};
    s.z = javaCast("null","");
    shapeResult = serializeJSON(structCount(s));
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("null new member: script at page level", shapeResult, "1");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_null_new_member() {
    try {
        s = {};
        s.z = javaCast("null","");
        return serializeJSON(structCount(s));
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("null new member: script in a function", shape_script_null_new_member(), "1");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>s = {};</cfscript>
<cfset s.z = javaCast("null","")>
<cfset shapeResult = serializeJSON(structCount(s))>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("null new member: tag at page level", shapeResult, "1");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_null_new_member">
    <cftry>
    <cfscript>s = {};</cfscript>
    <cfset s.z = javaCast("null","")>
    <cfreturn serializeJSON(structCount(s))>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("null new member: tag in a function", shape_tag_null_new_member(), "1");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    x = 1;
    x = javaCast("null","");
    shapeResult = serializeJSON(isNull(x));
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("null whole: script at page level", shapeResult, "true");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_null_whole() {
    try {
        x = 1;
        x = javaCast("null","");
        return serializeJSON(isNull(x));
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("null whole: script in a function", shape_script_null_whole(), "true");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>x = 1;</cfscript>
<cfset x = javaCast("null","")>
<cfset shapeResult = serializeJSON(isNull(x))>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("null whole: tag at page level", shapeResult, "true");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_null_whole">
    <cftry>
    <cfscript>x = 1;</cfscript>
    <cfset x = javaCast("null","")>
    <cfreturn serializeJSON(isNull(x))>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("null whole: tag in a function", shape_tag_null_whole(), "true");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    x = 1;
    shapeResult = serializeJSON(x);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("plain: script at page level", shapeResult, "1");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_plain() {
    try {
        x = 1;
        return serializeJSON(x);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("plain: script in a function", shape_script_plain(), "1");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfset x = 1>
<cfset shapeResult = serializeJSON(x)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("plain: tag at page level", shapeResult, "1");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_plain">
    <cftry>
    <cfset x = 1>
    <cfreturn serializeJSON(x)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("plain: tag in a function", shape_tag_plain(), "1");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    q = queryNew("c","integer",[[1],[2]]);
    q.c[2] = 7;
    shapeResult = serializeJSON(q.c[2]);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("query cell: script at page level", shapeResult, "7");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_query_cell() {
    try {
        q = queryNew("c","integer",[[1],[2]]);
        q.c[2] = 7;
        return serializeJSON(q.c[2]);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("query cell: script in a function", shape_script_query_cell(), "7");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>q = queryNew("c","integer",[[1],[2]]);</cfscript>
<cfset q.c[2] = 7>
<cfset shapeResult = serializeJSON(q.c[2])>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("query cell: tag at page level", shapeResult, "7");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_query_cell">
    <cftry>
    <cfscript>q = queryNew("c","integer",[[1],[2]]);</cfscript>
    <cfset q.c[2] = 7>
    <cfreturn serializeJSON(q.c[2])>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("query cell: tag in a function", shape_tag_query_cell(), "7");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    q = queryNew("c","integer",[[1],[2]]);
    q["c"][2] = 7;
    shapeResult = serializeJSON(q.c[2]);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("query cell bracket: script at page level", shapeResult, "7");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_query_cell_bracket() {
    try {
        q = queryNew("c","integer",[[1],[2]]);
        q["c"][2] = 7;
        return serializeJSON(q.c[2]);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("query cell bracket: script in a function", shape_script_query_cell_bracket(), "7");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>q = queryNew("c","integer",[[1],[2]]);</cfscript>
<cfset q["c"][2] = 7>
<cfset shapeResult = serializeJSON(q.c[2])>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("query cell bracket: tag at page level", shapeResult, "7");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_query_cell_bracket">
    <cftry>
    <cfscript>q = queryNew("c","integer",[[1],[2]]);</cfscript>
    <cfset q["c"][2] = 7>
    <cfreturn serializeJSON(q.c[2])>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("query cell bracket: tag in a function", shape_tag_query_cell_bracket(), "7");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    q = queryNew("c","integer",[[1],[2]]);
    q.c = 7;
    shapeResult = serializeJSON(q.c[1] & "," & q.c[2]);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("query col assign: script at page level", shapeResult, """7,2""");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_query_col_assign() {
    try {
        q = queryNew("c","integer",[[1],[2]]);
        q.c = 7;
        return serializeJSON(q.c[1] & "," & q.c[2]);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("query col assign: script in a function", shape_script_query_col_assign(), """7,2""");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>q = queryNew("c","integer",[[1],[2]]);</cfscript>
<cfset q.c = 7>
<cfset shapeResult = serializeJSON(q.c[1] & "," & q.c[2])>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("query col assign: tag at page level", shapeResult, """7,2""");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_query_col_assign">
    <cftry>
    <cfscript>q = queryNew("c","integer",[[1],[2]]);</cfscript>
    <cfset q.c = 7>
    <cfreturn serializeJSON(q.c[1] & "," & q.c[2])>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("query col assign: tag in a function", shape_tag_query_col_assign(), """7,2""");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    q = queryNew("c","integer",[[1]]);
    q.d[1] = 7;
    shapeResult = serializeJSON(q.columnList);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("query new col: script at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_query_new_col() {
    try {
        q = queryNew("c","integer",[[1]]);
        q.d[1] = 7;
        return serializeJSON(q.columnList);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("query new col: script in a function", shape_script_query_new_col(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>q = queryNew("c","integer",[[1]]);</cfscript>
<cfset q.d[1] = 7>
<cfset shapeResult = serializeJSON(q.columnList)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("query new col: tag at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_query_new_col">
    <cftry>
    <cfscript>q = queryNew("c","integer",[[1]]);</cfscript>
    <cfset q.d[1] = 7>
    <cfreturn serializeJSON(q.columnList)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("query new col: tag in a function", shape_tag_query_new_col(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    q = queryNew("c","integer",[[1]]);
    q.c[3] = 7;
    shapeResult = serializeJSON(q.recordCount);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("query past end: script at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_query_past_end() {
    try {
        q = queryNew("c","integer",[[1]]);
        q.c[3] = 7;
        return serializeJSON(q.recordCount);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("query past end: script in a function", shape_script_query_past_end(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>q = queryNew("c","integer",[[1]]);</cfscript>
<cfset q.c[3] = 7>
<cfset shapeResult = serializeJSON(q.recordCount)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("query past end: tag at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_query_past_end">
    <cftry>
    <cfscript>q = queryNew("c","integer",[[1]]);</cfscript>
    <cfset q.c[3] = 7>
    <cfreturn serializeJSON(q.recordCount)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("query past end: tag in a function", shape_tag_query_past_end(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    "z.w" = 1;
    shapeResult = serializeJSON(z);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("quoted lhs: script at page level", shapeResult, "{""w"":1}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_quoted_lhs() {
    try {
        "z.w" = 1;
        return serializeJSON(z);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("quoted lhs: script in a function", shape_script_quoted_lhs(), "{""w"":1}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfset "z.w" = 1>
<cfset shapeResult = serializeJSON(z)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("quoted lhs: tag at page level", shapeResult, "{""w"":1}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_quoted_lhs">
    <cftry>
    <cfset "z.w" = 1>
    <cfreturn serializeJSON(z)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("quoted lhs: tag in a function", shape_tag_quoted_lhs(), "{""w"":1}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    url.q = 1;
    shapeResult = serializeJSON(url.q);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("reassign scope name: script at page level", shapeResult, "1");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_reassign_scope_name() {
    try {
        url.q = 1;
        return serializeJSON(url.q);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("reassign scope name: script in a function", shape_script_reassign_scope_name(), "1");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfset url.q = 1>
<cfset shapeResult = serializeJSON(url.q)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("reassign scope name: tag at page level", shapeResult, "1");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_reassign_scope_name">
    <cftry>
    <cfset url.q = 1>
    <cfreturn serializeJSON(url.q)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("reassign scope name: tag in a function", shape_tag_reassign_scope_name(), "1");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    request.r.s = 1;
    shapeResult = serializeJSON(request.r);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("request scope: script at page level", shapeResult, "{""S"":1}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_request_scope() {
    try {
        request.r.s = 1;
        return serializeJSON(request.r);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("request scope: script in a function", shape_script_request_scope(), "{""S"":1}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfset request.r.s = 1>
<cfset shapeResult = serializeJSON(request.r)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("request scope: tag at page level", shapeResult, "{""S"":1}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_request_scope">
    <cftry>
    <cfset request.r.s = 1>
    <cfreturn serializeJSON(request.r)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("request scope: tag in a function", shape_tag_request_scope(), "{""S"":1}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    variables["v w"] = 1;
    shapeResult = serializeJSON(variables["v w"]);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("scope bracket: script at page level", shapeResult, "1");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_scope_bracket() {
    try {
        variables["v w"] = 1;
        return serializeJSON(variables["v w"]);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("scope bracket: script in a function", shape_script_scope_bracket(), "1");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfset variables["v w"] = 1>
<cfset shapeResult = serializeJSON(variables["v w"])>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("scope bracket: tag at page level", shapeResult, "1");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_scope_bracket">
    <cftry>
    <cfset variables["v w"] = 1>
    <cfreturn serializeJSON(variables["v w"])>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("scope bracket: tag in a function", shape_tag_scope_bracket(), "1");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    variables.v = 1;
    shapeResult = serializeJSON(v);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("scope explicit: script at page level", shapeResult, "1");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_scope_explicit() {
    try {
        variables.v = 1;
        return serializeJSON(v);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("scope explicit: script in a function", shape_script_scope_explicit(), "1");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfset variables.v = 1>
<cfset shapeResult = serializeJSON(v)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("scope explicit: tag at page level", shapeResult, "1");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_scope_explicit">
    <cftry>
    <cfset variables.v = 1>
    <cfreturn serializeJSON(v)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("scope explicit: tag in a function", shape_tag_scope_explicit(), "1");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    a = [1,2,3]; i = 1;
    a[i++] += i++;
    shapeResult = serializeJSON(serializeJSON(a) & ":" & i);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("side effect index: script at page level", shapeResult, """[3,2,3]:3""");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_side_effect_index() {
    try {
        a = [1,2,3]; i = 1;
        a[i++] += i++;
        return serializeJSON(serializeJSON(a) & ":" & i);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("side effect index: script in a function", shape_script_side_effect_index(), """[3,2,3]:3""");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>a = [1,2,3]; i = 1;</cfscript>
<cfset a[i++] += i++>
<cfset shapeResult = serializeJSON(serializeJSON(a) & ":" & i)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("side effect index: tag at page level", shapeResult, """[3,2,3]:3""");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_side_effect_index">
    <cftry>
    <cfscript>a = [1,2,3]; i = 1;</cfscript>
    <cfset a[i++] += i++>
    <cfreturn serializeJSON(serializeJSON(a) & ":" & i)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("side effect index: tag in a function", shape_tag_side_effect_index(), """[3,2,3]:3""");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    x = "abc";
    x[1] = "z";
    shapeResult = serializeJSON(x);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("simple index: script at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_simple_index() {
    try {
        x = "abc";
        x[1] = "z";
        return serializeJSON(x);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("simple index: script in a function", shape_script_simple_index(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>x = "abc";</cfscript>
<cfset x[1] = "z">
<cfset shapeResult = serializeJSON(x)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("simple index: tag at page level", shapeResult, "ERR");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_simple_index">
    <cftry>
    <cfscript>x = "abc";</cfscript>
    <cfset x[1] = "z">
    <cfreturn serializeJSON(x)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("simple index: tag in a function", shape_tag_simple_index(), "ERR");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    s = {};
    s.list[2] = 1;
    shapeResult = serializeJSON(isArray(s.list) & ":" & isStruct(s.list));
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("struct array autocreate: script at page level", shapeResult, """false:true""");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_struct_array_autocreate() {
    try {
        s = {};
        s.list[2] = 1;
        return serializeJSON(isArray(s.list) & ":" & isStruct(s.list));
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("struct array autocreate: script in a function", shape_script_struct_array_autocreate(), """false:true""");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>s = {};</cfscript>
<cfset s.list[2] = 1>
<cfset shapeResult = serializeJSON(isArray(s.list) & ":" & isStruct(s.list))>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("struct array autocreate: tag at page level", shapeResult, """false:true""");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_struct_array_autocreate">
    <cftry>
    <cfscript>s = {};</cfscript>
    <cfset s.list[2] = 1>
    <cfreturn serializeJSON(isArray(s.list) & ":" & isStruct(s.list))>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("struct array autocreate: tag in a function", shape_tag_struct_array_autocreate(), """false:true""");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cfscript>
try {
    s = {};
    s[1] = 2;
    shapeResult = serializeJSON(s);
} catch (any e) {}
</cfscript>
<cfscript>shapeCheck("struct numeric key: script at page level", shapeResult, "{""1"":2}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cfscript>
function shape_script_struct_numeric_key() {
    try {
        s = {};
        s[1] = 2;
        return serializeJSON(s);
    } catch (any e) { return "ERR"; }
}
</cfscript>
<cfscript>shapeCheck("struct numeric key: script in a function", shape_script_struct_numeric_key(), "{""1"":2}");</cfscript>

<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r"); shapeResult = "ERR";</cfscript>
<cftry>
<cfscript>s = {};</cfscript>
<cfset s[1] = 2>
<cfset shapeResult = serializeJSON(s)>
<cfcatch></cfcatch></cftry>
<cfscript>shapeCheck("struct numeric key: tag at page level", shapeResult, "{""1"":2}");</cfscript>
<cfscript>for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");</cfscript>
<cffunction name="shape_tag_struct_numeric_key">
    <cftry>
    <cfscript>s = {};</cfscript>
    <cfset s[1] = 2>
    <cfreturn serializeJSON(s)>
    <cfcatch><cfreturn "ERR"></cfcatch>
    </cftry>
</cffunction>
<cfscript>shapeCheck("struct numeric key: tag in a function", shape_tag_struct_numeric_key(), "{""1"":2}");</cfscript>

<cfscript>
for (shapeName in ["x","y","s","a","q","i","z","v","v w","n","dyn_1","g"]) { structDelete(variables, shapeName); } structClear(url); structDelete(request, "r");
suiteEnd();
</cfscript>
