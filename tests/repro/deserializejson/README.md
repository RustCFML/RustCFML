# deserializeJSON: repro cases

Branch `fix/deserializejson-key-order` (based on upstream `main`, v0.762.0).

## Fixed on this branch (tests registered in `tests/runner.cfm`)
- `deserializeJSON` returns struct keys in JSON text order, as Lucee does (serde_json
  `preserve_order`). `tests/stdlib/test_deserializejson_key_order.cfm`.
- Decimals are parsed correctly rounded (serde_json `float_roundtrip`); `0.19913172102878818`
  was one ulp off. `tests/stdlib/test_deserializejson_float_precision.cfm`.
- `1E400` (a number beyond the double range) is Infinity, not an error "number out of range".
  `tests/stdlib/test_deserializejson_number_range.cfm`.
- `serializeJSON` of a fractional double follows Lucee's number-to-string rule: at most 12
  fractional digits, so `1/3` is `0.333333333333` and `5e-324` is `0` (it was a 326-character
  zero-padded decimal). Same test file.
- `{:}` (a separator with no key) is a syntax error, as on Lucee ("Invalid Construct"); it
  used to build a struct with one `""` key. `tests/core/test_struct_literal_empty_key.cfm`.

## Still open (`adjacent_numbers.cfm`, deliberately not in the runner: it is red)
Measured on the pinned Lucee 7.1.2.191. Both engines parse an integer beyond i64 / 2^53 as a
double, so digits are lost on both; only the printed text differs.

| Input | RustCFML | Lucee 7.1.2.191 |
|---|---|---|
| `123456789012345678901234567890` | `123456789012345677877719597056` | `123456789012345680000000000000` |
| `9223372036854775809` | `9223372036854775808` | `9223372036854775807` |

Cause: RustCFML prints a large integral double as its exact decimal expansion
(`format_double`, `crates/cfml-common/src/dynamic.rs`), Lucee as the shortest round-trip digits
padded with zeros. This also applies to non-JSON doubles (`1.5e300`, in `toString`/`numberFormat`).
Not changed: it touches every number-to-string conversion.

Not a bug: `2^53 + 1` (`9007199254740993`) is exact on RustCFML and rounded on Lucee. `{}` is
insertion-ordered here and hash-ordered on Lucee (`docs/known-issues.md` section 15).

## Known side effects
- The serde_json features apply to the whole workspace. Output built from a serde_json map
  (debug footer, config merging) may now be in insertion order instead of sorted.
- `serializeJSON(deserializeJSON("1E400"))` still writes Rust's `inf`, which is not JSON; Lucee
  writes `∞`. Not addressed.
- Out-of-range numbers pass through a private marker object between the lenient parser and the
  converter (`JSON_INFINITY_MARKER` in `crates/cfml-stdlib/src/builtins.rs`), because
  `serde_json::Value` cannot hold Infinity.

## Not done
- Cost of parsing big JSON objects (IndexMap vs BTreeMap, exact float parse) is not measured.
