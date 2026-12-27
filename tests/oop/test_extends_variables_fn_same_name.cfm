<cfscript>
// A CFC with `extends` whose variables-scope assignment shares a (case-insensitive)
// name with one of its own functions: `variables.FLAGS = [...]` in the pseudo-constructor
// replaces the function `flags` in `variables`, with or without a parent (Lucee 7.1.2.191
// verified). Shapes where the assignment replaces the function the CALLED one throw on Lucee
// too (this.FLAGS, a private function, a parent that assigns while the child owns the function).
suiteBegin( "extends: variables.X = ... next to a function x()" );
// Compares by JSON, so arrays and strings are judged the way the exception checks are.
function chk( label, got, expected ) { assert( label, serializeJSON( got ), serializeJSON( expected ) ); }
// Lucee itself throws for some shapes; pin the exception, not a value.
function chkExc( label, got, fragment ) {
    assertTrue( label & " (got: " & serializeJSON( got ) & ")", isSimpleValue( got ) && left( got, 4 ) == "EXC:" && findNoCase( fragment, got ) > 0 );
}
function tryFlags( cfcName, method = "flags" ) {
    try {
        var o = new "#cfcName#"();
        return invoke( o, method );
    } catch ( any e ) { return "EXC: " & e.message; }
}
ab = [ "a", "b" ];
chk( "B: no extends, variables.FLAGS + flags()", tryFlags( "oop.fixtures.extends_fn_var.s1.B" ), ab );
chk( "A: extends Base, variables.FLAGS + flags()", tryFlags( "oop.fixtures.extends_fn_var.s1.A" ), ab );
chk( "GrandChild: extends Mid extends Base", tryFlags( "oop.fixtures.extends_fn_var.s1.GrandChild" ), ab );
chk( "PkgA: extends=""s1.Base"" (package path)", tryFlags( "oop.fixtures.extends_fn_var.PkgA" ), ab );
// Lucee: the parent's variables.FLAGS shadows the child's flags() -> same error RustCFML gives for A
chkExc( "ChildOwnsFn: parent pseudo-ctor assigns, child owns flags() (Lucee throws too)", tryFlags( "oop.fixtures.extends_fn_var.s1.ChildOwnsFn" ), "has an invalid return value" );
// The same two outcomes one level further down, through a child that adds nothing.
chk( "InheritsDataOverFn: empty child of A keeps A's assignment", tryFlags( "oop.fixtures.extends_fn_var.s1.InheritsDataOverFn" ), ab );
chkExc( "InheritsFnOverData: empty child of ChildOwnsFn keeps its function", tryFlags( "oop.fixtures.extends_fn_var.s1.InheritsFnOverData" ), "has an invalid return value" );
// A second instance in the same request, and (served) a later request, must agree with
// the first: the parent's value hid the child's function from the second construction on.
chkExc( "ChildOwnsFn again: a later construction agrees with the first", tryFlags( "oop.fixtures.extends_fn_var.s1.ChildOwnsFn" ), "has an invalid return value" );
chk( "A again: a later construction agrees with the first", tryFlags( "oop.fixtures.extends_fn_var.s1.A" ), ab );
// Lucee: this.FLAGS = [...] REPLACES the member function flags(), so calling it throws.
chkExc( "ThisB: this.FLAGS replaces flags(), no extends", tryFlags( "oop.fixtures.extends_fn_var.s1.ThisB" ), "is not a function" );
chkExc( "ThisA: this.FLAGS replaces flags(), extends Base", tryFlags( "oop.fixtures.extends_fn_var.s1.ThisA" ), "is not a function" );
chk( "FnBeforeB: fn declared before assignment, no extends", tryFlags( "oop.fixtures.extends_fn_var.s1.FnBeforeB" ), ab );
chk( "FnBeforeA: fn declared before assignment, extends", tryFlags( "oop.fixtures.extends_fn_var.s1.FnBeforeA" ), ab );
// Lucee: variables.FLAGS = [...] REPLACES the private function flags() (same variables scope), so flags() is not callable.
chkExc( "PrivB: private flags(), no extends", tryFlags( "oop.fixtures.extends_fn_var.s1.PrivB", "viaPriv" ), "No matching function [FLAGS]" );
chkExc( "PrivA: private flags(), extends", tryFlags( "oop.fixtures.extends_fn_var.s1.PrivA", "viaPriv" ), "No matching function [FLAGS]" );
chk( "OtherNameA: control, different names, extends", tryFlags( "oop.fixtures.extends_fn_var.s1.OtherNameA" ), ab );
suiteEnd();
</cfscript>
