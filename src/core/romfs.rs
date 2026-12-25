use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::Arc;

use crate::core::{CoreError, CoreResult, PathFilter, ReadStorage, TaskReporter, safe_join};
use crate::lang::Language;

const SENTINEL: u32 = 0xFFFF_FFFF;

#[derive(Debug, Clone)]
struct RomFsFileEntry {
    rel_path: String,
    data_offset: u64,
    data_size: u64,
}

/// Reader for Nintendo Switch RomFS images.
pub struct RomFsReader {
    storage: Arc<dyn ReadStorage>,
    data_offset: u64,
    files: Vec<RomFsFileEntry>,
}

impl RomFsReader {
    pub fn open(storage: Arc<dyn ReadStorage>) -> CoreResult<Self> {
        let mut head = [0u8; 0x50];
        storage.read_exact_at(0, &mut head)?;

        let header_size = u64::from_le_bytes(head[0x00..0x08].try_into().unwrap());
        if header_size != 0x50 {
            return Err(CoreError::Message(format!(
                "Invalid RomFS header size: 0x{header_size:x}"
            )));
        }

        let dir_meta_off = u64::from_le_bytes(head[0x18..0x20].try_into().unwrap());
        let dir_meta_size = u64::from_le_bytes(head[0x20..0x28].try_into().unwrap()) as usize;
        let file_meta_off = u64::from_le_bytes(head[0x38..0x40].try_into().unwrap());
        let file_meta_size = u64::from_le_bytes(head[0x40..0x48].try_into().unwrap()) as usize;
        let data_offset = u64::from_le_bytes(head[0x48..0x50].try_into().unwrap());

        if dir_meta_off + dir_meta_size as u64 > storage.len()
            || file_meta_off + file_meta_size as u64 > storage.len()
        {
            return Err(CoreError::Message("Truncated RomFS metadata tables".into()));
        }

        let mut dir_table = vec![0u8; dir_meta_size];
        storage.read_exact_at(dir_meta_off, &mut dir_table)?;
        let mut file_table = vec![0u8; file_meta_size];
        storage.read_exact_at(file_meta_off, &mut file_table)?;

        let mut files = Vec::new();
        if dir_table.len() >= 0x18 {
            walk_dir(&dir_table, &file_table, 0, "", 0, &mut files)?;
        }

        Ok(Self {
            storage,
            data_offset,
            files,
        })
    }

    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    pub fn extract_all(
        &self,
        out_dir: &Path,
        lang: Language,
        reporter: &dyn TaskReporter,
    ) -> CoreResult<usize> {
        self.extract_filtered(out_dir, &PathFilter::all(), lang, reporter)
    }

    /// Extract files matching `filter` from this RomFS into `out_dir`. Returns extracted file count.
    pub fn extract_filtered(
        &self,
        out_dir: &Path,
        filter: &PathFilter,
        lang: Language,
        reporter: &dyn TaskReporter,
    ) -> CoreResult<usize> {
        let selected: Vec<&RomFsFileEntry> = self
            .files
            .iter()
            .filter(|f| filter.matches(&f.rel_path))
            .collect();
        if selected.is_empty() {
            return Ok(0);
        }
        fs::create_dir_all(out_dir)?;
        let total: u64 = selected.iter().map(|f| f.data_size).sum();
        reporter.set_total(total.max(1));

        let mut done = 0u64;
        let mut buf = vec![0u8; 4 << 20];

        for file in &selected {
            let dst = safe_join(out_dir, &file.rel_path, lang)?;
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = BufWriter::with_capacity(1 << 20, File::create(&dst)?);
            let mut remaining = file.data_size;
            let mut pos = self.data_offset + file.data_offset;
            while remaining > 0 {
                let to_read = (remaining as usize).min(buf.len());
                self.storage.read_exact_at(pos, &mut buf[..to_read])?;
                out.write_all(&buf[..to_read])?;
                pos += to_read as u64;
                remaining -= to_read as u64;
                done += to_read as u64;
                reporter.report(done);
            }
            out.flush()?;
        }

        Ok(selected.len())
    }
}

