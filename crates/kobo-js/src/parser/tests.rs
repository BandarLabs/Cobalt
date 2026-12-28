use super::{parse, parse_dynamic_function, parse_function, Goal};
use crate::ast::*;
use crate::atom::{Atom, Atoms};
use std::fmt::Write as _;
use std::rc::Rc;

fn read(source: &str, goal: Goal) -> Result<(Ast, Atoms), String> {
    let mut atoms = Atoms::new();
    let ast = parse(source.as_bytes(), goal, &mut atoms)
        .map_err(|e| format!("{} at {}", e.message, e.at))?;
    Ok((ast, atoms))
}

fn script(source: &str) -> (Ast, Atoms) {
    read(source, Goal::Script).unwrap_or_else(|e| panic!("{source}: {e}"))
}

fn root(ast: &Ast) -> &Func {
    &ast.funcs[ast.root as usize]
}

fn accepts(source: &str) {
    script(source);
}

fn refuses(source: &str) {
    assert!(
        read(source, Goal::Script).is_err(),
        "should be refused: {source}"
    );
}

fn eval_goal(strict: bool) -> Goal {
    Goal::Eval {
        strict,
        in_function: false,
        in_method: false,
        in_derived_constructor: false,
        in_class_field: false,
        private_names: Vec::new(),
    }
}

/// The record of the function with this name, wherever it is.
fn find(info: &Rc<FuncInfo>, name: Atom) -> Option<Rc<FuncInfo>> {
    if info.name == name {
        return Some(info.clone());
    }
    info.children.iter().find_map(|c| find(c, name))
}

/// Reads `name` again and gives its scopes as text: the kind of each, then
/// its names with `*` for captured and `=` for assigned.
fn scopes_of(source: &str, name: &str) -> String {
    let (ast, mut atoms) = script(source);
    let atom = atoms.intern_str(name);
    let info = find(&root(&ast).info, atom).expect("the function is there");
    let again = parse_function(source.as_bytes(), &info, &mut atoms).expect("reads again");
    assert!(Rc::ptr_eq(&root(&again).info, &info));
    scopes(&again, &atoms)
}

fn scopes(ast: &Ast, atoms: &Atoms) -> String {
    let mut out = String::new();
    for scope in &ast.scopes {
        write!(out, "{:?}(", scope.kind).unwrap();
        for (i, d) in scope.decls.iter().enumerate() {
            let space = if i > 0 { " " } else { "" };
            let (c, a) = (
                if d.captured { "*" } else { "" },
                if d.assigned { "=" } else { "" },
            );
            write!(out, "{space}{}{c}{a}", atoms.text(d.name)).unwrap();
        }
        out.push(')');
    }
    out
}

fn free(source: &str, name: &str) -> Vec<String> {
    let (ast, mut atoms) = script(source);
    let atom = atoms.intern_str(name);
    let info = find(&root(&ast).info, atom).expect("the function is there");
    let mut names: Vec<String> = info.free.iter().map(|&a| atoms.text(a)).collect();
    names.sort();
    names
}

#[test]
fn a_function_is_put_off_unless_it_is_about_to_be_called() {
    let (ast, _) = script("function a(){} var b = function(){}, c = () => 1; (function d(){ function e(){} })(); !function(){}(); (() => 2)()");
    let kept: Vec<bool> = ast.funcs.iter().map(|f| f.body.is_some()).collect();
    // a, b, c, e, d, the one after `!`, the arrow in parentheses, the script.
    assert_eq!(kept, [false, false, false, false, true, true, true, true]);
    assert_eq!(root(&ast).info.children.len(), 6);
}

#[test]
fn the_tree_of_a_function_that_is_put_off_leaves_nothing_behind() {
    let (with, _) = script("function a(){ if (b) { let c = [1, 2, {d: 3}]; return () => c } }");
    let (without, _) = script("function a(){}");
    assert_eq!(with.nodes, without.nodes);
    assert_eq!(with.extra, without.extra);
    assert_eq!(with.scopes.len(), without.scopes.len());
}

