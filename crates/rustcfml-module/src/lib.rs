//! Write a RustCFML extension in safe Rust.
//!
//! The raw [`cfml_module_abi`] surface is a C ABI full of raw pointers and
//! status codes. Nobody should write that by hand, so this crate wraps it: you
//! write ordinary functions taking `&Ctx` and `&[Value]` and returning
//! `Result<Value>`, list them in [`module!`], and the macro generates the
//! `extern "C"` layer.
//!
//! ```ignore
//! use rustcfml_module::{module, Ctx, Result, Value};
//!
//! fn greet(ctx: &Ctx, args: &[Value]) -> Result<Value> {
//!     let name = args.first().map(|v| v.to_string()).unwrap_or_else(|| "World".into());
//!     Ok(ctx.string(format!("Hello, {name}")))
//! }
//!
//! module! {
//!     name: "greeter",
//!     version: "0.1.0",
//!     bifs: { "rustGreet" => greet },
//! }
//! ```
//!
//! # Two things that are deliberate, not accidental
//!
//! **`Value` is a borrowed handle, not an owned value.** You pay one host call
//! per field you actually touch, and a 10,000-row query passed as an argument
//! is never copied. A `Value` cannot outlive the call it came from — the borrow
//! checker enforces what the ABI's generation tag would otherwise only catch at
//! runtime.
//!
//! **Class methods take `&self`, not `&mut self`.** Interior mutability is
//! required from day one, because it is what lets the host dispatch a module's
//! methods without holding an exclusive lock once CFML re-entry arrives. Use a
//! `Mutex` or an atomic; the host asserts `Send + Sync` by contract.

use core::ffi::c_void;
use core::sync::atomic::{AtomicPtr, Ordering};

pub use cfml_module_abi as abi;
use abi::{HostVtable, StrRef, ValueHandle};

// ---------------------------------------------------------------------------
// The host vtable, installed once at load
// ---------------------------------------------------------------------------

static HOST: AtomicPtr<HostVtable> = AtomicPtr::new(core::ptr::null_mut());

/// Install the host's service table. Called by the generated `on_load`.
///
/// # Safety
/// `vtable` must live for the process (the host's does; extensions are never
/// unloaded).
pub unsafe fn install_host(vtable: *const HostVtable) {
    HOST.store(vtable as *mut HostVtable, Ordering::Release);
}

fn host() -> &'static HostVtable {
    let p = HOST.load(Ordering::Acquire);
    assert!(!p.is_null(), "rustcfml-module: host vtable not installed — was on_load skipped?");
    unsafe { &*p }
}

/// The tier the loaded host implements. Compare against [`abi::tier`] before
/// using anything beyond values.
pub fn host_tier() -> u32 {
    host().tier
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// The CFML error a failed call raises.
#[derive(Debug, Clone)]
pub struct Error {
    pub kind: u32,
    pub custom_type: String,
    pub message: String,
}

impl Error {
    pub fn new(message: impl Into<String>) -> Error {
        Error {
            kind: abi::error_type::APPLICATION,
            custom_type: String::new(),
            message: message.into(),
        }
    }

    /// An expression error — the category CFML uses for a bad argument.
    pub fn expression(message: impl Into<String>) -> Error {
        Error { kind: abi::error_type::EXPRESSION, ..Error::new(message) }
    }

    /// A custom-typed error, catchable by `<cfcatch type="my.type">`.
    pub fn custom(custom_type: impl Into<String>, message: impl Into<String>) -> Error {
        Error {
            kind: abi::error_type::CUSTOM,
            custom_type: custom_type.into(),
            message: message.into(),
        }
    }
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = core::result::Result<T, Error>;

fn status(code: u32, what: &str) -> Result<()> {
    if code == abi::status::OK {
        return Ok(());
    }
    let reason = match code {
        abi::status::BAD_HANDLE => "the value handle is stale or invalid",
        abi::status::WRONG_TYPE => "the value is of the wrong type",
        abi::status::NOT_FOUND => "no such key or index",
        abi::status::BAD_CTX => "the ctx is not valid for this call",
        abi::status::UNSUPPORTED => "this host does not provide that capability",
        abi::status::UNLOCKED => "the shared scope is not locked; take ctx.lock() before writing it",
        abi::status::TIMEOUT => "timed out waiting for the lock",
        abi::status::NO_SCOPE => "no such scope, or no VM in this context",
        abi::status::NOT_CATCHABLE => {
            "the request is ending (an abort, a redirect or a request timeout), which cannot be caught"
        }
        _ => "unknown host error",
    };
    Err(Error::expression(format!("{what}: {reason}")))
}

// ---------------------------------------------------------------------------
// Ctx
// ---------------------------------------------------------------------------

/// The per-call context. Every entry point receives one, and it is the only
/// way to make a value or raise an error.
///
/// It is `!Send`, `!Sync` and carries no lifetime you can escape: storing one
/// and using it on a later request is the mistake the ABI's generation tag
/// exists to catch, and this type makes it hard to reach that point.
pub struct Ctx {
    raw: *mut abi::Ctx,
    _not_send: core::marker::PhantomData<*const ()>,
}

impl Ctx {
    /// # Safety
    /// `raw` must be the pointer the host passed for the call in progress.
    pub unsafe fn from_raw(raw: *mut abi::Ctx) -> Ctx {
        Ctx { raw, _not_send: core::marker::PhantomData }
    }

    fn wrap(&self, h: ValueHandle) -> Value<'_> {
        Value { h, ctx: self }
    }

    pub fn null(&self) -> Value<'_> {
        self.wrap(unsafe { (host().new_null)(self.raw) })
    }

    pub fn bool(&self, v: bool) -> Value<'_> {
        self.wrap(unsafe { (host().new_bool)(self.raw, v) })
    }

    pub fn int(&self, v: i64) -> Value<'_> {
        self.wrap(unsafe { (host().new_int)(self.raw, v) })
    }

    pub fn double(&self, v: f64) -> Value<'_> {
        self.wrap(unsafe { (host().new_double)(self.raw, v) })
    }

    /// A CFML timespan — numerically a count of fractional days.
    pub fn timespan(&self, days: f64) -> Value<'_> {
        self.wrap(unsafe { (host().new_timespan)(self.raw, days) })
    }

    pub fn string(&self, v: impl AsRef<str>) -> Value<'_> {
        let s = v.as_ref();
        self.wrap(unsafe { (host().new_string)(self.raw, StrRef::new(s)) })
    }

    pub fn binary(&self, v: &[u8]) -> Value<'_> {
        let r = StrRef { ptr: v.as_ptr(), len: v.len() };
        self.wrap(unsafe { (host().new_binary)(self.raw, r) })
    }

    pub fn array(&self) -> Value<'_> {
        self.wrap(unsafe { (host().arr_new)(self.raw, 0) })
    }

    pub fn array_with_capacity(&self, n: usize) -> Value<'_> {
        self.wrap(unsafe { (host().arr_new)(self.raw, n) })
    }

    pub fn strukt(&self) -> Value<'_> {
        self.wrap(unsafe { (host().struct_new)(self.raw) })
    }

    /// A query with the given column names and no rows.
    pub fn query(&self, columns: &[&str]) -> Result<Value<'_>> {
        let cols = self.array_with_capacity(columns.len());
        for c in columns {
            cols.push(self.string(c))?;
        }
        Ok(self.wrap(unsafe { (host().query_new)(self.raw, cols.h) }))
    }

    /// "Return the receiver" — the fluent self-handle. Only valid as the return
    /// value of a native class method.
    pub fn this(&self) -> Value<'_> {
        self.wrap(ValueHandle::SELF)
    }

    /// Hand a module-owned instance to the host as a CFML native object, so a
    /// BIF can return one of the module's own classes.
    pub fn new_object<C: NativeClass>(&self, instance: C) -> Value<'_> {
        let data = Box::into_raw(Box::new(instance)) as *mut c_void;
        self.wrap(unsafe { (host().new_native)(self.raw, data, class_vtable::<C>()) })
    }
}

// ---------------------------------------------------------------------------
// Value
// ---------------------------------------------------------------------------

/// A borrowed handle onto a host-owned CFML value.
///
/// Reading costs one indirect call per field you touch; nothing is copied
/// until you ask for it. The lifetime ties it to its call, so it cannot be
/// stored across requests.
#[derive(Copy, Clone)]
pub struct Value<'a> {
    h: ValueHandle,
    ctx: &'a Ctx,
}

impl<'a> Value<'a> {
    pub fn handle(self) -> ValueHandle {
        self.h
    }

    pub fn kind(self) -> u32 {
        unsafe { (host().val_type)(self.ctx.raw, self.h) }
    }

    pub fn is_null(self) -> bool {
        self.kind() == abi::ty::NULL
    }

    /// CFML truthiness — `true`, `"yes"`, `1`, a non-empty query, …
    pub fn is_true(self) -> bool {
        let mut out = false;
        unsafe { (host().val_is_true)(self.ctx.raw, self.h, &mut out) };
        out
    }

