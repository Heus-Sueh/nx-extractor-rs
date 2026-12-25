pub mod bktr;
pub mod converter;
pub mod crypto;
pub mod extractor;
pub mod firmware_patcher;
pub mod hfs0;
pub mod nca;
pub mod ncz;
pub mod nup;
pub mod nxformat;
pub mod pfs0;
pub mod romfs;
pub mod ticket;

use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::lang::Language;

/// Errors produced by the core extraction, conversion, and patching engines.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("{0}")]
    Message(String),
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

pub type CoreResult<T> = Result<T, CoreError>;

/// Progress & log reporting channel passed to background engine tasks.
pub trait TaskReporter: Send + Sync {
    fn log(&self, message: &str);
    fn set_total(&self, total: u64);
    fn report(&self, current: u64);
    fn report_add(&self, delta: u64);
}

/// No-op reporter useful in unit tests and verification helpers.
#[derive(Debug, Default)]
pub struct NullReporter;

impl TaskReporter for NullReporter {
    fn log(&self, _message: &str) {}
    fn set_total(&self, _total: u64) {}
    fn report(&self, _current: u64) {}
    fn report_add(&self, _delta: u64) {}
}

/// Random-access read-only byte storage abstraction (similar to LibHac's `IStorage`).
pub trait ReadStorage: Send + Sync {
    fn len(&self) -> u64;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize>;

    fn read_exact_at(&self, mut offset: u64, mut buf: &mut [u8]) -> io::Result<()> {
        while !buf.is_empty() {
            let n = self.read_at(offset, buf)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "unexpected EOF reading storage",
                ));
            }
            offset = offset.saturating_add(n as u64);
            buf = &mut buf[n..];
        }
        Ok(())
    }
}

/// File-backed `ReadStorage` using OS positional reads (`pread` on Unix, `seek_read` on Windows)
/// or synchronized fallback, so sub-storages can safely share one underlying file handle.
pub struct FileStorage {
    file: std::fs::File,
    len: u64,
}

impl FileStorage {
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = std::fs::File::open(path)?;
        let len = file.metadata()?.len();
        Ok(Self { file, len })
    }
}

impl ReadStorage for FileStorage {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        if offset >= self.len || buf.is_empty() {
            return Ok(0);
        }
        let max_len = (self.len - offset).min(buf.len() as u64) as usize;
        let slice = &mut buf[..max_len];
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileExt;
            self.file.read_at(slice, offset)
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::FileExt;
            self.file.seek_read(slice, offset)
        }
    }
}

/// In-memory `ReadStorage`.
pub struct MemoryStorage {
    data: Vec<u8>,
}

impl MemoryStorage {
    pub fn new(data: Vec<u8>) -> Self {
        Self { data }
    }
}

impl ReadStorage for MemoryStorage {
    fn len(&self) -> u64 {
        self.data.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        if offset >= self.data.len() as u64 {
            return Ok(0);
        }
        let start = offset as usize;
        let n = buf.len().min(self.data.len() - start);
        buf[..n].copy_from_slice(&self.data[start..start + n]);
        Ok(n)
    }
}

/// Clamped slice view over any `ReadStorage`.
pub struct SubStorage<S> {
    inner: S,
    offset: u64,
    len: u64,
}

impl<S: ReadStorage> SubStorage<S> {
    pub fn new(inner: S, offset: u64, len: u64) -> Self {
        let avail = inner.len().saturating_sub(offset);
        Self {
            inner,
            offset,
            len: len.min(avail),
        }
    }
}

impl<S: ReadStorage> ReadStorage for SubStorage<S> {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        if offset >= self.len || buf.is_empty() {
            return Ok(0);
        }
        let max_len = (self.len - offset).min(buf.len() as u64) as usize;
        self.inner
            .read_at(self.offset + offset, &mut buf[..max_len])
    }
}

impl<S: ReadStorage + ?Sized> ReadStorage for std::sync::Arc<S> {
    fn len(&self) -> u64 {
        (**self).len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        (**self).read_at(offset, buf)
    }
}

/// `Read + Seek` adapter over any `ReadStorage`.
pub struct StorageReader<S> {
    storage: S,
    pos: u64,
}

impl<S: ReadStorage> StorageReader<S> {
    pub fn new(storage: S) -> Self {
        Self { storage, pos: 0 }
    }
}

impl<S: ReadStorage> Read for StorageReader<S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.storage.read_at(self.pos, buf)?;
        self.pos = self.pos.saturating_add(n as u64);
        Ok(n)
    }
}