#[test]
fn names_a_function_does_not_declare_are_its_free_names() {
    assert_eq!(
        free(
            "function f(a, b = q){ var c; let d; { let e; } return a + b + c + d + e + g(h) }",
            "f"
        ),
        ["e", "g", "h", "q"]
    );
    assert_eq!(
        free("function f(){ return () => this + arguments[0] + x }", "f"),
        ["x"]
    );
    assert_eq!(
        free(
            "function f(){ return function f2(){ return f2 + f + y } }",
            "f"
        ),
        ["f", "y"]
    );
    assert_eq!(
        free(
            "function f(){ return class A extends B { #p; m(){ return A + this.#p + C } } }",
            "f"
        ),
        ["B", "C"]
    );
}

#[test]
fn assigned_free_names_come_first() {
    let source = "function f(){ a; b = 1; c; d++; ({e} = a) }";
    let (ast, atoms) = script(source);
    let info = &root(&ast).info.children[0];
    let mut written: Vec<String> = info.free[..info.free_assigned as usize]
        .iter()
        .map(|&a| atoms.text(a))
        .collect();
    written.sort();
    assert_eq!(written, ["b", "d", "e"]);
    assert_eq!(info.free.len(), 5);
}

#[test]
fn a_name_used_by_an_inner_function_is_captured() {
    assert_eq!(
        scopes_of(
            "function f(a, b, c){ c = 1; return () => a + (b = 2) }",
            "f"
        ),
        "Function(a* b*= c=)"
    );
    assert_eq!(
        scopes_of("function f(){ let a; { let a; g(() => a) } }", "f"),
        "Function(a)Block(a*)"
    );
    assert_eq!(
        scopes_of(
            "function f(){ for (let i = 0; i < 9; i++) g(() => i) }",
            "f"
        ),
        "Function()Loop(i*=)"
    );
}

#[test]
fn a_var_belongs_to_the_function_and_counts_as_assigned_in_a_loop() {
    assert_eq!(
        scopes_of("function f(){ { var a = 1 } if (a) { var b } }", "f"),
        "Function(a b)Block()Block()"
    );
    assert_eq!(
        scopes_of("function f(){ while (x) { var a = 1; g(() => a) } }", "f"),
        "Function(a*=)Block()"
    );
    assert_eq!(
        scopes_of("function f(){ for (var a of x); }", "f"),
        "Function(a=)Loop()"
    );
}

#[test]
fn this_and_its_like_are_declared_where_they_are_used() {
    assert_eq!(
        scopes_of("function f(){ return () => this }", "f"),
        "Function(this*)"
    );
    assert_eq!(
        scopes_of("function f(){ return this.x }", "f"),
        "Function(this)"
    );
    assert_eq!(
        scopes_of(
            "function f(){ return function(){ return this + arguments } }",
            "f"
        ),
        "Function()"
    );
    assert_eq!(
        scopes_of("function f(){ var arguments; return arguments }", "f"),
        "Function(arguments)"
    );
    assert_eq!(
        scopes_of("function f(arguments){ return arguments }", "f"),
        "Function(arguments)"
    );
    let (ast, atoms) =
        script("(class extends Object { constructor(){ (() => super())(); super.x } })");
    let constructor = root(&ast).info.children[0].clone();
    assert_eq!(constructor.kind, FuncKind::DerivedConstructor);
    assert!(constructor.free.is_empty(), "{:?}", constructor.free);
    drop(atoms);
}

#[test]
fn parameters_with_expressions_give_the_body_a_scope_of_its_own() {
    assert_eq!(
        scopes_of("function f(a, b = 1){ var a; let c }", "f"),
        "Function(a b)Body(a c)"
    );
    assert_eq!(
        scopes_of("function f(a, {b}){ var c }", "f"),
        "Function(a b c)"
    );
    assert_eq!(
        scopes_of("function f(a = 1){ var arguments }", "f"),
        "Function(a arguments)Body(arguments)"
    );
}

