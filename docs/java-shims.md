# Java Shim Support

[← Back to README](../README.md)

RustCFML has **no JVM under the hood**, so `createObject("java", …)` and `<cfobject type="java">` are served by hand-written **shims** — pure-Rust emulations of a curated set of Java classes that real-world CFML frameworks (ColdBox, Preside, Taffy, Wheels, etc.) reach for. The goal is to run those libraries, not to reimplement the JDK.

```cfml
// Constructor + chaining
sb = createObject("java", "java.lang.StringBuilder").init("Hello");
sb.append(", World").append("!");
writeOutput(sb.toString());   // Hello, World!

// Static method
now = createObject("java", "java.lang.System").currentTimeMillis();

// UUID
id = createObject("java", "java.util.UUID").randomUUID().toString();

// java.time (JSR-310) date math
dt = createObject("java", "java.time.LocalDateTime").now().plusDays(7);
writeOutput(dt.toString());
```

> **Expect differences.** These are emulations, not the real classes. Anything outside the lists below is **not** shimmed. Class names are matched case-insensitively, so `java.lang.System` and `java.lang.system` both work.

## Important caveats

- **Unsupported classes throw.** `createObject("java", "java.util.HashMap")` raises `createObject: Java class [java.util.HashMap] is not supported.` rather than silently returning null. (This changed from the old "returns null" behaviour — a missing class now fails loudly at construction.)
- **Unsupported *methods* on a supported class usually return `null`** (no error), so subsequent calls can fail in confusing ways. See **Known gaps** below. A few classes are stricter and *throw* on an unknown method — the deferred class-loader tower, `java.net.URL` network methods, and the third-party library shims (BCrypt, SnakeYAML, JSON-schema, commons-imaging).
- **Many values are hardcoded, not measured.** `Runtime.freeMemory()`/`totalMemory()`/`maxMemory()`, `Thread.getPriority()` (5), `UUID.getVersion()` (4), `Process.isAlive()` (false) and similar return fixed values — enough for framework boot, not for real introspection. (`TimeZone` offsets were in this list; as of v0.551.0 they are real, chrono-tz-backed values including DST.)
- **`java.security.MessageDigest` hashes correctly.** `getInstance(alg)` + `update(bytes)` + `digest()` produces a real digest — `SHA-256` of `"abc"` is `BA7816BF…15AD`, as it should be. An algorithm the shim does not implement raises `java.security.NoSuchAlgorithmException` rather than quietly substituting MD5 (v0.551.0). Supported: `MD5`, `SHA`/`SHA-1`, `SHA-256`, `SHA-384`, `SHA-512`. `MessageDigest.isEqual(a, b)` does a correct constant-shape byte-array comparison. *(This entry previously said `digest()` "does NOT actually hash" and steered callers away — that was wrong.)*
- **`java.security.Signature` really signs and verifies.** `getInstance("SHA256withRSA")` + `initVerify`/`initSign` + `update` + `verify`/`sign` performs genuine RSASSA-PKCS1-v1_5 — the surface vendored JWT libraries (jwt-cfml and friends) use for RS256, so an unmodified library verifies real Auth0 id tokens, including the JWKS `n`/`e` path through `BigInteger` + `RSAPublicKeySpec`. Signing is deterministic and byte-identical to OpenSSL. Scope is **RSA verify/sign only**: EC/ECDSA, `CertificateFactory` and `KeyPairGenerator` are not shimmed, and a non-RSA algorithm throws rather than being verified under the wrong scheme.
- **AntiSamy really sanitises.** `org.owasp.validator.html.AntiSamy` parses the OWASP policy XML you hand it and applies it — tag actions (`validate`/`filter`/`remove`/`truncate`), per-attribute regexp and literal validation with `onInvalid` semantics, and `style`/`<style>` filtering against `<css-rules>` — over html5ever, with no JVM and no jars. Output was diffed against the real AntiSamy 1.5.3 jar across 77 inputs × the six shipped 1.4.4 policies: **no security-relevant divergence**, and the remainder are cosmetic (see `docs/known-issues.md` §50). The same core is available as the `sanitizeHtml(html, policyPath)` BIF.
- **Regex uses the Rust [`regex`](https://docs.rs/regex) crate**, whose syntax is a close superset of common Java `Pattern` usage but is **not identical** (no backreferences/lookaround). `\uXXXX` escapes are translated. Invalid patterns throw a clear `java.util.regex.Pattern: invalid pattern …` error.
- **The Java `Thread` shim is a stub.** `Thread.sleep()` is a no-op and it offers no concurrency. This is **separate** from CFML's `<cfthread>`, which *does* run on real OS threads — see **[Threading](threads.md)**.
- **`java.util.concurrent` executors run tasks, but simply.** `submit`/`execute`/`invokeAll`/`invokeAny` spawn work through RustCFML's async kernel, but the pool is not a real thread pool: statistics (`getActiveCount`, `getPoolSize`, …) are 0, `awaitTermination` always returns true, and **periodic scheduling (`scheduleAtFixedRate`/`scheduleWithFixedDelay`) fires only once**, not repeatedly.
- **Little true immutability/thread-safety.** `Collections.unmodifiableList()` / `unmodifiableSet()` of a `java.util` collection from the shims below return a real read-only *view* (it follows the wrapped collection and refuses every change with Lucee's error); of a plain CFML array, and `unmodifiableMap()`, `synchronized*()`, they are identity operations. The "concurrent" collections are single-threaded emulations.
- **`java.lang.ref.*` never clears.** `SoftReference`/`WeakReference` hold their referent strongly forever (no JVM GC), and a `ReferenceQueue` is permanently empty.
- **`System.getProperty("java.version")` returns `"rustcfml"`** — a deliberate tell that there is no JVM.

## Shimmed classes

Unless noted as *(indirect)*, each class is constructible via `createObject("java", …)` and/or `.init()`. Static methods are called on the class object (e.g. `createObject("java","java.util.UUID").randomUUID()`).

### java.lang

| Class (and aliases) | Supported methods |
|---|---|
| `java.lang.System` | static `currentTimeMillis()`, `nanoTime()`, `getProperty(key[, default])`, `setProperty(k, v)`, `clearProperty(k)`, `getenv([name])`, `identityHashCode(o)`, `exit(code)`, and `System.out`/`System.err` fields. `System.exit(code)` ends the process at once with status `code & 0xff`, as in Lucee: no `catch`, `finally`, `onError` or `onRequestEnd` runs, and the root output buffer is flushed to stdout first (also from a custom tag's end phase, and in `onError` after an exception left a capture open), then buffered `<cflog>` lines are written and upload temp files removed. Output held by an open `savecontent`/`cfsilent` capture is dropped; from code running on another thread (a `cfthread`, a `runAsync` callback or a scheduled task) the process still ends, but the parent's unflushed output and the thread's own are lost, so a page that has printed text and then exits inside `runAsync` prints nothing. To keep that output, return the status from the future and call `exit` on the page: `code = runAsync(work).get(); createObject("java", "java.lang.System").exit(code);`. Not run: `cfhtmlhead`/`cfhtmlbody` injection, `--profile`/`--memprofile` reports, closing MCP client children. The status converts as Lucee 7.1.2 converts it: a boolean is 1/0, a number or numeric string truncates, anything else (non-numeric string, array, struct, no argument) throws "No matching method for java.lang.System.exit(...)", null throws `IllegalArgumentException`. Only in one-shot CLI runs (file, `-c`, `--repl`, `--build --mode cli` binaries): in a server or an MCP stdio process it throws a `security` error |
| `java.lang.System.out` / `.err` *(indirect, via `System.out`/`System.err`)* | `println`, `print`, `write`, `append`, `printf`, `format`; `flush`/`close`/`checkError` are no-ops |
| `java.lang.StringBuilder` / `java.lang.StringBuffer` | `init([s])`, `append(v)` (chainable), `toString()`, `length()`, `clear()`, `insert(i,v)`, `delete(from,to)`, `deleteCharAt(i)`, `setLength(n)`, `replace(from,to,s)`, `reverse()` — all mutate in place and return the builder, so a builder passed into a function is mutated for the caller |
| `java.lang.Thread` | static `currentThread()`, static `interrupted()` (reads and clears the current thread's flag); `isInterrupted()`, `interrupt()` (a flag only, as in Java; cancelling a scheduled task's future also interrupts it), `getState()` (`RUNNABLE` for the current thread, `NEW` for a ThreadFactory thread; `name()`/`toString()`/`ordinal()`), `getContextClassLoader()`/`setContextClassLoader()`, `getName()`/`setName()`, `getThreadGroup()`, `getPriority()` (→ 5), `isDaemon()` (→ false), static `sleep(ms)` (throws `InterruptedException` if the thread is interrupted), `getStackTrace()` (the CFML call stack under a `Thread.getStackTrace` frame; `StackTraceElement` has `getClassName`/`getMethodName`/`getFileName`/`getLineNumber`; empty for a ThreadFactory thread, which never starts). A method the shim lacks throws, and is logged to stderr the first time it is called |
| `java.lang.ThreadGroup` *(indirect, via `Thread.getThreadGroup()`)* | `getName()` |
| `java.lang.Runtime` | static `getRuntime()`; `availableProcessors()`, `freeMemory()`/`totalMemory()`/`maxMemory()` (hardcoded), `gc()`/`runFinalization()` (no-op) |
| `java.lang.ProcessBuilder` | `init(command…)`, `command(…)`, `start()` (runs the process synchronously → `Process` shim) |
| `java.lang.Process` *(indirect, via `ProcessBuilder.start()`)* | `waitFor()`, `exitValue()`, `isAlive()` (→ false), `destroy()`/`destroyForcibly()` (no-op) |
| `java.lang.Class` *(also produced by any value's `getClass()`)* | static `forName(name)`; `getName()`, `getCanonicalName()`, `getTypeName()`, `getSimpleName()`, `toString()` |
| `java.lang.reflect.Array` | static `newInstance(type, len)`, `get(arr, i)`, `set(arr, i, v)`, `getLength(arr)` (0-based indices) |
| `java.lang.ref.SoftReference` / `java.lang.ref.WeakReference` | `init(referent[, queue])`, `get()`, `clear()`, `isEnqueued()` (→ false), `enqueue()` (→ false), `hashCode()` — *never cleared* |
| `java.lang.ref.ReferenceQueue` | `init()`, `poll()`/`remove()` — *always empty* |
| `java.lang.ClassLoader` / `java.net.URLClassLoader` / `coldfusion.runtime.java.JavaProxy` | "deferred" tower: `loadClass`/`forName` return a `Class` shim, `getSystemClassLoader`/`getParent`/`getContextClassLoader` return self, `addURL`/`setContextClassLoader` no-op, `getURLs`/`getName`/`toString`. **Any other method throws** ("no JVM") |

### java.util

| Class (and aliases) | Supported methods |
|---|---|
| `java.util.UUID` | static `randomUUID()`; `toString()`, `getVersion()` (→ 4), `getVariant()` (→ 2) |
| `java.util.Date` *(also from `Calendar.getTime()`)* | `init([millis])`, `getTime()`, `setTime(millis)`, `before(d)`, `after(d)`, `equals(d)`, `compareTo(d)` |
| `java.util.GregorianCalendar` / `java.util.Calendar` | `init([y,m,d[,h,mi,s]])` (month 0-based), `getTime()` (→ `Date`), `getTimeInMillis()`, `setTime(date)`, `setTimeInMillis(ms)`, `get(field)`, `set(field,v)` / `set(y,m,d,…)`, `add(field,n)`, `roll(field,n)`; the `YEAR`/`MONTH`/`DATE`/… field constants are exposed as properties. `add` carries into larger fields, `roll` wraps within the field |
| `java.util.TreeMap` | `init([struct])`, `put(k, v)`, `get(k)`, `keySet()`/`keys()` (**sorted**), `size()`, `containsKey(k)`, `isEmpty()`, `remove(k)` |
| `java.util.LinkedHashMap` | `init([struct])`, `put(k, v)`, `get(k)`, `keySet()`/`keys()` (insertion order), `size()`, `containsKey(k)`, `isEmpty()`, `remove(k)` |
| `java.util.ArrayList` / `java.util.LinkedList` | A **reference object** (not a CFML array): `isArray` is true, `isObject`/`isStruct` false, as on Lucee. `init()`, `init(capacity)`, `init(collection\|cfarray)`; `add(e)`, `add(i, e)`, `addAll(c)`, `addAll(i, c)`, `get(i)`, `remove(Object)` (a CFML number is a boxed `Double`/`Long`, so Lucee always picks the *value* overload), `removeAll`, `retainAll`, `removeIf(fn)`, `replaceAll(fn)`, `forEach(fn)`, `sort(comparator)`, `indexOf`, `lastIndexOf`, `containsAll`, `isEmpty`, `size`, `clear`, `iterator()`, `listIterator([i])` (with `hasPrevious`/`previous`/`set`/`add`, fail-fast `ConcurrentModificationException`), `subList` (a detached copy), `toArray()`, `equals`, `hashCode`, `toString` (`[a, b]`), `clone`, `ensureCapacity`/`trimToSize`; `LinkedList` adds `addFirst`/`addLast`/`offer*`/`getFirst`/`getLast`/`peek*`/`poll*`/`removeFirst`/`removeLast`/`remove()`/`element`/`removeFirstOccurrence`/`removeLastOccurrence`/`descendingIterator`. Java exceptions carry the JVM class as `type` and the JVM message (`Index 3 out of bounds for length 3`). **Lucee quirk reproduced:** a name that is also a CFML array member (`contains`, `map`, `each`, `filter`, `find`, `first`, `last`, `len`, `toList`, `append`, `push`, `pop`, …) runs the *array member function* on the list, so `list.contains(x)` answers the 1-based position and `list.map(fn)` returns a CFML array. The array BIFs read **and mutate** a list (`arrayAppend(list, x)`, `arrayDeleteAt`, `arraySort`, …); `for (x in list)`, `arrayLen`, `arrayMap`, `serializeJSON` accept it. Not supported (throw "not supported"): `stream()`, `parallelStream()`, `spliterator()`; the Java 21 sequenced-collection methods do not exist on Lucee 7.1's JDK either |
| `java.util.HashSet` / `java.util.LinkedHashSet` | A reference object: `isArray` false, `isObject` true. `init()`, `init(capacity[, loadFactor])`, `init(collection\|cfarray)`; `add` (→ whether it was new), `remove`, `contains`, `addAll`/`removeAll`/`retainAll` (→ whether it changed), `containsAll`, `removeIf(fn)`, `forEach(fn)`, `size`, `isEmpty`, `clear`, `iterator()`, `toArray()`, `equals`, `hashCode`, `toString`, `clone`. **`HashSet` iterates in the JVM's `HashMap` bucket order** (String/Long/Double/Boolean `hashCode`, `h ^ h>>>16`, table 16 doubling at 0.75 load, insertion order within a bucket — verified against Lucee for a 30-string set that resizes twice); `LinkedHashSet` iterates in insertion order. Elements compare as on the JVM, type-strict: `1`, `1.0` and `"1"` are three different elements. The array BIFs read a set (`arrayLen`, `arrayMap`, `arrayToList`, …, and `for-in`); they cannot mutate it (Lucee answers `true` and leaves it alone) |
| `java.util.TreeSet` | A sorted set: natural order (`String` by UTF-16 `compareTo`, `Long`/`Double`/`Boolean` by value; mixed element types throw the JVM's `ClassCastException`, `null` throws `NullPointerException`) or a CFML closure comparator `init(function(a, b){ … })`. Everything `HashSet` has, plus `first`, `last`, `floor`, `ceiling`, `higher`, `lower`, `pollFirst`, `pollLast`, `headSet`, `tailSet`, `subSet` (detached copies, not views), `descendingSet`, `descendingIterator`, `comparator` |
| `java.util.Optional` | static `empty()`, `of(v)`, `ofNullable(v)`; `isPresent()`, `isEmpty()`, `get()` (throws if empty), `ifPresent(fn)`, `map(fn)`, `filter(fn)`, `orElse(v)`, `orElseGet(supplier)` (lazy — only called when empty), `orElseThrow([supplier])`, `equals()`, `hashCode()`, `toString()`. Note a real JVM rejects a CFML closure for `orElseGet`/`orElseThrow`; the shim accepts one |
| `java.util.Collections` | `list(e)`, `emptyList()`/`emptySet()`/`emptyMap()`, `sort(list)` (natural ordering — numeric for all-numeric lists, lexicographic otherwise), `reverse(list)`, `unmodifiableList`/`unmodifiableSet` (a read-only view of a collection shim; `UnsupportedOperationException` on any change), and identity `unmodifiable*` (other values)/`synchronized*` wrappers |
| `java.util.Iterator` *(indirect, via `array.iterator()` / queue `iterator()`)* | `hasNext()`, `next()` (throws past end) |
| `java.util.Enumeration` *(indirect, via `ResourceBundle.getKeys()`)* | `hasMoreElements()`/`hasNext()`, `nextElement()`/`next()` |
| `java.util.Map.Entry` *(indirect, via `ConcurrentHashMap.entrySet()`)* | `getKey()`, `getValue()`, `toString()` |
| `java.util.Locale` | static `getDefault()`, `getAvailableLocales()`, `getISOLanguages()`, `getISOCountries()`; `getLanguage()`, `getCountry()`, `getVariant()`, `getDisplayLanguage()`, `getDisplayCountry()`, `getDisplayName()`, `getISO3Language()`, `getISO3Country()`, `toString()` |
| `java.util.TimeZone` | static `getDefault()`, `getTimeZone(id)`, `getAvailableIDs()`; `getID()`, `getDisplayName()`, `getRawOffset()`/`getDSTSavings()`/`getOffset(millis)`, `useDaylightTime()`/`inDaylightTime()` — real chrono-tz values, DST included (`America/New_York` is -18000000 in January and -14400000 in July) |
| `java.util.PropertyResourceBundle` | `init(reader)` (parses a `.properties` file), `getKeys()`/`keySet()` (→ `Enumeration`), `getString(k)`/`getObject(k)`/`handleGetObject(k)`, `containsKey(k)` |

### java.util.stream / java.util.Arrays

Implemented in `crates/cfml-vm/src/java_stream.rs`. The engine under ColdBox's
`cbstreams` module (and TestBox's CodeBrowser, which uses it).

| Class | Supported |
|---|---|
| `java.util.stream.Stream` | static `of(…)`, `ofNullable`, `empty`, `generate`, `iterate` (2- and 3-argument), `concat`, `builder`; intermediate `filter`, `map`, `mapToInt/Long/Double`, `flatMap`, `distinct`, `sorted([comparator])` (stable), `peek`, `limit`, `skip`, `takeWhile`, `dropWhile`, `sequential`, `parallel`, `unordered`, `onClose`; terminal `forEach`, `forEachOrdered`, `toArray`, `reduce` (1/2/3 args), `collect(Collector)` and `collect(supplier, accumulator, combiner)`, `count`, `min(cmp)`, `max(cmp)`, `findFirst`, `findAny`, `anyMatch`, `allMatch`, `noneMatch`, `iterator`, `isParallel`, `close` |
| `IntStream` / `LongStream` / `DoubleStream` | the above plus `range`, `rangeClosed` (Int/Long), `mapToObj`, `boxed`, `asLongStream`, `asDoubleStream`, `sum` (IntStream wraps at 32 bits; DoubleStream uses the JDK's compensated summation), `average`, `min()`, `max()`, `summaryStatistics` |
| `Stream.Builder` | `add` (fluent), `accept`, `build`; an operation after `build()` throws `IllegalStateException` |
| `Collectors` | `toList`, `toSet`, `toUnmodifiableList/Set`, `joining` (0–3 args), `counting`, `summingInt/Long/Double`, `averagingInt/Long/Double`, `summarizingInt/Long/Double`, `minBy`, `maxBy`, `mapping`, `filtering`, `flatMapping`, `reducing` (1–3 args), `collectingAndThen`, `groupingBy` (1–3 args; downstream collectors compose), `partitioningBy`, `toMap` (2–4 args; duplicate key without a merge function throws `IllegalStateException`) |
| `Int/Long/DoubleSummaryStatistics` | `accept`, `getCount`, `getSum`, `getMin`, `getMax`, `getAverage`, `toString` (Java's format) |
| `OptionalInt` / `OptionalLong` / `OptionalDouble` | the existing `Optional` shim (`getAsInt`/`getAsLong`/`getAsDouble`, `isPresent`, `orElse`…), with the Java `toString` (`OptionalDouble[2.5]`) |
| `java.util.Arrays` | `stream(array[, from, to])` — an array made by `javaCast("int[]"/"long[]"/"double[]", …)` yields an `IntStream`/`LongStream`/`DoubleStream`, any other array a `Stream`; `asList(…)`, `toString(array)` |
| `collection.stream()` / `.parallelStream()` | on a CFML array (the engine's `java.util.List`) |

**Functional arguments** are CFML closures **or** `createDynamicProxy(cfc, [iface])`
wrappers (what cbproxies passes). The proxy's SAM method is derived from the
interface name (`Function`/`IntFunction`/`LongFunction`… → `apply`, `*Predicate` →
`test`, `*Consumer` → `accept`, `Comparator` → `compare`, `Supplier` → `get`,
`ToInt/Long/DoubleFunction` and the `*UnaryOperator`/`*BinaryOperator` families →
`applyAsInt/Long/Double`, …); if the wrapped CFC lacks that method but has
another single-method SAM name (cbstreams hands `Function` proxies to
`LongStream.mapToObj`), the shim calls that one.

**Laziness.** A stream is a recorded pipeline; nothing runs until a terminal
operation, which drives it one element at a time through every stage. So
`generate`/`iterate` + `limit` pull exactly `n` elements, `findFirst` /
`anyMatch` / `allMatch` / `noneMatch` short-circuit, `peek`/`map` side effects
interleave per element, `sorted` is a barrier, and `onClose` handlers run on
`close()` only. `count()` of a pipeline whose size is known without running it
(array/range source, only `map`/`peek`/`sorted`/`limit`/`skip`) does not run the
stages — JDK 9+ behaviour, so a `peek` before such a `count()` never fires. A
second use of a stream throws `java.lang.IllegalStateException: stream has
already been operated upon or closed`.

**Representation.** A Java array result (`toArray()`) is a CFML array.
`Collectors.toList()` returns an `ArrayList` and `Collectors.toSet()` a `HashSet`
(the shims above). `groupingBy`/`partitioningBy`/`toMap` return the existing
`HashMap` shim, whose keys are strings that ignore case: keys only Java can tell
apart (`"a"` and `"A"`) throw rather than drop an entry. `javaCast("int[]", …)`
and the other primitive array types throw on an element that is not a number or
is out of range, as on Lucee.

**Not supported** (calling them throws the engine's usual "not supported"
error): `spliterator()`, `Stream.mapMulti`, `Stream.toList()`, `collect` with a
user-built `Collector.of(...)`, `Collectors.toCollection`/`teeing`,
`IntStream.chars()`-style sources (`String.chars()`), `Files.lines`,
`Stream.iterator()` on an unbounded `generate`/`iterate` (it materialises the
stream eagerly, so it is refused rather than hanging).

### java.util.concurrent

| Class (and aliases) | Supported methods |
|---|---|
| `java.util.concurrent.Executors` | static `newFixedThreadPool()`, `newCachedThreadPool()`, `newSingleThreadExecutor()`, `newWorkStealingPool()`, `newScheduledThreadPool()`, `newSingleThreadScheduledExecutor()`, `defaultThreadFactory()` |
| `ThreadPoolExecutor` / `ScheduledThreadPoolExecutor` / `AbstractExecutorService` | `submit`, `execute`, `invokeAll`, `invokeAny`, `schedule`/`scheduleAtFixedRate`/`scheduleWithFixedDelay` (periodic until the future is cancelled or the pool shut down); each task run gets its **own empty `request` scope and no session**, as on Lucee (application scope and mappings are the submitter's); `shutdown`, `shutdownNow`, `isShutdown`, `isTerminated`, `awaitTermination` (→ true), `getActiveCount`/`getPoolSize`/`getTaskCount`/… (→ 0), `getQueue` (empty) |
| `java.util.concurrent.ExecutorCompletionService` | `init(executor)`, `submit(task)`, `poll()`/`take()` (FIFO completed futures) |
| `java.util.concurrent.TimeUnit` | constant fields `NANOSECONDS`…`DAYS`; `toString()`/`name()` |
| `java.util.concurrent.ThreadFactory` | `newThread(runnable)` |
| `java.lang.ThreadLocal` | `init()`, `get()`, `set(v)`, `remove()`. One slot per OS thread (a value set on the request thread is not visible in a `cfthread`, and vice versa), freed when that thread exits, as in Java; `get()` is `null` until set. Static `withInitial(supplier)` and `initialValue()` are not supported |
| `java.util.concurrent.ConcurrentHashMap` | `init()`, `put(k, v)`, `putIfAbsent(k, v)`, `get(k)`, `getOrDefault(k, d)`, `replace(k, v)`, `remove(k)`, `containsKey(k)`, `keys()`/`keySet()`/`values()`, `entrySet()` (→ `Map.Entry` array), `size()`, `isEmpty()`, `clear()`. `compute`/`computeIfAbsent`/`computeIfPresent`/`merge` **throw** — they need a remapping function the shim cannot invoke |
| `java.util.concurrent.ConcurrentLinkedQueue` *(aliases `LinkedQueue`, `LinkedBlockingQueue`, `ArrayBlockingQueue`)* | `init()`, `add(v)`/`offer(v)`, `poll()`, `peek()`, `remove()`, `contains(v)`, `drainTo(sink[, max])`, `iterator()` (→ `Iterator`), `size()`, `isEmpty()`, `clear()`. `take()` **throws** — it would have to block |

### java.io / java.nio.file / java.net

| Class (and aliases) | Supported methods |
|---|---|
| `java.io.File` | `init(path)`, `toString()`, `getAbsolutePath()`, `getCanonicalPath()`, `isAbsolute()`, `exists()`, `isFile()`, `isDirectory()`, `getName()`, `getParent()`, `lastModified()`, `length()`, `toPath()`, `toURL()`/`toURI()`, `mkdir()`/`mkdirs()`, `delete()`, `createNewFile()`, plus `separator`/`pathSeparator` fields |
| `java.io.FileInputStream` | `init(path\|File)`, `close()` (no-op) |
| `java.io.InputStreamReader` | `init(FileInputStream[, charset])`, `close()` (no-op) |
| `java.nio.file.Paths` / `java.nio.file.Path` *(also via `File.toPath()`)* | static `get(s)`; `getParent()`, `isAbsolute()`, `toString()`, `toAbsolutePath()` |
| `java.nio.file.Files` | static `exists(p)`, `isDirectory(p)`, `isSymbolicLink(p)`, `delete(p)`, `write(p, content)`, `copy(src,dst)`, `move(src,dst)`, `createDirectory(p)`/`createDirectories(p)`, `readAllBytes(p)` (→ byte array). Paths may be a `Path` shim or a plain string. I/O failure raises `java.io.IOException` |
| `java.net.InetAddress` | static `getLocalHost()`, `getByName(host)`; `getHostName()`, `getHostAddress()`, `getCanonicalHostName()`, `isLoopbackAddress()`, `toString()`. `getByName` resolves through the system resolver and raises `java.net.UnknownHostException` when it cannot; IP literals and `localhost` short-circuit without a lookup |
| `java.net.URL` | `init(spec)` (or protocol/host/port/file), `getProtocol()`, `getHost()`, `getPort()`, `getDefaultPort()`, `getPath()`, `getQuery()`, `getRef()`, `getFile()`, `getAuthority()`, `getUserInfo()`, `toString()`/`toExternalForm()`, `equals()`. **`openConnection`/`openStream`/`getContent`/`getInputStream` throw** — use `<cfhttp>` |

### Engine runtime (Lucee / ColdFusion)

| Class (and aliases) | Supported methods |
|---|---|
| `getPageContext().getCFMLFactory()` | `getActiveRequests()`: requests in flight, **this one included** (1 for a lone request, as on Lucee 7.1; 1 in a CLI run); `resetPageContext()`/`releasePageContext()` are no-ops |
| `getPageContext().getConfig()` | `getDatasource(name)` (throws `database` "datasource [x] doesn't exist"); `getDatasourceConnectionPool(ds, user, pass)` → `getMaxTotal()` (the driver pool's real maximum), `getNumActive()` / `getNumIdle()` (**empty** — not observable, see [known-issues §116](known-issues.md#116)) |
| `coldfusion.runtime.SessionTracker` | `getSessionCount()`: live sessions across all applications, from the in-memory or cluster session store. **Throws** with the datasource or memcached store, which cannot count without scanning the backend. A session exists once a request uses the `session` scope. Other methods **throw** |
| `org.pixl8.cbjgroups.CbJGroupsClusterWrapper` *(the `cbjgroups` module)* | `init(configXmlPath, discardOwnMessages, listener, logger, contextRoot)`, `connect(name)`, `isConnected()`, `sendMessage(string)`, `getStats()`, `isCoordinator()`, `close()` — over RustCFML's cluster; the listener's `receive(msg)` / `viewAccepted(view)` run on background VMs in the creating application. See [configuration.md](configuration.md#application-messaging-between-nodes-cbjgroups) |
| `org.jgroups.Message` / `org.jgroups.View` *(indirect, passed to the listener)* | `getBuffer()`, `getLength()` / `getMembers()`, `size()`, `toString()` |
| `org.pixl8.cbehcache.CbEhCacheService` *(the `cbehcache` CacheBox provider)* | `init(dir)`, `init()`, `close()`, `getStatus()`, `createCache(name, config)`, `getStats(name)` — EhCache 3 semantics: minute TTL/TTI, `maxObjects` / `maxSizeInMb`, `heap` (by reference) / `offheap` / `disk` (serialised; `persistent` survives a restart), enforced `valueClass`, LRU eviction |
| `org.ehcache.Cache` *(indirect, from `createCache`)* | `get`, `put`, `containsKey`, `remove`, `clear`, `iterator()` (→ entries with `getKey()` / `getValue()`); statistics: `getCacheHits/Misses/Evictions()`, `getCacheHitPercentage()`, `getKnownStatistics()` (with `…:MappingCount`), `clear()` |
| `org.pixl8.s3storageprovider.Service` *(the `preside-ext-s3-storage-provider` extension)* | `init(region, bucket, accessKey, secretKey)` (static credentials, no network I/O; a blank region throws), `checkS3Access()` / `checkBucketAccess()` (booleans, never throw), `checkBucketRegion()` (location constraint == region, so `us-east-1` and legacy `EU` buckets are `false`, as with the jar), `listObjects(prefix)` (query `name, path, size, lastmodified`, every page), `getObject(key)` / `getObject(key, newFilePath)`, `getObjectInfo(key)`, `deleteObject(key)`, `putObject(key, bytes \| localPath, mimetype, disposition, isPrivate, isTrashed)`, `moveObject(…)` (copy with `REPLACE`, then delete), `getPresignedUrl(key, minutes)` (≤ 7 days). ACL `private` when private or trashed, else `public-read`; trashed objects are reduced-redundancy. Errors carry the AWS SDK exception class and S3 message. Needs the `s3` feature; honours `AWS_ENDPOINT_URL` |

### Third-party libraries

| Class (and aliases) | Supported methods |
|---|---|
| `org.owasp.validator.html.AntiSamy` | `scan(html, policy)` → `CleanResults`. Real policy-driven sanitisation over a native Rust core (`cfml-sanitize`); the jar-path argument is accepted and ignored. Unknown methods **throw** |
| `org.owasp.validator.html.Policy` | static `getInstance(file)` taking a `java.io.File` (or a path string) to an AntiSamy policy XML; `getDirective(name)`. An unreadable or malformed policy raises `PolicyException` at `getInstance`, as the real library does. Parsed policies are cached, so repeated `getInstance` calls are cheap |
| `org.owasp.validator.html.CleanResults` | `getCleanHtml()`. `getErrorMessages()`/`getNumberOfErrors()` **throw** rather than report zero — we do not track per-change messages, and answering "no errors" would falsely imply nothing was removed |

### java.security / java.util.regex / java.text

| Class (and aliases) | Supported methods |
|---|---|
| `java.security.MessageDigest` | static `getInstance(algorithm)`, `isEqual(a, b)`; `update(data)`, `digest()`, `reset()`. Real hashing — `MD5`, `SHA`/`SHA-1`, `SHA-256`, `SHA-384`, `SHA-512`; an unknown algorithm throws `NoSuchAlgorithmException` |
| `java.security.Signature` | static `getInstance(algorithm)`; `initVerify(publicKey)`, `initSign(privateKey)`, `update(data)` (accumulates across calls), `verify(sigBytes)`, `sign()`, `getAlgorithm()`. Real RSASSA-PKCS1-v1_5 — `SHA1withRSA`, `SHA256withRSA`, `SHA384withRSA`, `SHA512withRSA`. **RSA only**: a non-RSA cipher (`SHA256withECDSA`) throws `NoSuchAlgorithmException` rather than verifying under the wrong scheme. `verify()` returns `false` for a bad signature — it does not throw |
| `java.security.KeyFactory` | static `getInstance("RSA")`; `generatePublic(spec)` (from `X509EncodedKeySpec` or `RSAPublicKeySpec`), `generatePrivate(spec)` (from `PKCS8EncodedKeySpec`), `getAlgorithm()`. A malformed key raises `InvalidKeySpecException` at generate time |
| `java.security.spec.X509EncodedKeySpec` / `.PKCS8EncodedKeySpec` | `init(derBytes)` — the DER a PEM body base64-decodes to; `getEncoded()`, `getFormat()` |
| `java.security.spec.RSAPublicKeySpec` | `init(modulus, exponent)` taking two `BigInteger`s — the JWKS `n`/`e` path; `getModulus()`, `getPublicExponent()` |
| `java.security.PublicKey` / `PrivateKey` *(indirect, via `KeyFactory`)* | `getAlgorithm()`, `getFormat()`, `getEncoded()` |
| `java.math.BigInteger` | `init(signum, magnitudeBytes)` — **signum-magnitude, not two's-complement**, which is what a JWKS modulus with its high bit set needs — or `init("decimal")`; `bitLength()`, `signum()`, `toString()`, `toByteArray()` |
| `java.util.regex.Pattern` | static/instance `compile(regex)`, `pattern()`/`toString()`, `matcher(input)` |
| `java.util.regex.Matcher` *(indirect, via `Pattern.matcher()`)* | `find()`, `matches()`, `lookingAt()`, `group([n])`, `groupCount()`, `start([n])`, `end([n])` |
| `java.text.DateFormat` / `java.text.SimpleDateFormat` | static `getDateInstance()`, `getTimeInstance()`, `getDateTimeInstance()`, `getInstance()`; `format(date)`, `setTimeZone(tz)`; `setLenient`/`setCalendar`/`applyPattern` (no-op). **Only `en`/`en_US`/`en_GB` locales** — others throw |
| `java.text.DateFormatSymbols` | `getMonths()`, `getShortMonths()`, `getWeekdays()`, `getShortWeekdays()`, `getAmPmStrings()`, `getEras()` (English only) |
| `java.text.DecimalFormatSymbols` | `getPercent()`, `getMinusSign()`, `getCurrencySymbol()`, `getDecimalSeparator()`, `getGroupingSeparator()`, `getExponentSeparator()`, `getZeroDigit()`, `getInfinity()`, `getNaN()`, … (US locale) |

### java.time (JSR-310)

A chrono-backed shim covering enough of JSR-310 for ColdBox's async/scheduler date library. Arithmetic is real; a few exotic operations (`with(adjuster)`, `truncatedTo`, custom `format(pattern)`) are benign identity/best-effort. Instants are UTC epoch-millis internally.

| Class | Supported methods |
|---|---|
| `java.time.LocalDateTime` / `LocalDate` / `ZonedDateTime` | static `now()`, `parse(s)`, `ofEpochSecond(n)`; `plus*/minus*` (Days/Hours/Minutes/Seconds/Weeks/Months/Years), `plus`/`minus`, `with*` (Hour/Minute/Second/Nano/Year/Month/DayOfMonth), `isBefore`/`isAfter`/`isEqual`, `atZone`/`atStartOfDay`, `toInstant`, `toLocalDate(Time)`, `getYear`/`getMonthValue`/`getDayOfMonth`/`getHour`/`getMinute`/`getSecond`/`getDayOfWeek`, `toEpochSecond`/`toEpochMilli`, `format`/`toString`; `truncatedTo`/`with` are identity |
| `java.time.Instant` | static `now()`, `ofEpochMilli(n)`, `ofEpochSecond(n)`; `toEpochMilli`, `getEpochSecond`, `atZone`, `plusMillis`/`plusSeconds`, `isBefore`/`isAfter`, `toString` |
| `java.time.Duration` | static `ofDays`/`ofHours`/`ofMinutes`/`ofSeconds`/`ofMillis`/`ofNanos`/`of`/`between`; `toMillis`/`getSeconds`/`toMinutes`/`toHours`/`toDays`/`getNano`, `plus`/`minus`, `plus*`, `with*`, `isNegative`/`isZero`, `toString` |
| `java.time.Period` | static `ofDays`/`ofWeeks`/`ofMonths`/`ofYears`/`of`; `getDays`/`getMonths`/`getYears` |
| `java.time.ZoneId` / `java.time.ZoneOffset` | static `of(id)`, `systemDefault()`; `getId`/`toString`/`getDisplayName`/`normalized` (`ZoneOffset.UTC` field) |
| `java.time.DayOfWeek` | constants `MONDAY`…`SUNDAY`; static `of(n)`, `getValue()` |
| `java.time.Month` | constants `JANUARY`…`DECEMBER`; `getValue()` |
| `java.time.temporal.ChronoUnit` | constants `NANOS`…`FOREVER`; `valueOf(name)` |
| `java.time.temporal.ChronoField` / `TemporalAdjusters` | construct with constant fields only — no method dispatch |

### Servlet bridge (`lucee.runtime.*`)

**Not created via `createObject`** — these are produced by `getPageContext()` and drive real request/response state in serve mode.

| Class | Notes |
|---|---|
| `lucee.runtime.PageContextImpl` | `getRequest()`/`getResponse()`, `getRequestTimeout()`/`setRequestTimeout()`, and response forwards (`getStatus`, `setStatus`, `setContentType`, `addHeader`, `sendRedirect`, …) |
| `HttpServletRequestWrap` | read-only accessors synthesized from CGI scope: `getRequestURL`, `getRequestURI`, `getQueryString`, `getMethod`, `getScheme`, `getServerName`, `getServerPort`, `getHeader`, `isSecure`, … |
| `HttpServletResponseDummy` | drives `response_status`/`response_headers`: `setStatus`, `getStatus`, `setHeader`, `addHeader`, `containsHeader`, `setContentType`, `sendRedirect`, … |

### Third-party library shims (non-`java.*`)

These route real work to native Rust builtins; an unknown method **throws** rather than returning null.

| Class | Backed by | Methods |
|---|---|---|
| `org.mindrot.jbcrypt.BCrypt` | `bcryptHash`/`bcryptVerify` | `gensalt()`, `hashpw()`, `checkpw()` |
| `org.yaml.snakeyaml.Yaml` | `yamlSerialize`/`yamlDeserialize` | `load()`/`loadAs()`, `dump()`/`dumpAsMap()` |
| `ca.vanmulligen.json.schema.Validator` | JSON-schema validator | `init(schema[, baseUri])`, `isValid(json)` |
| `org.apache.commons.imaging.Imaging` | `imageInfo`/`imageRead` | `getImageInfo()` (→ `ImageInfo`), `getBufferedImage()` |
| `org.apache.commons.imaging.ImageInfo` *(indirect)* | — | `getWidth`, `getHeight`, `getFormatName`, `getBitsPerPixel`, `getColorType`, … |

## Known gaps

Methods on otherwise-supported classes that are **not** implemented (they return `null`):

- **`java.io.File`** — `canRead()`/`canWrite()`/`canExecute()`, `getParentFile()`, `listFiles()`. (`renameTo()` is implemented as of v0.551.0.)
- **`java.lang.StringBuilder`** — `substring()`. (`insert()`, `delete()`, `deleteCharAt()`, `setLength()`, `replace()` and `reverse()` are implemented as of v0.551.0.)
- **`TreeMap` / `LinkedHashMap`** — `values()`, `entrySet()`, `clear()`.
- **`java.nio.file.Paths`** — `getFileName()`, `getNameCount()`, `normalize()`, `relativize()`.
- **`java.util.regex`** — `Matcher.replaceAll()`/`replaceFirst()`/`split()`, `Pattern.matches()` (static), `Pattern.quote()`.
- **`java.time`** — `with(adjuster)` and `truncatedTo(unit)` are identity (return the receiver unchanged); `format(pattern)` ignores custom patterns and emits ISO-8601.

Whole classes commonly requested but **not** shimmed include `java.util.ArrayList`, `java.io.InputStream`/`OutputStream`/generic `Reader`/`Writer`, `java.sql.*`, and `javax.crypto.*` (use CFML's built-in `hash()`, `encrypt()`, `hmac()` instead). Requesting one of these from `createObject` now **throws** rather than returning null.

If you hit a missing class or method that a framework needs, please [open an Issue](https://github.com/RustCFML/RustCFML/issues) with the call and the framework context — the shim set grows from real-world demand.

## Tests

The shims are exercised by the CFML suite under [`tests/java_shims/`](../tests/java_shims/) — e.g. `test_all.cfm`, `test_comprehensive.cfm`, `test_security.cfm`, `test_concurrent_map.cfm`, `test_stringbuilder.cfm`, `test_file.cfm`, `test_java_url.cfm`, `test_optional.cfm`, `test_property_bundle.cfm`, `test_classloader_shims.cfm`, `test_commons_imaging.cfm`, `test_system_properties.cfm` — which is also run against Lucee to confirm the emulated behaviour matches the reference engine. See **[Testing](testing.md)**.
