<cfscript>
// Builtins micro-benchmark: arraySort, left/right/mid, removeDuplicates,
// listRemoveDuplicates, listSort, structToSorted.
//
// Prints one `label=milliseconds` line per scenario. Run it through
// bench/builtins/ab.sh, which interleaves two binaries and reports the noise
// floor; a single run of this file means little on its own.
//
// Sizes: each function is exercised at LOW (0-10 elements, many repetitions —
// the per-call overhead), EXPECTED (100-1,000 elements) and HIGH (10k-50k) so a
// change that helps one end cannot hide a regression at the other. Data is
// deterministic ((i * 7919) % k), never random, so every leg sorts the same
// input. Repetition counts keep each scenario above ~50 ms; a shorter one
// measures the clock, not the function. Scenarios marked "control" call a path
// this change does NOT touch — they should show no delta.
function t(label, fn) {
  var s = getTickCount();
  fn();
  writeOutput(label & "=" & (getTickCount() - s) & chr(10));
}
// data builders: ~50% duplicates, mixed case
function mkArr(n) {
  var a = [];
  for (var i = 1; i <= n; i++) a.append( "Item" & ((i * 7919) % max(1, int(n/2))) & (i % 3 == 0 ? "X" : "x") );
  return a;
}
function mkNumList(n) {
  var a = [];
  for (var i = 1; i <= n; i++) a.append( (i * 7919) % 10007 );
  return a.toList();
}
function mkTextList(n) { return mkArr(n).toList(); }

// ---------- removeDuplicates (array member) + listRemoveDuplicates ----------
// low
a1=mkArr(1); a2=mkArr(2); a10=mkArr(10); a100=mkArr(100); a1k=mkArr(1000); a10k=mkArr(10000); a50k=mkArr(50000);
t("arrDedup_1_x200k",    function(){ for (var r=1;r<=200000;r++) a1.removeDuplicates(); });
t("arrDedup_2_x200k",    function(){ for (var r=1;r<=200000;r++) a2.removeDuplicates(); });
t("arrDedup_10_x50k",    function(){ for (var r=1;r<=50000;r++)  a10.removeDuplicates(); });
t("arrDedup_100_x5k",    function(){ for (var r=1;r<=5000;r++)   a100.removeDuplicates(); });
t("arrDedup_1k_x100",    function(){ for (var r=1;r<=100;r++)    a1k.removeDuplicates(); });
t("arrDedup_10k_x3",     function(){ for (var r=1;r<=3;r++)      a10k.removeDuplicates(); });
t("arrDedup_50k_x1",     function(){ a50k.removeDuplicates(); });
l1=mkTextList(1); l10=mkTextList(10); l100=mkTextList(100); l1k=mkTextList(1000); l10k=mkTextList(10000); l50k=mkTextList(50000);
t("listDedup_1_x200k",   function(){ for (var r=1;r<=200000;r++) listRemoveDuplicates(l1); });
t("listDedup_10_x50k",   function(){ for (var r=1;r<=50000;r++)  listRemoveDuplicates(l10); });
t("listDedup_100_x5k",   function(){ for (var r=1;r<=5000;r++)   listRemoveDuplicates(l100); });
t("listDedup_1k_x100",   function(){ for (var r=1;r<=100;r++)    listRemoveDuplicates(l1k); });
t("listDedup_10k_x3",    function(){ for (var r=1;r<=3;r++)      listRemoveDuplicates(l10k); });
t("listDedup_50k_x1",    function(){ listRemoveDuplicates(l50k); });
t("listDedupNoCase_1k_x100", function(){ for (var r=1;r<=100;r++) listRemoveDuplicates(l1k, ",", true); });

// ---------- listSort ----------
n1=mkNumList(1); n10=mkNumList(10); n100=mkNumList(100); n1k=mkNumList(1000); n50k=mkNumList(50000);
t("listSortNum_1_x200k",   function(){ for (var r=1;r<=200000;r++) listSort(n1,"numeric"); });
t("listSortNum_10_x50k",   function(){ for (var r=1;r<=50000;r++)  listSort(n10,"numeric"); });
t("listSortNum_100_x5k",   function(){ for (var r=1;r<=5000;r++)   listSort(n100,"numeric"); });
t("listSortNum_1k_x300",   function(){ for (var r=1;r<=300;r++)    listSort(n1k,"numeric"); });
t("listSortNum_50k_x3",    function(){ for (var r=1;r<=3;r++)      listSort(n50k,"numeric"); });
t("listSortNoCase_1_x200k",function(){ for (var r=1;r<=200000;r++) listSort(l1,"textnocase"); });
t("listSortNoCase_10_x50k",function(){ for (var r=1;r<=50000;r++)  listSort(l10,"textnocase"); });
t("listSortNoCase_100_x5k",function(){ for (var r=1;r<=5000;r++)   listSort(l100,"textnocase"); });
t("listSortNoCase_1k_x300",function(){ for (var r=1;r<=300;r++)    listSort(l1k,"textnocase"); });
t("listSortNoCase_50k_x3", function(){ for (var r=1;r<=3;r++)      listSort(l50k,"textnocase"); });
// control: case-sensitive text listSort is not changed by this PR
t("listSortText_1k_x300",  function(){ for (var r=1;r<=300;r++)    listSort(l1k,"text"); });