#[test]
fn a_direct_eval_keeps_every_name_in_reach() {
    let source = "function f(a){ let b; { let c; } return function g(){ return eval('a') } }";
    assert_eq!(scopes_of(source, "f"), "Function(a*= b*=)Block(c)");
    let (ast, _) = script(source);
    let f = &root(&ast).info.children[0];
    assert!(!f.has_eval && f.inner_eval);
    assert!(f.children[0].has_eval && f.children[0].inner_eval);
    assert!(root(&ast).info.inner_eval);
    let (ast, _) = script("(function(a){ eval(''); (() => 1)() })()");
    let scope = &ast.scopes[1];
    assert!(
        scope.has_eval && scope.eval_vars && ast.scopes[0].has_eval && !ast.scopes[0].eval_vars
    );
    let (ast, _) = script("(function(){ 'use strict'; eval('') })()");
    assert!(ast.scopes[1].has_eval && !ast.scopes[1].eval_vars);
    let (ast, _) = script("(function(){ (0, eval)(''); eval?.('') })()");
    assert!(!ast.scopes[1].has_eval);
}

#[test]
fn an_arrow_functions_head_becomes_its_parameters() {
    let source = "function f(){ q; return (a, {b, c: [d = q]}, ...e) => a + b + c + d + e }";
    assert_eq!(free(source, "f"), ["c", "q"]);
    let (ast, atoms) = script("((a, b = 1, c = (b = 2)) => { var d })()");
    assert_eq!(scopes(&ast, &atoms), "Function()Function(a b= c)Body(d)");
    let arrow = &root(&ast).info.children[0];
    assert_eq!(
        (
            arrow.length,
            arrow.simple_params,
            arrow.start,
            arrow.params_start
        ),
        (1, false, 1, 1)
    );
}

#[test]
fn functions_in_an_arrow_functions_head_are_its_own() {
    let source = "x = (a = function(){ return z }, b = class { m(){} static n = () => a }) => a";
    let (ast, mut atoms) = script(source);
    let info = root(&ast).info.clone();
    assert_eq!(info.children.len(), 1);
    assert_eq!(info.children[0].children.len(), 3);
    parse_function(source.as_bytes(), &info.children[0], &mut atoms).expect("reads again");
    let (ast, _) = script("((a = class { [function(){}](){} }) => a)()");
    for (at, scope) in ast.scopes.iter().enumerate() {
        assert_eq!(scope.parent == ScopeId::NONE, at == 0);
    }
}

#[test]
fn a_function_in_a_block_becomes_a_var_unless_a_let_is_in_the_way() {
    let annex = |source: &str| {
        let (ast, _) = script(source);
        let flags: Vec<bool> = ast
            .nodes
            .iter()
            .filter_map(|n| {
                if let Node::FunctionDecl { annex_b, .. } = n {
                    Some(*annex_b)
                } else {
                    None
                }
            })
            .collect();
        flags
    };
    assert_eq!(annex("{ function f(){} }"), [true]);
    assert_eq!(annex("let f; { function f(){} }"), [false]);
    assert_eq!(annex("{ function f(){} } let f;"), [false]);
    assert_eq!(annex("{ let f; { function f(){} } }"), [false]);
    assert_eq!(annex("(function(f){ { function f(){} } })()"), [false]);
    assert_eq!(
        annex("(function(f, g = 1){ { function f(){} } })()"),
        [false]
    );
    assert_eq!(
        annex("if (x) function f(){} else function g(){}"),
        [true, true]
    );
    assert_eq!(annex("switch (x) { case 1: function f(){} }"), [true]);
    assert_eq!(annex("try {} catch (f) { { function f(){} } }"), [true]);
    assert_eq!(annex("try {} catch ([f]) { { function f(){} } }"), [false]);
    assert_eq!(annex("{ async function f(){} }"), [false]);
    assert_eq!(annex("'use strict'; { function f(){} }"), [false]);
    let (ast, _) = script("{ function f(){} } var g;");
    let ready: Vec<u32> = ast.scopes[0].decls.iter().map(|d| d.ready).collect();
    assert_eq!(ready, [24, u32::MAX]);
}