impl<S: ReadStorage> Seek for StorageReader<S> {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let next: i128 = match style {
            SeekFrom::Start(p) => p as i128,
            SeekFrom::End(delta) => self.storage.len() as i128 + delta as i128,
            SeekFrom::Current(delta) => self.pos as i128 + delta as i128,
        };
        if next < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid seek to a negative position",
            ));
        }
        self.pos = next as u64;
        Ok(self.pos)
    }
}

const WINDOWS_DEVICES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "COM1", "COM2", "COM3", "COM4", "COM5",
    "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8",
    "LPT9",
];

/// Safely join a package-relative `/`-delimited path under `root`, rejecting traversal (`..`),
/// invalid characters, trailing spaces/dots, and Windows device names on all platforms.
pub fn safe_join(root: &Path, rel: &str, lang: Language) -> CoreResult<PathBuf> {
    let mut out = root.to_path_buf();
    let trimmed = rel.trim_start_matches('/');
    if trimmed.is_empty() {
        return Err(CoreError::Message(lang.fmt("unsafePath", &[rel])));
    }
    for part in trimmed.split('/') {
        let invalid_char = part
            .chars()
            .any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '\\' | '|' | '?' | '*'));
        let stem = part.split('.').next().unwrap_or("").trim_end();
        let is_device = WINDOWS_DEVICES
            .iter()
            .any(|dev| dev.eq_ignore_ascii_case(stem));
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.ends_with(' ')
            || part.ends_with('.')
            || invalid_char
            || is_device
        {
            return Err(CoreError::Message(lang.fmt("unsafePath", &[rel])));
        }
        out.push(part);
    }
    Ok(out)
}

/// Optional case-insensitive selective extraction filter supporting folder prefixes and `*`/`?` globs.
#[derive(Debug, Clone, Default)]
pub struct PathFilter {
    patterns: Vec<String>,
}

impl PathFilter {
    pub fn all() -> Self {
        Self {
            patterns: Vec::new(),
        }
    }

    pub fn from_patterns(raw: &[String]) -> Self {
        let mut patterns = Vec::new();
        for item in raw {
            for part in item.split([',', ';', '\n']) {
                let norm = part.trim().replace('\\', "/");
                let norm = norm.trim_start_matches('/');
                if !norm.is_empty() {
                    patterns.push(norm.to_ascii_lowercase());
                }
            }
        }
        Self { patterns }
    }

    pub fn parse(raw: &str) -> Self {
        Self::from_patterns(&[raw.to_owned()])
    }

    pub fn is_active(&self) -> bool {
        !self.patterns.is_empty()
    }

    pub fn matches(&self, rel_path: &str) -> bool {
        if self.patterns.is_empty() {
            return true;
        }
        let path_norm = rel_path
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_ascii_lowercase();
        let file_name = path_norm.rsplit('/').next().unwrap_or(&path_norm);

        self.patterns.iter().any(|pat| {
            if pat.contains('*') || pat.contains('?') {
                if pat.contains('/') {
                    glob_match(pat, &path_norm)
                } else {
                    glob_match(pat, file_name) || glob_match(pat, &path_norm)
                }
            } else if pat.ends_with('/') {
                path_norm.starts_with(pat)
            } else if pat.contains('/') {
                path_norm == *pat || path_norm.starts_with(&format!("{pat}/"))
            } else {
                path_norm == *pat || file_name == *pat || path_norm.starts_with(&format!("{pat}/"))
            }
        })
    }
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (None, 0usize);

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_p = Some(pi);
            pi += 1;
            star_t = ti;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_join_blocks_traversal_and_windows_devices() {
        let root = Path::new("/tmp/out");
        assert!(safe_join(root, "../evil.bin", Language::En).is_err());
        assert!(safe_join(root, "a/../../b", Language::En).is_err());
        assert!(safe_join(root, "dir/CON.txt", Language::En).is_err());
        assert!(safe_join(root, "dir/file.", Language::En).is_err());
        assert_eq!(
            safe_join(root, "romfs/data/test.bin", Language::En).unwrap(),
            PathBuf::from("/tmp/out/romfs/data/test.bin")
        );
    }

    #[test]
    fn path_filter_matches_prefixes_filenames_and_globs() {
        let filter = PathFilter::parse("Actor/, *.npdm, Movie/Demo*.mp4");
        assert!(filter.is_active());
        assert!(filter.matches("Actor/Link.sbactorpack"));
        assert!(filter.matches("actor/sub/Enemy.sbfres"));
        assert!(filter.matches("main.npdm"));
        assert!(filter.matches("Movie/Demo01.mp4"));
        assert!(!filter.matches("Sound/Bgm.bfstm"));
        assert!(!filter.matches("Movie/Intro.mp4"));
    }
}
