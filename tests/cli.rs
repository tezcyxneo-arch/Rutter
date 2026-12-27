use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn rutter() -> Command {
    Command::new(env!("CARGO_BIN_EXE_rutter"))
}

fn example(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join(name)
}

fn run_example(name: &str) -> Output {
    rutter()
        .arg("run")
        .arg(example(name))
        .output()
        .expect("rutter calistirilamadi")
}

fn run_source(test_name: &str, source: &str) -> Output {
    let dir =
        std::env::temp_dir().join(format!("rutter_test_{}_{}", std::process::id(), test_name));
    fs::create_dir_all(&dir).expect("gecici dizin olusturulamadi");
    let path = dir.join("test.rt");
    fs::write(&path, source).expect("test dosyasi yazilamadi");
    rutter()
        .arg("run")
        .arg(&path)
        .output()
        .expect("rutter calistirilamadi")
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).replace("\r\n", "\n")
}

#[test]
fn javascript_backend_builds_rutter_game() {
    let dir = std::env::temp_dir().join(format!("rutter_js_test_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let output = dir.join("rules.js");
    let build = rutter()
        .arg("build-js")
        .arg(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Projects/Snake/src/main.rt"))
        .arg(&output)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", stderr(&build));
    let code = fs::read_to_string(output).unwrap();
    assert!(code.contains("snake_step: f_snake_step"));
    assert!(code.contains("BigInt"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn bounded_contract_verification() {
    let dir = std::env::temp_dir().join(format!("rutter_verify_test_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("main.rt");
    fs::write(
        &source,
        r#"
fn square(n: Int) -> Int:
    requires(n >= 0)
    ensures(result >= 0)
    return n * n

fn wrong(n: Int) -> Int:
    ensures(result >= 0)
    return n - 3

fn effect(n: Int) -> Int:
    ensures(result >= 0)
    print(n)
    return n

fn main():
    pass
"#,
    )
    .unwrap();
    let verify = |name: &str, min: &str, max: &str| {
        rutter()
            .arg("verify")
            .arg(&source)
            .args([name, min, max])
            .output()
            .unwrap()
    };
    let good = verify("square", "-2", "4");
    assert!(good.status.success(), "{}", stderr(&good));
    let report: serde_json::Value = serde_json::from_str(&stdout(&good)).unwrap();
    assert_eq!(report["status"], "passed");
    assert_eq!(report["checked"], 5);
    assert_eq!(report["skipped"], 2);
    let bad = verify("wrong", "0", "5");
    assert!(!bad.status.success());
    let report: serde_json::Value = serde_json::from_str(&stdout(&bad)).unwrap();
    assert_eq!(report["status"], "failed");
    assert_eq!(report["input"], 0);
    let skipped = verify("square", "-4", "-1");
    assert!(!skipped.status.success());
    let report: serde_json::Value = serde_json::from_str(&stdout(&skipped)).unwrap();
    assert_eq!(report["status"], "incomplete");
    let effect = verify("effect", "0", "1");
    assert!(!effect.status.success());
    let report: serde_json::Value = serde_json::from_str(&stdout(&effect)).unwrap();
    assert_eq!(report["status"], "incomplete");
    assert!(!verify("square", "0", "10000").status.success());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn formal_contract_verification() {
    let dir = std::env::temp_dir().join(format!("rutter_formal_test_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("main.rt");
    fs::write(
        &source,
        r#"
fn square(n: Int) -> Int:
    requires(n >= 0 and n <= 1000)
    ensures(result >= 0)
    if n == 0:
        return 0
    return n * n

fn linear(n: Int) -> Int:
    requires(n >= 0 and n <= 10)
    ensures(result > 0)
    return n

fn div_const(n: Int) -> Int:
    requires(n >= 0 and n <= 100)
    ensures(result >= 0)
    return n / 2

fn overflow(n: Int) -> Int:
    requires(n >= 0)
    ensures(result >= 0)
    return n * n

fn zero_div(n: Int) -> Int:
    requires(n >= 0 and n <= 10)
    ensures(result >= 0)
    return 10 / n

fn loop(n: Int) -> Int:
    ensures(result >= 0)
    let mut i = 0
    while i < n:
        i += 1
    return i

fn effect(n: Int) -> Int:
    ensures(result >= 0)
    print(n)
    return n

fn main():
    pass
"#,
    )
    .unwrap();
    let verify = |name: &str| {
        rutter()
            .arg("verify")
            .arg(&source)
            .arg(name)
            .output()
            .unwrap()
    };
    let good = verify("square");
    assert!(good.status.success(), "{}", stderr(&good));
    let report: serde_json::Value = serde_json::from_str(&stdout(&good)).unwrap();
    assert_eq!(report["status"], "passed");
    assert_eq!(report["proved"], true);
    assert_eq!(report["method"], "formal_symbolic");
    assert_eq!(report["domain"], "all_i64");
    assert_eq!(report["paths"], 2);
    assert!(report["obligations"].as_u64().unwrap() >= 3);
    assert!(verify("div_const").status.success());

    let bad = verify("linear");
    assert!(!bad.status.success());
    let report: serde_json::Value = serde_json::from_str(&stdout(&bad)).unwrap();
    assert_eq!(report["status"], "failed");
    assert_eq!(report["proved"], false);
    assert_eq!(report["input"], 0);
    assert!(report["error"]
        .as_str()
        .unwrap()
        .contains("ensures contract violated"));

    let overflow = verify("overflow");
    assert!(!overflow.status.success());
    let report: serde_json::Value = serde_json::from_str(&stdout(&overflow)).unwrap();
    assert_eq!(report["status"], "failed");
    assert!(report["error"]
        .as_str()
        .unwrap()
        .contains("Integer overflow"));

    let div_zero = verify("zero_div");
    assert!(!div_zero.status.success());
    let report: serde_json::Value = serde_json::from_str(&stdout(&div_zero)).unwrap();
    assert_eq!(report["status"], "failed");
    assert_eq!(report["input"], 0);
    assert!(report["error"]
        .as_str()
        .unwrap()
        .contains("Division by zero"));

    for (name, reason) in [("loop", "loops"), ("effect", "side-effecting")] {
        let unknown = verify(name);
        assert!(!unknown.status.success());
        let report: serde_json::Value = serde_json::from_str(&stdout(&unknown)).unwrap();
        assert_eq!(report["status"], "incomplete");
        assert_eq!(report["proved"], false);
        assert!(report["reason"].as_str().unwrap().contains(reason));
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn http_get_vm_and_native() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut byte = [0u8; 1];
            while !request.ends_with(b"\r\n\r\n") {
                assert_eq!(stream.read(&mut byte).unwrap(), 1);
                request.push(byte[0]);
                assert!(request.len() < 8192);
            }
            assert!(std::str::from_utf8(&request)
                .unwrap()
                .starts_with("GET /hello "));
            stream
                .write_all(b"HTTP/1.0 200 OK\r\nContent-Length: 5\r\n\r\nhello")
                .unwrap();
        }
    });
    let dir = std::env::temp_dir().join(format!("rutter_http_test_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("main.rt");
    let exe = dir.join(format!("app{}", std::env::consts::EXE_SUFFIX));
    fs::write(
        &source,
        format!(
            "use net\nfn main():\n    print(http_get(\"http://{}/hello\"))\n",
            address
        ),
    )
    .unwrap();
    let output = rutter().arg("run").arg(&source).output().unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output), "hello\n");
    let build = rutter()
        .arg("build")
        .arg(&source)
        .arg(&exe)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", stderr(&build));
    let output = Command::new(&exe).output().unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output), "hello\n");
    server.join().unwrap();
    fs::remove_dir_all(dir).unwrap();
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).replace("\r\n", "\n")
}

fn remove_build_artifacts(path: &std::path::Path) {
    let _ = fs::remove_file(path);
    let _ = fs::remove_file(path.with_extension("pdb"));
    for suffix in [".lib", ".exp"] {
        let mut companion = path.as_os_str().to_os_string();
        companion.push(suffix);
        let _ = fs::remove_file(PathBuf::from(companion));
    }
}

// ---------------------------------------------------------------------------
// Example programs
// ---------------------------------------------------------------------------

#[test]
fn example_hello() {
    let o = run_example("hello.rt");
    assert!(o.status.success(), "stderr: {}", stderr(&o));
    assert_eq!(stdout(&o), "Hello, Rutter!\n");
}

#[test]
fn example_fibonacci() {
    let o = run_example("fibonacci.rt");
    assert!(o.status.success(), "stderr: {}", stderr(&o));
    let out = stdout(&o);
    assert!(out.contains("fib( 9 ) = 34"), "cikti: {}", out);
    assert!(out.contains("fib( 0 ) = 0"));
    assert_eq!(out.lines().count(), 10);
}

#[test]
fn example_loops() {
    let o = run_example("loops.rt");
    assert!(o.status.success(), "stderr: {}", stderr(&o));
    assert_eq!(stdout(&o).trim(), "45 369051 145 199");
}

#[test]
fn example_lists() {
    let o = run_example("lists.rt");
    assert!(o.status.success(), "stderr: {}", stderr(&o));
    let out = stdout(&o);
    for expected in [
        "list: [0, 1, 4, 9, 16, 25]",
        "length: 6",
        "sum: 55",
        "updated: [100, 6, 4, 9, 16, 25]",
        "last element: 25 | now: [100, 6, 4, 9, 16]",
        "equality works",
    ] {
        assert!(
            out.contains(expected),
            "eksik satir: {}\ncikti:\n{}",
            expected,
            out
        );
    }
}

#[test]
fn enum_with_struct_payload_and_recursive_box() {
    let o = run_source(
        "enum_struct_recursive",
        r#"struct P:
    x: Int

enum E:
    A(P)
    B

enum Node:
    Leaf(Int)
    Pair(Box[Node], Box[Node])

fn sum(n: Node) -> Int:
    match n:
        Node.Leaf(v):
            return v
        Node.Pair(a, b):
            let va = sum(unbox(a))
            let vb = sum(unbox(b))
            return va + vb

fn main():
    let e = E.A(P { x: 7 })
    match e:
        E.A(p):
            print(p.x)
        E.B:
            print(0)
    let t = Node.Pair(box_new(Node.Leaf(2)), box_new(Node.Pair(box_new(Node.Leaf(3)), box_new(Node.Leaf(4)))))
    print(sum(t))
"#,
    );
    assert!(o.status.success(), "stderr: {}", stderr(&o));
    assert_eq!(stdout(&o), "7\n9\n");
}

#[test]
fn list_of_structs_and_nested_lists() {
    let o = run_source(
        "list_struct_nested",
        r#"struct P:
    x: Int
    y: Int

fn sum_ps(ps: &List[P]) -> Int:
    let mut i = 0
    let mut s = 0
    while i < len(ps):
        s = s + ps[i].x + ps[i].y
        i = i + 1
    return s

fn main():
    let mut ps: List[P] = []
    push(ps, P { x: 1, y: 2 })
    push(ps, P { x: 3, y: 4 })
    print(sum_ps(&ps))
    print(len(ps))
    let xs: List[List[Int]] = [[1, 2], [3]]
    print(xs[0][1])
    print(len(xs))
"#,
    );
    assert!(o.status.success(), "stderr: {}", stderr(&o));
    assert_eq!(stdout(&o), "10\n2\n2\n2\n");
}

#[test]
fn example_ownership() {
    let o = run_example("ownership.rt");
    assert!(o.status.success(), "stderr: {}", stderr(&o));
    let out = stdout(&o);
    assert!(out.contains("ys: [1, 2, 3]"));
    assert!(out.contains("xs: [4, 5] | ys: [1, 2, 3]"));
    assert!(out.contains("hello 5"));
    assert!(out.contains("42 true 3.5"));
}

#[test]
fn example_average() {
    let o = run_example("average.rt");
    assert!(o.status.success(), "stderr: {}", stderr(&o));
    assert!(stdout(&o).starts_with("average: 2.333"));
}

// ---------------------------------------------------------------------------
// Language features
// ---------------------------------------------------------------------------

const LANGUAGE_PROGRAM: &str = r#"fn is_even(x: Int) -> Bool:
    return x % 2 == 0

fn maximum(a: Int, b: Int) -> Int:
    if a > b:
        return a
    elif a == b:
        return a
    else:
        return b

fn first(xs: &List[Int]) -> Int:
    return xs[0]

fn add_two(xs: &mut List[Int], ys: &List[Int]) -> Int:
    push(xs, len(ys))
    return xs[len(xs) - 1] + ys[0]

fn main():
    let mut i = 0
    let mut sum = 0
    while i < 10:
        i += 1
        if i % 2 == 0:
            continue
        if i > 7:
            break
        sum += i
    print("odd sum:", sum)

    let mut square = 0
    for j in 0..6:
        if j == 2:
            continue
        square += j * j
    print("square:", square)

    let x = 5
    let x = x + 1
    print("x:", x, "maximum:", maximum(3, 9), "even:", is_even(4))

    let mut xs = [1, 2]
    if false and pop(xs) == 1:
        print("unreachable")
    if true or pop(xs) == 2:
        print("short circuit:", xs)

    print(len("hello world"), "a" < "b", "abc" >= "abb")
    print(3.0, 1.0 / 4.0, -2.5)
    print("len+1:", len([10, 20, 30]) + 1, "first:", first(&xs))

    let mut ys: List[Int] = []
    let r = add_two(&mut ys, &xs)
    print("r:", r, "ys:", ys)
"#;

#[test]
fn language_features() {
    let o = run_source("dil", LANGUAGE_PROGRAM);
    assert!(o.status.success(), "stderr: {}", stderr(&o));
    let expected = "\
odd sum: 16
square: 51
x: 6 maximum: 9 even: true
short circuit: [1, 2]
11 true true
3.0 0.25 -2.5
len+1: 4 first: 1
r: 3 ys: [2]
";
    assert_eq!(stdout(&o), expected);
}

#[test]
fn division_and_modulo_zero_and_negative() {
    let o = run_source(
        "neg",
        "fn main():\n    let a = -7\n    print(a / 2, a % 2, -a)\n",
    );
    assert!(o.status.success(), "stderr: {}", stderr(&o));
    assert_eq!(stdout(&o), "-3 -1 7\n");
}

#[test]
fn check_command_succeeds() {
    let o = rutter()
        .arg("check")
        .arg(example("lists.rt"))
        .output()
        .unwrap();
    assert!(o.status.success(), "stderr: {}", stderr(&o));
    assert!(stdout(&o).contains("checks passed"));
}

// ---------------------------------------------------------------------------
// Compile-time errors (types, ownership, and borrowing)
// ---------------------------------------------------------------------------

fn assert_compile_error(test_name: &str, source: &str, expected: &str) {
    let o = run_source(test_name, source);
    assert!(
        !o.status.success(),
        "program beklenmedik sekilde calisti:\n{}",
        stdout(&o)
    );
    let err = stderr(&o);
    assert!(err.contains("error:"), "Missing error prefix: {}", err);
    assert!(
        err.contains(expected),
        "expected mesaj `{}` bulunamadi:\n{}",
        expected,
        err
    );
}

#[test]
fn error_use_after_move() {
    assert_compile_error(
        "move_use",
        "fn main():\n    let xs = [1, 2]\n    let ys = xs\n    print(xs)\n",
        "was moved",
    );
}

#[test]
fn error_move_on_second_loop_iteration() {
    assert_compile_error(
        "loop_move_while",
        "fn take(s: List[Int]):\n    print(len(s))\n\nfn main():\n    let s = [1]\n    let mut i = 0\n    while i < 2:\n        take(s)\n        i += 1\n",
        "was moved",
    );
    assert_compile_error(
        "loop_move_for",
        "fn take(s: List[Int]):\n    print(len(s))\n\nfn main():\n    let s = [1]\n    for i in 0..2:\n        take(s)\n",
        "was moved",
    );
    assert_compile_error(
        "loop_move_for_in",
        "fn take(s: List[Int]):\n    print(len(s))\n\nfn main():\n    let s = [1]\n    let items = [10, 20]\n    for n in items:\n        take(s)\n",
        "was moved",
    );
}

#[test]
fn error_pass_after_move() {
    assert_compile_error(
        "move_call",
        "fn ye(xs: List[Int]):\n    print(xs)\n\nfn main():\n    let xs = [1]\n    ye(xs)\n    print(xs)\n",
        "was moved",
    );
}

#[test]
fn error_push_immutable_list() {
    assert_compile_error(
        "immut_push",
        "fn main():\n    let xs = [1]\n    push(xs, 2)\n",
        "immutable",
    );
}

#[test]
fn returning_branch_moves_do_not_taint_if_continuation() {
    let o = run_source(
        "if_return_merge",
        "fn build(x: Int) -> List[Float]:\n    let mut out: List[Float] = []\n    if x < 0:\n        return out\n    push(out, 1.0)\n    return out\n\nfn main():\n    print(build(1))\n",
    );
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o).trim(), "[1.0]");
}

#[test]
fn error_moving_branch_still_taints_if_continuation() {
    assert_compile_error(
        "if_move_merge",
        "fn f(x: Int) -> Int:\n    let xs = [1]\n    if x > 0:\n        let ys = xs\n    return len(xs)\n\nfn main():\n    print(f(1))\n",
        "was moved",
    );
}

#[test]
fn returning_match_arms_do_not_taint_match_continuation() {
    let o = run_source(
        "match_return_merge",
        "enum Choice:\n    Early\n    Later\n\nfn build(c: Choice) -> List[Float]:\n    let mut out: List[Float] = []\n    match c:\n        Choice.Early:\n            return out\n        Choice.Later:\n            push(out, 2.0)\n    return out\n\nfn main():\n    print(build(Choice.Later))\n",
    );
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o).trim(), "[2.0]");
}

#[test]
fn error_moving_match_arm_still_taints_match_continuation() {
    assert_compile_error(
        "match_move_merge",
        "enum Choice:\n    A\n    B\n\nfn f(c: Choice) -> Int:\n    let xs = [1]\n    match c:\n        Choice.A:\n            let ys = xs\n        Choice.B:\n            print(1)\n    return len(xs)\n\nfn main():\n    print(f(Choice.A))\n",
        "was moved",
    );
}

#[test]
fn error_assign_immutable_variable() {
    assert_compile_error(
        "immut_assign",
        "fn main():\n    let x = 1\n    x = 2\n",
        "immutable",
    );
}

#[test]
fn error_type_mismatch() {
    assert_compile_error(
        "type_mismatch",
        "fn main():\n    let x: Int = \"a\"\n",
        "Type mismatch",
    );
}

#[test]
fn error_wrong_argument_type() {
    assert_compile_error(
        "arg_type",
        "fn square(x: Int) -> Int:\n    return x * x\n\nfn main():\n    print(square(\"uc\"))\n",
        "expects `Int`",
    );
}

#[test]
fn error_wrong_variable_type() {
    assert_compile_error(
        "var_type",
        "fn main():\n    let mut x = 1\n    x = true\n",
        "Type mismatch",
    );
}

#[test]
fn error_missing_return() {
    assert_compile_error(
        "missing_return",
        "fn f(x: Int) -> Int:\n    if x > 0:\n        return 1\n\nfn main():\n    print(f(2))\n",
        "return",
    );
}

#[test]
fn error_untyped_empty_list() {
    assert_compile_error(
        "empty_list",
        "fn main():\n    let xs = []\n",
        "element type",
    );
}

#[test]
fn error_mutable_and_shared_borrow() {
    assert_compile_error(
        "alias",
        "fn iki(xs: &mut List[Int], ys: &List[Int]):\n    push(xs, 1)\n    print(ys)\n\nfn main():\n    let mut xs = [1]\n    iki(&mut xs, &xs)\n",
        "cannot be borrowed multiple times",
    );
}

#[test]
fn error_double_mutable_borrow() {
    assert_compile_error(
        "double_mut",
        "fn iki(xs: &mut List[Int], ys: &mut List[Int]):\n    push(xs, 1)\n    push(ys, 2)\n\nfn main():\n    let mut xs = [1]\n    iki(&mut xs, &mut xs)\n",
        "cannot be borrowed multiple times",
    );
}

#[test]
fn error_mutable_borrow_of_immutable() {
    assert_compile_error(
        "immut_borrow",
        "fn fill(xs: &mut List[Int]):\n    push(xs, 1)\n\nfn main():\n    let xs = [1]\n    fill(&mut xs)\n",
        "must be mutable",
    );
}

#[test]
fn error_move_borrowed_value() {
    assert_compile_error(
        "borrow_move",
        "fn kullan(xs: &List[Int], ys: List[Int]):\n    print(xs, ys)\n\nfn main():\n    let xs = [1]\n    kullan(&xs, xs)\n",
        "cannot be moved",
    );
}

#[test]
fn error_mutate_shared_borrow() {
    assert_compile_error(
        "shared_borrow_mut",
        "fn f(xs: &List[Int]):\n    push(xs, 1)\n\nfn main():\n    let mut xs = [1]\n    f(&xs)\n",
        "mutable",
    );
}

#[test]
fn error_use_after_move_has_help() {
    let o = run_source(
        "move_help",
        "fn main():\n    let xs = [1]\n    let ys = xs\n    print(xs)\n",
    );
    assert!(!o.status.success());
    let err = stderr(&o);
    assert!(err.contains("was moved"), "{}", err);
    assert!(err.contains("help:"), "{}", err);
}

#[test]
fn error_move_while_borrowed() {
    assert_compile_error(
        "move_while_borrowed",
        "fn read(xs: &List[Int]) -> Int:\n    return len(xs)\n\nfn main():\n    let xs = [1, 2]\n    let r = &xs\n    let ys = xs\n    print(r, ys)\n",
        "borrowed",
    );
}

#[test]
fn error_double_mutable_borrow_conflict() {
    assert_compile_error(
        "double_mut_conflict",
        "fn touch(a: &mut List[Int], b: &mut List[Int]):\n    push(a, 1)\n    push(b, 2)\n\nfn main():\n    let mut xs = [1]\n    touch(&mut xs, &mut xs)\n",
        "borrowed multiple times",
    );
}

#[test]
fn error_unknown_function() {
    assert_compile_error(
        "unknown_fn",
        "fn main():\n    yok(1)\n",
        "Undefined function",
    );
}

#[test]
fn error_unknown_variable() {
    assert_compile_error(
        "unknown_var",
        "fn main():\n    print(yok)\n",
        "Undefined variable",
    );
}

#[test]
fn error_path_has_no_verbatim_prefix() {
    let o = run_source("readable_path", "fn main():\n    print(missing)\n");
    let err = stderr(&o);
    assert!(err.contains("test.rt:2:11"), "{}", err);
    assert!(!err.contains(r"\\?\"), "{}", err);
}

#[test]
fn error_break_outside_loop() {
    assert_compile_error("break", "fn main():\n    break\n", "break");
}

#[test]
fn error_missing_main() {
    assert_compile_error("no_main", "fn yardimci():\n    pass\n", "main");
}

#[test]
fn error_bad_indentation() {
    assert_compile_error(
        "indent",
        "fn main():\n    let x = 1\n  let y = 2\n",
        "Indentation error",
    );
}

#[test]
fn error_unterminated_string() {
    assert_compile_error(
        "string",
        "fn main():\n    print(\"abc)\n",
        "Unterminated string",
    );
}

#[test]
fn error_missing_newline() {
    assert_compile_error(
        "newline",
        "fn main():\n    let x = 1\n    print(x) print(x)\n",
        "end of line",
    );
}

// ---------------------------------------------------------------------------
// Runtime errors
// ---------------------------------------------------------------------------

fn assert_runtime_error(test_name: &str, source: &str, expected: &str) {
    let o = run_source(test_name, source);
    assert!(
        !o.status.success(),
        "program beklenmedik sekilde basarili oldu"
    );
    let err = stderr(&o);
    assert!(
        err.contains("Runtime error"),
        "calisma zamani hata formati yok: {}",
        err
    );
    assert!(
        err.contains(expected),
        "expected mesaj `{}` bulunamadi:\n{}",
        expected,
        err
    );
}

#[test]
fn runtime_index_out_of_bounds() {
    assert_runtime_error(
        "rt_bounds",
        "fn main():\n    let xs = [1]\n    print(xs[3])\n",
        "out of bounds",
    );
}

#[test]
fn runtime_negative_index() {
    assert_runtime_error(
        "rt_neg_idx",
        "fn main():\n    let xs = [1]\n    print(xs[-1])\n",
        "out of bounds",
    );
}

#[test]
fn runtime_division_by_zero() {
    assert_runtime_error(
        "rt_div",
        "fn main():\n    let z = 0\n    print(10 / z)\n",
        "Division by zero",
    );
}

#[test]
fn runtime_pop_empty_list() {
    assert_runtime_error(
        "rt_pop",
        "fn main():\n    let mut xs: List[Int] = []\n    print(pop(xs))\n",
        "pop from an empty list",
    );
}

#[test]
fn runtime_integer_overflow() {
    assert_runtime_error(
        "rt_ovf",
        "fn main():\n    let x = 9223372036854775807\n    print(x + 1)\n",
        "Integer overflow",
    );
}

#[test]
fn runtime_deep_recursion() {
    assert_runtime_error(
        "rt_rec",
        "fn f(n: Int) -> Int:\n    return f(n + 1)\n\nfn main():\n    print(f(0))\n",
        "Stack overflow",
    );
}

// ---------------------------------------------------------------------------
// CLI
// ---------------------------------------------------------------------------

#[test]
fn cli_help_and_version() {
    let h = rutter().arg("help").output().unwrap();
    assert!(h.status.success());
    assert!(stdout(&h).contains("USAGE"));

    let v = rutter().arg("version").output().unwrap();
    assert!(v.status.success());
    assert!(stdout(&v).starts_with("rutter "));
}

#[test]
fn cli_missing_file() {
    let o = rutter()
        .arg("run")
        .arg("olmayan_dosya.rt")
        .output()
        .unwrap();
    assert!(!o.status.success());
    assert!(stderr(&o).contains("Error reading file"));
}

#[test]
fn iterate_list() {
    let o = run_source("for_in", "fn main():\n    let mut sum = 0\n    for x in [1, 2, 3, 4]:\n        if x == 2:\n            continue\n        if x == 4:\n            break\n        sum += x\n    print(sum)\n");
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o).trim(), "4");
}

#[test]
fn struct_fields_and_methods() {
    let o = run_source("struct_run", "struct Point:\n    x: Int\n    y: Int\n\nfn increment(self: &mut Point):\n    self.x += 1\n\nfn main():\n    let mut p = Point { x: 2, y: 3 }\n    p.increment()\n    print(p.x, p.y)\n");
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o).trim(), "3 3");
}

