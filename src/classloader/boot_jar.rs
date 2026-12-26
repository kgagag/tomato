// Spring Boot 2 JarLauncher 使用 BOOT-INF/classes 和一组独立的依赖 JAR。
// 把它们交给现有的类加载器，JDK 也能按相同顺序枚举重名的 Spring 配置文件。
use crate::classloader::zip_reader::ZipReader;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};
use zip::{read::ZipFile, ZipArchive};

// 解包在 Java 堆之外。应用资源和所有依赖共享一份磁盘额度。
const MAX_METADATA_BYTES: u64 = 4 * 1024 * 1024;
const MAX_UNPACKED_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_BOOT_ENTRIES: usize = 100_000;
const MAX_LIBRARY_ENTRIES: usize = 1_000_000;

pub struct Directory(PathBuf);

impl Drop for Directory {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            if error.kind() != io::ErrorKind::NotFound {
                eprintln!("无法清理 Boot 临时目录 {}: {error}", self.0.display());
            }
        }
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

// 先检查声明的长度，再限制实际读取量。额外读一次，检查结尾和 CRC。
fn copy_entry(
    mut entry: ZipFile<'_, impl Read>,
    mut output: impl Write,
    limit: u64,
) -> io::Result<u64> {
    let size = entry.size();
    if size > limit {
        return Err(invalid(&format!(
            "{} 解压需要 {size} 字节，剩余额度 {limit} 字节",
            entry.name()
        )));
    }
    let copied = io::copy(&mut entry.by_ref().take(size), &mut output)?;
    if copied != size || entry.read(&mut [0])? != 0 {
        return Err(invalid(&format!("{} 解压长度与声明不符", entry.name())));
    }
    Ok(copied)
}

pub(super) fn metadata(jar: &mut ZipArchive<ZipReader>, name: &str) -> io::Result<String> {
    let mut bytes = Vec::new();
    copy_entry(jar.by_name(name)?, &mut bytes, MAX_METADATA_BYTES)?;
    String::from_utf8(bytes).map_err(|_| invalid("JAR 元数据编码无效"))
}

pub(super) fn unpack(
    path: &str,
    jar: &mut ZipArchive<ZipReader>,
) -> io::Result<(BootJar, Directory)> {
    if jar.len() > MAX_BOOT_ENTRIES {
        return Err(invalid(&format!(
            "Boot JAR 条目数量超过 {MAX_BOOT_ENTRIES}"
        )));
    }
    let mut remaining = MAX_UNPACKED_BYTES;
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
        let entry = jar.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        if let Some(name) = entry.name().strip_prefix("BOOT-INF/classes/") {
            if !valid_path(name) {
                return Err(invalid("无效的 BOOT-INF/classes 路径"));
            }
            let dest = classes.join(name);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            remaining -= copy_entry(entry, File::create_new(dest)?, remaining)?;
        } else if entry.name().starts_with("BOOT-INF/lib/") && entry.name().ends_with(".jar") {
            libraries.push(entry.name().to_owned());
        }
    }

    let index = "BOOT-INF/classpath.idx";
    if jar.index_for_name(index).is_some() {
        let text = metadata(jar, index).map_err(|e| invalid(&format!("{index}: {e}")))?;
        let order: HashMap<_, _> = text
            .lines()
            .filter_map(|line| line.strip_prefix("- \"")?.strip_suffix('"'))
            .enumerate()
            .map(|(i, name)| (name, i))
            .collect();
        libraries.sort_by_key(|name| order.get(name.as_str()).copied().unwrap_or(usize::MAX));
    }
    let mut entries_left = MAX_LIBRARY_ENTRIES;
    for name in libraries {
        let entry = jar.by_name(&name)?;
        let file = name
            .strip_prefix("BOOT-INF/lib/")
            .ok_or_else(|| invalid("无效的依赖路径"))?;
        if file.contains(['/', '\\', ':']) {
            return Err(invalid("无效的 BOOT-INF/lib 路径"));
        }
        let dest = dir.0.join(file);
        remaining -= copy_entry(entry, File::create_new(&dest)?, remaining)?;
        let lib = ZipArchive::new(ZipReader::new(File::open(&dest)?))
            .map_err(|e| invalid(&format!("{name}: {e}")))?;
        entries_left = entries_left
            .checked_sub(lib.len())
            .ok_or_else(|| invalid(&format!("Boot 依赖条目总数超过 {MAX_LIBRARY_ENTRIES}")))?;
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
        let mut reader = ZipArchive::new(ZipReader::new(File::open(&jar).unwrap())).unwrap();
        let (app, dir) = unpack(jar.to_str().unwrap(), &mut reader).unwrap();
        drop(reader);
        assert_eq!(app.read_class("demo/Main.class").unwrap(), b"app");
        assert_eq!(app.read_class("demo/Helper.class").unwrap(), b"two");
        assert!(app.read_class("../one.jar").is_none());
        let root = dir.0.clone();
        drop(dir);
        assert!(!root.exists());
        fs::remove_file(jar).unwrap();
    }

    #[test]
    fn copy_checks_the_budget_before_writing_and_accepts_an_exact_fit() {
        let bytes = archive(&[("data", b"tomato")]);
        let mut reader = ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut dest = Vec::new();
        let err = copy_entry(reader.by_index(0).unwrap(), &mut dest, 5).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(dest.is_empty());
        assert_eq!(
            copy_entry(reader.by_index(0).unwrap(), &mut dest, 6).unwrap(),
            6
        );
        assert_eq!(dest, b"tomato");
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