#[test]
fn reading_again_steps_over_the_functions_inside() {
    let source = "function f(){ let a = () => { return b }; class C { x = 1; [k(function(){ return 0 })](){ return c } } return {g(){ return a }, get h(){ return 1 }} }";
    let (ast, mut atoms) = script(source);
    let info = root(&ast).info.children[0].clone();
    let again = parse_function(source.as_bytes(), &info, &mut atoms).expect("reads again");
    let kept: Vec<bool> = again.funcs.iter().map(|f| f.body.is_some()).collect();
    assert_eq!(kept, [false, true, false, false, false, false, true]);
    assert_eq!(info.children.len(), 6);
}

#[test]
fn long_chains_do_not_nest() {
    accepts(&format!("x = {}1", "a + ".repeat(50_000)));
    accepts(&format!("x = {}1", "a, ".repeat(50_000)));
    accepts(&format!("x = {}1", "a ? 1 : ".repeat(50_000)));
    accepts(&format!("{}1", "a = ".repeat(50_000)));
    accepts(&format!("x = 1{}", " ** a".repeat(50_000)));
    accepts(&format!("x{}", ".a".repeat(50_000)));
    accepts(&format!("x{}", "()".repeat(50_000)));
    accepts(&format!("if (a) b; {}", "else if (c) d; ".repeat(5_000)));
}

#[test]
fn hostile_nesting_is_refused_without_running_out_of_stack() {
    // What a small thread has; without optimisation frames are far larger.
    let size = if cfg!(debug_assertions) {
        8 << 20
    } else {
        1 << 20
    };
    std::thread::Builder::new()
        .stack_size(size)
        .spawn(nest)
        .unwrap()
        .join()
        .unwrap();
}

fn nest() {
    let n = 100_000;
    for open in [
        "(",
        "[",
        "{",
        "a(",
        "a[",
        "`${",
        "!",
        "- ",
        "new ",
        "typeof ",
        "{a:",
        "x=>",
        "(a=",
        "[a=",
        "function f(){",
        "(function(){",
        "()=>{",
        "if(a)",
        "for(;;)",
        "while(1)",
        "a:{",
        "class A{m(){",
        "class A extends ",
        "class{x=",
        "async()=>",
        "a?",
        "a?b:(",
        "var[",
        "var{a:",
        "try{",
        "do ",
        "with(a)",
        "switch(a){case 1:",
        "++",
        "import(",
        "f`${",
        "x={y(){",
    ] {
        refuses(&open.repeat(n));
    }
    let labels: Vec<String> = (0..n).map(|i| format!("a{i}")).collect();
    refuses(&labels.join(":"));
    refuses(&format!("async function f(){{ {}", "await ".repeat(n)));
    refuses(&format!("function* f(){{ {}", "yield ".repeat(n)));
}

#[test]
fn octal_before_use_strict_is_still_an_error() {
    refuses("function f(){ '\\01'; 'use strict' }");
    refuses("function f(){ 'use strict'; '\\01' }");
    refuses("function f(){ 'use strict'\n010 }");
    refuses("'use strict'; 010");
    accepts("function f(){ '\\01'; 'use\\x20strict'; 010 }");
    refuses("function eval(){ 'use strict' }");
    refuses("function f(a, a){ 'use strict' }");
    refuses("function f(a = 1){ 'use strict' }");
    refuses("(interface) => { 'use strict' }");
}