    /// The string contents, without copying — only for an actual string.
    pub fn as_str(self) -> Result<&'a str> {
        let mut r = StrRef::EMPTY;
        status(unsafe { (host().val_str)(self.ctx.raw, self.h, &mut r) }, "as_str")?;
        Ok(unsafe { r.as_str() })
    }

    /// The bytes of a Binary value, without copying.
    pub fn as_bytes(self) -> Result<&'a [u8]> {
        let mut r = StrRef::EMPTY;
        status(unsafe { (host().val_bytes)(self.ctx.raw, self.h, &mut r) }, "as_bytes")?;
        if r.ptr.is_null() {
            return Ok(&[]);
        }
        Ok(unsafe { core::slice::from_raw_parts(r.ptr, r.len) })
    }

    pub fn as_i64(self) -> Result<i64> {
        let mut out = 0i64;
        status(unsafe { (host().val_i64)(self.ctx.raw, self.h, &mut out) }, "as_i64")?;
        Ok(out)
    }

    pub fn as_f64(self) -> Result<f64> {
        let mut out = 0f64;
        status(unsafe { (host().val_f64)(self.ctx.raw, self.h, &mut out) }, "as_f64")?;
        Ok(out)
    }

    pub fn as_bool(self) -> Result<bool> {
        let mut out = false;
        status(unsafe { (host().val_bool)(self.ctx.raw, self.h, &mut out) }, "as_bool")?;
        Ok(out)
    }

    // ---- arrays ----------------------------------------------------------

    pub fn len(self) -> Result<usize> {
        let mut out = 0usize;
        status(unsafe { (host().arr_len)(self.ctx.raw, self.h, &mut out) }, "len")?;
        Ok(out)
    }

    pub fn is_empty(self) -> Result<bool> {
        Ok(self.len()? == 0)
    }

    /// Zero-based, unlike CFML itself. The ABI is not the place for 1-based
    /// arithmetic; convert at your own API's edge if it matters.
    pub fn get(self, index: usize) -> Value<'a> {
        self.ctx.wrap(unsafe { (host().arr_get)(self.ctx.raw, self.h, index) })
    }

    pub fn set(self, index: usize, v: Value<'_>) -> Result<()> {
        status(unsafe { (host().arr_set)(self.ctx.raw, self.h, index, v.h) }, "set")
    }

    pub fn push(self, v: Value<'_>) -> Result<()> {
        status(unsafe { (host().arr_push)(self.ctx.raw, self.h, v.h) }, "push")
    }

    /// Every element, as a Vec of handles. One crossing per element — use it
    /// when you are going to touch them all anyway.
    pub fn to_vec(self) -> Result<Vec<Value<'a>>> {
        let n = self.len()?;
        Ok((0..n).map(|i| self.get(i)).collect())
    }

    // ---- structs ---------------------------------------------------------

    /// Case-insensitive, like every CFML key lookup.
    pub fn key(self, name: &str) -> Value<'a> {
        self.ctx.wrap(unsafe { (host().struct_get)(self.ctx.raw, self.h, StrRef::new(name)) })
    }

    pub fn put(self, name: &str, v: Value<'_>) -> Result<()> {
        status(
            unsafe { (host().struct_set)(self.ctx.raw, self.h, StrRef::new(name), v.h) },
            "put",
        )
    }

    pub fn has_key(self, name: &str) -> bool {
        let mut out = false;
        unsafe { (host().struct_has)(self.ctx.raw, self.h, StrRef::new(name), &mut out) };
        out
    }

    pub fn remove(self, name: &str) -> Result<()> {
        status(
            unsafe { (host().struct_delete)(self.ctx.raw, self.h, StrRef::new(name)) },
            "remove",
        )
    }

    pub fn key_count(self) -> Result<usize> {
        let mut out = 0usize;
        status(unsafe { (host().struct_len)(self.ctx.raw, self.h, &mut out) }, "key_count")?;
        Ok(out)
    }

    /// Keys in insertion order.
    pub fn keys(self) -> Result<Vec<&'a str>> {
        let n = self.key_count()?;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let mut r = StrRef::EMPTY;
            status(
                unsafe { (host().struct_key_at)(self.ctx.raw, self.h, i, &mut r) },
                "keys",
            )?;
            out.push(unsafe { r.as_str() });
        }
        Ok(out)
    }

    // ---- queries ---------------------------------------------------------

    pub fn query_columns(self) -> Result<Vec<&'a str>> {
        let mut n = 0usize;
        status(unsafe { (host().query_cols)(self.ctx.raw, self.h, &mut n) }, "query_columns")?;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let mut r = StrRef::EMPTY;
            status(
                unsafe { (host().query_col_name)(self.ctx.raw, self.h, i, &mut r) },
                "query_columns",
            )?;
            out.push(unsafe { r.as_str() });
        }
        Ok(out)
    }

    pub fn query_row_count(self) -> Result<usize> {
        let mut out = 0usize;
        status(unsafe { (host().query_rows)(self.ctx.raw, self.h, &mut out) }, "query_row_count")?;
        Ok(out)
    }

    /// Zero-based row and column.
    pub fn query_cell(self, row: usize, col: usize) -> Value<'a> {
        self.ctx.wrap(unsafe { (host().query_cell)(self.ctx.raw, self.h, row, col) })
    }

    pub fn query_column_index(self, name: &str) -> Result<usize> {
        let mut out = 0usize;
        status(
            unsafe { (host().query_col_index)(self.ctx.raw, self.h, StrRef::new(name), &mut out) },
            "query_column_index",
        )?;
        Ok(out)
    }

    /// A whole column as an array — **one** crossing rather than one per row.
    /// This is the bulk read; reach for it before looping `query_cell`.
    pub fn query_column(self, col: usize) -> Value<'a> {
        self.ctx.wrap(unsafe { (host().query_col_values)(self.ctx.raw, self.h, col) })
    }

    pub fn query_set_cell(self, row: usize, col: usize, v: Value<'_>) -> Result<()> {
        status(
            unsafe { (host().query_set_cell)(self.ctx.raw, self.h, row, col, v.h) },
            "query_set_cell",
        )
    }

    /// Append a row from an array of cell values, in column order.
    pub fn query_add_row(self, row: Value<'_>) -> Result<()> {
        status(unsafe { (host().query_add_row)(self.ctx.raw, self.h, row.h) }, "query_add_row")
    }

    // ---- components and natives ------------------------------------------

    pub fn component_name(self) -> Result<&'a str> {
        let mut r = StrRef::EMPTY;
        status(
            unsafe { (host().component_name)(self.ctx.raw, self.h, &mut r) },
            "component_name",
        )?;
        Ok(unsafe { r.as_str() })
    }

    pub fn native_class_name(self) -> Result<&'a str> {
        let mut r = StrRef::EMPTY;
        status(
            unsafe { (host().native_class_name)(self.ctx.raw, self.h, &mut r) },
            "native_class_name",
        )?;
        Ok(unsafe { r.as_str() })
    }
}

impl core::fmt::Display for Value<'_> {
    /// CFML's own stringification, for any value.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let h = unsafe { (host().val_to_string)(self.ctx.raw, self.h) };
        let mut r = StrRef::EMPTY;
        let code = unsafe { (host().val_str)(self.ctx.raw, h, &mut r) };
        if code == abi::status::OK {
            f.write_str(unsafe { r.as_str() })
        } else {
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------
// Native classes
// ---------------------------------------------------------------------------

/// A Rust type exposed to CFML as a class.
///
/// Note `&self` on every method. Interior mutability is required, not
/// suggested: the host asserts `Send + Sync` for you, and dispatching without
/// an exclusive lock is what makes CFML re-entry possible later without a
/// breaking change to this trait.
pub trait NativeClass: Send + Sync + Sized + 'static {
    /// The name CFML sees, e.g. in `getMetadata()` and `writeDump`.
    const CLASS_NAME: &'static str;

    /// `createObject( "rust", CLASS_NAME, … )`.
    fn new(ctx: &Ctx, args: &[Value]) -> Result<Self>;

    fn call<'a>(&self, ctx: &'a Ctx, method: &str, args: &[Value<'a>]) -> Result<Value<'a>>;

    /// Comma-separated parameter names for `method`, in positional order, so a
    /// NAMED call binds correctly. Returning `None` makes the host **refuse**
    /// named arguments for that method rather than binding them by position —
    /// which is a silent wrong answer, so the refusal is deliberate.
    fn method_params(_method: &str) -> Option<&'static str> {
        None
    }

    /// `this.X` read fall-through for `component extends="rust:…"`. `None`
    /// declines and lets the CFC's own struct answer.
    fn get_property<'a>(&self, _ctx: &'a Ctx, _name: &str) -> Option<Result<Value<'a>>> {
        None
    }

    /// `this.X` write fall-through. `None` declines.
    fn set_property(&self, _ctx: &Ctx, _name: &str, _value: Value) -> Option<Result<()>> {
        None
    }
}

/// Turn a `Result` into what the ABI wants: a handle, or a thrown error and
/// [`ValueHandle::NULL`].
fn finish(ctx: &Ctx, r: Result<Value>) -> ValueHandle {
    match r {
        Ok(v) => v.h,
        Err(e) => {
            unsafe {
                (host().throw)(
                    ctx.raw,
                    e.kind,
                    StrRef::new(&e.custom_type),
                    StrRef::new(&e.message),
                    ValueHandle::NULL,
                )
            };
            ValueHandle::NULL
        }
    }
}

/// Run module code with panics turned into CFML errors.
///
/// The host catches too, as a backstop, but catching here produces a much
/// better message: we still know which function panicked.
fn guard<F: FnOnce() -> ValueHandle + std::panic::UnwindSafe>(
    ctx: &Ctx,
    what: &str,
    f: F,
) -> ValueHandle {
    match std::panic::catch_unwind(f) {
        Ok(h) => h,
        Err(payload) => {
            let detail = payload
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_string());
            finish(ctx, Err(Error::new(format!("{what} panicked: {detail}"))))
        }
    }
}

#[doc(hidden)]
pub mod internal {
    //! Machinery the [`module!`] macro emits. Not a stable surface.

    use super::*;

    /// One declared BIF, as a type so the trampoline can be a generic
    /// `extern "C"` function. `macro_rules!` cannot build an identifier out of
    /// a string literal, and this sidesteps needing to: the macro declares an
    /// anonymous unit struct per entry inside the `static` initialiser.
    pub trait Bif {
        const NAME: &'static str;
        fn call<'a>(ctx: &'a Ctx, args: &[Value<'a>]) -> Result<Value<'a>>;
    }

    /// How many arguments are borrowed without touching the heap.
    ///
    /// Almost every CFML call is under this, and the `Vec` it replaces was a
    /// malloc/free pair on every single crossing — material on a BIF whose whole
    /// job takes a few hundred nanoseconds.
    const INLINE_ARGS: usize = 8;

    /// Borrow the host's argument array as `Value`s for the duration of `f`.
    ///
    /// # Safety
    /// `args` must point to `argc` initialised `ValueHandle`s that stay valid
    /// for the call (the host's contract for every shim below), or `argc`
    /// must be 0. A safe signature here let any caller build a slice from an
    /// arbitrary pointer.
    pub unsafe fn with_args<'a, R>(
        ctx: &'a Ctx,
        args: *const ValueHandle,
        argc: usize,
        f: impl FnOnce(&[Value<'a>]) -> R,
    ) -> R {
        if argc == 0 {
            return f(&[]);
        }
        // SAFETY: the caller guarantees `args` points to `argc` live handles.
        let handles = unsafe { core::slice::from_raw_parts(args, argc) };
        if argc <= INLINE_ARGS {
            // Build on the stack. `Value` is Copy and two words wide, so a
            // fixed array costs nothing and skips the allocation entirely.
            let first = Value { h: handles[0], ctx };
            let mut buf = [first; INLINE_ARGS];
            for (i, h) in handles.iter().enumerate() {
                buf[i] = Value { h: *h, ctx };
            }
            return f(&buf[..argc]);
        }
        let spilled: Vec<Value> = handles.iter().map(|h| Value { h: *h, ctx }).collect();
        f(&spilled)
    }

    /// Split a tag handler's three host arguments — attributes, body (NULL
    /// when the tag had none) and children — tolerating a short list.
    pub fn tag_args<'a>(
        ctx: &'a Ctx,
        args: &[Value<'a>],
    ) -> (Value<'a>, Option<Value<'a>>, Value<'a>) {
        let attributes = args.first().copied().unwrap_or_else(|| ctx.strukt());
        let body = args.get(1).copied().filter(|v| !v.is_null());
        let children = args.get(2).copied().unwrap_or_else(|| ctx.array());
        (attributes, body, children)
    }

    /// Wrap a raw handle the host handed us.
    pub fn value_from<'a>(ctx: &'a Ctx, h: ValueHandle) -> Value<'a> {
        Value { h, ctx }
    }

    /// # Safety
    /// Called by the host with a live ctx and `argc` valid handles.
    pub unsafe extern "C-unwind" fn bif_shim<B: Bif>(
        raw: *mut abi::Ctx,
        args: *const ValueHandle,
        argc: usize,
    ) -> ValueHandle {
        let ctx = Ctx::from_raw(raw);
        with_args(&ctx, args, argc, |values| {
            guard(
                &ctx,
                B::NAME,
                std::panic::AssertUnwindSafe(|| finish(&ctx, B::call(&ctx, values))),
            )
        })
    }

