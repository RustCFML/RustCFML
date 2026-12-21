//! A `break`/`continue` that leaves the BODY of a `try` must emit that try's
//! `TryEnd` itself (the fall-through `TryEnd` is skipped by the jump), or the
//! runtime handler leaks and catches a later, unrelated exception. A jump from
//! a catch body must NOT emit one (the handler is already consumed there).

use cfml_codegen::{compiler::CfmlCompiler, BytecodeOp};
use cfml_compiler::parser::Parser;

fn count(src: &str) -> (usize, usize) {
    let ast = Parser::new(src.to_string()).parse().expect("parse");
    let program = CfmlCompiler::new().compile(ast);
    let ops = || program.functions.iter().flat_map(|f| f.instructions.iter());
    (
        ops().filter(|o| matches!(o, BytecodeOp::TryStart(_))).count(),
        ops().filter(|o| matches!(o, BytecodeOp::TryEnd)).count(),
    )
}

#[test]
fn break_and_continue_in_try_body_emit_try_end() {
    // fall-through TryEnd + one on the jump path
    assert_eq!(count("function f(){ for(i=1;i<=2;i++){ try { break; } finally { x=1; } } }"), (1, 2));
    assert_eq!(count("function f(){ for(i=1;i<=2;i++){ try { continue; } finally { x=1; } } }"), (1, 2));
    assert_eq!(count("function f(){ for(i=1;i<=2;i++){ try { break; } catch (any e) { x=1; } } }"), (1, 2));
    // nested: both handlers are left by the jump
    assert_eq!(
        count("function f(){ for(i=1;i<=2;i++){ try { try { break; } finally { x=1; } } finally { y=1; } } }"),
        (2, 4)
    );
    // a try-without-finally nested between two try/finally
    assert_eq!(
        count("function f(){ for(i=1;i<=2;i++){ try { try { try { continue; } finally { x=1; } } catch (any e) { z=1; } } finally { y=1; } } }"),
        (3, 6)
    );
}

#[test]
fn jump_outside_try_body_emits_no_extra_try_end() {
    // catch body: handler already consumed
    assert_eq!(count("function f(){ for(i=1;i<=2;i++){ try { x=1; } catch (any e) { break; } } }"), (1, 1));
    // try wholly outside the loop: the jump stays inside it
    assert_eq!(count("function f(){ try { for(i=1;i<=2;i++){ break; } } catch (any e) { x=1; } }"), (1, 1));
    // break in a switch inside a try only leaves the switch
    assert_eq!(count("function f(){ try { switch(1){ case 1: break; } } catch (any e) { x=1; } }"), (1, 1));
    // no try at all
    assert_eq!(count("function f(){ for(i=1;i<=2;i++){ continue; } }"), (0, 0));
}
