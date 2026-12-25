// Spring Boot 2 JarLauncher 使用 BOOT-INF/classes 和一组独立的依赖 JAR。
// 把它们交给现有的类加载器，JDK 也能按相同顺序枚举重名的 Spring 配置文件。
use crate::classloader::zip_reader::ZipReader;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read},
    path::{Component, Path, PathBuf},
};
use zip::ZipArchive;

pub struct Directory(PathBuf);

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) struct BootJar {
    pub paths: Vec<PathBuf>,
    directories: usize,
    // 类名到依赖 JAR 的索引，避免每次加载都打开所有依赖。
    classes: HashMap<String, usize>,
}

pub(super) fn valid_path(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['\\', ':'])
        && Path::new(name)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

impl BootJar {
    pub fn read_class(&self, entry: &str) -> Option<Vec<u8>> {
        if !valid_path(entry) {
            return None;
        }
        for dir in &self.paths[..self.directories] {
            if let Ok(bytes) = fs::read(dir.join(entry)) {
                return Some(bytes);
            }
        }
        let path = &self.paths[*self.classes.get(entry)?];
        super::class_loader::read_jar_entry(&path.to_string_lossy(), entry)
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub(crate) fn unpack(path: &str) -> io::Result<(BootJar, Directory)> {
    let mut jar = ZipArchive::new(ZipReader::new(File::open(path)?))?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("tomato-boot-{}-{nonce}", std::process::id()));
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&root)?;
    let dir = Directory(root);
    let classes = dir.0.join("classes");
    fs::create_dir(&classes)?;
    // 可选的同名 .d 目录优先提供本机的配置和扩展类。
    let local = std::env::current_dir()?.join(format!("{path}.d"));
    let mut paths = Vec::new();
    if local.is_dir() {
        paths.push(local);
    }
    paths.push(classes.clone());
    let mut app = BootJar {
        directories: paths.len(),
        paths,
        classes: HashMap::new(),
    };
    let mut libraries = Vec::new();
    for i in 0..jar.len() {
        let mut entry = jar.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        if let Some(name) = entry.name().strip_prefix("BOOT-INF/classes/") {
            if !valid_path(name) {
                return Err(invalid("无效的 BOOT-INF/classes 路径"));
            }
            let dest = classes.join(name);
            fs::create_dir_all(dest.parent().unwrap())?;
            io::copy(&mut entry, &mut File::create_new(dest)?)?;
        } else if entry.name().starts_with("BOOT-INF/lib/") && entry.name().ends_with(".jar") {
            libraries.push(entry.name().to_owned());
        }
    }

    if let Ok(mut index) = jar.by_name("BOOT-INF/classpath.idx") {
        let mut text = String::new();
        index.read_to_string(&mut text)?;
        let order: HashMap<_, _> = text
            .lines()
            .filter_map(|line| line.strip_prefix("- \"")?.strip_suffix('"'))
            .enumerate()
            .map(|(i, name)| (name, i))
            .collect();
        libraries.sort_by_key(|name| order.get(name.as_str()).copied().unwrap_or(usize::MAX));
    }
    for name in libraries {
        let mut entry = jar.by_name(&name)?;
        let file = name.strip_prefix("BOOT-INF/lib/").unwrap();
        if file.contains(['/', '\\', ':']) {
            return Err(invalid("无效的 BOOT-INF/lib 路径"));
        }
        let dest = dir.0.join(file);
        io::copy(&mut entry, &mut File::create_new(&dest)?)?;
        let lib = ZipArchive::new(ZipReader::new(File::open(&dest)?))?;
        for class in lib.file_names().filter(|n| n.ends_with(".class")) {
            app.classes
                .entry(class.to_owned())
                .or_insert(app.paths.len());
        }
        app.paths.push(dest);
    }
    Ok((app, dir))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::{write::SimpleFileOptions, ZipWriter};

    fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn boot_classpath_keeps_application_first_and_honors_the_index() {
        let jar = std::env::temp_dir().join(format!("tomato-launcher-{}.jar", std::process::id()));
        let first = archive(&[
            ("demo/Main.class", b"shadow"),
            ("demo/Helper.class", b"one"),
        ]);
        let second = archive(&[("demo/Helper.class", b"two")]);
        let bytes = archive(&[
            ("BOOT-INF/classes/demo/Main.class", b"app"),
            ("BOOT-INF/lib/one.jar", &first),
            ("BOOT-INF/lib/two.jar", &second),
            (
                "BOOT-INF/classpath.idx",
                b"- \"BOOT-INF/lib/two.jar\"\n- \"BOOT-INF/lib/one.jar\"\n",
            ),
        ]);
        File::create_new(&jar).unwrap().write_all(&bytes).unwrap();
        let (app, dir) = unpack(jar.to_str().unwrap()).unwrap();
        assert_eq!(app.read_class("demo/Main.class").unwrap(), b"app");
        assert_eq!(app.read_class("demo/Helper.class").unwrap(), b"two");
        assert!(app.read_class("../one.jar").is_none());
        let root = dir.0.clone();
        drop(dir);
        assert!(!root.exists());
        fs::remove_file(jar).unwrap();
    }

    #[test]
    fn boot_classes_must_stay_inside_their_directory() {
        for name in [
            "../outer",
            "/outside",
            "C:/outside",
            "a/../../outside",
            "a\\..\\outside",
        ] {
            assert!(!valid_path(name));
        }
    }
}