    /// # Safety
    /// Called by the host with a live ctx and `argc` valid handles.
    pub unsafe extern "C-unwind" fn class_ctor<C: NativeClass>(
        raw: *mut abi::Ctx,
        args: *const ValueHandle,
        argc: usize,
        out: *mut *mut c_void,
    ) -> u32 {
        let ctx = Ctx::from_raw(raw);
        let built = with_args(&ctx, args, argc, |values| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| C::new(&ctx, values)))
        });
        match built {
            Ok(Ok(instance)) => {
                *out = Box::into_raw(Box::new(instance)) as *mut c_void;
                abi::status::OK
            }
            Ok(Err(e)) => {
                throw(raw, &e);
                1
            }
            Err(_) => {
                throw(raw, &Error::new(format!("{}: constructor panicked", C::CLASS_NAME)));
                1
            }
        }
    }

    /// Tell the engine why `on_load` failed, so it can say so.
    pub fn refuse_load(ctx: &Ctx, e: &Error) -> u32 {
        throw(ctx.raw, e);
        1
    }

    fn throw(raw: *mut abi::Ctx, e: &Error) {
        unsafe {
            (host().throw)(
                raw,
                e.kind,
                StrRef::new(&e.custom_type),
                StrRef::new(&e.message),
                ValueHandle::NULL,
            )
        };
    }
}

// ---- the generated class vtable -------------------------------------------

unsafe extern "C" fn vt_class_name<C: NativeClass>(_data: *mut c_void) -> StrRef {
    StrRef::new(C::CLASS_NAME)
}

unsafe extern "C-unwind" fn vt_call_method<C: NativeClass>(
    raw: *mut abi::Ctx,
    data: *mut c_void,
    name: StrRef,
    args: *const ValueHandle,
    argc: usize,
) -> ValueHandle {
    let ctx = Ctx::from_raw(raw);
    let this = &*(data as *const C);
    let method = name.as_str();
    internal::with_args(&ctx, args, argc, |values| {
        guard(
            &ctx,
            C::CLASS_NAME,
            std::panic::AssertUnwindSafe(|| finish(&ctx, this.call(&ctx, method, values))),
        )
    })
}

// The three plain `extern "C"` entries below (`method_params`, `drop_fn` for
// a class and a driver) run module code with no host `with_call` backstop,
// and unwinding out of an `extern "C"` fn aborts the process. Each catches a
// panic itself, so a panicking `Drop` or `method_params` cannot take the
// server down. (`class_name` returns a constant and cannot panic.)

unsafe extern "C" fn vt_method_params<C: NativeClass>(
    _data: *mut c_void,
    name: StrRef,
    out: *mut StrRef,
) -> u32 {
    let declared = std::panic::catch_unwind(|| C::method_params(name.as_str())).unwrap_or(None);
    match declared {
        Some(list) => {
            *out = StrRef::new(list);
            abi::status::OK
        }
        None => {
            *out = StrRef::EMPTY;
            abi::status::NOT_FOUND
        }
    }
}

unsafe extern "C-unwind" fn vt_get_property<C: NativeClass>(
    raw: *mut abi::Ctx,
    data: *mut c_void,
    name: StrRef,
    out: *mut ValueHandle,
) -> u32 {
    let ctx = Ctx::from_raw(raw);
    let this = &*(data as *const C);
    match this.get_property(&ctx, name.as_str()) {
        None => abi::status::NOT_FOUND,
        Some(r) => {
            *out = finish(&ctx, r);
            abi::status::OK
        }
    }
}

unsafe extern "C-unwind" fn vt_set_property<C: NativeClass>(
    raw: *mut abi::Ctx,
    data: *mut c_void,
    name: StrRef,
    value: ValueHandle,
) -> u32 {
    let ctx = Ctx::from_raw(raw);
    let this = &*(data as *const C);
    let v = Value { h: value, ctx: &ctx };
    match this.set_property(&ctx, name.as_str(), v) {
        None => abi::status::NOT_FOUND,
        Some(Ok(())) => abi::status::OK,
        Some(Err(e)) => {
            (host().throw)(
                raw,
                e.kind,
                StrRef::new(&e.custom_type),
                StrRef::new(&e.message),
                ValueHandle::NULL,
            );
            1
        }
    }
}

unsafe extern "C" fn vt_drop<C: NativeClass>(data: *mut c_void) {
    if !data.is_null() {
        let boxed = Box::from_raw(data as *mut C);
        // A panic in `Drop for C` is reported by the panic hook and otherwise
        // ignored: there is no caller to hand an error to.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || drop(boxed)));
    }
}

// ---- database-driver shims ------------------------------------------------

/// Stage `e` as the pending host error and return a failure status.
unsafe fn raise(raw: *mut abi::Ctx, e: &Error) -> u32 {
    (host().throw)(
        raw,
        e.kind,
        StrRef::new(&e.custom_type),
        StrRef::new(&e.message),
        ValueHandle::NULL,
    );
    1
}

unsafe extern "C-unwind" fn drv_execute<D: DbDriver>(
    raw: *mut abi::Ctx,
    data: *mut c_void,
    sql: StrRef,
    params: ValueHandle,
    return_type: StrRef,
) -> ValueHandle {
    let ctx = Ctx::from_raw(raw);
    let this = &*(data as *const D);
    let p = Value { h: params, ctx: &ctx };
    finish(&ctx, this.execute(&ctx, sql.as_str(), p, return_type.as_str()))
}

unsafe extern "C-unwind" fn drv_begin<D: DbDriver>(
    raw: *mut abi::Ctx,
    data: *mut c_void,
    isolation: StrRef,
    out: *mut *mut c_void,
) -> u32 {
    let ctx = Ctx::from_raw(raw);
    let this = &*(data as *const D);
    match this.begin(&ctx, isolation.as_str()) {
        // A driver that left `begin` at its default but did not set
        // `SUPPORTS_TRANSACTIONS = false` still advertises the entry.
        None => raise(raw, &Error::new("this driver does not support transactions")),
        Some(Err(e)) => raise(raw, &e),
        Some(Ok(txn)) => {
            *out = Box::into_raw(Box::new(txn)) as *mut c_void;
            abi::status::OK
        }
    }
}

unsafe extern "C-unwind" fn drv_txn_execute<D: DbDriver>(
    raw: *mut abi::Ctx,
    txn: *mut c_void,
    sql: StrRef,
    params: ValueHandle,
    return_type: StrRef,
) -> ValueHandle {
    let ctx = Ctx::from_raw(raw);
    let t = &mut *(txn as *mut Box<dyn DbTransaction>);
    let p = Value { h: params, ctx: &ctx };
    finish(&ctx, t.execute(&ctx, sql.as_str(), p, return_type.as_str()))
}

unsafe extern "C-unwind" fn drv_txn_commit<D: DbDriver>(
    raw: *mut abi::Ctx,
    txn: *mut c_void,
) -> u32 {
    let ctx = Ctx::from_raw(raw);
    let mut t = Box::from_raw(txn as *mut Box<dyn DbTransaction>);
    match t.commit(&ctx) {
        Ok(()) => abi::status::OK,
        Err(e) => raise(raw, &e),
    }
}

unsafe extern "C-unwind" fn drv_txn_rollback<D: DbDriver>(
    raw: *mut abi::Ctx,
    txn: *mut c_void,
) -> u32 {
    let ctx = Ctx::from_raw(raw);
    let mut t = Box::from_raw(txn as *mut Box<dyn DbTransaction>);
    match t.rollback(&ctx) {
        Ok(()) => abi::status::OK,
        Err(e) => raise(raw, &e),
    }
}

unsafe extern "C-unwind" fn drv_txn_savepoint<D: DbDriver>(
    raw: *mut abi::Ctx,
    txn: *mut c_void,
    op: u32,
    name: StrRef,
) -> u32 {
    let ctx = Ctx::from_raw(raw);
    let t = &mut *(txn as *mut Box<dyn DbTransaction>);
    if !t.supports_savepoints() {
        return raise(raw, &Error::new("this driver does not support savepoints"));
    }
    let r = match op {
        abi::savepoint_op::SET => t.savepoint(&ctx, name.as_str()),
        abi::savepoint_op::RELEASE => t.release_savepoint(&ctx, name.as_str()),
        _ => t.rollback_to_savepoint(&ctx, name.as_str()),
    };
    match r {
        Ok(()) => abi::status::OK,
        Err(e) => raise(raw, &e),
    }
}

unsafe extern "C-unwind" fn drv_dbinfo<D: DbDriver>(
    raw: *mut abi::Ctx,
    data: *mut c_void,
    info_type: StrRef,
    attrs: ValueHandle,
) -> ValueHandle {
    let ctx = Ctx::from_raw(raw);
    let this = &*(data as *const D);
    let a = Value { h: attrs, ctx: &ctx };
    match this.dbinfo(&ctx, info_type.as_str(), a) {
        // Declining is OK + NULL; the engine then answers it itself.
        None => ValueHandle::NULL,
        Some(r) => finish(&ctx, r),
    }
}

unsafe extern "C" fn drv_drop<D: DbDriver>(data: *mut c_void) {
    if !data.is_null() {
        let boxed = Box::from_raw(data as *mut D);
        // See `vt_drop`: a panicking `Drop` must not unwind out of `extern "C"`.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || drop(boxed)));
    }
}

/// Constructor shim for a driver — same shape as [`internal::class_ctor`].
#[doc(hidden)]
pub unsafe extern "C-unwind" fn driver_ctor<D: DbDriver>(
    raw: *mut abi::Ctx,
    args: *const ValueHandle,
    argc: usize,
    out: *mut *mut c_void,
) -> u32 {
    let ctx = Ctx::from_raw(raw);
    internal::with_args(&ctx, args, argc, |values| match D::new(&ctx, values) {
        Ok(instance) => {
            *out = Box::into_raw(Box::new(instance)) as *mut c_void;
            abi::status::OK
        }
        Err(e) => raise(raw, &e),
    })
}

/// Holder for the per-driver method table — see [`Vt`] for why this is an
/// associated `const` rather than a `static`.
pub struct DrvVt<D>(core::marker::PhantomData<D>);

impl<D: DbDriver> DrvVt<D> {
    pub const TABLE: abi::DbDriverVtable = abi::DbDriverVtable {
        size: core::mem::size_of::<abi::DbDriverVtable>(),
        execute: drv_execute::<D>,
        begin: if D::SUPPORTS_TRANSACTIONS { Some(drv_begin::<D>) } else { None },
        txn_execute: if D::SUPPORTS_TRANSACTIONS { Some(drv_txn_execute::<D>) } else { None },
        txn_commit: if D::SUPPORTS_TRANSACTIONS { Some(drv_txn_commit::<D>) } else { None },
        txn_rollback: if D::SUPPORTS_TRANSACTIONS { Some(drv_txn_rollback::<D>) } else { None },
        txn_savepoint: if D::SUPPORTS_TRANSACTIONS { Some(drv_txn_savepoint::<D>) } else { None },
        dbinfo: Some(drv_dbinfo::<D>),
        drop_fn: drv_drop::<D>,
    };
}

/// The `#[repr(C)]` driver table for `D`, with process lifetime.
pub const fn driver_vtable<D: DbDriver>() -> *const abi::DbDriverVtable {
    &DrvVt::<D>::TABLE
}

/// Holder for the per-class method table.
///
/// An associated `const` can be generic where a `static` cannot, and a table of
/// nothing but function pointers and a `usize` is const-promotable — so each
/// class gets one `'static` vtable with no allocation, no lock and no leak.
pub struct Vt<C>(core::marker::PhantomData<C>);

impl<C: NativeClass> Vt<C> {
    pub const TABLE: abi::NativeClassVtable = abi::NativeClassVtable {
        size: core::mem::size_of::<abi::NativeClassVtable>(),
        class_name: vt_class_name::<C>,
        call_method: vt_call_method::<C>,
        method_params: vt_method_params::<C>,
        get_property: vt_get_property::<C>,
        set_property: vt_set_property::<C>,
        drop_fn: vt_drop::<C>,
    };
}

