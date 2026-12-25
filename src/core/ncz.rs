use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::core::crypto::aes_ctr_xor;
use crate::core::{CoreError, CoreResult, TaskReporter};
use crate::lang::Language;

pub const UNCOMPRESSABLE_HEADER_SIZE: u64 = 0x4000;

#[derive(Debug, Clone)]
pub struct NczSection {
    pub offset: u64,
    pub size: u64,
    pub crypto_type: u64,
    pub key: [u8; 16],
    pub counter: [u8; 16],
}

/// Decompress an NCZ stream back into a standard encrypted NCA file on disk.
/// Supports both solid zstd streams and `NCZBLOCK` independent zstd blocks.
pub fn decompress_ncz<R: Read + Seek>(
    input: &mut R,
    output_path: &Path,
    lang: Language,
    log: impl Fn(&str),
) -> CoreResult<()> {
    let mut output = File::options()
        .create(true)
        .truncate(true)
        .read(true)
        .write(true)
        .open(output_path)?;

    input.seek(SeekFrom::Start(0))?;
    copy_exact(input, &mut output, UNCOMPRESSABLE_HEADER_SIZE)?;

    let mut magic = [0u8; 8];
    input.read_exact(&mut magic)?;
    if &magic != b"NCZSECTN" {
        return Err(CoreError::Message(lang.t("badNcz").into()));
    }

    let section_count = read_u64_le(input)?;
    let mut sections = Vec::with_capacity(section_count as usize);
    for _ in 0..section_count {
        let offset = read_u64_le(input)?;
        let size = read_u64_le(input)?;
        let crypto_type = read_u64_le(input)?;
        let _padding = read_u64_le(input)?;
        let mut key = [0u8; 16];
        let mut counter = [0u8; 16];
        input.read_exact(&mut key)?;
        input.read_exact(&mut counter)?;
        sections.push(NczSection {
            offset,
            size,
            crypto_type,
            key,
            counter,
        });
    }

    let body_start = input.stream_position()?;
    let mut block_magic = [0u8; 8];
    let is_block = input.read_exact(&mut block_magic).is_ok() && &block_magic == b"NCZBLOCK";

    {
        let mut writer = BufWriter::with_capacity(1 << 20, &mut output);
        if is_block {
            let mut hdr = [0u8; 4];
            input.read_exact(&mut hdr)?; // version, type, unused, block_size_exp
            let block_size_exp = hdr[3] as u32;
            let block_count = read_u32_le(input)? as usize;
            let decompressed_size = read_u64_le(input)?;

            let mut comp_sizes = Vec::with_capacity(block_count);
            for _ in 0..block_count {
                comp_sizes.push(read_u32_le(input)? as usize);
            }

            let block_size = 1u64 << block_size_exp;
            let mut remaining = decompressed_size;
            for csize in comp_sizes {
                let out_size = block_size.min(remaining) as usize;
                let mut comp = vec![0u8; csize];
                input.read_exact(&mut comp)?;
                if csize < out_size {
                    let dec = zstd::bulk::decompress(&comp, out_size)?;
                    writer.write_all(&dec)?;
                } else {
                    writer.write_all(&comp)?;
                }
                remaining = remaining.saturating_sub(out_size as u64);
            }
        } else {
            input.seek(SeekFrom::Start(body_start))?;
            let mut dec = zstd::stream::read::Decoder::new(input)?;
            io::copy(&mut dec, &mut writer)?;
        }
        writer.flush()?;
    }

    let out_len = output.metadata()?.len();
    let mib = (out_len / (1024 * 1024)).to_string();
    log(&lang.fmt("logNczDone", &[&mib]));

    // Re-encrypt CTR (3) and BKTR (4) sections in place.
    for sec in &sections {
        if sec.crypto_type != 3 && sec.crypto_type != 4 {
            continue;
        }
        let start = sec.offset.max(UNCOMPRESSABLE_HEADER_SIZE);
        let end = sec.offset.saturating_add(sec.size).min(out_len);
        if end > start {
            let mut ctr_base = [0u8; 8];
            ctr_base.copy_from_slice(&sec.counter[..8]);
            encrypt_ctr_in_place(&mut output, start, end, &sec.key, &ctr_base)?;
        }
    }
    output.flush()?;
    Ok(())
}

