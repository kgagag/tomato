// ZIP 解码器在读每条中央目录记录时都会查询位置，再 seek 到当前位置。
// 只在缓冲区未命中时定位文件，和 ZipFile 读取压缩数据的句柄共用文件也不会串位。
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

pub(crate) struct ZipReader {
    file: File,
    pos: u64,
    start: u64,
    buf: Box<[u8]>,
    len: usize,
}

impl ZipReader {
    pub fn new(file: File) -> Self {
        Self {
            file,
            pos: 0,
            start: 0,
            buf: vec![0; 16384].into_boxed_slice(),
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
            self.file.seek(SeekFrom::Start(self.pos))?;
            if out.len() >= self.buf.len() {
                let n = self.file.read(out)?;
                self.pos += n as u64;
                return Ok(n);
            }
            self.len = self.file.read(&mut self.buf)?;
            self.start = self.pos;
            offset = 0;
        }
        let n = (&self.buf[offset as usize..self.len]).read(out)?;
        self.pos += n as u64;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seek_with_shared_file_position() {
        let source = std::env::current_exe().unwrap();
        let mut raw = File::open(source).unwrap();
        let mut reader = ZipReader::new(raw.try_clone().unwrap());
        let mut expected = vec![0; reader.buf.len() + 64];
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