/// The `#[repr(C)]` method table for `C`, with process lifetime.
pub const fn class_vtable<C: NativeClass>() -> *const abi::NativeClassVtable {
    &Vt::<C>::TABLE
}

// ---------------------------------------------------------------------------
// Database drivers
// ---------------------------------------------------------------------------

/// A database backend an extension provides, reached as an ordinary datasource.
///
/// Implement [`Self::execute`] and the datasource works with `queryExecute`,
/// `<cfquery>`, `cfqueryparam`, every return type and `maxrows`. The rest is
/// optional and each piece is independent: implement [`Self::begin`] to get
/// `transaction { }`, [`Self::dbinfo`] to answer `<cfdbinfo>`. Leave one out
/// and the engine reports it as unsupported rather than guessing.
///
/// One instance is built at load and shared by every request, so it is
/// `Send + Sync` and owns its own synchronisation.
pub trait DbDriver: Send + Sync + Sized + 'static {
    /// The driver KIND this backs, as a datasource's `driver` key names it —
    /// `"greptimedb"`, not the name of one particular datasource.
    ///
    /// Every datasource configured with this `driver` gets its own instance,
    /// built with that datasource's settings. The kind is also usable as a
    /// datasource name directly, so `datasource="greptimedb"` works with no
    /// configuration at all for the simple case.
    const DRIVER: &'static str;

    /// Build the driver. `args[0]` is the datasource's configuration as a
    /// struct — `host`, `port`, `database`, `username`, `password`,
    /// `connectionString` and anything else that was declared — or an empty
    /// struct when the engine is building the kind's default datasource.
    fn new(ctx: &Ctx, args: &[Value]) -> Result<Self>;

    /// Run one statement. `params` is an array of already-normalised values —
    /// the engine flattens `cfqueryparam` structs first — and `return_type` is
    /// `"query"`, `"array"` or `"struct:<columnKey>"`.
    fn execute<'a>(
        &self,
        ctx: &'a Ctx,
        sql: &str,
        params: Value<'a>,
        return_type: &str,
    ) -> Result<Value<'a>>;

    /// Whether this driver implements [`DbDriver::begin`]. The method table
    /// only advertises the transaction entries when this is `true`, so the
    /// host can tell a driver without transactions from one with them.
    /// Defaults to `true` so existing drivers that override `begin` keep
    /// working; a driver with no transactions should set it to `false`.
    const SUPPORTS_TRANSACTIONS: bool = true;

    /// Open a transaction. `None` — the default — means this driver has none,
    /// and `transaction { }` against it reports that rather than silently
    /// running the statements unprotected.
    fn begin(&self, _ctx: &Ctx, _isolation: &str) -> Option<Result<Box<dyn DbTransaction>>> {
        None
    }

    /// Answer a `<cfdbinfo type="...">`. `None` declines, so a driver can
    /// answer `version`/`tables`/`columns` and let the engine handle the rest.
    fn dbinfo<'a>(
        &self,
        _ctx: &'a Ctx,
        _info_type: &str,
        _attrs: Value<'a>,
    ) -> Option<Result<Value<'a>>> {
        None
    }
}

/// An open transaction belonging to a [`DbDriver`].
pub trait DbTransaction: Send + 'static {
    fn execute<'a>(
        &mut self,
        ctx: &'a Ctx,
        sql: &str,
        params: Value<'a>,
        return_type: &str,
    ) -> Result<Value<'a>>;
    fn commit(&mut self, ctx: &Ctx) -> Result<()>;
    fn rollback(&mut self, ctx: &Ctx) -> Result<()>;

    /// Whether savepoints work. `false` — the default — makes a NESTED
    /// `transaction { }` an error instead of letting it flatten into the outer
    /// one and commit work the inner block meant to roll back.
    fn supports_savepoints(&self) -> bool {
        false
    }
    fn savepoint(&mut self, _ctx: &Ctx, _name: &str) -> Result<()> {
        Err(Error::new("this driver does not support savepoints"))
    }
    fn release_savepoint(&mut self, _ctx: &Ctx, _name: &str) -> Result<()> {
        Err(Error::new("this driver does not support savepoints"))
    }
    fn rollback_to_savepoint(&mut self, _ctx: &Ctx, _name: &str) -> Result<()> {
        Err(Error::new("this driver does not support savepoints"))
    }
}


// ---------------------------------------------------------------------------
// Tier 2 — scopes, locks, and values that outlive a call
// ---------------------------------------------------------------------------

/// Fail clearly when the loaded host is older than the capability being used,
/// rather than calling through a vtable slot it never filled in.
fn require(entry_offset: usize, what: &str) -> Result<()> {
    require_tier(entry_offset, what, abi::tier::SCOPES)
}

fn require_tier(entry_offset: usize, what: &str, tier: u32) -> Result<()> {
    let host = host();
    if host.tier < tier || !host.has(entry_offset) {
        return Err(Error::new(format!(
            "{what} needs an engine that provides extension capability tier {}; \
             this one provides tier {}",
            tier, host.tier
        )));
    }
    Ok(())
}

/// Whether the loaded host provides `tier` and the entry at `entry_offset`,
/// for paths that degrade rather than fail on an older engine.
fn host_provides(entry_offset: usize, tier: u32) -> bool {
    let host = host();
    host.tier >= tier && host.has(entry_offset)
}

/// What [`Ctx::respond`] sets on the HTTP response. Every part is optional.
#[derive(Debug, Default, Clone)]
pub struct Response<'b> {
    status: Option<(u16, Option<&'b str>)>,
    headers: Vec<(&'b str, &'b str)>,
    content_type: Option<&'b str>,
    reset: bool,
    body: Option<ResponseBody<'b>>,
}

#[derive(Debug, Clone, Copy)]
enum ResponseBody<'b> {
    Text(&'b str),
    Bytes(&'b [u8]),
}

impl<'b> Response<'b> {
    pub fn new() -> Self {
        Self::default()
    }

    /// The status code; its text defaults to "OK".
    pub fn status(mut self, code: u16) -> Self {
        self.status = Some((code, None));
        self
    }

    pub fn status_text(mut self, code: u16, text: &'b str) -> Self {
        self.status = Some((code, Some(text)));
        self
    }

    /// Add a header. Headers are added in the order given.
    pub fn header(mut self, name: &'b str, value: &'b str) -> Self {
        self.headers.push((name, value));
        self
    }

    pub fn content_type(mut self, content_type: &'b str) -> Self {
        self.content_type = Some(content_type);
        self
    }

    /// Discard the page output generated so far, as `<cfcontent reset>`.
    pub fn reset(mut self) -> Self {
        self.reset = true;
        self
    }

    /// Bytes that REPLACE the page output as the response body.
    pub fn body(mut self, bytes: &'b [u8]) -> Self {
        self.body = Some(ResponseBody::Bytes(bytes));
        self
    }

    /// Text that REPLACES the page output as the response body.
    pub fn text(mut self, text: &'b str) -> Self {
        self.body = Some(ResponseBody::Text(text));
        self
    }
}

/// One CFML scope, reached by name.
///
/// Reads take that scope's read lock, so a value can never be read half-written
/// by a concurrent CFML `<cflock>`. **Writing a shared scope (`application`,
/// `session`, `server`) requires a lock you are already holding** — see
/// [`Ctx::lock`]. That is stricter than CFML itself, on purpose: an extension
/// can write a live shared scope from a thread the application never thinks
/// about.
pub struct Scope<'a> {
    ctx: &'a Ctx,
    /// Owned, so a returned [`Value`] borrows only the ctx. Borrowing the name
    /// instead tied every value read out of a scope to the lifetime of the
    /// string that named it, which made the obvious one-liner
    /// (`ctx.scope(&name).get(&key)`) fail to compile.
    name: String,
}

impl<'a> Scope<'a> {
    pub fn get(&self, key: &str) -> Result<Value<'a>> {
        require(core::mem::offset_of!(HostVtable, scope_get), "reading a scope")?;
        let h = unsafe {
            (host().scope_get)(self.ctx.raw, StrRef::new(&self.name), StrRef::new(key))
        };
        Ok(Value { h, ctx: self.ctx })
    }

    pub fn set(&self, key: &str, value: Value<'_>) -> Result<()> {
        require(core::mem::offset_of!(HostVtable, scope_set), "writing a scope")?;
        let code = unsafe {
            (host().scope_set)(
                self.ctx.raw,
                StrRef::new(&self.name),
                StrRef::new(key),
                value.h,
            )
        };
        if code == abi::status::UNLOCKED {
            return Err(Error::new(format!(
                "writing [{}] requires holding its lock — take ctx.lock(\"{}\", …) first",
                self.name, self.name
            )));
        }
        status(code, "scope set")
    }

    pub fn has(&self, key: &str) -> Result<bool> {
        require(core::mem::offset_of!(HostVtable, scope_has), "reading a scope")?;
        let mut out = false;
        let code = unsafe {
            (host().scope_has)(
                self.ctx.raw,
                StrRef::new(&self.name),
                StrRef::new(key),
                &mut out,
            )
        };
        status(code, "scope has")?;
        Ok(out)
    }

    pub fn remove(&self, key: &str) -> Result<()> {
        require(core::mem::offset_of!(HostVtable, scope_delete), "writing a scope")?;
        let code = unsafe {
            (host().scope_delete)(self.ctx.raw, StrRef::new(&self.name), StrRef::new(key))
        };
        status(code, "scope delete")
    }

    /// The whole scope as a **snapshot** struct — a copy. Walking a live shared
    /// scope key by key while another request writes it would race, so there is
    /// deliberately no live iterator.
    pub fn snapshot(&self) -> Result<Value<'a>> {
        require(core::mem::offset_of!(HostVtable, scope_snapshot), "reading a scope")?;
        let h = unsafe { (host().scope_snapshot)(self.ctx.raw, StrRef::new(&self.name)) };
        Ok(Value { h, ctx: self.ctx })
    }
}

/// A lock held for the rest of this call, or until dropped.
///
/// The host force-releases anything still held when the call returns, so a
/// forgotten guard cannot become a hang in the next request — but drop it when
/// you are done anyway, so CFML code waiting on the same scope is not blocked
/// for the rest of your function.
pub struct LockGuard<'a> {
    ctx: &'a Ctx,
    token: u64,
    released: bool,
}

impl LockGuard<'_> {
    /// Release now rather than at call end.
    pub fn release(mut self) {
        self.release_inner();
    }

    fn release_inner(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        unsafe { (host().unlock)(self.ctx.raw, self.token) };
    }
}

impl Drop for LockGuard<'_> {
    fn drop(&mut self) {
        self.release_inner();
    }
}

/// A value kept alive beyond the call that produced it — a cross-request cache.
///
/// Unroots on drop. Rooted values are visible to the cycle collector, so a
/// cache cannot be collected out from under you; the flip side is that a
/// `Rooted` you never drop is a leak for the life of the process.
pub struct Rooted {
    id: u64,
}

impl Rooted {
    /// Bring the value back as a handle in the current call.
    pub fn get<'a>(&self, ctx: &'a Ctx) -> Value<'a> {
        let h = unsafe { (host().root_get)(ctx.raw, self.id) };
        Value { h, ctx }
    }

    pub fn id(&self) -> u64 {
        self.id
    }
}