#[test]
fn patterns_and_expressions_are_told_apart() {
    for source in [
        "({a = 1})",
        "({a = 1}).b",
        "[{a = 1}].b",
        "f({a = 1})",
        "({a}) = 1",
        "[(a = 1)] = 2",
        "[...a,] = 1",
        "({a: ({b})} = 1)",
        "({__proto__: 1, __proto__: 2})",
        "((a)) => 1",
        "([(a)]) => 1",
        "(a, a) => 1",
        "a + (b) => 1",
        "(a)\n=> 1",
        "(...a, b) => 1",
        "()",
        "(a,)",
        "({a(){}} = 1)",
        "({...{a}} = 1)",
        "a?.b = 1",
        "[a?.b] = 1",
        "1 = 1",
        "f() &&= 1",
        "async (a)\n=> 1",
        "() => {} || 1",
        "() => {}()",
    ] {
        refuses(source);
    }
    for source in [
        "({a = 1} = {})",
        "[{a = 1}] = [1]",
        "({a = 1}) => a",
        "[(a)] = [1]",
        "[a.b, c[0]] = [1]",
        "({__proto__: a, __proto__: b} = {})",
        "(a) = 1",
        "f() = 1",
        "async(a, ...b, c)",
        "async (a) => 1",
        "async a => 1",
        "for ({a = 1} of []);",
        "[...[a]] = [1]",
        "(() => {}) || 1",
    ] {
        accepts(source);
    }
}

#[test]
fn a_module_knows_what_it_imports_and_exports() {
    let source = "import a, {b as c, 'd e' as d} from 'x' with {type: 'json'}; import * as ns from 'x'; import 'x' with {type: 'json'};
        export {c, ns as n}; export * from 'y'; export * as z from 'y'; export default function(){}; export let {p, q: [r]} = {}; await 1;";
    let (ast, atoms) = read(source, Goal::Module).unwrap();
    let m = &ast.module;
    assert_eq!(
        (m.requests.len(), m.imports.len(), m.exports.len()),
        (3, 4, 7)
    );
    assert!(m.has_top_level_await);
    assert!(
        matches!(m.exports[0], ExportEntry::Indirect { from, request: 0, .. } if atoms.text(from) == "b")
    );
    assert!(matches!(m.exports[1], ExportEntry::Local { local, .. } if atoms.text(local) == "ns"));
    assert!(matches!(
        m.exports[4],
        ExportEntry::Local {
            name: Atom::DEFAULT,
            local: Atom::STAR_DEFAULT
        }
    ));
    for source in [
        "export {a}",
        "export {a, a}; let a",
        "import {a} from 'x'; let a",
        "import {a, a} from 'x'",
        "export {'a'}",
        "export {a as '\\uD800'}; let a",
        "import a from 'x' with {b: '1', b: '2'}",
        "a\n--> b",
        "let await",
        "export default 1; export default 2",
        "function f(){} var f",
        "return",
        "arguments => { 1 }",
    ] {
        assert!(read(source, Goal::Module).is_err(), "{source}");
    }
}

#[test]
fn a_function_in_a_module_is_read_again_by_the_modules_rules() {
    let source = "export function f(a, b){ return a<!--b }";
    let (ast, mut atoms) = read(source, Goal::Module).unwrap();
    let info = root(&ast).info.children[0].clone();
    assert!(info.in_module);
    let again = parse_function(source.as_bytes(), &info, &mut atoms).unwrap();
    assert_eq!(scopes(&again, &atoms), "Function(a b=)");
}

#[test]
fn eval_code_sees_what_its_surroundings_allow() {
    assert!(read("new.target", eval_goal(false)).is_err());
    assert!(read("super.x", eval_goal(false)).is_err());
    assert!(read("with (a) b", eval_goal(true)).is_err());
    assert!(read("a.#b", eval_goal(true)).is_err());
    let mut atoms = Atoms::new();
    let name = atoms.intern_str("#b");
    let goal = Goal::Eval {
        strict: true,
        in_function: true,
        in_method: true,
        in_derived_constructor: false,
        in_class_field: true,
        private_names: vec![name],
    };
    let ast = parse(b"this.#b + super.x + new.target", goal.clone(), &mut atoms).unwrap();
    assert_eq!(root(&ast).info.free.len(), 4);
    assert!(ast.scopes[0].decls.is_empty());
    assert!(parse(b"() => arguments", goal, &mut atoms).is_err());
}

