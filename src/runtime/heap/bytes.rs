//! Native 字节缓冲区只在一次读写内解析地址。阻塞 I/O 只持有独立副本和对象编号。
use super::*;
use std::ops::Range;

impl Heap {
    fn byte_view(&self, id: u32, range: &Range<usize>) -> Result<ArrayView<'_>, Throwable> {
        let view = self
            .array_view(id)
            .filter(|a| a.kind == 8)
            .ok_or_else(|| Exception::IllegalArgumentException("Expected byte[]".into()))?;
        if range.start > range.end || range.end > view.len as usize {
            return Err(Exception::IndexOutOfBoundsException("Invalid byte range".into()).into());
        }
        Ok(view)
    }

    pub(crate) fn read_bytes(&self, id: u32, range: Range<usize>) -> Result<Vec<u8>, Throwable> {
        let view = self.byte_view(id, &range)?;
        if view.key & SPLIT != 0 {
            return Ok(range.map(|i| view.get(i).unwrap() as u8).collect());
        }
        let mut result = vec![0; range.len()];
        let head = (range.start.wrapping_neg() & 3).min(range.len());
        for (i, dst) in result[..head].iter_mut().enumerate() {
            *dst = view.get(range.start + i).unwrap() as u8;
        }
        let mut chunks = result[head..].chunks_exact_mut(4);
        let words = &self.array_words32(view.key)[(range.start + head) / 4..];
        for (dst, src) in (&mut chunks).zip(words) {
            dst.copy_from_slice(&src.load(Acquire).to_le_bytes());
        }
        let tail = chunks.into_remainder();
        let offset = range.end - tail.len();
        for (i, dst) in tail.iter_mut().enumerate() {
            *dst = view.get(offset + i).unwrap() as u8;
        }
        Ok(result)
    }

    pub(crate) fn write_bytes(&self, id: u32, start: usize, bytes: &[u8]) -> Result<(), Throwable> {
        let end = start.saturating_add(bytes.len());
        let view = self.byte_view(id, &(start..end))?;
        if view.key & SPLIT != 0 {
            for (i, &b) in bytes.iter().enumerate() {
                view.put(start + i, b.into());
            }
            return Ok(());
        }
        // 完整的字一次写入。两端只改请求范围内的字节，保留同字的并发写入。
        let head = (start.wrapping_neg() & 3).min(bytes.len());
        for (i, &b) in bytes[..head].iter().enumerate() {
            view.put(start + i, b.into());
        }
        let mut chunks = bytes[head..].chunks_exact(4);
        let words = &self.array_words32(view.key)[(start + head) / 4..];
        for (dst, src) in words.iter().zip(&mut chunks) {
            dst.store(u32::from_le_bytes(src.try_into().unwrap()), Release);
        }
        let tail = chunks.remainder();
        for (i, &b) in tail.iter().enumerate() {
            view.put(end - tail.len() + i, b.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(heap: &mut Heap) {
        let id = heap.create_basic_array(8, 73, 1).unwrap() as u32;
        let bytes: Vec<_> = (0..73).map(|i| (i * 149 + 11) as u8).collect();
        for start in 0..8 {
            for n in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 63, 64, 65] {
                heap.write_bytes(id, 0, &[55; 73]).unwrap();
                heap.write_bytes(id, start, &bytes[..n]).unwrap();
                let mut expected = [55; 73];
                expected[start..start + n].copy_from_slice(&bytes[..n]);
                assert_eq!(heap.read_bytes(id, start..start + n).unwrap(), &bytes[..n]);
                assert_eq!(heap.read_bytes(id, 0..73).unwrap(), expected);
                for (i, &b) in expected.iter().enumerate() {
                    assert_eq!(heap.get_basic_array_element(id, i).1, Some(b.into()));
                }
            }
        }
        let old = heap.read_bytes(id, 0..73).unwrap();
        assert!(heap.write_bytes(id, 72, &[3; 2]).is_err());
        assert!(heap.write_bytes(id, usize::MAX, &[3; 2]).is_err());
        assert!(heap.read_bytes(id, 0..74).is_err());
        assert_eq!(heap.read_bytes(id, 0..73).unwrap(), old);
        assert!(heap.read_bytes(id, 73..73).unwrap().is_empty());
        heap.write_bytes(id, 73, &[]).unwrap();
        if heap.concurrent().is_some() {
            assert_ne!(heap.location(id) & SPLIT, 0);
        }
    }

    #[test]
    fn byte_ranges_are_checked_before_writing() {
        let mut heap = Heap::with_limit(4096);
        check(&mut heap);
        let chars = heap.create_basic_array(5, 8, 1).unwrap() as u32;
        assert!(heap.read_bytes(chars, 0..1).is_err());
        assert!(heap.write_bytes(chars, 0, &[3]).is_err());
    }

    #[test]
    fn byte_ranges_on_fragmented_heap() {
        let mut heap = Heap::with_limit(1024);
        heap.enable_concurrent_gc().unwrap();
        for i in 0..128 {
            let id = heap.create_basic_array(8, 0, 1).unwrap();
            if i % 2 == 0 {
                heap.roots.temporary.push(id as u32);
            }
        }
        heap.standalone().collect().unwrap();
        check(&mut heap);
    }
}
