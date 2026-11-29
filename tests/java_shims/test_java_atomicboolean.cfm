<cfscript>
suiteBegin("java.util.concurrent.atomic.AtomicBoolean");

ab = createObject("java", "java.util.concurrent.atomic.AtomicBoolean").init(false);
assertFalse("init(false) get", ab.get());
assertTrue("compareAndSet(false,true) succeeds", ab.compareAndSet(false, true));
assertTrue("value flipped", ab.get());
assertFalse("compareAndSet(false,true) fails when true", ab.compareAndSet(false, true));
assertTrue("value unchanged after failed CAS", ab.get());

ab.set(false);
assertFalse("set(false)", ab.get());
assertFalse("getAndSet returns previous", ab.getAndSet(true));
assertTrue("getAndSet stored new", ab.get());
ab.lazySet(false);
assertFalse("lazySet", ab.get());
assert("toString", ab.toString(), "false");

assertFalse("no-arg init defaults false", createObject("java", "java.util.concurrent.atomic.AtomicBoolean").init().get());
assertTrue("init(true)", createObject("java", "java.util.concurrent.atomic.AtomicBoolean").init(true).get());

// Reference semantics: a write through one handle is seen by another.
holder = { flag: ab };
holder.flag.set(true);
assertTrue("shared reference sees write", ab.get());

suiteEnd();
</cfscript>
