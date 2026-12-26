use std::{fs, io::Write, path::Path, process::Command};
use zip::{write::SimpleFileOptions, ZipWriter};

fn write_jar(path: &Path, manifest: &[u8], entries: &[(&str, &[u8])]) {
    let mut zip = ZipWriter::new(fs::File::create_new(path).unwrap());
    zip.start_file("META-INF/MANIFEST.MF", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(manifest).unwrap();
    for (name, contents) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(contents).unwrap();
    }
    zip.finish().unwrap();
}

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
fn bootstrap_oom_preserves_the_original_allocation_failure() {
    for gc in ["-Xgc:full", "-Xgc:concurrent"] {
        let output = Command::new(env!("CARGO_BIN_EXE_tomato"))
            .current_dir("jre/lib")
            .args([gc, "-Xmx1k", "demo.Main"])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(stderr.contains("java.lang.OutOfMemoryError"), "{stderr}");
        assert!(stderr.contains("heap=1024, requested="), "{stderr}");
    }
}

#[test]
fn boot_launcher_requires_start_class_in_the_main_section() {
    let path =
        std::env::temp_dir().join(format!("tomato-missing-start-{}.jar", std::process::id()));
    write_jar(&path, b"Manifest-Version: 1.0\r\nMain-Class: org.springframework.boot.loader.JarLauncher\r\n\r\nName: other.class\r\nStart-Class: demo.Other\r\n", &[]);

    let output = Command::new(env!("CARGO_BIN_EXE_tomato"))
        .arg("-jar")
        .arg(&path)
        .output()
        .unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Start-Class"));
}

#[test]
fn retry_after_failed_launch_reads_the_replacement_manifest() {
    use tomato::classloader::class_loader::open_application;
    let path = std::env::temp_dir().join(format!("tomato-retry-{}.jar", std::process::id()));
    let launch = || open_application(path.to_str().unwrap().to_owned());
    write_jar(&path, b"Manifest-Version: 1.0\n\n", &[]);
    assert!(launch().err().unwrap().contains("Main-Class"));
    fs::remove_file(&path).unwrap();
    write_jar(
        &path,
        b"Manifest-Version: 1.0\nMain-Class: demo.Fixed\n\n",
        &[],
    );
    assert_eq!(launch().unwrap().0, "demo/Fixed");
    fs::remove_file(path).unwrap();
}

#[test]
fn failed_boot_launch_removes_partial_and_complete_extractions() {
    let dir = std::env::temp_dir().join(format!("tomato-cleanup-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("demo.jar");
    let manifest =
        b"Main-Class: org.springframework.boot.loader.JarLauncher\nStart-Class: demo.Main\n\n";
    let resource = ("BOOT-INF/classes/demo/config", b"example".as_slice());
    let check = |options: &[&str], message: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_tomato"))
            .env("TMPDIR", &dir)
            .env("TEMP", &dir)
            .env("TMP", &dir)
            .args(options)
            .arg("-jar")
            .arg(&path)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert!(stderr.contains(message), "{stderr}");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    };
    write_jar(&path, manifest, &[resource]);
    check(&["-Xgc:bad"], "Unknown GC mode");
    check(&["-Xjit", "-Xjit-threshold=0"], "Invalid JIT threshold");
    fs::remove_file(&path).unwrap();
    write_jar(
        &path,
        manifest,
        &[resource, ("BOOT-INF/lib/broken.jar", b"invalid")],
    );
    check(&[], "broken.jar");
    fs::remove_file(&path).unwrap();
    write_jar(
        &path,
        manifest,
        &[
            resource,
            ("BOOT-INF/classpath.idx", &vec![0; 4 * 1024 * 1024 + 1]),
        ],
    );
    check(&[], "classpath.idx");
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}