fn encrypt_ctr_in_place(
    file: &mut File,
    start: u64,
    end: u64,
    key: &[u8; 16],
    counter_base: &[u8; 8],
) -> io::Result<()> {
    const CHUNK: usize = 1 << 20;
    let mut buf = vec![0u8; CHUNK];
    let mut pos = start;
    while pos < end {
        let len = (end - pos).min(CHUNK as u64) as usize;
        file.seek(SeekFrom::Start(pos))?;
        file.read_exact(&mut buf[..len])?;
        aes_ctr_xor(key, counter_base, &mut buf[..len], pos);
        file.seek(SeekFrom::Start(pos))?;
        file.write_all(&buf[..len])?;
        pos += len as u64;
    }
    Ok(())
}

/// Compress an NCA stream into an NCZ stream with multi-threaded zstd.
pub fn compress_nca_to_ncz<R: Read + Seek, W: Write>(
    raw: &mut R,
    total_len: u64,
    sections: &[NczSection],
    level: i32,
    dst: &mut W,
    reporter: &dyn TaskReporter,
) -> CoreResult<()> {
    raw.seek(SeekFrom::Start(0))?;
    let mut head = vec![0u8; UNCOMPRESSABLE_HEADER_SIZE as usize];
    raw.read_exact(&mut head)?;
    dst.write_all(&head)?;

    dst.write_all(b"NCZSECTN")?;
    dst.write_all(&(sections.len() as u64).to_le_bytes())?;
    for s in sections {
        dst.write_all(&s.offset.to_le_bytes())?;
        dst.write_all(&s.size.to_le_bytes())?;
        dst.write_all(&s.crypto_type.to_le_bytes())?;
        dst.write_all(&0u64.to_le_bytes())?;
        dst.write_all(&s.key)?;
        dst.write_all(&s.counter)?;
    }

    reporter.set_total(total_len.max(1));

    let mut encoder = zstd::stream::write::Encoder::new(dst, level)?;
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().saturating_sub(1).max(1))
        .unwrap_or(1) as u32;
    let _ = encoder.multithread(workers);

    const CHUNK: usize = 4 << 20;
    let mut buf = vec![0u8; CHUNK];
    let mut pos = UNCOMPRESSABLE_HEADER_SIZE;
    while pos < total_len {
        let len = (total_len - pos).min(CHUNK as u64) as usize;
        raw.seek(SeekFrom::Start(pos))?;
        raw.read_exact(&mut buf[..len])?;

        for s in sections.iter().filter(|s| s.crypto_type == 3) {
            let a = pos.max(s.offset);
            let b = (pos + len as u64).min(s.offset.saturating_add(s.size));
            if b > a {
                let mut ctr_base = [0u8; 8];
                ctr_base.copy_from_slice(&s.counter[..8]);
                let start_i = (a - pos) as usize;
                let end_i = (b - pos) as usize;
                aes_ctr_xor(&s.key, &ctr_base, &mut buf[start_i..end_i], a);
            }
        }

        encoder.write_all(&buf[..len])?;
        pos += len as u64;
        reporter.report(pos);
    }

    encoder.finish()?;
    Ok(())
}

fn read_u32_le<R: Read>(r: &mut R) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn read_u64_le<R: Read>(r: &mut R) -> io::Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

fn copy_exact<R: Read, W: Write>(src: &mut R, dst: &mut W, mut count: u64) -> io::Result<()> {
    let mut buf = [0u8; 64 * 1024];
    while count > 0 {
        let to_read = (count as usize).min(buf.len());
        let n = src.read(&mut buf[..to_read])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "unexpected EOF copying NCZ header",
            ));
        }
        dst.write_all(&buf[..n])?;
        count -= n as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::NullReporter;
    use std::io::Cursor;

    #[test]
    fn ncz_compress_and_decompress_roundtrip() {
        let mut orig = vec![0u8; 0x8000];
        for (i, b) in orig.iter_mut().enumerate() {
            *b = ((i * 13) % 251) as u8;
        }
        let sec = NczSection {
            offset: 0x4000,
            size: 0x4000,
            crypto_type: 3,
            key: [0x22u8; 16],
            counter: [1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 0, 0, 0, 0, 0],
        };

        let mut ncz_bytes = Vec::new();
        let mut cursor = Cursor::new(&orig);
        compress_nca_to_ncz(
            &mut cursor,
            orig.len() as u64,
            &[sec],
            3,
            &mut ncz_bytes,
            &NullReporter,
        )
        .unwrap();

        let tmp = tempfile::tempdir().unwrap();
        let out_nca = tmp.path().join("roundtrip.nca");
        let mut ncz_cursor = Cursor::new(&ncz_bytes);
        decompress_ncz(&mut ncz_cursor, &out_nca, Language::En, |_| {}).unwrap();

        let restored = std::fs::read(&out_nca).unwrap();
        assert_eq!(restored, orig);
    }
}
