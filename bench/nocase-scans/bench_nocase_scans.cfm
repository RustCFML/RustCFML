<cfscript>
// Scans that compared an allocated lowercase/string copy of every element:
// arrayDelete / arrayDeleteNoCase, listFindNoCase, listContainsNoCase,
// structFindValue. Prints `label=milliseconds`; run it through ab.sh (interleaved
// legs + noise floor). Each function is exercised at LOW (1-10 items, many
// repetitions: per-call overhead), EXPECTED (100-1,000) and HIGH (20k) sizes.
// Scans are forced to their worst case (the match is last, or absent) so the
// whole input is visited. Data is deterministic. Repetition counts keep each
// scenario above ~50 ms.
function t(label, fn) {
  var s = getTickCount();
  fn();
  writeOutput(label & "=" & (getTickCount() - s) & chr(10));
}
function mkArr(n) {
  var a = [];
  for (var i = 1; i <= n; i++) a.append( "Item" & ((i * 7919) % 100003) & (i % 2 ? "x" : "X") );
  return a;
}
function mkStruct(n) {
  var s = {};
  for (var i = 1; i <= n; i++) s[ "key" & i ] = "Value" & ((i * 7919) % 100003);
  return s;
}
sizes = [ { n: 1, r: 200000 }, { n: 10, r: 50000 }, { n: 100, r: 5000 }, { n: 1000, r: 500 }, { n: 20000, r: 30 } ];

// arrayDelete / arrayDeleteNoCase: delete the LAST element and put it back, so the
// array keeps its size and every call scans all of it.
for (sz in sizes) {
  arr = mkArr(sz.n);
  last = arr[ sz.n ];
  cnt = sz.r;
  t("arrayDelete_" & sz.n & "_x" & sz.r, function(){
    for (var r = 1; r <= cnt; r++) { arrayDelete(arr, last); arr.append(last); }
  });
  t("arrayDeleteNoCase_" & sz.n & "_x" & sz.r, function(){
    for (var r = 1; r <= cnt; r++) { arrayDeleteNoCase(arr, lCase(last)); arr.append(last); }
  });
}
// list scans: a miss visits every item
for (sz in sizes) {
  lst = mkArr(sz.n).toList();
  cnt = sz.r;
  t("listFindNoCase_" & sz.n & "_x" & sz.r, function(){
    for (var r = 1; r <= cnt; r++) listFindNoCase(lst, "nomatch");
  });
  t("listContainsNoCase_" & sz.n & "_x" & sz.r, function(){
    for (var r = 1; r <= cnt; r++) listContainsNoCase(lst, "nomatch");
  });
}
// control: case-sensitive listFind is not changed
lstc = mkArr(1000).toList();
t("listFind_1000_x500_control", function(){ for (var r = 1; r <= 500; r++) listFind(lstc, "nomatch"); });
// structFindValue: a miss in "all" mode visits every value
for (sz in sizes) {
  st = mkStruct(sz.n);
  cnt = max(1, int(sz.r / 5));
  t("structFindValue_" & sz.n & "_x" & cnt, function(){
    for (var r = 1; r <= cnt; r++) structFindValue(st, "nomatch", "all");
  });
}
</cfscript>
