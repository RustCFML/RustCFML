<cfscript>
suiteBegin("java.lang.ThreadLocal");

tl = createObject("java", "java.lang.ThreadLocal").init();
assertTrue("get() before set() is null", isNull(tl.get()));

tl.set("first");
assert("get() after set()", tl.get(), "first");
tl.set("second");
assert("set() overwrites", tl.get(), "second");

tl.remove();
assertTrue("get() after remove() is null", isNull(tl.get()));

// Two instances do not share a slot
a = createObject("java", "java.lang.ThreadLocal").init();
b = createObject("java", "java.lang.ThreadLocal").init();
a.set(1);
assertTrue("a second instance is independent", isNull(b.get()));

// A value set on this thread is not visible on another one, and vice versa
tl.set("request-thread");
thread name="tlWorker" tl="#tl#" {
    thread.before = isNull(attributes.tl.get()) ? "null" : attributes.tl.get();
    attributes.tl.set("worker-thread");
    thread.after = attributes.tl.get();
}
threadJoin("tlWorker");
assert("worker does not see the request thread's value", cfthread.tlWorker.before, "null");
assert("worker sees its own value", cfthread.tlWorker.after, "worker-thread");
assert("request thread value untouched by the worker", tl.get(), "request-thread");

suiteEnd();
</cfscript>
