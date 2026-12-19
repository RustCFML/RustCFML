<cfscript>
// Position-based string BIFs on ASCII and BMP-only text (the common case) must
// not slow down now that strings count UTF-16 code units. Prints
// `label=milliseconds`; run it through ab.sh. The `wide_*` scenarios use a
// string with astral characters (they pay for unit translation by design).
function t(label, fn) {
  var s = getTickCount();
  fn();
  writeOutput(label & "=" & (getTickCount() - s) & chr(10));
}
ascii = repeatString("The quick brown fox jumps over the lazy dog. ", 4);     // 180 chars
asciiLong = repeatString("The quick brown fox jumps over the lazy dog. ", 4000); // 180k chars
bmp = repeatString("Caf" & chr(233) & " na" & chr(239) & "ve " & chr(8364) & "uro ", 20);
bmpLong = repeatString("Caf" & chr(233) & " na" & chr(239) & "ve " & chr(8364) & "uro ", 8000);
wide = repeatString("ab" & charsetEncode(binaryDecode("F09F9880","hex"),"utf-8") & "cd ", 20);

n = 300000;
t("len_ascii", function(){ for (var i = 1; i <= n; i++) len(ascii); });
t("len_bmp", function(){ for (var i = 1; i <= n; i++) len(bmp); });
t("len_asciiLong", function(){ for (var i = 1; i <= 2000; i++) len(asciiLong); });
t("len_bmpLong", function(){ for (var i = 1; i <= 2000; i++) len(bmpLong); });
t("mid_ascii", function(){ for (var i = 1; i <= n; i++) mid(ascii, 50, 20); });
t("mid_bmp", function(){ for (var i = 1; i <= n; i++) mid(bmp, 50, 20); });
t("left_right_ascii", function(){ for (var i = 1; i <= n; i++) { left(ascii, 20); right(ascii, 20); } });
t("left_right_bmp", function(){ for (var i = 1; i <= n; i++) { left(bmp, 20); right(bmp, 20); } });
t("find_ascii", function(){ for (var i = 1; i <= n; i++) find("lazy", ascii); });
t("find_bmp", function(){ for (var i = 1; i <= n; i++) find("euro", bmp); });
t("findNoCase_ascii", function(){ for (var i = 1; i <= n; i++) findNoCase("LAZY", ascii); });
t("reFind_ascii", function(){ for (var i = 1; i <= n; i++) reFind("la[zy]+", ascii); });
t("reFind_bmp", function(){ for (var i = 1; i <= n; i++) reFind("eu[rR]o", bmp); });
t("asc_chr", function(){ for (var i = 1; i <= n; i++) chr(asc(mid(ascii, (i % 100) + 1, 1))); });
t("concat_ascii", function(){ for (var i = 1; i <= n; i++) { var x = ascii & "tail"; } });
t("concat_bmp", function(){ for (var i = 1; i <= n; i++) { var x = bmp & "tail"; } });
t("scan_mid_asciiLong", function(){ for (var i = 1; i <= 20000; i++) mid(asciiLong, i * 7, 1); });
t("scan_mid_bmpLong", function(){ for (var i = 1; i <= 20000; i++) mid(bmpLong, i * 7, 1); });
t("json_ascii", function(){ for (var i = 1; i <= 100000; i++) serializeJSON(ascii); });
t("json_bmp", function(){ for (var i = 1; i <= 100000; i++) serializeJSON(bmp); });
t("wide_len", function(){ for (var i = 1; i <= n; i++) len(wide); });
t("wide_mid", function(){ for (var i = 1; i <= n; i++) mid(wide, 50, 20); });
t("wide_find", function(){ for (var i = 1; i <= 100000; i++) find("cd", wide, 100); });

// --- Scenarios for a per-string encoding class (literals, concat, long strings) ---
// Strings built only from literals and `&` (the class is known with no scan).
t("built_from_literals_len", function(){ for (var i = 1; i <= n; i++) { var x = "alpha" & "-" & "beta" & i; len(x); } });
t("built_from_literals_mid", function(){ for (var i = 1; i <= n; i++) { var x = "alpha" & "-" & "beta" & i; mid(x, 3, 4); } });
// A fresh long string per call: `len` cannot reuse a per-string answer unless the
// class travels with the value.
t("fresh_long_len_ascii", function(){ for (var i = 1; i <= 3000; i++) len(asciiLong & i); });
t("fresh_long_len_bmp", function(){ for (var i = 1; i <= 3000; i++) len(bmpLong & i); });
// Scan loops over a long ASCII string: len() in the loop condition and mid(s,i,1).
mid20k = left(asciiLong, 20000);
t("scan_loop_len_mid_ascii", function(){
  var c = 0;
  for (var r = 1; r <= 3; r++) for (var i = 1; i <= len(mid20k); i++) { if (mid(mid20k, i, 1) == "q") c++; }
});
t("scan_loop_len_only_ascii", function(){ for (var r = 1; r <= 3; r++) for (var i = 1; i <= len(asciiLong); i++) { if (i > 20000) break; } });
t("find_from_ascii_long", function(){ for (var i = 1; i <= 20000; i++) find("lazy", asciiLong, i * 5); });
t("trim_lcase_chain", function(){ for (var i = 1; i <= n; i++) len(lCase(trim(ascii))); });
</cfscript>