impl Drop for Rooted {
    fn drop(&mut self) {
        // No ctx here, and none needed: a root outlives every call, which is
        // why `unroot` is the one host entry that takes no context.
        unsafe { (host().unroot)(self.id) };
    }
}

impl Ctx {
    /// A CFML scope by name: `"application"`, `"session"`, `"server"`,
    /// `"request"`, `"variables"`, `"cgi"`, `"url"`, `"form"`, `"cookie"`.
    pub fn scope(&self, name: &str) -> Scope<'_> {
        Scope { ctx: self, name: name.to_string() }
    }

    /// An unqualified read, honouring CFML's own resolution order. Identical to
    /// what an unprefixed read in CFML source would see, because it goes through
    /// the engine's own resolver.
    pub fn var(&self, key: &str) -> Result<Value<'_>> {
        require(core::mem::offset_of!(HostVtable, var_get), "reading a variable")?;
        let h = unsafe { (host().var_get)(self.raw, StrRef::new(key)) };
        Ok(Value { h, ctx: self })
    }

    /// Take a scope lock — the same lock `<cflock scope="…">` takes, so CFML
    /// code and this extension mutually exclude.
    ///
    /// `timeout` of zero means wait forever, matching CFML.
    pub fn lock(&self, scope: &str, exclusive: bool, timeout_ms: u64) -> Result<LockGuard<'_>> {
        self.lock_inner(scope, "", exclusive, timeout_ms)
    }

    /// Take a named lock, equivalent to `<cflock name="…">`.
    pub fn lock_named(
        &self,
        name: &str,
        exclusive: bool,
        timeout_ms: u64,
    ) -> Result<LockGuard<'_>> {
        self.lock_inner("", name, exclusive, timeout_ms)
    }

    fn lock_inner(
        &self,
        scope: &str,
        name: &str,
        exclusive: bool,
        timeout_ms: u64,
    ) -> Result<LockGuard<'_>> {
        require(core::mem::offset_of!(HostVtable, lock), "locking")?;
        let mut token = 0u64;
        let code = unsafe {
            (host().lock)(
                self.raw,
                StrRef::new(scope),
                StrRef::new(name),
                exclusive,
                timeout_ms,
                &mut token,
            )
        };
        if code == abi::status::TIMEOUT {
            // The host has already staged the engine's own `lock`-typed error,
            // LockOperation and Lucee wording included, so returning a second
            // message of our own would mask it.
            return Err(Error::new(format!(
                "timed out acquiring the {} lock",
                if name.is_empty() { scope } else { name }
            )));
        }
        status(code, "lock")?;
        Ok(LockGuard { ctx: self, token, released: false })
    }

    /// Keep `value` alive beyond this call.
    pub fn root(&self, value: Value<'_>) -> Result<Rooted> {
        require(core::mem::offset_of!(HostVtable, root), "rooting a value")?;
        let mut id = 0u64;
        status(unsafe { (host().root)(self.raw, value.h, &mut id) }, "root")?;
        Ok(Rooted { id })
    }
}


// ---------------------------------------------------------------------------
// Tier 3 — running CFML
// ---------------------------------------------------------------------------

fn args_of(values: &[Value<'_>]) -> Vec<ValueHandle> {
    values.iter().map(|v| v.h).collect()
}

impl Ctx {
    /// Call a CFML function by name — a BIF, a UDF, anything in scope.
    ///
    /// ```ignore
    /// let upper = ctx.call( "ucase", &[ ctx.string( "hi" ) ] )?;
    /// ```
    ///
    /// If the CFML throws, this returns `Err` and the CFML error stays
    /// **pending**: it is raised when your call returns, whatever you return, so
    /// `?` propagates it exactly as CFML raised it. To handle it instead, use
    /// [`Ctx::try_call`] (or [`Ctx::take_error`]). The same holds for every
    /// call into CFML.
    pub fn call<'a>(&'a self, name: &str, args: &[Value<'a>]) -> Result<Value<'a>> {
        require_tier(
            core::mem::offset_of!(HostVtable, call_fn),
            "calling a CFML function",
            abi::tier::EXECUTION,
        )?;
        let handles = args_of(args);
        let h = unsafe {
            (host().call_fn)(self.raw, StrRef::new(name), handles.as_ptr(), handles.len())
        };
        self.checked(h, name)
    }

    /// `createObject( "component", path )`, constructor arguments included.
    pub fn new_component<'a>(&'a self, path: &str, args: &[Value<'a>]) -> Result<Value<'a>> {
        require_tier(
            core::mem::offset_of!(HostVtable, new_component),
            "instantiating a component",
            abi::tier::EXECUTION,
        )?;
        let handles = args_of(args);
        let h = unsafe {
            (host().new_component)(self.raw, StrRef::new(path), handles.as_ptr(), handles.len())
        };
        self.checked(h, path)
    }

    /// `getComponentMetadata( path )` — the annotations dependency injection
    /// is driven by.
    pub fn component_metadata(&self, path: &str) -> Result<Value<'_>> {
        require_tier(
            core::mem::offset_of!(HostVtable, component_metadata),
            "reading component metadata",
            abi::tier::EXECUTION,
        )?;
        let h = unsafe { (host().component_metadata)(self.raw, StrRef::new(path)) };
        self.checked(h, path)
    }

    /// Append to page output, honouring any capture in effect
    /// (`cfsavecontent`, `cfsilent`, a thread's buffer).
    pub fn write_output(&self, text: &str) -> Result<()> {
        require_tier(
            core::mem::offset_of!(HostVtable, write_output),
            "writing page output",
            abi::tier::EXECUTION,
        )?;
        status(unsafe { (host().write_output)(self.raw, StrRef::new(text)) }, "write_output")
    }

    /// Shape the HTTP response, as `<cfheader>` and `<cfcontent>` would: set
    /// the status, add headers, set the content type, and replace the page
    /// output with a body of your own.
    ///
    /// This is how a tag like `<cfdocument>` with no `name` sends its PDF to
    /// the browser:
    ///
    /// ```ignore
    /// ctx.respond(
    ///     &Response::new()
    ///         .content_type("application/pdf")
    ///         .header("Content-Disposition", "inline; filename=\"report.pdf\"")
    ///         .body(&pdf_bytes),
    /// )?;
    /// ```
    ///
    /// A body ENDS THE REQUEST, as `<cfcontent variable=…>` does on Lucee:
    /// this returns `Err` carrying the abort, which you return with `?`;
    /// nothing after the tag runs and `onRequestEnd` is skipped.
    ///
    /// The tags' checks apply: a status outside 100–599, a header carrying
    /// CR/LF, or a response that has already been flushed is refused, and
    /// nothing is applied. Needs an engine new enough to provide it.
    pub fn respond(&self, response: &Response<'_>) -> Result<()> {
        require_tier(
            core::mem::offset_of!(HostVtable, respond),
            "shaping the HTTP response",
            abi::tier::EXECUTION,
        )?;
        let opts = self.strukt();
        if let Some((code, text)) = response.status {
            opts.put("status", self.int(i64::from(code)))?;
            if let Some(text) = text {
                opts.put("statusText", self.string(text))?;
            }
        }
        if !response.headers.is_empty() {
            let headers = self.strukt();
            for (name, value) in &response.headers {
                headers.put(name, self.string(value))?;
            }
            opts.put("headers", headers)?;
        }
        if let Some(ct) = response.content_type {
            opts.put("type", self.string(ct))?;
        }
        if response.reset {
            opts.put("reset", self.bool(true))?;
        }
        match response.body {
            Some(ResponseBody::Text(t)) => opts.put("body", self.string(t))?,
            Some(ResponseBody::Bytes(b)) => opts.put("body", self.binary(b))?,
            None => {}
        }
        let code = unsafe { (host().respond)(self.raw, opts.h) };
        if code != abi::status::OK {
            // The host staged the real CFML error, which is what CFML sees.
            return Err(self.failure("respond"));
        }
        Ok(())
    }

    /// Tell the engine this extension created or replaced the file or folder
    /// at `path` with its own I/O (`std::fs`, a library that writes its own
    /// files). Call it after the write.
    ///
    /// The engine remembers which paths exist, including which do not, so
    /// without this `fileExists()` can go on answering for the state before the
    /// write, and a rewritten `.cfm`/`.cfc` can go on running its old code. A
    /// file written through `ctx.call("fileWrite", …)` needs no call.
    ///
    /// `path` must be absolute. An engine without this entry returns an error;
    /// use `.ok()` if the extension should carry on there.
    pub fn wrote(&self, path: impl AsRef<std::path::Path>) -> Result<()> {
        self.path_changed(path.as_ref(), false)
    }

    /// Tell the engine this extension deleted the file or folder at `path`,
    /// with everything under it. See [`Ctx::wrote`].
    pub fn removed(&self, path: impl AsRef<std::path::Path>) -> Result<()> {
        self.path_changed(path.as_ref(), true)
    }

    /// From inside a tag handler (the function `module!` names for a tag, which
    /// runs when the tag ends): run the tag's body again once the handler
    /// returns, then call the handler again with that pass's output — what a
    /// JSP tag's `EVAL_BODY_AGAIN` or a custom tag's `<cfexit method="loop">`
    /// does. `<cfdocumentitem evalAtPrint="true">` uses it to run a header's
    /// body once per page.
    ///
    /// The start hook does not run again. Whatever the handler returns from a
    /// pass that repeats is discarded: nothing is written back, and a child tag
    /// is recorded on its parent only by its last pass. Each pass's handler
    /// gets only that pass's children. See [`Ctx::body_pass`] for which pass
    /// is running.
    ///
    /// An error outside a tag handler, for a tag written without a body, and on
    /// an engine without this entry.
    pub fn repeat_body(&self) -> Result<()> {
        if !host().has(core::mem::offset_of!(HostVtable, tag_repeat)) {
            return Err(Error::new(
                "repeating a tag's body needs a newer engine: this one has no tag_repeat entry",
            ));
        }
        status(unsafe { (host().tag_repeat)(self.raw) }, "repeat_body")
            .map_err(|_| Error::new("repeat_body() works only in the handler of a tag written with a body"))
    }

    /// From inside a tag handler: which pass of the tag's body just ended,
    /// from 1 (more than 1 only after [`Ctx::repeat_body`]). 0 outside a tag
    /// handler, and on an engine without this entry.
    pub fn body_pass(&self) -> u32 {
        if !host().has(core::mem::offset_of!(HostVtable, tag_pass)) {
            return 0;
        }
        unsafe { (host().tag_pass)(self.raw) }
    }

    fn path_changed(&self, path: &std::path::Path, removed: bool) -> Result<()> {
        if !host().has(core::mem::offset_of!(HostVtable, path_changed)) {
            return Err(Error::new(
                "reporting a changed file needs a newer engine: this one has no path_changed entry",
            ));
        }
        if !path.is_absolute() {
            return Err(Error::new(format!(
                "the path of a changed file must be absolute, not [{}]",
                path.display()
            )));
        }
        let path = path.to_string_lossy();
        status(
            unsafe { (host().path_changed)(self.raw, StrRef::new(&path), u32::from(removed)) },
            "path_changed",
        )
    }

    /// Run a template for its output.
    ///
    /// Unlike `<cfinclude>` this has no calling frame to merge variables back
    /// into, so the template runs with a fresh scope and what it defines is
    /// discarded. Its output goes to the buffer.
    pub fn include(&self, path: &str) -> Result<()> {
        require_tier(
            core::mem::offset_of!(HostVtable, include_template),
            "including a template",
            abi::tier::EXECUTION,
        )?;
        let code = unsafe { (host().include_template)(self.raw, StrRef::new(path)) };
        if code != abi::status::OK {
            // The host staged the real CFML error, which is what CFML sees.
            return Err(self.failure(&format!("include {path}")));
        }
        Ok(())
    }

    /// A NULL return means the host staged a CFML error for us. That staged
    /// error is what CFML sees if this call returns `Err` — first error wins —
    /// so the `Err` here only has to describe it.
    fn checked<'a>(&'a self, h: ValueHandle, what: &str) -> Result<Value<'a>> {
        if h.is_null() {
            return Err(self.failure(what));
        }
        Ok(Value { h, ctx: self })
    }

    /// The `Err` for a failed call into CFML: the CFML error's own type and
    /// message where the host can tell us them (tier 4), the generic
    /// `[what] failed` where it cannot.
    ///
    /// The staged error is taken only to read it and is put straight back, so
    /// what CFML eventually sees is exactly what it saw before this existed: an
    /// extension that returns this `Err` — or ignores it — still has the
    /// original error raised. Use [`Ctx::take_error`] (or a `try_` call) to
    /// handle the error instead.
    fn failure(&self, what: &str) -> Error {
        match self.take_error() {
            Some(exception) if !exception.ends_request => exception.rethrow(),
            Some(exception) => Error::new(format!("[{what}] did not complete: {}", exception.message)),
            None => Error::new(format!("[{what}] failed")),
        }
    }
}