#[test]
fn example_patterns() {
    let o = run_example("patterns.rt");
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(
        stdout(&o),
        "zero one 9\nHello, Ada Hello, Rust\nfalse true\n"
    );
}

#[test]
fn native_scalar_matching_matches_vm() {
    let dir = std::env::temp_dir().join(format!("rutter_native_patterns_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let binary = dir.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let build = rutter()
        .arg("build")
        .arg(example("patterns.rt"))
        .arg(&binary)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", stderr(&build));
    let native = Command::new(&binary).output().unwrap();
    let vm = run_example("patterns.rt");
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&native), stdout(&vm));
    remove_build_artifacts(&binary);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn scalar_matching_negatives() {
    assert_compile_error(
        "match_inexhaustive_int",
        "fn main():\n    let n = 1\n    match n:\n        1:\n            pass\n",
        "Non-exhaustive `match`",
    );
    assert_compile_error(
        "match_inexhaustive_bool",
        "fn main():\n    let b = true\n    match b:\n        true:\n            pass\n",
        "missing literal patterns",
    );
    assert_compile_error(
        "match_duplicate_literal",
        "fn main():\n    let n = 1\n    match n:\n        1:\n            pass\n        1:\n            pass\n        _:\n            pass\n",
        "same literal pattern",
    );
    assert_compile_error(
        "match_literal_type",
        "fn main():\n    let n = 1\n    match n:\n        \"one\":\n            pass\n        _:\n            pass\n",
        "Literal pattern has type",
    );
    assert_compile_error(
        "match_variant_scalar",
        "fn main():\n    let n = 1\n    match n:\n        Outcome.Value(x):\n            pass\n",
        "requires an enum value",
    );
    assert_compile_error(
        "match_binding_scope",
        "fn main():\n    let n = 1\n    match n:\n        x:\n            print(x)\n    print(x)\n",
        "Undefined variable",
    );
}

#[test]
fn generic_inference_positive() {
    let source = "fn identity[T](x: T) -> T:\n    return x\n\nfn head[T](xs: List[T]) -> T:\n    return xs[0]\n\nfn wrap[T](x: T) -> List[T]:\n    return [x]\n\nfn unwrap_or[T](value: Option[T], fallback: T) -> T:\n    match value:\n        Option[T].Some(x):\n            return x\n        Option[T].None:\n            return fallback\n\nfn main():\n    print(identity(42), identity(\"ok\"), identity(3.5), identity(true))\n    print(head([7, 8]), wrap(11)[0])\n    let n = 5\n    print(identity(n), identity(identity(3)))\n    print(unwrap_or(Option[Int].Some(7), 0), unwrap_or(Option[Str].None, \"fallback\"))\n";
    let o = run_source("generic_infer", source);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o), "42 ok 3.5 true\n7 11\n5 3\n7 fallback\n");
}