#[test]
fn the_function_constructors_parts_must_be_valid_alone() {
    let mut atoms = Atoms::new();
    let (source, ast) =
        parse_dynamic_function(b"a, b = 1", b"return a //", true, true, &mut atoms).unwrap();
    assert_eq!(
        source,
        b"async function* anonymous(a, b = 1\n) {\nreturn a //\n}"
    );
    let info = &root(&ast).info;
    assert!(
        info.is_async && info.is_generator && info.kind == FuncKind::Normal && !info.named_expr
    );
    assert_eq!(
        (info.start, info.end as usize, info.length),
        (0, source.len(), 1)
    );
    assert!(parse_dynamic_function(b"/*", b"*/){", false, false, &mut atoms).is_err());
    assert!(parse_dynamic_function(b"", b"}, function(){", false, false, &mut atoms).is_err());
    assert!(parse_dynamic_function(b"a", b"super.x", false, false, &mut atoms).is_err());
    assert!(parse_dynamic_function(b"a //", b"-->", false, false, &mut atoms).is_ok());
}

#[test]
fn literals_have_their_exact_values() {
    let number = |source: &str| {
        let (ast, _) = script(source);
        ast.nodes
            .iter()
            .find_map(|n| if let Node::Num(x) = n { Some(*x) } else { None })
            .expect("a number")
    };
    assert_eq!(number("0x1fffffffffffff"), 9_007_199_254_740_991.0);
    assert_eq!(number("0x20000000000001"), 9_007_199_254_740_992.0);
    assert_eq!(number("0x20000000000003"), 9_007_199_254_740_996.0);
    // Halfway between two doubles, and just past it.
    assert_eq!(number("0x1000000000000080000000000"), 2_f64.powi(96));
    assert_eq!(
        number("0x1000000000000080000000001"),
        2_f64.powi(96) + 2_f64.powi(44)
    );
    assert_eq!(number("0b1_01"), 5.0);
    assert_eq!(number("017"), 15.0);
    assert_eq!(number("019.5"), 19.5);
    assert_eq!(number("1e400"), f64::INFINITY);
    assert_eq!(number(".5e1"), 5.0);
    assert_eq!(number("12345678901234567890"), 12_345_678_901_234_567_890.0);
    let text = |source: &str| {
        let (ast, atoms) = script(source);
        ast.nodes
            .iter()
            .find_map(|n| {
                if let Node::Str(a) = n {
                    Some(atoms.text(*a))
                } else {
                    None
                }
            })
            .expect("a string")
    };
    assert_eq!(
        text("'\\x41\\u{1F600}\\\n\\101\u{e9}'"),
        "A\u{1F600}A\u{e9}"
    );
    assert_eq!(text("({0x10n: 1})"), "16");
    assert_eq!(text("({1e21: 1})"), "1e+21");
    assert_eq!(
        text("({0x100000000000000000000n: 1})"),
        "1208925819614629174706176"
    );
}