impl<'a> Value<'a> {
    /// Call this value as a function — a UDF or closure handed to you as an
    /// argument. The mechanism behind `thing.onEvent( function(e){ … } )`.
    ///
    /// A CFML error stays pending (see [`Ctx::call`]); use
    /// [`Value::try_call_as_fn`] to handle it.
    pub fn call_as_fn(self, args: &[Value<'a>]) -> Result<Value<'a>> {
        require_tier(
            core::mem::offset_of!(HostVtable, call_value),
            "calling a function value",
            abi::tier::EXECUTION,
        )?;
        let handles = args_of(args);
        let h = unsafe {
            (host().call_value)(self.ctx.raw, self.h, handles.as_ptr(), handles.len())
        };
        self.ctx.checked(h, "function value")
    }

    /// Invoke a method on a component or native object. A CFML error stays
    /// pending (see [`Ctx::call`]); use [`Value::try_invoke`] to handle it.
    pub fn invoke(self, method: &str, args: &[Value<'a>]) -> Result<Value<'a>> {
        require_tier(
            core::mem::offset_of!(HostVtable, invoke_method),
            "invoking a method",
            abi::tier::EXECUTION,
        )?;
        let handles = args_of(args);
        let h = unsafe {
            (host().invoke_method)(
                self.ctx.raw,
                self.h,
                StrRef::new(method),
                handles.as_ptr(),
                handles.len(),
            )
        };
        self.ctx.checked(h, method)
    }

    /// Set a property on a component — dependency injection.
    pub fn set_property(self, name: &str, value: Value<'_>) -> Result<()> {
        require_tier(
            core::mem::offset_of!(HostVtable, component_set),
            "injecting a component property",
            abi::tier::EXECUTION,
        )?;
        status(
            unsafe {
                (host().component_set)(self.ctx.raw, self.h, StrRef::new(name), value.h)
            },
            "component_set",
        )
    }
}

// ---------------------------------------------------------------------------
// Tier 4 — CFML exceptions as data, named arguments
// ---------------------------------------------------------------------------

/// An exception raised by CFML this extension called, caught as data — what a
/// Lucee extension gets as a `PageException` from `udf.call( pc, … )`.
///
/// Holding one means the error has been **handled**: it will not be raised
/// when this call returns. Read it, turn it into something else (a tool result
/// for a model, a status code, a log line), or raise it again unchanged with
/// [`CfmlException::rethrow`] — or simply with `?`, which does the same.
///
/// ```ignore
/// match tool.try_call_as_fn( &[ input ] ) {
///     Ok( v )  => Ok( v ),
///     // The CFML `throw()` becomes data; the run carries on.
///     Err( e ) if e.error_type != "fatal" => Ok( ctx.string( format!( "Error: {}", e.message ) ) ),
///     // Anything else is raised exactly as CFML threw it.
///     Err( e ) => Err( e.rethrow() ),
/// }
/// ```
pub struct CfmlException<'a> {
    ctx: &'a Ctx,
    /// The host's id for the original error, so `rethrow` can stage it again
    /// with nothing lost. `None` when there was no CFML error to take.
    token: Option<u64>,
    /// The `catch ( any e )` struct, or NULL.
    info: ValueHandle,
    ends_request: bool,
    /// `e.type` — `"Expression"`, `"Application"`, `"database"`, or whatever
    /// `throw( type = … )` said.
    pub error_type: String,
    /// `e.message`.
    pub message: String,
    /// `e.detail`, as CFML reports it.
    pub detail: String,
    /// `e.extendedInfo`, as CFML reports it.
    pub extended_info: String,
    /// `e.errorCode`, as CFML reports it.
    pub error_code: String,
}

impl<'a> CfmlException<'a> {
    fn from_info(ctx: &'a Ctx, info: ValueHandle, token: Option<u64>) -> CfmlException<'a> {
        let v = Value { h: info, ctx };
        let field = |k: &str| {
            if v.has_key(k) {
                v.key(k).to_string()
            } else {
                String::new()
            }
        };
        CfmlException {
            ctx,
            token,
            info,
            ends_request: false,
            error_type: field("type"),
            message: field("message"),
            detail: field("detail"),
            extended_info: field("extendedInfo"),
            error_code: field("errorCode"),
        }
    }

    /// A failure with no CFML error behind it: the extension's own `Err`, or
    /// a request ending, which cannot be taken.
    fn from_error(ctx: &'a Ctx, e: Error, ends_request: bool) -> CfmlException<'a> {
        // The type names the host gives these kinds when it raises them.
        let error_type = match e.kind {
            abi::error_type::EXPRESSION => "Expression".to_string(),
            abi::error_type::DATABASE => "database".to_string(),
            abi::error_type::SECURITY => "Security".to_string(),
            abi::error_type::IO => "java.io.IOException".to_string(),
            abi::error_type::CUSTOM if !e.custom_type.is_empty() => e.custom_type.clone(),
            _ => "Application".to_string(),
        };
        CfmlException {
            ctx,
            token: None,
            info: ValueHandle::NULL,
            ends_request,
            error_type,
            message: e.message,
            detail: String::new(),
            extended_info: String::new(),
            error_code: String::new(),
        }
    }

    /// The exception as the struct CFML's `catch ( any e )` gives — with
    /// `tagContext`, `stackTrace`, `rootCause` and any custom members a
    /// `throw()` attached. A null value when there was no CFML error.
    pub fn info(&self) -> Value<'a> {
        if self.info.is_null() {
            return self.ctx.null();
        }
        Value { h: self.info, ctx: self.ctx }
    }

    /// True for an `abort`, a `cflocation` redirect or a request timeout.
    /// These are not exceptions: as with `catch( any )` in CFML they cannot be
    /// handled, and the request ends when this call returns whatever the
    /// extension returns. Return promptly.
    pub fn ends_request(&self) -> bool {
        self.ends_request
    }

    /// Raise this exception again, exactly as CFML threw it — type, message,
    /// detail, custom members and tag context — when this call returns. Return
    /// the `Error` from the call:
    ///
    /// ```ignore
    /// Err( e ) => return Err( e.rethrow() ),
    /// ```
    pub fn rethrow(self) -> Error {
        if let Some(token) = self.token {
            // Stage the original again. First error wins, so whatever `Err`
            // the module then returns, CFML sees this.
            unsafe { (host().error_restore)(self.ctx.raw, token) };
        }
        let kind = if self.error_type.eq_ignore_ascii_case("expression") {
            abi::error_type::EXPRESSION
        } else if self.error_type.is_empty() || self.error_type.eq_ignore_ascii_case("application") {
            abi::error_type::APPLICATION
        } else {
            abi::error_type::CUSTOM
        };
        let custom_type = if kind == abi::error_type::CUSTOM { self.error_type } else { String::new() };
        Error { kind, custom_type, message: self.message }
    }
}

/// `?` on a caught exception raises it again, unchanged.
impl From<CfmlException<'_>> for Error {
    fn from(e: CfmlException<'_>) -> Error {
        e.rethrow()
    }
}

impl core::fmt::Display for CfmlException<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}: {}", self.error_type, self.message)?;
        if !self.detail.is_empty() {
            write!(f, " ({})", self.detail)?;
        }
        Ok(())
    }
}

impl core::fmt::Debug for CfmlException<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CfmlException")
            .field("error_type", &self.error_type)
            .field("message", &self.message)
            .field("detail", &self.detail)
            .field("extended_info", &self.extended_info)
            .field("error_code", &self.error_code)
            .field("ends_request", &self.ends_request)
            .finish()
    }
}

impl Ctx {
    /// Take the CFML error that the last failed call into CFML left pending,
    /// so it is **not** raised when this call returns — the `catch`.
    ///
    /// Every call into CFML (`call`, `call_as_fn`, `invoke`, `new_component`,
    /// `component_metadata`, `include`, `lock`, the `_named` forms) that fails
    /// leaves its CFML error pending, and a pending error is raised when the
    /// extension returns, `Ok` or not. That is what makes `?` propagate the
    /// precise CFML error, and it is unchanged. Taking the error is how an
    /// extension says it has handled it.
    ///
    /// `None` when nothing is pending, on an engine older than tier 4, and for
    /// a request ending (`abort`, a redirect, a request timeout), which stays
    /// pending because it is not an exception.
    pub fn take_error(&self) -> Option<CfmlException<'_>> {
        if !host_provides(core::mem::offset_of!(HostVtable, error_take), abi::tier::EXCEPTIONS) {
            return None;
        }
        let mut info = ValueHandle::NULL;
        let mut token = 0u64;
        let code = unsafe { (host().error_take)(self.raw, &mut info, &mut token) };
        match code {
            abi::status::OK => Some(CfmlException::from_info(self, info, Some(token))),
            abi::status::NOT_CATCHABLE => Some(CfmlException::from_error(
                self,
                Error::new("the request is ending: an abort, a redirect or a request timeout"),
                true,
            )),
            _ => None,
        }
    }

    /// Run `f`, catching any CFML error it raises: on failure the error is
    /// handed back as data and will not be raised when this call returns.
    ///
    /// The general form of the `try_` calls, for anything that calls into CFML:
    ///
    /// ```ignore
    /// let outcome = ctx.catching( || tool.call_as_fn_named( args ) );
    /// ```
    ///
    /// An `Err` from `f` with no CFML error behind it (the extension's own, or
    /// a stale handle) comes back as a `CfmlException` with no `info`.
    pub fn catching<'a, T>(
        &'a self,
        f: impl FnOnce() -> Result<T>,
    ) -> core::result::Result<T, CfmlException<'a>> {
        match f() {
            Ok(v) => Ok(v),
            Err(e) => Err(self.take_error().unwrap_or_else(|| CfmlException::from_error(self, e, false))),
        }
    }

    /// [`Ctx::call`], with a CFML error caught as data.
    pub fn try_call<'a>(
        &'a self,
        name: &str,
        args: &[Value<'a>],
    ) -> core::result::Result<Value<'a>, CfmlException<'a>> {
        self.catching(|| self.call(name, args))
    }
}