#[test]
fn generic_inference_negatives() {
    assert_compile_error(
        "generic_infer_missing",
        "fn identity[T](x: T) -> T:\n    return x\n\nfn main():\n    print(identity())\n",
        "Specify type arguments",
    );
    assert_compile_error(
        "generic_infer_conflict",
        "fn pair[T](a: T, b: T) -> T:\n    return a\n\nfn main():\n    print(pair(1, \"x\"))\n",
        "expects `Int`",
    );
}

#[test]
fn enum_matching() {
    let o = run_source("enum_run", "enum Outcome:\n    Value(Int)\n    Empty\n\nfn main():\n    let s = Outcome.Value(42)\n    match s:\n        Outcome.Value(n):\n            print(n)\n        Outcome.Empty:\n            print(0)\n");
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o).trim(), "42");
}

#[test]
fn numeric_builtins() {
    let o = run_source(
        "numeric_builtins",
        "fn main():\n    print(to_int(\"42\"), to_float(2), abs(-3), sqrt(9.0))\n",
    );
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o).trim(), "42 2.0 3 3.0");
}

#[test]
fn ai_builtins_borrow_list_arguments() {
    let o = run_source(
        "ai_builtin_borrow",
        "fn score(a: &List[Float], b: &List[Float]) -> Float:\n    return dot(a, b)\n\nfn main():\n    let xs = [1.0, 2.0]\n    let ys = [3.0, 4.0]\n    print(dot(xs, ys), score(&xs, &ys), argmax(xs), softmax(xs))\n    print(len(xs), len(ys))\n",
    );
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(
        stdout(&o),
        "11.0 11.0 1 [0.2689414213699951, 0.7310585786300049]\n2 2\n"
    );
}

