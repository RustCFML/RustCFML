<cfscript>
suiteBegin("java.util.concurrent.atomic.AtomicInteger");

ai = createObject("java", "java.util.concurrent.atomic.AtomicInteger").init(0);
assert("init(0) get", ai.get(), 0);
assert("incrementAndGet", ai.incrementAndGet(), 1);
assert("getAndIncrement returns previous", ai.getAndIncrement(), 1);
assert("value after getAndIncrement", ai.get(), 2);
assert("addAndGet", ai.addAndGet(3), 5);
assert("getAndAdd returns previous", ai.getAndAdd(2), 5);
assert("value after getAndAdd", ai.get(), 7);
assert("decrementAndGet", ai.decrementAndGet(), 6);
assert("getAndDecrement returns previous", ai.getAndDecrement(), 6);
assert("value after getAndDecrement", ai.get(), 5);

assertTrue("compareAndSet(5,10) succeeds", ai.compareAndSet(5, 10));
assert("value after CAS", ai.get(), 10);
assertFalse("compareAndSet(5,11) fails", ai.compareAndSet(5, 11));
assert("value unchanged after failed CAS", ai.get(), 10);

ai.set(0);
assert("set(0)", ai.get(), 0);
assert("getAndSet returns previous", ai.getAndSet(42), 0);
assert("getAndSet stored new", ai.get(), 42);
ai.lazySet(7);
assert("lazySet", ai.get(), 7);
assert("intValue", ai.intValue(), 7);
assert("longValue", ai.longValue(), 7);
assert("toString", ai.toString(), "7");

assert("no-arg init defaults 0", createObject("java", "java.util.concurrent.atomic.AtomicInteger").init().get(), 0);
assert("init(9)", createObject("java", "java.util.concurrent.atomic.AtomicInteger").init(9).get(), 9);

holder = { counter: ai };
holder.counter.set(99);
assert("shared reference sees write", ai.get(), 99);

suiteEnd();
</cfscript>
