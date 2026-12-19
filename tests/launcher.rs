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

#[test]
fn boot_launcher_requires_start_class_in_the_main_section() {
    use std::io::Write;
    use zip::{write::SimpleFileOptions, ZipWriter};

    let path =
        std::env::temp_dir().join(format!("tomato-missing-start-{}.jar", std::process::id()));
    let mut zip = ZipWriter::new(std::fs::File::create_new(&path).unwrap());
    zip.start_file("META-INF/MANIFEST.MF", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"Manifest-Version: 1.0\r\nMain-Class: org.springframework.boot.loader.JarLauncher\r\n\r\nName: other.class\r\nStart-Class: demo.Other\r\n").unwrap();
    zip.finish().unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_tomato"))
        .arg("-jar")
        .arg(&path)
        .output()
        .unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Start-Class"));
}