#[test]
fn error_ai_builtin_rejects_moved_list() {
    assert_compile_error(
        "ai_builtin_moved",
        "fn main():\n    let xs = [1.0]\n    let ys = [2.0]\n    let taken = xs\n    print(dot(xs, ys))\n",
        "was moved",
    );
}

#[test]
fn error_ai_builtin_rejects_integer_lists() {
    assert_compile_error(
        "ai_builtin_type",
        "fn main():\n    print(dot([1, 2], [3, 4]))\n",
        "expects (List[Float], List[Float])",
    );
}

const LIST_AND_STRING_BUILTINS_PROGRAM: &str = r#"struct Bag:
    items: List[Int]

fn mutate(xs: &mut List[Int]) -> Int:
    list_insert(xs, 1, 99)
    list_reverse(xs)
    list_swap(xs, 0, len(xs) - 1)
    let removed = list_remove(xs, 0)
    list_extend(xs, [7, 8])
    list_extend(xs, xs)
    print("mutated:", xs)
    list_clear(xs)
    return removed

fn describe(xs: &List[Int], words: &List[Str]) -> Str:
    let summary = str_join(words, ":")
    return summary

fn main():
    let mut xs: List[Int] = [1, 2, 3]
    list_insert(xs, 3, 4)
    print("insert:", xs)
    let removed = list_remove(xs, 1)
    print("remove:", removed, xs)
    list_swap(xs, 0, 2)
    print("swap:", xs)
    list_reverse(xs)
    print("reverse:", xs)
    list_extend(xs, [5, 6])
    print("extend:", xs)
    list_extend(xs, xs)
    print("self-extend:", xs)
    print("query:", list_contains(xs, 5), list_contains(xs, 99), list_index_of(xs, 6), list_index_of(xs, 99))
    print("slice:", list_slice(xs, 1, 4), list_slice(xs, -3, 100), list_slice(xs, 4, 2), list_slice(xs, -100, 2))
    let mut words: List[Str] = ["alpha", "beta", "gamma"]
    let sep = "-"
    print("join:", str_join(words, sep), "empty:", str_join([], ","))
    print("kept:", words, len(words), sep)
    print("describe:", describe(&xs, &words))
    let needle = "beta"
    print("word query:", list_contains(words, needle), list_index_of(words, needle), needle)
    let mut bag = Bag { items: [1, 2] }
    list_reverse(bag.items)
    list_extend(bag.items, [3])
    print("field:", bag.items, list_contains(bag.items, 3), list_slice(bag.items, 0, 2))
    print("mutate result:", mutate(&mut xs), len(xs))
    list_clear(words)
    print("cleared:", words, len(words))
    let flag = true
    print("bang:", !flag, !!flag, !(1 == 1), 1 != 2, !flag == false, !false and true)
"#;

const LIST_AND_STRING_BUILTINS_OUTPUT: &str = "insert: [1, 2, 3, 4]\nremove: 2 [1, 3, 4]\nswap: [4, 3, 1]\nreverse: [1, 3, 4]\nextend: [1, 3, 4, 5, 6]\nself-extend: [1, 3, 4, 5, 6, 1, 3, 4, 5, 6]\nquery: true false 4 -1\nslice: [3, 4, 5] [4, 5, 6] [] [1, 3]\njoin: alpha-beta-gamma empty: \nkept: [\"alpha\", \"beta\", \"gamma\"] 3 -\ndescribe: alpha:beta:gamma\nword query: true 1 beta\nfield: [2, 1, 3] true [2, 1]\nmutated: [5, 4, 3, 1, 6, 5, 4, 3, 99, 6, 7, 8, 5, 4, 3, 1, 6, 5, 4, 3, 99, 6, 7, 8]\nmutate result: 1 0\ncleared: [] 0\nbang: false true false true true true\n";

#[test]
fn list_and_string_builtins_vm() {
    let o = run_source("list_string_builtins", LIST_AND_STRING_BUILTINS_PROGRAM);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o), LIST_AND_STRING_BUILTINS_OUTPUT);
}

#[test]
fn native_list_and_string_builtins_match_vm() {
    let dir = std::env::temp_dir().join(format!(
        "rutter_list_builtins_native_{}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("program.rt");
    let binary = dir.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    fs::write(&source, LIST_AND_STRING_BUILTINS_PROGRAM).unwrap();
    let vm = rutter().arg("run").arg(&source).output().unwrap();
    assert!(vm.status.success(), "{}", stderr(&vm));
    let build = rutter()
        .arg("build")
        .arg(&source)
        .arg(&binary)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", stderr(&build));
    let native = Command::new(&binary).output().unwrap();
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&native), stdout(&vm));
    assert_eq!(stdout(&native), LIST_AND_STRING_BUILTINS_OUTPUT);
    remove_build_artifacts(&binary);
    fs::remove_file(source).unwrap();
    let _ = fs::remove_dir(dir);
}

#[test]
fn list_read_only_builtin_evaluation_order_matches_vm() {
    let source = r#"fn append(xs: &mut List[Int], value: Int) -> Int:
    push(xs, value)
    return value

fn main():
    let mut xs = [1, 2]
    print("slice:", list_slice(xs, append(&mut xs, 2), 3), xs)
    print("contains:", list_contains(xs, append(&mut xs, 5)), xs)
    print("index:", list_index_of(xs, append(&mut xs, 7)), xs)
"#;
    let expected = "slice: [2] [1, 2, 2]\ncontains: true [1, 2, 2, 5]\nindex: 4 [1, 2, 2, 5, 7]\n";
    let vm = run_source("list_builtin_order_vm", source);
    assert!(vm.status.success(), "{}", stderr(&vm));
    assert_eq!(stdout(&vm), expected);
    let dir = std::env::temp_dir().join(format!(
        "rutter_list_builtin_order_native_{}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    let source_path = dir.join("program.rt");
    let binary = dir.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    fs::write(&source_path, source).unwrap();
    let build = rutter()
        .arg("build")
        .arg(&source_path)
        .arg(&binary)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", stderr(&build));
    let native = Command::new(&binary).output().unwrap();
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&native), expected);
    remove_build_artifacts(&binary);
    fs::remove_file(source_path).unwrap();
    let _ = fs::remove_dir(dir);
}

