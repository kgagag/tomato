// ZIP 解码器在读每条中央目录记录时都会查询位置，再 seek 到当前位置。
// 只在缓冲区未命中时定位文件，和 ZipFile 读取压缩数据的句柄共用文件也不会串位。
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, Weak};
use zip::ZipArchive;

const BUFFER_SIZE: usize = 16 * 1024;

pub(crate) struct ZipReader {
    file: Arc<File>,
    pos: u64,
    start: u64,
    buf: Box<[u8]>,
    len: usize,
}

// ZipArchive::clone 共享只读目录。每个读者的文件位置和缓冲区独立。
impl Clone for ZipReader {
    fn clone(&self) -> Self {
        Self {
            file: self.file.clone(),
            pos: self.pos,
            start: 0,
            buf: Box::default(),
            len: 0,
        }
    }
}

impl ZipReader {
    pub fn new(file: File) -> Self {
        Self {
            file: Arc::new(file),
            pos: 0,
            start: 0,
            buf: Box::default(),
            len: 0,
        }
    }
}

impl Seek for ZipReader {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.pos = match from {
            SeekFrom::Start(pos) => Some(pos),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
            SeekFrom::End(n) => self.file.metadata()?.len().checked_add_signed(n),
        }
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        Ok(self.pos)
    }
}

impl Read for ZipReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        let mut offset = self.pos.wrapping_sub(self.start);
        if offset >= self.len as u64 {
            #[cfg(unix)]
            let read = |bytes: &mut [u8]| {
                std::os::unix::fs::FileExt::read_at(&*self.file, bytes, self.pos)
            };
            #[cfg(windows)]
            let read = |bytes: &mut [u8]| {
                std::os::windows::fs::FileExt::seek_read(&*self.file, bytes, self.pos)
            };
            if out.len() >= BUFFER_SIZE {
                let n = read(out)?;
                self.pos += n as u64;
                return Ok(n);
            }
            if self.buf.is_empty() {
                self.buf = vec![0; BUFFER_SIZE].into_boxed_slice();
            }
            self.len = read(&mut self.buf)?;
            self.start = self.pos;
            offset = 0;
        }
        let n = (&self.buf[offset as usize..self.len]).read(out)?;
        self.pos += n as u64;
        Ok(n)
    }
}

type Index = OnceLock<Option<ZipArchive<ZipReader>>>;

// 在打开的文件上取标识，避免替换了同名 JAR 后新读者拿到旧目录。
#[derive(PartialEq, Eq, Hash)]
struct ArchiveId {
    #[cfg(unix)]
    file: (u64, u64),
    #[cfg(not(unix))]
    file: std::path::PathBuf,
    size: u64,
    modified: std::time::SystemTime,
}

// 只有同一个 JAR 的首次打开需要等待解析。最后一个线程离开后，目录和文件都能释放。
pub(super) struct LocalArchive {
    _index: Arc<Index>,
    pub reader: ZipArchive<ZipReader>,
}

impl LocalArchive {
    pub fn open(path: &str) -> Option<Self> {
        static INDEXES: LazyLock<Mutex<HashMap<ArchiveId, Weak<Index>>>> =
            LazyLock::new(Mutex::default);
        let file = File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        let key = ArchiveId {
            #[cfg(unix)]
            file: (meta.dev(), meta.ino()),
            #[cfg(not(unix))]
            file: std::fs::canonicalize(path).ok()?,
            size: meta.len(),
            modified: meta.modified().ok()?,
        };
        let index = {
            let mut all = INDEXES.lock().unwrap();
            if let Some(index) = all.get(&key).and_then(Weak::upgrade) {
                index
            } else {
                if all.len() == all.capacity() {
                    all.retain(|_, item| item.strong_count() > 0);
                }
                let index = Arc::new(Index::new());
                all.insert(key, Arc::downgrade(&index));
                index
            }
        };
        let archive = index.get_or_init(|| {
            let reader = ZipReader::new(file);
            // 不在共享目录里保留解析时用过的 16 KiB 缓冲区。
            Some(ZipArchive::new(reader).ok()?.clone())
        });
        let reader = archive.as_ref()?.clone();
        Some(Self {
            _index: index,
            reader,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_jar(path: &str, len: usize) {
        use std::io::Write;
        let mut jar = zip::ZipWriter::new(File::create_new(path).unwrap());
        for value in 1..=3 {
            jar.start_file(
                value.to_string(),
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
            jar.write_all(&vec![value; len]).unwrap();
        }
        jar.finish().unwrap();
    }

    #[test]
    fn threads_share_only_the_directory_and_release_it_after_last_reader() {
        let path = std::env::temp_dir().join(format!("tomato-index-{}.jar", std::process::id()));
        let path = path.to_str().unwrap();
        let size = 3 * BUFFER_SIZE + 1;
        write_jar(path, size);
        let archive = LocalArchive::open(path).unwrap();
        let metadata = Arc::downgrade(&archive.reader.metadata());
        std::thread::scope(|scope| {
            for value in 1..=3 {
                let metadata = &metadata;
                scope.spawn(move || {
                    let mut other = LocalArchive::open(path).unwrap();
                    assert!(Arc::ptr_eq(
                        &metadata.upgrade().unwrap(),
                        &other.reader.metadata()
                    ));
                    for _ in 0..5 {
                        let mut bytes = Vec::new();
                        other
                            .reader
                            .by_name(&value.to_string())
                            .unwrap()
                            .read_to_end(&mut bytes)
                            .unwrap();
                        assert_eq!(bytes, vec![value; size]);
                    }
                });
            }
        });
        drop(archive);
        assert!(metadata.upgrade().is_none());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn replacement_jar_does_not_inherit_the_old_index() {
        let path = std::env::temp_dir().join(format!("tomato-replace-{}.jar", std::process::id()));
        let path = path.to_str().unwrap();
        write_jar(path, 10);
        let mut first = LocalArchive::open(path).unwrap();
        std::fs::remove_file(path).unwrap();
        write_jar(path, 100);
        let mut second = LocalArchive::open(path).unwrap();
        assert_eq!(first.reader.by_index(0).unwrap().size(), 10);
        assert_eq!(second.reader.by_index(0).unwrap().size(), 100);
        drop((first, second));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn seek_with_shared_file_position() {
        let source = std::env::current_exe().unwrap();
        let mut raw = File::open(source).unwrap();
        let mut reader = ZipReader::new(raw.try_clone().unwrap());
        let mut expected = vec![0; BUFFER_SIZE + 64];
        raw.read_exact(&mut expected).unwrap();

        let mut bytes = [0; 32];
        reader.read_exact(&mut bytes).unwrap();
        assert_eq!(bytes, expected[..32]);
        raw.rewind().unwrap();
        assert_eq!(reader.stream_position().unwrap(), 32);
        reader.seek(SeekFrom::Current(-8)).unwrap();
        reader.read_exact(&mut bytes).unwrap();
        assert_eq!(bytes, expected[24..56]);

        let end = reader.buf.len() - 8;
        reader.seek(SeekFrom::Start(end as u64)).unwrap();
        reader.read_exact(&mut bytes).unwrap();
        assert_eq!(bytes, expected[end..end + 32]);
        assert!(reader.seek(SeekFrom::Current(i64::MIN)).is_err());
        reader.seek(SeekFrom::End(0)).unwrap();
        assert_eq!(reader.read(&mut bytes).unwrap(), 0);
        reader.rewind().unwrap();
        let mut whole = vec![0; expected.len()];
        reader.read_exact(&mut whole).unwrap();
        assert_eq!(whole, expected);
    }
}