impl<'a> Value<'a> {
    /// [`Value::call_as_fn`], with a CFML error caught as data.
    pub fn try_call_as_fn(
        self,
        args: &[Value<'a>],
    ) -> core::result::Result<Value<'a>, CfmlException<'a>> {
        self.ctx.catching(|| self.call_as_fn(args))
    }

    /// [`Value::invoke`], with a CFML error caught as data.
    pub fn try_invoke(
        self,
        method: &str,
        args: &[Value<'a>],
    ) -> core::result::Result<Value<'a>, CfmlException<'a>> {
        self.ctx.catching(|| self.invoke(method, args))
    }

    /// Call this function with NAMED arguments — `fn( argumentCollection = args )`.
    ///
    /// `args` is a struct whose keys bind to the function's parameter names,
    /// whatever order they arrive in; a positive-integer key is positional, and
    /// a key that matches no parameter lands in `arguments`, as in CFML. An
    /// array is positional. Lucee's equivalent is `udf.callWithNamedValues`.
    pub fn call_as_fn_named(self, args: Value<'_>) -> Result<Value<'a>> {
        require_tier(
            core::mem::offset_of!(HostVtable, call_value_named),
            "calling a function with named arguments",
            abi::tier::EXCEPTIONS,
        )?;
        let h = unsafe { (host().call_value_named)(self.ctx.raw, self.h, args.h) };
        self.ctx.checked(h, "function value")
    }

    /// Invoke a method with NAMED arguments — `invoke( object, method, args )`,
    /// with `args` as for [`Value::call_as_fn_named`].
    pub fn invoke_named(self, method: &str, args: Value<'_>) -> Result<Value<'a>> {
        require_tier(
            core::mem::offset_of!(HostVtable, invoke_method_named),
            "invoking a method with named arguments",
            abi::tier::EXCEPTIONS,
        )?;
        let h = unsafe {
            (host().invoke_method_named)(self.ctx.raw, self.h, StrRef::new(method), args.h)
        };
        self.ctx.checked(h, method)
    }
}

// ---------------------------------------------------------------------------
// Running CFML from the extension's own threads
// ---------------------------------------------------------------------------

/// Why a [`Dispatcher::dispatch`] failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchErrorKind {
    /// No server is running: before `on_start`, after shutdown, or in a CLI
    /// run. Also an engine too old to dispatch.
    Unavailable,
    /// Every `server.maxConcurrentRequests` slot stayed busy. Nothing ran, so
    /// a retry is safe.
    Busy,
    /// The application failed to start. Your closure did not run.
    AppStart,
    /// Your closure ran and failed: it returned `Err`, it panicked, or CFML it
    /// called threw and you did not take the error.
    Failed,
}

/// A failed [`Dispatcher::dispatch`]. Owned, so it can leave the thread.
#[derive(Debug, Clone)]
pub struct DispatchError {
    pub kind: DispatchErrorKind,
    /// The CFML exception type. `abort`, `redirect` or `requesttimeout` when
    /// the CFML ended the call rather than threw.
    pub error_type: String,
    pub message: String,
    pub detail: String,
}

impl DispatchError {
    /// Whether the same dispatch might succeed later without anything changing
    /// in the application — for SMTP, a 4xx answer rather than a 5xx.
    pub fn is_transient(&self) -> bool {
        self.kind != DispatchErrorKind::Failed
    }
}

impl core::fmt::Display for DispatchError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DispatchError {}

/// Runs CFML from any thread the extension owns. Copy it wherever it is needed.
///
/// Everything else in this crate needs a [`Ctx`], which exists only while the
/// engine is calling the extension. A listener thread has no such call, so it
/// asks for one: [`Dispatcher::dispatch`] has the engine build a fresh VM on one
/// of its own threads, enter the application (starting it if this is its first
/// use) and lend a `Ctx` to a closure.
#[derive(Debug, Clone, Copy)]
pub struct Dispatcher {
    _private: (),
}

struct DispatchJob<T, F> {
    f: Option<F>,
    out: Option<T>,
    error: Option<DispatchError>,
}

unsafe extern "C-unwind" fn dispatch_run<T, F>(raw: *mut abi::Ctx, data: *mut c_void) -> u32
where
    F: for<'a> FnOnce(&'a Ctx) -> Result<T>,
{
    let job = &mut *(data as *mut DispatchJob<T, F>);
    let ctx = Ctx::from_raw(raw);
    let Some(f) = job.f.take() else { return 1 };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&ctx))) {
        Ok(Ok(v)) => {
            job.out = Some(v);
            abi::status::OK
        }
        Ok(Err(e)) => {
            finish(&ctx, Err(e));
            1
        }
        Err(payload) => {
            let detail = payload
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_string());
            finish(&ctx, Err(Error::new(format!("dispatch panicked: {detail}"))));
            1
        }
    }
}

unsafe extern "C" fn dispatch_failed<T, F>(
    data: *mut c_void,
    error_type: StrRef,
    message: StrRef,
    detail: StrRef,
) {
    let job = &mut *(data as *mut DispatchJob<T, F>);
    job.error = Some(DispatchError {
        kind: DispatchErrorKind::Failed,
        error_type: error_type.as_str().to_string(),
        message: message.as_str().to_string(),
        detail: detail.as_str().to_string(),
    });
}

impl Dispatcher {
    /// Whether this engine can dispatch at all. Call it in `on_load` to refuse
    /// an engine too old to run the extension; it says nothing about whether a
    /// server is running yet.
    pub fn supported() -> bool {
        host().has(core::mem::offset_of!(HostVtable, dispatch))
    }

    /// The dispatcher. An error only on an engine too old to have one.
    pub fn get() -> Result<Dispatcher> {
        if Dispatcher::supported() {
            return Ok(Dispatcher { _private: () });
        }
        Err(Error::expression(
            "this engine cannot run CFML from an extension's own threads; upgrade RustCFML",
        ))
    }

    /// Run `f` inside the application, and wait for it.
    ///
    /// `source` is the file to run as: it decides which `Application.cfc`
    /// applies and what a relative component path is relative to. Absolute, or
    /// relative to the web root; `""` for the web root itself.
    ///
    /// ```ignore
    /// let accepted = dispatcher.dispatch("smtp/Inbound.cfc", |ctx| {
    ///     let mail = ctx.strukt();
    ///     mail.put("from", ctx.string(&from))?;
    ///     let handler = ctx.new_component("Inbound", &[])?;
    ///     Ok(handler.invoke("onMessage", &[mail])?.is_true())
    /// })?;
    /// ```
    ///
    /// What `f` returns is copied out of the call, so it is plain Rust data: a
    /// [`Value`] cannot leave the closure. Page output is discarded.
    ///
    /// This **blocks** the calling thread. From async code, call it through your
    /// runtime's `spawn_blocking`. Do not call it from inside a CFML request
    /// (you already have a `Ctx` there): it would hold a second request slot,
    /// and wait forever on any lock that request holds.
    pub fn dispatch<T, F>(&self, source: &str, f: F) -> core::result::Result<T, DispatchError>
    where
        F: for<'a> FnOnce(&'a Ctx) -> Result<T> + Send,
        T: Send,
    {
        let mut job = DispatchJob { f: Some(f), out: None, error: None };
        let request = abi::DispatchRequest {
            size: core::mem::size_of::<abi::DispatchRequest>(),
            source: StrRef::new(source),
            run: dispatch_run::<T, F>,
            data: &mut job as *mut DispatchJob<T, F> as *mut c_void,
            on_error: Some(dispatch_failed::<T, F>),
        };
        // SAFETY: `f` and `T` are `Send`, and the host returns only once `run`
        // has finished with `job` or will never be called.
        let code = unsafe { (host().dispatch)(&request) };
        let kind = match code {
            abi::status::OK => {
                if let Some(v) = job.out.take() {
                    return Ok(v);
                }
                DispatchErrorKind::Failed
            }
            abi::status::BUSY => DispatchErrorKind::Busy,
            abi::status::APP_START => DispatchErrorKind::AppStart,
            abi::status::FAILED => DispatchErrorKind::Failed,
            _ => DispatchErrorKind::Unavailable,
        };
        let error = job.error.take().unwrap_or_else(|| DispatchError {
            kind,
            error_type: String::new(),
            message: format!("the dispatch did not run (status {code})"),
            detail: String::new(),
        });
        Err(DispatchError { kind, ..error })
    }
}

/// The running web server, as handed to `on_start`. Owned and `Send`, so move
/// it into the listener thread.
#[derive(Debug, Clone)]
pub struct Server {
    pub dispatcher: Dispatcher,
    /// Absolute path of the web root.
    pub webroot: std::path::PathBuf,
    /// Whether the server runs with `--production`.
    pub production: bool,
}

#[doc(hidden)]
pub mod lifecycle {
    //! Shims the [`module!`] macro emits. Not a stable surface.
    use super::*;

    pub trait Hooks {
        fn start(_server: Server) -> Result<()> {
            Ok(())
        }
        fn stop(_timeout: core::time::Duration) -> Result<()> {
            Ok(())
        }
    }

    unsafe fn run(raw: *mut abi::Ctx, what: &str, f: impl FnOnce(&Ctx) -> Result<()>) -> u32 {
        let ctx = Ctx::from_raw(raw);
        let mut ok = false;
        let ok_ref = &mut ok;
        guard(
            &ctx,
            what,
            std::panic::AssertUnwindSafe(|| {
                let r = f(&ctx);
                *ok_ref = r.is_ok();
                finish(&ctx, r.map(|()| ctx.null()))
            }),
        );
        if ok {
            abi::status::OK
        } else {
            1
        }
    }

    /// # Safety
    /// Called by the host with a live ctx and handle.
    pub unsafe extern "C-unwind" fn start_shim<H: Hooks>(
        raw: *mut abi::Ctx,
        server: ValueHandle,
    ) -> u32 {
        run(raw, "on_start", |ctx| {
            let info = internal::value_from(ctx, server);
            H::start(Server {
                dispatcher: Dispatcher::get()?,
                webroot: info.key("webroot").to_string().into(),
                production: info.key("production").is_true(),
            })
        })
    }

    /// # Safety
    /// Called by the host with a live ctx.
    pub unsafe extern "C-unwind" fn stop_shim<H: Hooks>(
        raw: *mut abi::Ctx,
        timeout_ms: u64,
    ) -> u32 {
        run(raw, "on_stop", |_| H::stop(core::time::Duration::from_millis(timeout_ms)))
    }
}

// ---------------------------------------------------------------------------
// module!
// ---------------------------------------------------------------------------

#[doc(hidden)]
#[macro_export]
macro_rules! __tag_option {
    (body None) => { $crate::abi::tag_body::NONE };
    (body Optional) => { $crate::abi::tag_body::OPTIONAL };
    (body Required) => { $crate::abi::tag_body::REQUIRED };
    (parent $p:literal) => { $crate::abi::StrRef::new($p) };
    (writeback [ $( $w:literal ),* $(,)? ]) => {
        $crate::abi::StrRef::new(concat!( $( $w, "," ),* ))
    };
}

