use std::path::PathBuf;
use std::process::Command;

fn compiler() -> Command {
    Command::new(env!("CARGO_BIN_EXE_rutter"))
}

fn workdir(name: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("rutter_c_{name}_{}_{stamp}", std::process::id()));
    std::fs::create_dir_all(&path).unwrap();
    path
}

const PROGRAM: &str = r#"
fn square(n: Int) -> Int:
    requires(n >= 0)
    ensures(result >= 0)
    return n * n

fn main():
    let mut total = 0
    for i in 0..5:
        if i == 3:
            continue
        total += square(i)
    print("Hello", total, true, len("é"))
"#;

#[test]
fn emits_standalone_c_and_rejects_unsupported_types() {
    let dir = workdir("emit");
    let source = dir.join("main.rt");
    let output = dir.join("main.c");
    std::fs::write(&source, PROGRAM).unwrap();
    let result = compiler()
        .arg("emit-c")
        .arg(&source)
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let code = std::fs::read_to_string(output).unwrap();
    assert!(code.contains("rtr_mul"));
    assert!(code.contains("int main(void)"));
    assert!(!code.contains("#include \"rutter_runtime.h\""));

    std::fs::write(&source, "fn main():\n    let xs = [1, 2]\n    print(xs)\n").unwrap();
    let result = compiler()
        .arg("emit-c")
        .arg(&source)
        .arg(dir.join("unsupported.c"))
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("C compilation error"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn c_executable_matches_vm_when_compiler_is_available() {
    let cc = std::env::var_os("RUTTER_TEST_C_COMPILER")
        .or_else(|| std::env::var_os("CC"))
        .or_else(|| {
            ["cc", "clang", "gcc", "cl"]
                .into_iter()
                .find(|name| Command::new(name).arg("--version").output().is_ok())
                .map(Into::into)
        });
    let Some(cc) = cc else { return };
    let dir = workdir("execute");
    let source = dir.join("main.rt");
    let executable = dir.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&source, PROGRAM).unwrap();
    let vm = compiler().arg("run").arg(&source).output().unwrap();
    assert!(
        vm.status.success(),
        "{}",
        String::from_utf8_lossy(&vm.stderr)
    );
    let build = compiler()
        .env("CC", &cc)
        .arg("build-c")
        .arg(&source)
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let native = Command::new(&executable).output().unwrap();
    assert!(
        native.status.success(),
        "{}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout).replace("\r\n", "\n"),
        String::from_utf8_lossy(&vm.stdout).replace("\r\n", "\n")
    );
    std::fs::write(
        &source,
        "fn main():\n    let n = 9223372036854775807\n    print(n + 1)\n",
    )
    .unwrap();
    let overflow_exe = dir.join(format!("overflow{}", std::env::consts::EXE_SUFFIX));
    let build = compiler()
        .env("CC", &cc)
        .arg("build-c")
        .arg(&source)
        .arg(&overflow_exe)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let overflow = Command::new(overflow_exe).output().unwrap();
    assert!(!overflow.status.success());
    assert!(String::from_utf8_lossy(&overflow.stderr).contains("Integer overflow"));
    std::fs::remove_dir_all(dir).unwrap();
}