#[test]
fn list_builtin_borrow_and_mutation_errors() {
    assert_compile_error(
        "list_insert_immutable",
        "fn main():\n    let xs = [1, 2]\n    list_insert(xs, 0, 3)\n",
        "immutable",
    );
    assert_compile_error(
        "list_reverse_shared_ref",
        "fn touch(xs: &List[Int]):\n    list_reverse(xs)\n\nfn main():\n    let xs = [1, 2]\n    touch(&xs)\n",
        "cannot modify it with `list_reverse`",
    );
    assert_compile_error(
        "list_clear_shared_ref",
        "fn touch(xs: &List[Int]):\n    list_clear(xs)\n\nfn main():\n    let xs = [1, 2]\n    touch(&xs)\n",
        "cannot modify it with `list_clear`",
    );
    assert_compile_error(
        "list_extend_shared_ref",
        "fn touch(xs: &List[Int]):\n    list_extend(xs, xs)\n\nfn main():\n    let xs = [1, 2]\n    touch(&xs)\n",
        "cannot modify it with `list_extend`",
    );
    assert_compile_error(
        "list_swap_immutable",
        "fn main():\n    let xs = [1, 2]\n    list_swap(xs, 0, 1)\n",
        "immutable",
    );
    assert_compile_error(
        "list_remove_immutable",
        "fn main():\n    let xs = [1, 2]\n    let x = list_remove(xs, 0)\n    print(x)\n",
        "immutable",
    );
}

#[test]
fn list_builtin_type_and_arity_errors() {
    assert_compile_error(
        "list_insert_bad_index",
        "fn main():\n    let mut xs = [1, 2]\n    list_insert(xs, \"zero\", 3)\n",
        "expects an Int index",
    );
    assert_compile_error(
        "list_insert_bad_value",
        "fn main():\n    let mut xs = [1, 2]\n    list_insert(xs, 0, \"three\")\n",
        "expects a value of type `Int`",
    );
    assert_compile_error(
        "list_remove_arity",
        "fn main():\n    let mut xs = [1, 2]\n    let x = list_remove(xs, 0, 1)\n    print(x)\n",
        "expects 2 arguments, got 3",
    );
    assert_compile_error(
        "list_slice_bad_list",
        "fn main():\n    print(list_slice(\"abc\", 0, 1))\n",
        "expects a List as first argument",
    );
    assert_compile_error(
        "list_slice_bad_index",
        "fn main():\n    let xs = [1, 2]\n    print(list_slice(xs, 0.5, 1))\n",
        "expects (List, Int, Int)",
    );
    assert_compile_error(
        "list_contains_bad_value",
        "fn main():\n    let xs = [1, 2]\n    print(list_contains(xs, \"2\"))\n",
        "expects an element of type `Int`",
    );
    assert_compile_error(
        "str_join_bad_list",
        "fn main():\n    print(str_join([1, 2], \",\"))\n",
        "expects List[Str] as first argument",
    );
    assert_compile_error(
        "str_join_bad_separator",
        "fn main():\n    print(str_join([\"a\", \"b\"], 1))\n",
        "expects a Str separator",
    );
    assert_compile_error(
        "list_extend_bad_source",
        "fn main():\n    let mut xs = [1, 2]\n    list_extend(xs, [\"a\"])\n",
        "expects List[Int] as second argument",
    );
    assert_compile_error(
        "not_bang_non_bool",
        "fn main():\n    print(!1)\n",
        "requires Bool",
    );
}

#[test]
fn list_builtin_runtime_bounds_errors() {
    for (name, source, expected) in [
        (
            "insert_bounds_hi",
            "fn main():\n    let mut xs = [1, 2, 3]\n    list_insert(xs, 4, 9)\n",
            "insert index 4, length 3",
        ),
        (
            "insert_bounds_neg",
            "fn main():\n    let mut xs = [1, 2, 3]\n    list_insert(xs, -1, 9)\n",
            "insert index -1, length 3",
        ),
        (
            "remove_bounds",
            "fn main():\n    let mut xs = [1, 2, 3]\n    let x = list_remove(xs, 3)\n    print(x)\n",
            "index 3, length 3",
        ),
        (
            "swap_bounds",
            "fn main():\n    let mut xs = [1, 2, 3]\n    list_swap(xs, 0, 3)\n",
            "index 3, length 3",
        ),
    ] {
        let o = run_source(name, source);
        assert!(!o.status.success(), "{} unexpectedly succeeded", name);
        let err = stderr(&o);
        assert!(
            err.contains("List index out of bounds") && err.contains(expected),
            "expected bounds error `{}` for {}, got:\n{}",
            expected,
            name,
            err
        );
    }
}