/// The children of a node, as numbers.
fn below(ast: &Ast, node: Node) -> Vec<NodeId> {
    let of = |list: List| ast.items(list).collect::<Vec<_>>();
    match node {
        Node::Template(l)
        | Node::Array(l)
        | Node::Object(l)
        | Node::SuperCall(l)
        | Node::Seq(l) => of(l),
        Node::ArrayPattern(l) | Node::ObjectPattern(l) => of(l),
        Node::TaggedTemplate { tag, parts } => [vec![tag], of(parts)].concat(),
        Node::Prop { key, value, .. } | Node::PatProp { key, value } => vec![key, value],
        Node::Computed(n)
        | Node::Spread(n)
        | Node::OptChain(n)
        | Node::SuperIndex(n)
        | Node::Paren(n) => vec![n],
        Node::Yield(n)
        | Node::YieldStar(n)
        | Node::Await(n)
        | Node::Rest(n)
        | Node::ExprStmt(n) => vec![n],
        Node::Return(n)
        | Node::Throw(n)
        | Node::ExportDefault(n)
        | Node::Labeled { body: n, .. } => vec![n],
        Node::Unary { expr, .. } | Node::Update { expr, .. } => vec![expr],
        Node::Member { obj, .. }
        | Node::PrivateMember { obj, .. }
        | Node::PrivateIn { obj, .. } => vec![obj],
        Node::Binary { l, r, .. } | Node::Logical { l, r, .. } => vec![l, r],
        Node::Assign { target, value, .. } => vec![target, value],
        Node::AssignPattern {
            target: a,
            default: b,
        }
        | Node::Declarator { target: a, init: b } => vec![a, b],
        Node::Cond { test, yes, no } | Node::If { test, yes, no } => vec![test, yes, no],
        Node::Index { obj, key, .. } => vec![obj, key],
        Node::Call { callee, args, .. } | Node::New { callee, args } => {
            [vec![callee], of(args)].concat()
        }
        Node::ImportCall { spec, options, .. } => vec![spec, options],
        Node::VarDecl { decls, .. } => of(decls),
        Node::Block { body, .. } => of(body),
        Node::Switch { disc, cases, .. } => [vec![disc], of(cases)].concat(),
        Node::For { parts, .. } | Node::ForIn { parts, .. } | Node::ForOf { parts, .. } => {
            of(parts)
        }
        Node::While { test: a, body: b }
        | Node::DoWhile { body: b, test: a }
        | Node::With { obj: a, body: b } => {
            vec![a, b]
        }
        Node::Try {
            block,
            handler,
            finalizer,
        } => vec![block, handler, finalizer],
        Node::Catch { param, body, .. } => vec![param, body],
        Node::Case { test, body } => [vec![test], of(body)].concat(),
        _ => Vec::new(),
    }
}

/// Everything about a function's own tree and scopes as text, up to the
/// functions inside it. Numbers that only say where something is stored are
/// left out.
fn dump(ast: &Ast, func: &Func) -> String {
    fn scope(ast: &Ast, id: ScopeId, out: &mut String) {
        if id == ScopeId::NONE {
            return;
        }
        let mut at = id;
        let mut first = true;
        // The scopes around it count as well, as far as the function goes.
        while at != ScopeId::NONE {
            let s = ast.scope(at);
            write!(out, "<{:?}", s.kind).unwrap();
            if first {
                let mut decls: Vec<String> = s.decls.iter().map(|d| format!("{d:?}")).collect();
                decls.sort();
                write!(
                    out,
                    "{decls:?} {} {} {}",
                    s.functions.len(),
                    s.has_eval,
                    s.eval_vars
                )
                .unwrap();
            }
            first = false;
            if matches!(s.kind, ScopeKind::Function | ScopeKind::FuncName) {
                break;
            }
            at = s.parent;
        }
    }
    fn plain(node: &Node) -> String {
        let text = format!("{node:?}");
        let mut out = String::new();
        let mut rest = text.as_str();
        while let Some(at) = ["NodeId(", "List(", "FuncId(", "ClassId(", "ScopeId("]
            .iter()
            .filter_map(|w| rest.find(w))
            .min()
        {
            out.push_str(&rest[..at]);
            rest = &rest[at + rest[at..].find(')').unwrap()..];
        }
        out + rest
    }
    fn node(ast: &Ast, id: NodeId, out: &mut String) {
        if id.is_none() {
            out.push('-');
            return;
        }
        let n = ast.node(id);
        write!(out, "({}@{}", plain(&n), ast.position(id)).unwrap();
        match n {
            Node::Function(f) | Node::FunctionDecl { func: f, .. } => {
                write!(out, " f{}", ast.func(f).info.start).unwrap()
            }
            Node::Block { scope: s, .. }
            | Node::For { scope: s, .. }
            | Node::ForIn { scope: s, .. } => scope(ast, s, out),
            Node::ForOf { scope: s, .. }
            | Node::Catch { scope: s, .. }
            | Node::Switch { scope: s, .. } => scope(ast, s, out),
            Node::Class(c) | Node::ClassDecl(c) => {
                let c = ast.class(c);
                scope(ast, c.scope, out);
                write!(out, "{:?} {} {}", c.name, c.start, c.end).unwrap();
                node(ast, c.heritage, out);
                write!(out, "{:?}", c.constructor.map(|f| ast.func(f).info.start)).unwrap();
                for m in &c.members {
                    write!(out, "{:?}{}{}", m.kind, m.is_static, m.is_private).unwrap();
                    node(ast, m.key, out);
                    node(ast, m.value, out);
                }
            }
            _ => {}
        }
        for child in below(ast, n) {
            node(ast, child, out);
        }
        out.push(')');
    }
    let mut out = String::new();
    let body = func.body.as_ref().expect("the tree was kept");
    for s in [body.name_scope, body.scope, body.body_scope] {
        scope(ast, s, &mut out);
        // An arrow function's parameters are known to be ready a little later
        // when they were first read as an expression.
        if func.info.kind == FuncKind::Arrow && s == body.scope {
            while let Some(at) = out.find(", ready: ") {
                let end = at + out[at..].find(" }").unwrap();
                out.replace_range(at..end, "");
            }
        }
    }
    for item in ast.items(body.params).chain(ast.items(body.body)) {
        node(ast, item, &mut out);
    }
    out
}

