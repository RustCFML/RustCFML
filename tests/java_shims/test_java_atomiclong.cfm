<cfscript>
suiteBegin("java.util.concurrent.atomic.AtomicLong");

al = createObject("java", "java.util.concurrent.atomic.AtomicLong").init(0);
assert("init(0) get", al.get(), 0);
assert("incrementAndGet", al.incrementAndGet(), 1);
assert("getAndIncrement returns previous", al.getAndIncrement(), 1);
assert("value after getAndIncrement", al.get(), 2);
assert("addAndGet", al.addAndGet(3), 5);
assert("getAndAdd returns previous", al.getAndAdd(2), 5);
assert("value after getAndAdd", al.get(), 7);
assert("decrementAndGet", al.decrementAndGet(), 6);
assert("getAndDecrement returns previous", al.getAndDecrement(), 6);
assert("value after getAndDecrement", al.get(), 5);

assertTrue("compareAndSet(5,10) succeeds", al.compareAndSet(5, 10));
assert("value after CAS", al.get(), 10);
assertFalse("compareAndSet(5,11) fails", al.compareAndSet(5, 11));
assert("value unchanged after failed CAS", al.get(), 10);

al.set(0);
assert("set(0)", al.get(), 0);
assert("getAndSet returns previous", al.getAndSet(42), 0);
assert("getAndSet stored new", al.get(), 42);
al.lazySet(7);
assert("lazySet", al.get(), 7);
assert("intValue", al.intValue(), 7);
assert("longValue", al.longValue(), 7);
assert("toString", al.toString(), "7");

assert("no-arg init defaults 0", createObject("java", "java.util.concurrent.atomic.AtomicLong").init().get(), 0);
assert("init(9)", createObject("java", "java.util.concurrent.atomic.AtomicLong").init(9).get(), 9);

// 64-bit arithmetic wraps silently at the limits, as Java's does.
big = createObject("java", "java.util.concurrent.atomic.AtomicLong").init(javaCast("long", "9223372036854775807"));
assert("incrementAndGet wraps at Long.MAX_VALUE", big.incrementAndGet() & "", "-9223372036854775808");
assert("decrementAndGet wraps at Long.MIN_VALUE", big.decrementAndGet() & "", "9223372036854775807");
assert("addAndGet wraps past Long.MAX_VALUE", big.addAndGet(javaCast("long", "9223372036854775807")) & "", "-2");
// intValue() narrows to 32 bits: 2^32 + 1 is 1.
assert("intValue narrows", createObject("java", "java.util.concurrent.atomic.AtomicLong").init(4294967297).intValue(), 1);

holder = { counter: al };
holder.counter.set(99);
assert("shared reference sees write", al.get(), 99);

suiteEnd();
</cfscript>