#[test]
fn list_and_string_builtins_rejected_by_unsupported_backends() {
    let dir = std::env::temp_dir().join(format!("rutter_builtin_backend_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("main.rt");
    fs::write(
        &source,
        "fn main():\n    let mut xs = [1, 2]\n    list_insert(xs, 0, 3)\n    print(xs)\n",
    )
    .unwrap();
    let c = rutter()
        .arg("emit-c")
        .arg(&source)
        .arg(dir.join("main.c"))
        .output()
        .unwrap();
    assert!(!c.status.success());
    assert!(stderr(&c).contains("C backend does not support"));
    let js = rutter()
        .arg("build-js")
        .arg(&source)
        .arg(dir.join("main.js"))
        .output()
        .unwrap();
    assert!(!js.status.success());
    assert!(stderr(&js).contains("Unsupported JavaScript builtin: list_insert"));
    fs::remove_file(source).unwrap();
    let _ = fs::remove_dir(dir);
}

#[test]
fn native_matches_vm() {
    let dir = std::env::temp_dir().join(format!("rutter_native_test_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("program.rt");
    let binary = dir.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    fs::write(&source, "fn square(n: Int) -> Int:\n    return n * n\n\nfn main():\n    let mut xs: List[Int] = [1, 2, 3]\n    push(xs, 4)\n    xs[0] += 2\n    let mut sum = 0\n    for x in xs:\n        sum += square(x)\n    print(sum)\n").unwrap();
    let vm = rutter().arg("run").arg(&source).output().unwrap();
    assert!(vm.status.success(), "{}", stderr(&vm));
    let build = rutter()
        .arg("build")
        .arg(&source)
        .arg(&binary)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", stderr(&build));
    let native = Command::new(&binary).output().unwrap();
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&vm), stdout(&native));
    remove_build_artifacts(&binary);
    fs::remove_file(source).unwrap();
    let _ = fs::remove_dir(dir);
}

#[test]
fn fused_loops_match_vm_and_native() {
    let program = r#"
fn chain_from_counter(n: Int) -> Int:
    let mut total = 0
    for i in 0..n:
        total = total + i
    return total

fn multi_local(n: Int) -> Int:
    let mut x = 1
    let mut y = 5
    for i in 0..n:
        x = x * 2 + x
        y = (y * 3 + i) % 1000000007
    return x + y

fn copy_loop(n: Int) -> Int:
    let mut a = 1
    let mut b = 2
    for i in 0..n:
        let t = a + b
        b = a
        a = t
    return a

fn tricky(n: Int) -> Int:
    let mut x = 3
    let mut y = 5
    for i in 0..n:
        x = x * 2 + x
        y = (y * 3 + i) % 1000003
    return x + y

fn fib(n: Int) -> Int:
    let mut a = 0
    let mut b = 1
    for i in 0..n:
        let t = (a + b) % 1000000007
        a = b
        b = t
    return a

fn first_write(n: Int) -> Int:
    let mut out = 0
    for i in 0..n:
        let t = i * 3 + 1
        out = out + t
    return out

fn main():
    print(chain_from_counter(10), multi_local(10), copy_loop(10), tricky(10), fib(20), first_write(10))
"#;
    let vm = run_source("fused_loops_vm", program);
    assert!(vm.status.success(), "{}", stderr(&vm));
    assert_eq!(stdout(&vm).trim(), "45 369051 199 487149 6765 145");

    let dir = std::env::temp_dir().join(format!("rutter_fused_native_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("program.rt");
    let binary = dir.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    fs::write(&source, program).unwrap();
    let build = rutter()
        .arg("build")
        .arg(&source)
        .arg(&binary)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", stderr(&build));
    let native = Command::new(&binary).output().unwrap();
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&vm), stdout(&native));
    remove_build_artifacts(&binary);
    fs::remove_file(source).unwrap();
    let _ = fs::remove_dir(dir);

    let overflow = run_source(
        "fused_loop_overflow",
        "fn main():\n    let mut x = 1\n    for i in 0..10:\n        x = x * 1000000000000\n    print(x)\n",
    );
    assert!(!overflow.status.success());
    assert!(stderr(&overflow).contains("Integer overflow"));

    let division = run_source(
        "fused_loop_division",
        "fn main():\n    let mut x = 5\n    for i in 0..10:\n        x = x / (i - 2)\n    print(x)\n",
    );
    assert!(!division.status.success());
    assert!(stderr(&division).contains("Division by zero"));
}

#[test]
fn native_struct_enum_methods_match_vm() {
    let dir = std::env::temp_dir().join(format!("rutter_native_types_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("program.rt");
    let binary = dir.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    fs::write(&source, "struct Point:\n    x: Int\n\nenum Outcome:\n    Value(Int)\n    Empty\n\nfn increment(self: &mut Point):\n    self.x += 1\n\nfn main():\n    let mut p = Point { x: 2 }\n    p.increment()\n    let s = Outcome.Value(p.x)\n    print(p, s)\n    match s:\n        Outcome.Value(n):\n            print(n)\n        Outcome.Empty:\n            pass\n").unwrap();
    let vm = rutter().arg("run").arg(&source).output().unwrap();
    assert!(vm.status.success(), "{}", stderr(&vm));
    let build = rutter()
        .arg("build")
        .arg(&source)
        .arg(&binary)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", stderr(&build));
    let native = Command::new(&binary).output().unwrap();
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&vm), stdout(&native));
    remove_build_artifacts(&binary);
    fs::remove_file(source).unwrap();
    let _ = fs::remove_dir(dir);
}

#[test]
fn shared_library_builds() {
    let dir = std::env::temp_dir().join(format!("rutter_native_lib_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let library = dir.join(format!(
        "{}test{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));
    let build = rutter()
        .arg("build-lib")
        .arg(example("library.rt"))
        .arg(&library)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", stderr(&build));
    assert!(library.is_file());
    remove_build_artifacts(&library);
    let _ = fs::remove_dir(dir);
}

#[test]
fn publish_and_use_package() {
    let root = std::env::temp_dir().join(format!("rutter_pkg_test_{}", std::process::id()));
    let lib = root.join("math_utils");
    let app = root.join("app");
    let home = root.join("home");
    let invoke = |args: &[&str]| {
        rutter()
            .env("RUTTER_HOME", &home)
            .arg("pkg")
            .args(args)
            .output()
            .unwrap()
    };
    let lib_s = lib.to_str().unwrap();
    let app_s = app.to_str().unwrap();
    for args in [
        vec!["init-lib", lib_s],
        vec!["init", app_s],
        vec!["publish", lib_s],
        vec!["add", "math_utils@0.1.0", app_s],
    ] {
        let out = invoke(&args);
        assert!(out.status.success(), "{}", stderr(&out));
    }
    fs::write(
        app.join("src/main.rt"),
        "use math_utils\n\nfn main():\n    print(add(20, 22))\n",
    )
    .unwrap();
    let out = invoke(&["run", app_s]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "42");
    assert!(app.join("Rutter.lock").is_file());
    for i in 0..2 {
        let build = invoke(&["build", app_s]);
        assert!(build.status.success(), "{}", stderr(&build));
        if i == 1 {
            assert!(stdout(&build).contains("Cached"));
        }
    }
    let release = invoke(&["build", app_s, "--release"]);
    assert!(release.status.success(), "{}", stderr(&release));
    fs::write(
        app.join("src/main.rt"),
        "use math_utils\nfn main():\n    print(add(1, 2))\n",
    )
    .unwrap();
    let rebuilt = invoke(&["build", app_s]);
    assert!(rebuilt.status.success(), "{}", stderr(&rebuilt));
    assert!(!stdout(&rebuilt).contains("Cached"));
    let duplicate = invoke(&["publish", lib_s]);
    assert!(!duplicate.status.success());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn package_update_list_info_remove() {
    let root = std::env::temp_dir().join(format!("rutter_pkg_lifecycle_{}", std::process::id()));
    let lib = root.join("library");
    let app = root.join("app");
    let lib_s = lib.to_str().unwrap();
    let app_s = app.to_str().unwrap();
    let invoke = |args: &[&str]| {
        rutter()
            .env("RUTTER_HOME", root.join("home"))
            .arg("pkg")
            .args(args)
            .output()
            .unwrap()
    };
    let ok = |args: &[&str]| {
        let out = invoke(args);
        assert!(out.status.success(), "{}", stderr(&out));
        out
    };
    ok(&["init-lib", lib_s]);
    ok(&["init", app_s]);
    ok(&["publish", lib_s]);
    ok(&["install", "library", app_s]);
    let lib_manifest = lib.join("Rutter.toml");
    let original = fs::read_to_string(&lib_manifest).unwrap();
    fs::write(&lib_manifest, original.replace("0.1.0", "0.2.0")).unwrap();
    ok(&["publish", lib_s]);

    let updated = ok(&["update", app_s]);
    assert!(stdout(&updated).contains("Updated library: 0.1.0 -> 0.2.0"));
    let manifest = fs::read_to_string(app.join("Rutter.toml")).unwrap();
    assert!(manifest.contains("registry:0.2.0"));
    assert!(fs::read_to_string(app.join("Rutter.lock"))
        .unwrap()
        .contains("version = \"0.2.0\""));
    let up_to_date = ok(&["update", app_s]);
    assert!(stdout(&up_to_date).contains("All dependencies are up to date."));

    let list = ok(&["list", app_s]);
    assert!(stdout(&list).contains("library 0.2.0 (registry)"));
    let info = ok(&["info", "library"]);
    let info = stdout(&info);
    assert!(info.contains("package: library"));
    assert!(info.contains("latest: 0.2.0"));
    assert!(info.contains("versions: 0.1.0, 0.2.0"));

    ok(&["remove", "library", app_s]);
    assert!(!fs::read_to_string(app.join("Rutter.toml"))
        .unwrap()
        .contains("library"));
    assert!(!fs::read_to_string(app.join("Rutter.lock"))
        .unwrap()
        .contains("library"));
    let empty = ok(&["list", app_s]);
    assert!(stdout(&empty).contains("No dependencies."));
    let missing = invoke(&["remove", "library", app_s]);
    assert!(!missing.status.success());
    assert!(stderr(&missing).contains("Dependency not found: library"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn reject_module_cycle() {
    let root = std::env::temp_dir().join(format!("rutter_module_test_{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.rt"), "use b\nfn main():\n    pass\n").unwrap();
    fs::write(root.join("b.rt"), "use a\n").unwrap();
    let out = rutter()
        .arg("check")
        .arg(root.join("a.rt"))
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(stderr(&out).contains("Module cycle"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn standard_modules() {
    let out = run_source("std_modules", "use math\nuse stats\n\nfn main():\n    let xs = [2, 4, 6]\n    print(pow_int(2, 5), clamp_int(12, 0, 10), sum_int(&xs), mean_int(&xs))\n");
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "32 10 12 4.0");
}

fn collect_rutter_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("could not read {}: {}", dir.display(), e))
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_rutter_sources(&path, out);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rt") {
            out.push(path);
        }
    }
}

#[test]
fn all_library_ports_check_and_run() {
    let libs = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("libs");
    let mut files = Vec::new();
    collect_rutter_sources(&libs, &mut files);
    assert!(
        files.len() >= 100,
        "expected the full port library, found {}",
        files.len()
    );
    for file in files {
        let check = rutter().arg("check").arg(&file).output().unwrap();
        assert!(
            check.status.success(),
            "check failed for {}:\n{}",
            file.display(),
            stderr(&check)
        );
        let run = rutter().arg("run").arg(&file).output().unwrap();
        assert!(
            run.status.success(),
            "run failed for {}:\n{}",
            file.display(),
            stderr(&run)
        );
    }
}

#[test]
fn contracts_and_violations() {
    let ok = run_example("contracts.rt");
    assert!(ok.status.success(), "{}", stderr(&ok));
    assert_eq!(stdout(&ok).trim(), "144 5");
    for (name, source, expected) in [
        ("pre", "fn f(n: Int) -> Int:\n    requires(n > 0)\n    return n\nfn main():\n    print(f(0))\n", "requires contract violated"),
        ("post", "fn f(n: Int) -> Int:\n    ensures(result > 0)\n    if n == 0:\n        return 0\n    return n\nfn main():\n    print(f(0))\n", "ensures contract violated"),
    ] {
        assert_runtime_error(name, source, expected);
    }
    assert_compile_error(
        "contract_type",
        "fn f(n: Int) -> Int:\n    requires(n)\n    return n\nfn main():\n    print(f(1))\n",
        "Bool",
    );
    assert_compile_error(
        "contract_effect",
        "fn main():\n    requires(print(1))\n    pass\n",
        "side-effect-free",
    );
}

#[test]
fn native_contracts() {
    let dir = std::env::temp_dir().join(format!("rutter_contract_native_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let binary = dir.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let build = rutter()
        .arg("build")
        .arg(example("contracts.rt"))
        .arg(&binary)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", stderr(&build));
    let native = Command::new(&binary).output().unwrap();
    let vm = run_example("contracts.rt");
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&native), stdout(&vm));
    remove_build_artifacts(&binary);
    let _ = fs::remove_dir(dir);
}

#[test]
fn generics_and_result() {
    let run = run_example("generics.rt");
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(stdout(&run), "42 Welcome\n7 inferred\n5\n");
    let test = rutter()
        .arg("test")
        .arg(example("generics.rt"))
        .output()
        .unwrap();
    assert!(test.status.success(), "{}", stderr(&test));
    assert!(stdout(&test).contains("2 tests passed"));
}

#[test]
fn generics_native_build() {
    let dir = std::env::temp_dir().join(format!("rutter_generic_native_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let binary = dir.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let build = rutter()
        .arg("build")
        .arg(example("generics.rt"))
        .arg(&binary)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", stderr(&build));
    let native = Command::new(&binary).output().unwrap();
    let vm = run_example("generics.rt");
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&native), stdout(&vm));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn python_bridge_builds() {
    let dir = std::env::temp_dir().join(format!("rutter_python_native_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let binary = dir.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let build = rutter()
        .arg("build")
        .arg(example("python_bridge.rt"))
        .arg(&binary)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", stderr(&build));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn external_c_abi_function() {
    let dir = std::env::temp_dir().join(format!("rutter_ffi_test_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let library = dir.join(format!(
        "{}sample{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));
    let build = rutter()
        .arg("build-lib")
        .arg(example("library.rt"))
        .arg(&library)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", stderr(&build));
    let source = dir.join("program.rt");
    let lib_path = library.to_str().unwrap().replace('\\', "/");
    fs::write(&source, format!("extern \"{}\" fn rutter_add(a: Int, b: Int) -> Int\nfn main():\n    print(rutter_add(20, 22))\n", lib_path)).unwrap();
    let run = rutter().arg("run").arg(&source).output().unwrap();
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(stdout(&run).trim(), "42");
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(all(windows, target_pointer_width = "64"))]
#[test]
fn c_string_transfer() {
    let out = run_source("ffi_cstr", "extern \"msvcrt.dll\" fn strlen(text: CStr) -> Int\nfn main():\n    print(strlen(\"Welcome\"))\n");
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "7");
}

#[test]
fn json_and_file_builtins() {
    let out = run_source("json_field", "fn main():\n    print(json_field(\"{\\\"name\\\":\\\"Ali\\\",\\\"n\\\":42}\", \"name\"), json_field(\"{\\\"n\\\":42}\", \"n\"))\n");
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "Ali 42");
    let dir = std::env::temp_dir().join(format!("rutter_json_native_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let src = dir.join("program.rt");
    let exe = dir.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    fs::write(
        &src,
        "fn main():\n    print(json_field(\"{\\\"n\\\":42}\", \"n\"), unix_ms() > 0)\n",
    )
    .unwrap();
    let build = rutter().arg("build").arg(&src).arg(&exe).output().unwrap();
    assert!(build.status.success(), "{}", stderr(&build));
    let native = Command::new(&exe).output().unwrap();
    assert_eq!(stdout(&native).trim(), "42 true");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn lsp_startup_and_diagnostics() {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = rutter()
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let messages = [
        serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        serde_json::json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///test.rt","text":"fn main():\n    print(yok)\n"}}}),
        serde_json::json!({"jsonrpc":"2.0","id":2,"method":"shutdown"}),
        serde_json::json!({"jsonrpc":"2.0","method":"exit"}),
    ];
    {
        let mut input = child.stdin.take().unwrap();
        for message in messages {
            let bytes = serde_json::to_vec(&message).unwrap();
            write!(input, "Content-Length: {}\r\n\r\n", bytes.len()).unwrap();
            input.write_all(&bytes).unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("publishDiagnostics"));
    assert!(text.contains("Undefined variable"));
}

#[test]
fn error_str_move_is_rejected() {
    assert_compile_error(
        "str_move",
        "fn take(s: Str):\n    print(s)\n\nfn main():\n    let s = \"hi\"\n    take(s)\n    print(s)\n",
        "was moved",
    );
}

#[test]
fn str_clone_allows_reuse() {
    let o = run_source(
        "str_clone",
        "fn main():\n    let s = \"hi\"\n    let t = clone(s)\n    print(s)\n    print(t)\n",
    );
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o), "hi\nhi\n");
}

#[test]
fn rust_style_syntax_runs() {
    let o = run_source(
        "rust_style",
        r#"
struct Point {
    x: Int,
    y: Int,
}

enum Color {
    Red,
    Rgb(Int, Int, Int),
}

fn add(a: Int, b: Int) -> Int {
    return a + b;
}

fn main() {
    let p = Point { x: 1, y: 2 };
    let mut i = 0;
    while i < 3 {
        i = i + 1;
    }
    if p.x == 1 && p.y == 2 {
        println!(add(p.x, p.y));
    } else {
        println!(0);
    }
    let c = Color::Rgb(255, 0, 0);
    match c {
        Color::Red => { println!("red"); }
        Color::Rgb(r, g, b) => { println!(r); println!(g); println!(b); }
    }
    for n in 0..2 {
        println!(n);
    }
    // line comment
    let v: Vec<Int> = [1, 2, 3];
    println!(len(v));
}
"#,
    );
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o), "3\n255\n0\n0\n0\n1\n3\n");
}

#[test]
fn generics_nested_field_and_bitand() {
    let dir = std::env::temp_dir().join(format!("rutter_gen_nested_bitand_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("g.rt");
    fs::write(&source, "struct Pair[T, U]:\n    a: T\n    b: U\n\nstruct Inner:\n    x: Int\nstruct Outer:\n    a: Inner\n\nfn main():\n    let p: Pair[Int, Str] = Pair { a: 7, b: \"ok\" }\n    let mut o = Outer { a: Inner { x: 1 } }\n    o.a.x = o.a.x + 1\n    println(p.a)\n    println(p.b)\n    println(o.a.x)\n    println(6 & 3)\n").unwrap();
    let output = rutter().arg("run").arg(&source).output().unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output), "7\nok\n2\n2\n");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn tuple_literals_and_field_access() {
    let o = run_source(
        "tuple_basic",
        r#"fn main() {
    let t = (10, "ok");
    println(t.0);
    println(t.1);
    let p = (1, (2, 3));
    println(p.1.0 + p.1.1);
}
"#,
    );
    assert!(o.status.success(), "stderr: {}", stderr(&o));
    assert_eq!(stdout(&o), "10\nok\n5\n");
}

#[test]
fn hashmap_basic() {
    let o = run_source(
        "hashmap_basic",
        r#"
fn main() {
    let mut m: HashMap[Str, Int] = map_new();
    map_put(m, "a", 10);
    map_put(m, "b", 20);
    println(map_len(m));
    println(map_has(m, "a"));
    println(map_get(m, "b"));
    map_remove(m, "a");
    println(map_has(m, "a"));
    println(map_len(m));
    map_put(m, "b", 99);
    println(map_get(m, "b"));
}
"#,
    );
    assert!(o.status.success(), "stderr: {}", stderr(&o));
    assert_eq!(stdout(&o), "2\ntrue\n20\nfalse\n1\n99\n");
}

#[test]
fn lambda_no_capture_vm() {
    let dir = std::env::temp_dir().join(format!("rutter_lambda_test_{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let file = dir.join("t.rt");
    let source = r#"
fn apply(f: Fn(Int) -> Int, x: Int) -> Int {
    return f(x);
}
fn main() {
    let inc = |v: Int| -> Int { return v + 1; };
    let dec = |v: Int| -> Int { return v - 1; };
    println(apply(inc, 41));
    println(apply(dec, 1));
}
"#;
    fs::write(&file, source).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_rutter"))
        .arg("run")
        .arg(&file)
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout), "42\n0\n");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn println_format_placeholder_vm() {
    let dir = std::env::temp_dir().join(format!("rutter_fmt_test_{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let file = dir.join("t.rt");
    let source = "fn main() {\n    println(\"{}\", 1);\n}\n";
    fs::write(&file, source).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_rutter"))
        .arg("run")
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "1\n");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn option_result_implicit_constructors_example() {
    let run = run_example("option_result.rt");
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(stdout(&run), "4\n-1\n9\n5\n5\ndivision by zero\n");
    let test = rutter()
        .arg("test")
        .arg(example("option_result.rt"))
        .output()
        .unwrap();
    assert!(test.status.success(), "{}", stderr(&test));
    assert!(stdout(&test).contains("1 tests passed"));
}

#[test]
fn option_result_implicit_constructors_infer_in_context() {
    let out = run_source(
        "option_result_context",
        r#"
struct Holder {
    value: Option[Int],
}

struct Wrap[T] {
    value: Option[T],
}

struct Counter {
    value: Option[Int],
}

fn set_value(self: &mut Counter, value: Option[Int]) -> Int {
    self.value = value;
    match self.value {
        Option[Int].Some(n) => { return n; }
        Option[Int].None => { return -1; }
    }
}

fn take_opt(o: Option[Int]) -> Int {
    match o {
        Option[Int].Some(n) => { return n; }
        Option[Int].None => { return -1; }
    }
}

fn take_res(r: Result[Int, Str]) -> Int {
    match r {
        Result[Int, Str].Ok(n) => { return n; }
        Result[Int, Str].Err(e) => { return -1; }
    }
}

fn unwrap_generic[T](value: Option[T], fallback: T) -> T {
    match value {
        Option[T].Some(n) => { return n; }
        Option[T].None => { return fallback; }
    }
}

fn pick_res[T](r: Result[T, Str], fallback: T) -> T {
    match r {
        Result[T, Str].Ok(n) => { return n; }
        Result[T, Str].Err(e) => { return fallback; }
    }
}

fn add_one(o: Option[Int]) -> Option[Int] {
    match o {
        Option[Int].Some(n) => { return Option.Some(n + 1); }
        Option[Int].None => { return Option.None; }
    }
}

fn main() {
    let inferred = Option.Some(4);
    let empty: Option[Int] = Option.None;
    let mut assigned: Option[Int] = Option.Some(1);
    assigned = Option.None;
    let holder = Holder { value: Option.None };
    let wrapped: Wrap[Int] = Wrap { value: Option.Some(13) };
    let xs: List[Option[Int]] = [Option.None, Option.Some(14)];
    let mut counter = Counter { value: Option.Some(1) };
    let mut values: List[Option[Int]] = [];
    push(values, Option.None);
    push(values, Option.Some(3));
    let boxed: Box[Option[Int]] = box_new(Option.None);
    print(unwrap_generic(Option.None, 11), unwrap_generic(Option.Some(12), 0));
    print(take_opt(Option.None), take_opt(Option.Some(3)), take_res(Result.Ok(4)), take_res(Result.Err("e")));
    print(pick_res[Int](Result.Ok(6), 0), pick_res[Int](Result.Err("x"), 7));
    print(empty == Option.None, Option.None == Option.Some(2), assigned == Option.None);
    print(take_opt(holder.value), take_opt(wrapped.value), take_opt(xs[0]), take_opt(xs[1]));
    print(take_opt(add_one(Option.Some(16))), take_opt(inferred));
    print(counter.set_value(Option.None), counter.set_value(Option.Some(8)), list_contains(values, Option.None), list_index_of(values, Option.Some(3)));
    print(take_opt(unbox(boxed)));
}
"#,
    );
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert_eq!(
        stdout(&out),
        "11 12\n-1 3 4 -1\n6 7\ntrue false true\n-1 13 -1 14\n17 4\n-1 8 true 1\n-1\n"
    );
}

#[test]
fn option_result_implicit_constructors_native() {
    let dir = std::env::temp_dir().join(format!(
        "rutter_option_result_native_{}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    let binary = dir.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let build = rutter()
        .arg("build")
        .arg(example("option_result.rt"))
        .arg(&binary)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", stderr(&build));
    let native = Command::new(&binary).output().unwrap();
    let vm = run_example("option_result.rt");
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&native), stdout(&vm));
    remove_build_artifacts(&binary);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn option_result_implicit_constructors_need_type_context() {
    let cases = [
        (
            "none_without_context",
            "fn main() {\n    let x = Option.None;\n    print(x);\n}\n",
            "Cannot infer the concrete type of `Option.None`",
        ),
        (
            "ok_without_context",
            "fn main() {\n    let x = Result.Ok(1);\n    print(x);\n}\n",
            "Cannot infer the concrete type of `Result.Ok`",
        ),
        (
            "err_without_context",
            "fn main() {\n    let x = Result.Err(\"e\");\n    print(x);\n}\n",
            "Cannot infer the concrete type of `Result.Err`",
        ),
        (
            "wrong_payload_type",
            "fn main() {\n    let x: Option[Int] = Option.Some(\"wrong\");\n    print(x);\n}\n",
            "expects `Int`, got `Str`",
        ),
        (
            "unsupported_payload",
            "fn main() {\n    let x = Option.Some([1, 2]);\n    print(x);\n}\n",
            "Option and Result currently require Int, Float, Bool, or Str",
        ),
    ];
    for (name, source, needle) in cases {
        let out = run_source(name, source);
        assert!(!out.status.success(), "{name} unexpectedly compiled");
        assert!(
            stderr(&out).contains(needle),
            "{name} stderr did not contain {needle:?}:\n{}",
            stderr(&out)
        );
    }
}

#[test]
fn example_bitwise_runs_and_matches_native() {
    let vm = run_example("bitwise.rt");
    assert!(vm.status.success(), "stderr: {}", stderr(&vm));
    assert_eq!(
        stdout(&vm),
        "compound: 3\nbitwise: 8 14 6 32 16\npopcount: 8 1\nmap: 10 -1 30 2\ncleared: 0\nstr: ababab 3\n"
    );
    let dir = std::env::temp_dir().join(format!("rutter_bitwise_native_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let binary = dir.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let build = rutter()
        .arg("build")
        .arg(example("bitwise.rt"))
        .arg(&binary)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", stderr(&build));
    let native = Command::new(&binary).output().unwrap();
    assert!(native.status.success(), "{}", stderr(&native));
    assert_eq!(stdout(&native), stdout(&vm));
    remove_build_artifacts(&binary);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn bitwise_and_new_builtin_errors() {
    let cases = [
        (
            "bitand_str",
            "fn main() {\n    let x = \"a\" & 1;\n}\n",
            "Operator `&` expects Int operands",
        ),
        (
            "shl_float",
            "fn main() {\n    let x = 1.0 << 2;\n}\n",
            "Operator `<<` expects Int operands",
        ),
        (
            "compound_or_str",
            "fn main() {\n    let mut s = \"a\";\n    s |= 1;\n}\n",
            "Operation `|=` is unsupported for type `Str`",
        ),
        (
            "compound_shl_rhs",
            "fn main() {\n    let mut x = 1;\n    x <<= \"a\";\n}\n",
            "expects `Int`, assigning `Str`",
        ),
        (
            "map_values_wrong_type",
            "fn main() {\n    let xs = map_values(1);\n}\n",
            "`map_values` expects HashMap[K,V]",
        ),
        (
            "str_repeat_bool",
            "fn main() {\n    let s = str_repeat(\"a\", true);\n}\n",
            "`str_repeat` expects an Int repeat count",
        ),
        (
            "str_chars_int",
            "fn main() {\n    let xs = str_chars(1);\n}\n",
            "`str_chars` expects Str",
        ),
    ];
    for (name, source, needle) in cases {
        assert_compile_error(name, source, needle);
    }
}

#[test]
fn shift_out_of_range_is_runtime_error() {
    let out = run_source(
        "shift_range",
        "fn main() {\n    let x = 1 << 64;\n    println(x);\n}\n",
    );
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("Shift amount out of range (expected 0..63)"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn module_with_brace_style_main_loads() {
    let root = std::env::temp_dir().join(format!("rutter_mod_braces_{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("helper.rt"),
        "fn main() {\n    println(\"helper main must not run\");\n}\n\nfn twice(x: Int) -> Int {\n    return x * 2;\n}\n",
    )
    .unwrap();
    let main = root.join("main.rt");
    fs::write(
        &main,
        "use helper\n\nfn main() {\n    println(twice(5));\n}\n",
    )
    .unwrap();
    let out = rutter().arg("run").arg(&main).output().unwrap();
    assert!(out.status.success(), "how: {}", stderr(&out));
    assert_eq!(stdout(&out), "10\n");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn build_bundles_standalone_executable_without_rustc() {
    let dir = std::env::temp_dir().join(format!("rutter_bundle_test_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("app.rt");
    fs::write(&source, "fn main() {\n    println(6 * 7);\n}\n").unwrap();
    let exe = dir.join(format!("app{}", std::env::consts::EXE_SUFFIX));
    let build = rutter()
        .arg("build")
        .arg(&source)
        .arg(&exe)
        .env("RUSTC", "definitely-not-a-rustc-binary")
        .env("CC", "definitely-not-a-c-compiler")
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", stderr(&build));
    let bytes = fs::read(&exe).unwrap();
    assert!(
        bytes.windows(8).any(|window| window == b"RTRBNDL1"),
        "executable does not contain an embedded bytecode bundle"
    );
    let rebuild = rutter()
        .arg("build")
        .arg(&source)
        .arg(&exe)
        .output()
        .unwrap();
    assert!(!rebuild.status.success());
    assert!(
        stderr(&rebuild).contains("Output already exists"),
        "{}",
        stderr(&rebuild)
    );
    fs::remove_file(&source).unwrap();
    let run = Command::new(&exe)
        .arg("--ignored-runtime-arg")
        .output()
        .unwrap();
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(stdout(&run), "42\n");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn tux_interpreted_model_runs_without_compilation() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let model = rutter()
        .arg("run")
        .arg(root.join("libs/tux/tux_model.rt"))
        .output()
        .unwrap();
    assert!(model.status.success(), "{}", stderr(&model));
    assert_eq!(
        stdout(&model),
        "[0.05490435222836687, 0.8210570709111877, 0.1240385768604455]\nnext token id: 1\nnext token: runs\nconfidence: 0.8210570709111877\n"
    );
    let tokenizer = rutter()
        .arg("run")
        .arg(root.join("libs/tux/tux_tokenizer.rt"))
        .output()
        .unwrap();
    assert!(tokenizer.status.success(), "{}", stderr(&tokenizer));
    assert_eq!(
        stdout(&tokenizer),
        "tokens: [2, 3, 4, 5, 6]\ndecoded: tux is a tiny model\n"
    );
    let ops = rutter()
        .arg("run")
        .arg(root.join("libs/tux/tux_ops.rt"))
        .output()
        .unwrap();
    assert!(ops.status.success(), "{}", stderr(&ops));
    assert_eq!(stdout(&ops), "[1.5, 2.0, 2.0]\n[6.0]\nstack depth: 2\n");
}

#[test]
fn tux_producer_runs_model_files() {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("libs/tux/tux_producer.rt");
    let out = rutter()
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .arg("run")
        .arg(&file)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let text = String::from_utf8_lossy(&out.stdout).replace('\r', "");
    assert_eq!(
        text,
        "0.0\n1.0\n1.0\n0.0\ntux is a tiny model that runs from code\n"
    );
}

#[test]
fn math_builtins_match_reference_values() {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/math.rt");
    let out = rutter().arg("run").arg(&file).output().unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
}