// ---------- structToSorted textnocase ----------
function mkStruct(n){ var s={}; for (var i=1;i<=n;i++) s["Key" & ((i*7919)%(n*2+1)) & (i%2?"a":"A")]=i; return s; }
s1=mkStruct(1); s10=mkStruct(10); s100=mkStruct(100); s1k=mkStruct(1000); s20k=mkStruct(20000);
t("structSorted_1_x100k",   function(){ for (var r=1;r<=100000;r++) structToSorted(s1,"textnocase"); });
t("structSorted_10_x50k",   function(){ for (var r=1;r<=50000;r++)  structToSorted(s10,"textnocase"); });
t("structSorted_100_x5k",   function(){ for (var r=1;r<=5000;r++)   structToSorted(s100,"textnocase"); });
t("structSorted_1k_x200",   function(){ for (var r=1;r<=200;r++)    structToSorted(s1k,"textnocase"); });
t("structSorted_20k_x3",    function(){ for (var r=1;r<=3;r++)      structToSorted(s20k,"textnocase"); });

// ---------- arraySort, left/right on a long string, small strings ----------
function mkSortArr(n, kind) {
  var a = [];
  for (var i = 1; i <= n; i++) {
    if (kind == "num") a.append( (i * 7919) % 10007 );
    else a.append( "Item" & ((i * 7919) % 10007) & (i % 2 ? "x" : "X") );
  }
  return a;
}
big = repeatString("abcdefghij", 100000); // 1 MB
// large sorts
t("sort_text_50k",     function(){ var a = mkSortArr(50000, "str"); arraySort(a, "text"); });
t("sort_nocase_50k",   function(){ var a = mkSortArr(50000, "str"); arraySort(a, "textnocase"); });
t("sort_numeric_50k",  function(){ var a = mkSortArr(50000, "num"); arraySort(a, "numeric"); });
// mid sizes
t("sort_numeric_100x2000", function(){ for (var r=1;r<=2000;r++){ var a = mkSortArr(100,"num"); arraySort(a,"numeric"); } });
// control: the array build alone (no sort) — must show no delta
t("mk_only_100x2000",      function(){ for (var r=1;r<=2000;r++){ var a = mkSortArr(100,"num"); } });
// tiny arrays: the case that may be slightly slower
t("sort_0_x200k",      function(){ var a=[]; for (var r=1;r<=200000;r++){ arraySort(a,"text"); } });
t("sort_1_x200k",      function(){ var a=[5]; for (var r=1;r<=200000;r++){ arraySort(a,"numeric"); } });
t("sort_2_x200k",      function(){ for (var r=1;r<=200000;r++){ var a=["b","a"]; arraySort(a,"textnocase"); } });
// left/right on a 1 MB string
t("left_big_x20k",     function(){ for (var r=1;r<=20000;r++){ left(big, 5); } });
t("right_big_x20k",    function(){ for (var r=1;r<=20000;r++){ right(big, 5); } });
// common small-string case
t("left_small_x1M",    function(){ for (var r=1;r<=1000000;r++){ left("hello world", 5); } });
t("right_small_x1M",   function(){ for (var r=1;r<=1000000;r++){ right("hello world", 5); } });
t("left_neg_small_x1M",function(){ for (var r=1;r<=1000000;r++){ left("hello world", -3); } });

// ---------- left / right / mid on a long string (whole-string result shares the Arc) ----------
whole = repeatString("abcdefghij", 100000); // 1 MB
t("left_whole_big_x2k",     function(){ for (var r=1;r<=2000;r++) left(whole, 5000000); });
t("right_whole_big_x2k",    function(){ for (var r=1;r<=2000;r++) right(whole, 5000000); });
t("mid_whole_big_x2k",      function(){ for (var r=1;r<=2000;r++) mid(whole, 1); });
t("left_whole_small_x1M",   function(){ for (var r=1;r<=1000000;r++) left("hello", 50); });
</cfscript>