/// Declare everything the extension provides and generate the `extern "C"`
/// layer the host loads.
///
/// ```ignore
/// module! {
///     name: "typst",
///     version: "0.1.0",
///     bifs: { "typstCompile" => typst_compile, "Document" => document },
///     classes: { Document },
/// }
/// ```
///
/// `bifs` maps the CFML name to a `fn(&Ctx, &[Value]) -> Result<Value>`;
/// `classes` lists types implementing [`NativeClass`], whose CFML name comes
/// from `CLASS_NAME`. `tier` is the capability tier the extension needs (see
/// [`abi::tier`]); an engine providing less refuses to load it, naming both.
/// `tags` maps a tag name, without its `cf` prefix, to a handler
/// `fn(&Ctx, attributes: Value, body: Option<Value>, children: Value) ->
/// Result<Value>`, optionally followed by `{ body: None | Optional | Required,
/// parent: "pdf", writeback: ["name"] }` (see [`abi::TagDecl`] for what each
/// means and what the handler returns):
///
/// ```ignore
/// tags: {
///     "pdf"      => pdf_tag { writeback: ["name"] },
///     "pdfparam" => pdfparam_tag { parent: "pdf", body: None },
/// },
/// ```
///
/// `tag_starts` maps some of those tags to a start hook,
/// `fn(&Ctx, attributes: Value) -> Result<()>`, run when the tag starts and
/// before its body, in the caller's frame (see [`abi::TagStartDecl`]):
///
/// ```ignore
/// tag_starts: { "documentitem" => documentitem_start },
/// ```
///
/// `on_load` names an optional `fn(&Ctx, Value) -> Result<()>` run once per
/// process, after the host vtable is installed, with the extension's
/// `.cfconfig.json` settings — the place for thread pools and caches, never
/// per-call work.
///
/// `on_start` names an optional `fn(Server) -> Result<()>` run when the web
/// server is about to answer its first request, and `on_stop` an optional
/// `fn(Duration) -> Result<()>` run when it shuts down, given how long the
/// engine will wait. Neither runs in a CLI run. See [`Server`] and
/// [`Dispatcher`].
#[macro_export]
macro_rules! module {
    (
        name: $name:literal,
        version: $version:literal
        $(, tier: $tier:expr )?
        $(, bifs: { $( $bif_name:literal => $bif_fn:path ),* $(,)? } )?
        $(, classes: { $( $class:ty ),* $(,)? } )?
        $(, qoq_scalars: { $( $qs_name:literal => $qs_fn:path ),* $(,)? } )?
        $(, qoq_aggregates: { $( $qa_name:literal => $qa_fn:path ),* $(,)? } )?
        $(, drivers: { $( $driver:ty ),* $(,)? } )?
        $(, tags: { $( $tag_name:literal => $tag_fn:path $( { $( $tag_key:ident : $tag_val:tt ),* $(,)? } )? ),* $(,)? } )?
        $(, tag_starts: { $( $start_tag:literal => $start_fn:path ),* $(,)? } )?
        $(, on_load: $on_load:path )?
        $(, on_start: $on_start:path )?
        $(, on_stop: $on_stop:path )?
        $(,)?
    ) => {
        #[doc(hidden)]
        struct __RustcfmlHooks;
        impl $crate::lifecycle::Hooks for __RustcfmlHooks {
            $( fn start(server: $crate::Server) -> $crate::Result<()> { $on_start(server) } )?
            $( fn stop(timeout: core::time::Duration) -> $crate::Result<()> { $on_stop(timeout) } )?
        }

        #[doc(hidden)]
        static __RUSTCFML_BIFS: &[$crate::abi::BifDecl] = &[
            $( $(
                $crate::abi::BifDecl {
                    name: $crate::abi::StrRef::new($bif_name),
                    entry: {
                        // One unit type per entry, declared inside the
                        // initialiser: `macro_rules!` cannot mint an identifier
                        // from a string literal, and it does not need to.
                        struct Shim;
                        impl $crate::internal::Bif for Shim {
                            const NAME: &'static str = $bif_name;
                            fn call<'a>(
                                ctx: &'a $crate::Ctx,
                                args: &[$crate::Value<'a>],
                            ) -> $crate::Result<$crate::Value<'a>> {
                                $bif_fn(ctx, args)
                            }
                        }
                        $crate::internal::bif_shim::<Shim> as $crate::abi::ModuleFn
                    },
                }
            ),* )?
        ];

        #[doc(hidden)]
        static __RUSTCFML_DRIVERS: &[$crate::abi::DbDriverDecl] = &[
            $( $(
                $crate::abi::DbDriverDecl {
                    name: $crate::abi::StrRef::new(
                        <$driver as $crate::DbDriver>::DRIVER,
                    ),
                    ctor: $crate::driver_ctor::<$driver>
                        as $crate::abi::ClassCtorFn,
                    vtable: $crate::driver_vtable::<$driver>(),
                }
            ),* )?
        ];

        #[doc(hidden)]
        static __RUSTCFML_TAGS: &[$crate::abi::TagDecl] = &[
            $( $(
                $crate::abi::TagDecl::new(
                    $crate::abi::StrRef::new($tag_name),
                    {
                        struct Shim;
                        impl $crate::internal::Bif for Shim {
                            const NAME: &'static str = $tag_name;
                            fn call<'a>(
                                ctx: &'a $crate::Ctx,
                                args: &[$crate::Value<'a>],
                            ) -> $crate::Result<$crate::Value<'a>> {
                                let (attributes, body, children) =
                                    $crate::internal::tag_args(ctx, args);
                                $tag_fn(ctx, attributes, body, children)
                            }
                        }
                        $crate::internal::bif_shim::<Shim> as $crate::abi::ModuleFn
                    },
                )
                $( $( .$tag_key($crate::__tag_option!($tag_key $tag_val)) )* )?
            ),* )?
        ];

        #[doc(hidden)]
        static __RUSTCFML_TAG_STARTS: &[$crate::abi::TagStartDecl] = &[
            $( $(
                $crate::abi::TagStartDecl {
                    tag: $crate::abi::StrRef::new($start_tag),
                    entry: {
                        struct Shim;
                        impl $crate::internal::Bif for Shim {
                            const NAME: &'static str = $start_tag;
                            fn call<'a>(
                                ctx: &'a $crate::Ctx,
                                args: &[$crate::Value<'a>],
                            ) -> $crate::Result<$crate::Value<'a>> {
                                let attributes = args
                                    .first()
                                    .copied()
                                    .unwrap_or_else(|| ctx.null());
                                $start_fn(ctx, attributes)?;
                                Ok(ctx.null())
                            }
                        }
                        $crate::internal::bif_shim::<Shim> as $crate::abi::ModuleFn
                    },
                }
            ),* )?
        ];

        #[doc(hidden)]
        static __RUSTCFML_CLASSES: &[$crate::abi::ClassDecl] = &[
            $( $(
                $crate::abi::ClassDecl {
                    name: $crate::abi::StrRef::new(
                        <$class as $crate::NativeClass>::CLASS_NAME,
                    ),
                    ctor: $crate::internal::class_ctor::<$class>
                        as $crate::abi::ClassCtorFn,
                    vtable: $crate::class_vtable::<$class>(),
                }
            ),* )?
        ];

        #[doc(hidden)]
        static __RUSTCFML_QOQ: &[$crate::abi::QoqFnDecl] = &[
            $( $(
                $crate::abi::QoqFnDecl {
                    name: $crate::abi::StrRef::new($qs_name),
                    entry: {
                        struct Shim;
                        impl $crate::internal::Bif for Shim {
                            const NAME: &'static str = $qs_name;
                            fn call<'a>(
                                ctx: &'a $crate::Ctx,
                                args: &[$crate::Value<'a>],
                            ) -> $crate::Result<$crate::Value<'a>> {
                                $qs_fn(ctx, args)
                            }
                        }
                        $crate::internal::bif_shim::<Shim> as $crate::abi::ModuleFn
                    },
                    kind: 0,
                },
            )* )?
            $( $(
                $crate::abi::QoqFnDecl {
                    name: $crate::abi::StrRef::new($qa_name),
                    entry: {
                        struct Shim;
                        impl $crate::internal::Bif for Shim {
                            const NAME: &'static str = $qa_name;
                            fn call<'a>(
                                ctx: &'a $crate::Ctx,
                                args: &[$crate::Value<'a>],
                            ) -> $crate::Result<$crate::Value<'a>> {
                                $qa_fn(ctx, args)
                            }
                        }
                        $crate::internal::bif_shim::<Shim> as $crate::abi::ModuleFn
                    },
                    kind: 1,
                },
            )* )?
        ];

        #[doc(hidden)]
        unsafe extern "C-unwind" fn __rustcfml_on_load(
            vtable: *const $crate::abi::HostVtable,
            ctx: *mut $crate::abi::Ctx,
            config: $crate::abi::ValueHandle,
        ) -> u32 {
            $crate::install_host(vtable);
            $(
                let ctx = $crate::Ctx::from_raw(ctx);
                let settings = $crate::internal::value_from(&ctx, config);
                if let Err(e) = $on_load(&ctx, settings) {
                    return $crate::internal::refuse_load(&ctx, &e);
                }
            )?
            0
        }

        #[doc(hidden)]
        static __RUSTCFML_DECL: $crate::abi::ModuleDecl = $crate::abi::ModuleDecl {
            size: core::mem::size_of::<$crate::abi::ModuleDecl>(),
            abi_major: $crate::abi::ABI_MAJOR,
            // The tier this extension REQUIRES. Declaring it lets an older
            // engine refuse the load up front with a legible message instead of
            // failing at the first call.
            tier: {
                #[allow(unused_mut, unused_assignments)]
                let mut t = $crate::abi::tier::VALUES;
                $( t = $tier; )?
                t
            },
            name: $crate::abi::StrRef::new($name),
            version: $crate::abi::StrRef::new($version),
            target: $crate::abi::StrRef::new($crate::abi::TARGET),
            on_load: Some(__rustcfml_on_load),
            bifs: __RUSTCFML_BIFS.as_ptr(),
            bif_count: __RUSTCFML_BIFS.len(),
            classes: __RUSTCFML_CLASSES.as_ptr(),
            class_count: __RUSTCFML_CLASSES.len(),
            qoq_fns: __RUSTCFML_QOQ.as_ptr(),
            qoq_fn_count: __RUSTCFML_QOQ.len(),
            drivers: __RUSTCFML_DRIVERS.as_ptr(),
            driver_count: __RUSTCFML_DRIVERS.len(),
            tags: __RUSTCFML_TAGS.as_ptr(),
            tag_count: __RUSTCFML_TAGS.len(),
            tag_starts: __RUSTCFML_TAG_STARTS.as_ptr(),
            tag_start_count: __RUSTCFML_TAG_STARTS.len(),
            on_start: {
                #[allow(unused_mut, unused_assignments)]
                let mut hook: Option<$crate::abi::ServerStartFn> = None;
                $(
                    let _ = stringify!($on_start);
                    hook = Some($crate::lifecycle::start_shim::<__RustcfmlHooks>);
                )?
                hook
            },
            on_stop: {
                #[allow(unused_mut, unused_assignments)]
                let mut hook: Option<$crate::abi::ServerStopFn> = None;
                $(
                    let _ = stringify!($on_stop);
                    hook = Some($crate::lifecycle::stop_shim::<__RustcfmlHooks>);
                )?
                hook
            },
        };

        /// The symbol the loader resolves.
        #[no_mangle]
        pub extern "C" fn rustcfml_module_decl() -> *const $crate::abi::ModuleDecl {
            &__RUSTCFML_DECL
        }
    };
}