fn both_ways_agree(source: &[u8], goal: &Goal) -> usize {
    let mut atoms = Atoms::new();
    super::KEEP_ALL.set(true);
    let whole = parse(source, goal.clone(), &mut atoms);
    super::KEEP_ALL.set(false);
    let Ok(whole) = whole else {
        assert!(parse(source, goal.clone(), &mut atoms).is_err());
        return 0;
    };
    let lazy = parse(source, goal.clone(), &mut atoms).expect("accepted a moment ago");
    assert_eq!(dump(&whole, root(&whole)), dump(&lazy, root(&lazy)));
    let mut todo = root(&lazy).info.children.clone();
    let mut count = 0;
    while let Some(info) = todo.pop() {
        let kept = whole.funcs.iter().find(|f| {
            (f.info.start, f.info.end, f.info.kind, f.info.params_start)
                == (info.start, info.end, info.kind, info.params_start)
        });
        let again = parse_function(source, &info, &mut atoms).expect("reads again");
        assert_eq!(
            dump(&whole, kept.expect("both know it")),
            dump(&again, root(&again))
        );
        todo.extend(info.children.iter().cloned());
        count += 1;
    }
    count
}

#[test]
fn reading_a_function_later_gives_the_same_tree_as_reading_it_at_once() {
    for source in [
        "function f(a){ let b = 1; b; { var c = b; function d(){ a = c } } return () => { b++; return class { #x; m(){ return this.#x } } } }",
        "function f(a = () => a, {b} = {}){ eval('x'); var a; return function g(){ return eval(arguments) } }",
        "class A extends B { constructor(){ super(); (() => super.x)() } static #p = () => this; static { let q; (() => q)() } }",
        "function* f(){ for (var i of yield* g()) { let j = i; k = () => i + j } switch (i) { case 1: let z; default: () => z } }",
        "async (a, {b = async () => await a}) => { try { await b } catch ({c}) { (() => c = 1)() } finally { with (a) b } }",
    ] {
        assert!(both_ways_agree(source.as_bytes(), &Goal::Script) > 0 || source.contains("with"));
    }
}

/// `KOBO_JS_SOURCES=folder cargo test -- --ignored` does the same for every
/// script in a folder.
#[test]
#[ignore = "needs a folder of scripts"]
fn reading_later_gives_the_same_trees_for_a_folder_of_scripts() {
    let mut todo = vec![std::path::PathBuf::from(
        std::env::var("KOBO_JS_SOURCES").expect("a folder"),
    )];
    let mut count = 0;
    while let Some(path) = todo.pop() {
        if path.is_dir() {
            todo.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
        } else if path.extension().is_some_and(|e| e == "js") {
            let source = std::fs::read(&path).unwrap();
            println!("{}", path.display());
            count += both_ways_agree(&source, &Goal::Script);
            count += both_ways_agree(&source, &Goal::Module);
        }
    }
    println!("{count} functions");
}
