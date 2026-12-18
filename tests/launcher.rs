use std::process::Command;

#[test]
fn missing_jar_never_silently_runs_the_default_suite_or_exits_successfully() {
    for args in [
        &["-jar"][..],
        &["-jar", "Cargo.toml/missing.jar"],
        &["Cargo.toml/missing.jar"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_tomato"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("-jar"));
    }
}