fn walk_dir(
    dir_table: &[u8],
    file_table: &[u8],
    dir_off: u32,
    prefix: &str,
    depth: usize,
    out: &mut Vec<RomFsFileEntry>,
) -> CoreResult<()> {
    if depth > 128 {
        return Err(CoreError::Message(
            "RomFS directory nesting too deep".into(),
        ));
    }
    let off = dir_off as usize;
    if off + 0x18 > dir_table.len() {
        return Err(CoreError::Message(
            "RomFS directory entry out of bounds".into(),
        ));
    }
    let child_dir = u32::from_le_bytes(dir_table[off + 0x08..off + 0x0C].try_into().unwrap());
    let child_file = u32::from_le_bytes(dir_table[off + 0x0C..off + 0x10].try_into().unwrap());

    // Visit files in this directory
    let mut cur_file = child_file;
    while cur_file != SENTINEL {
        let foff = cur_file as usize;
        if foff + 0x20 > file_table.len() {
            return Err(CoreError::Message("RomFS file entry out of bounds".into()));
        }
        let sibling = u32::from_le_bytes(file_table[foff + 0x04..foff + 0x08].try_into().unwrap());
        let data_offset =
            u64::from_le_bytes(file_table[foff + 0x08..foff + 0x10].try_into().unwrap());
        let data_size =
            u64::from_le_bytes(file_table[foff + 0x10..foff + 0x18].try_into().unwrap());
        let name_len =
            u32::from_le_bytes(file_table[foff + 0x1C..foff + 0x20].try_into().unwrap()) as usize;
        if foff + 0x20 + name_len > file_table.len() {
            return Err(CoreError::Message("RomFS file name out of bounds".into()));
        }
        let name = String::from_utf8_lossy(&file_table[foff + 0x20..foff + 0x20 + name_len]);
        let rel_path = if prefix.is_empty() {
            name.into_owned()
        } else {
            format!("{prefix}/{name}")
        };
        out.push(RomFsFileEntry {
            rel_path,
            data_offset,
            data_size,
        });
        cur_file = sibling;
    }

    // Visit subdirectories
    let mut cur_sub = child_dir;
    while cur_sub != SENTINEL {
        let soff = cur_sub as usize;
        if soff + 0x18 > dir_table.len() {
            return Err(CoreError::Message(
                "RomFS subdir entry out of bounds".into(),
            ));
        }
        let sibling = u32::from_le_bytes(dir_table[soff + 0x04..soff + 0x08].try_into().unwrap());
        let name_len =
            u32::from_le_bytes(dir_table[soff + 0x14..soff + 0x18].try_into().unwrap()) as usize;
        if soff + 0x18 + name_len > dir_table.len() {
            return Err(CoreError::Message("RomFS subdir name out of bounds".into()));
        }
        let name = String::from_utf8_lossy(&dir_table[soff + 0x18..soff + 0x18 + name_len]);
        let next_prefix = if prefix.is_empty() {
            name.into_owned()
        } else {
            format!("{prefix}/{name}")
        };
        walk_dir(dir_table, file_table, cur_sub, &next_prefix, depth + 1, out)?;
        cur_sub = sibling;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{MemoryStorage, NullReporter};

    #[test]
    fn extracts_minimal_romfs() {
        // Build a valid RomFS containing root -> "hello.txt" = b"switch"
        let mut img = vec![0u8; 0x200];
        img[0x00..0x08].copy_from_slice(&0x50u64.to_le_bytes()); // header size
        img[0x18..0x20].copy_from_slice(&0x50u64.to_le_bytes()); // dir meta off
        img[0x20..0x28].copy_from_slice(&0x18u64.to_le_bytes()); // dir meta size
        img[0x38..0x40].copy_from_slice(&0x80u64.to_le_bytes()); // file meta off
        img[0x40..0x48].copy_from_slice(&0x30u64.to_le_bytes()); // file meta size
        img[0x48..0x50].copy_from_slice(&0x100u64.to_le_bytes()); // data off

        // Root dir entry at 0x50
        img[0x50..0x54].copy_from_slice(&0u32.to_le_bytes());
        img[0x54..0x58].copy_from_slice(&SENTINEL.to_le_bytes());
        img[0x58..0x5C].copy_from_slice(&SENTINEL.to_le_bytes());
        img[0x5C..0x60].copy_from_slice(&0u32.to_le_bytes()); // first file at 0
        img[0x60..0x64].copy_from_slice(&SENTINEL.to_le_bytes());
        img[0x64..0x68].copy_from_slice(&0u32.to_le_bytes());

        // File entry at 0x80: "hello.txt"
        let fname = b"hello.txt";
        img[0x80..0x84].copy_from_slice(&0u32.to_le_bytes());
        img[0x84..0x88].copy_from_slice(&SENTINEL.to_le_bytes());
        img[0x88..0x90].copy_from_slice(&0u64.to_le_bytes()); // data offset 0
        img[0x90..0x98].copy_from_slice(&6u64.to_le_bytes()); // size 6
        img[0x98..0x9C].copy_from_slice(&SENTINEL.to_le_bytes());
        img[0x9C..0xA0].copy_from_slice(&(fname.len() as u32).to_le_bytes());
        img[0xA0..0xA0 + fname.len()].copy_from_slice(fname);

        // File payload at 0x100
        img[0x100..0x106].copy_from_slice(b"switch");

        let storage: Arc<dyn ReadStorage> = Arc::new(MemoryStorage::new(img));
        let romfs = RomFsReader::open(storage).unwrap();
        assert_eq!(romfs.file_count(), 1);

        let tmp = tempfile::tempdir().unwrap();
        romfs
            .extract_all(tmp.path(), Language::En, &NullReporter)
            .unwrap();
        assert_eq!(fs::read(tmp.path().join("hello.txt")).unwrap(), b"switch");
    }
}
