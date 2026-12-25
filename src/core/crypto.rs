use std::collections::HashMap;
use std::fs;
use std::path::Path;

use aes::Aes128;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit, generic_array::GenericArray};

use crate::core::{CoreError, CoreResult};

pub const KEY_GEN_COUNT: usize = 32;

/// Encrypt a single 16-byte block with AES-128-ECB.
pub fn aes_ecb_encrypt_block(key: &[u8; 16], block: &[u8; 16]) -> [u8; 16] {
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let mut out = *block;
    cipher.encrypt_block(GenericArray::from_mut_slice(&mut out));
    out
}

/// Decrypt a single 16-byte block with AES-128-ECB.
pub fn aes_ecb_decrypt_block(key: &[u8; 16], block: &[u8; 16]) -> [u8; 16] {
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let mut out = *block;
    cipher.decrypt_block(GenericArray::from_mut_slice(&mut out));
    out
}

/// Apply AES-128-CTR (encrypt or decrypt) to `data` starting at `nca_offset` within an NCA.
/// `counter_base` is the upper 8 bytes of the big-endian 16-byte counter.
pub fn aes_ctr_xor(key: &[u8; 16], counter_base: &[u8; 8], data: &mut [u8], nca_offset: u64) {
    if data.is_empty() {
        return;
    }
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let first_block = nca_offset >> 4;
    let skip = (nca_offset & 0xF) as usize;

    let mut block_idx = first_block;
    let mut pos = 0usize;

    if skip != 0 {
        let mut ctr = [0u8; 16];
        ctr[..8].copy_from_slice(counter_base);
        ctr[8..].copy_from_slice(&block_idx.to_be_bytes());
        cipher.encrypt_block(GenericArray::from_mut_slice(&mut ctr));
        let take = (16 - skip).min(data.len());
        for i in 0..take {
            data[i] ^= ctr[skip + i];
        }
        pos += take;
        block_idx += 1;
    }

    while pos < data.len() {
        let mut ctr = [0u8; 16];
        ctr[..8].copy_from_slice(counter_base);
        ctr[8..].copy_from_slice(&block_idx.to_be_bytes());
        cipher.encrypt_block(GenericArray::from_mut_slice(&mut ctr));
        let take = (data.len() - pos).min(16);
        for i in 0..take {
            data[pos + i] ^= ctr[i];
        }
        pos += take;
        block_idx += 1;
    }
}

/// Nintendo Switch AES-128-XTS (0x200-byte sectors, big-endian sector tweak in bytes 8..16,
/// little-endian GF(2^128) multiplication by alpha).
pub fn aes_xts_nintendo(
    header_key: &[u8; 32],
    data: &mut [u8],
    sector_size: usize,
    start_sector: u64,
    decrypt: bool,
) {
    assert!(sector_size.is_multiple_of(16) && sector_size > 0);
    assert!(data.len().is_multiple_of(sector_size));

    let k1 = Aes128::new(GenericArray::from_slice(&header_key[..16]));
    let k2 = Aes128::new(GenericArray::from_slice(&header_key[16..32]));

    for (s, sector) in data.chunks_exact_mut(sector_size).enumerate() {
        let mut tweak = [0u8; 16];
        tweak[8..16].copy_from_slice(&(start_sector + s as u64).to_be_bytes());
        k2.encrypt_block(GenericArray::from_mut_slice(&mut tweak));

        for chunk in sector.as_chunks_mut::<16>().0 {
            let mut block = [0u8; 16];
            for i in 0..16 {
                block[i] = chunk[i] ^ tweak[i];
            }
            if decrypt {
                k1.decrypt_block(GenericArray::from_mut_slice(&mut block));
            } else {
                k1.encrypt_block(GenericArray::from_mut_slice(&mut block));
            }
            for i in 0..16 {
                chunk[i] = block[i] ^ tweak[i];
            }

            // T *= alpha in GF(2^128), little-endian
            let carry = tweak[15] >> 7;
            for i in (1..16).rev() {
                tweak[i] = (tweak[i] << 1) | (tweak[i - 1] >> 7);
            }
            tweak[0] = (tweak[0] << 1) ^ if carry != 0 { 0x87 } else { 0 };
        }
    }
}

pub fn is_zero(bytes: &[u8]) -> bool {
    bytes.iter().all(|&b| b == 0)
}

/// Nintendo Switch cryptographic key set loaded from `prod.keys` and optional `title.keys`.
#[derive(Debug, Clone)]
pub struct KeySet {
    pub header_key: [u8; 32],
    pub key_area_keys: [[[u8; 16]; 3]; KEY_GEN_COUNT],
    pub titlekeks: [[u8; 16]; KEY_GEN_COUNT],
    pub external_keys: HashMap<[u8; 16], [u8; 16]>,

    // Key derivation intermediates (matching LibHac KeySet::DeriveKeys)
    master_keys: [[u8; 16]; KEY_GEN_COUNT],
    aes_kek_generation_source: [u8; 16],
    aes_key_generation_source: [u8; 16],
    key_area_key_sources: [[u8; 16]; 3],
    titlekek_source: [u8; 16],
    header_kek_source: [u8; 16],
    header_key_source: [u8; 32],
}

impl Default for KeySet {
    fn default() -> Self {
        Self {
            header_key: [0u8; 32],
            key_area_keys: [[[0u8; 16]; 3]; KEY_GEN_COUNT],
            titlekeks: [[0u8; 16]; KEY_GEN_COUNT],
            external_keys: HashMap::new(),
            master_keys: [[0u8; 16]; KEY_GEN_COUNT],
            aes_kek_generation_source: [0u8; 16],
            aes_key_generation_source: [0u8; 16],
            key_area_key_sources: [[0u8; 16]; 3],
            titlekek_source: [0u8; 16],
            header_kek_source: [0u8; 16],
            header_key_source: [0u8; 32],
        }
    }
}

impl KeySet {
    pub fn from_files(prod_keys: Option<&Path>, title_keys: Option<&Path>) -> CoreResult<Self> {
        let mut ks = Self::default();
        if let Some(p) = prod_keys
            && p.is_file()
        {
            let content = fs::read_to_string(p)?;
            ks.parse_prod_keys(&content);
            ks.derive_keys();
        }
        if let Some(t) = title_keys
            && t.is_file()
        {
            let content = fs::read_to_string(t)?;
            ks.parse_title_keys(&content);
        }
        Ok(ks)
    }

    pub fn parse_prod_keys(&mut self, text: &str) {
        for raw_line in text.lines() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key_name = k.trim().to_ascii_lowercase();
            let val_hex = v.trim();
            let Ok(bytes) = hex::decode(val_hex) else {
                continue;
            };

            match key_name.as_str() {
                "header_key" if bytes.len() == 32 => {
                    self.header_key.copy_from_slice(&bytes);
                }
                "header_key_source" if bytes.len() == 32 => {
                    self.header_key_source.copy_from_slice(&bytes);
                }
                "header_kek_source" if bytes.len() == 16 => {
                    self.header_kek_source.copy_from_slice(&bytes);
                }
                "aes_kek_generation_source" if bytes.len() == 16 => {
                    self.aes_kek_generation_source.copy_from_slice(&bytes);
                }
                "aes_key_generation_source" if bytes.len() == 16 => {
                    self.aes_key_generation_source.copy_from_slice(&bytes);
                }
                "key_area_key_application_source" if bytes.len() == 16 => {
                    self.key_area_key_sources[0].copy_from_slice(&bytes);
                }
                "key_area_key_ocean_source" if bytes.len() == 16 => {
                    self.key_area_key_sources[1].copy_from_slice(&bytes);
                }
                "key_area_key_system_source" if bytes.len() == 16 => {
                    self.key_area_key_sources[2].copy_from_slice(&bytes);
                }
                "titlekek_source" if bytes.len() == 16 => {
                    self.titlekek_source.copy_from_slice(&bytes);
                }
                _ if bytes.len() == 16 => {
                    if let Some(idx) = parse_indexed(&key_name, "master_key_") {
                        self.master_keys[idx].copy_from_slice(&bytes);
                    } else if let Some(idx) = parse_indexed(&key_name, "titlekek_") {
                        self.titlekeks[idx].copy_from_slice(&bytes);
                    } else if let Some(idx) = parse_indexed(&key_name, "key_area_key_application_")
                    {
                        self.key_area_keys[idx][0].copy_from_slice(&bytes);
                    } else if let Some(idx) = parse_indexed(&key_name, "key_area_key_ocean_") {
                        self.key_area_keys[idx][1].copy_from_slice(&bytes);
                    } else if let Some(idx) = parse_indexed(&key_name, "key_area_key_system_") {
                        self.key_area_keys[idx][2].copy_from_slice(&bytes);
                    }
                }
                _ => {}
            }
        }
    }

    pub fn parse_title_keys(&mut self, text: &str) {
        for raw_line in text.lines() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let Ok(rid) = hex::decode(k.trim()) else {
                continue;
            };
            let Ok(tk) = hex::decode(v.trim()) else {
                continue;
            };
            if rid.len() == 16 && tk.len() == 16 {
                let mut r = [0u8; 16];
                let mut t = [0u8; 16];
                r.copy_from_slice(&rid);
                t.copy_from_slice(&tk);
                self.external_keys.insert(r, t);
            }
        }
    }

    /// Derive `header_key`, `titlekeks`, and `key_area_keys` from `master_key_XX` + sources
    /// when not explicitly provided in `prod.keys`.
    pub fn derive_keys(&mut self) {
        // Header key
        if is_zero(&self.header_key)
            && !is_zero(&self.master_keys[0])
            && !is_zero(&self.header_kek_source)
            && !is_zero(&self.header_key_source)
            && !is_zero(&self.aes_kek_generation_source)
            && !is_zero(&self.aes_key_generation_source)
        {
            let kek = generate_kek(
                &self.header_kek_source,
                &self.master_keys[0],
                &self.aes_kek_generation_source,
                &self.aes_key_generation_source,
            );
            let mut left = [0u8; 16];
            let mut right = [0u8; 16];
            left.copy_from_slice(&self.header_key_source[..16]);
            right.copy_from_slice(&self.header_key_source[16..32]);
            let dec_l = aes_ecb_decrypt_block(&kek, &left);
            let dec_r = aes_ecb_decrypt_block(&kek, &right);
            self.header_key[..16].copy_from_slice(&dec_l);
            self.header_key[16..32].copy_from_slice(&dec_r);
        }

        // Titlekeks and Key Area Keys
        for i in 0..KEY_GEN_COUNT {
            if is_zero(&self.master_keys[i]) {
                continue;
            }
            if is_zero(&self.titlekeks[i]) && !is_zero(&self.titlekek_source) {
                self.titlekeks[i] =
                    aes_ecb_decrypt_block(&self.master_keys[i], &self.titlekek_source);
            }
            if !is_zero(&self.aes_kek_generation_source)
                && !is_zero(&self.aes_key_generation_source)
            {
                for kind in 0..3 {
                    if is_zero(&self.key_area_keys[i][kind])
                        && !is_zero(&self.key_area_key_sources[kind])
                    {
                        self.key_area_keys[i][kind] = generate_kek(
                            &self.key_area_key_sources[kind],
                            &self.master_keys[i],
                            &self.aes_kek_generation_source,
                            &self.aes_key_generation_source,
                        );
                    }
                }
            }
        }
    }

    pub fn add_external_key(&mut self, rights_id: [u8; 16], title_key: [u8; 16]) {
        self.external_keys.insert(rights_id, title_key);
    }

    pub fn get_key_area_key(&self, key_gen: u8, key_index: u8) -> CoreResult<[u8; 16]> {
        let idx = if key_gen > 0 {
            (key_gen - 1) as usize
        } else {
            0
        };
        let kind = key_index as usize;
        if idx >= KEY_GEN_COUNT || kind >= 3 {
            return Err(CoreError::Message(format!(
                "Invalid key generation {key_gen} or key index {key_index}"
            )));
        }
        let key = self.key_area_keys[idx][kind];
        if is_zero(&key) {
            return Err(CoreError::Message(format!(
                "Missing key_area_key for generation {key_gen} (index {kind})"
            )));
        }
        Ok(key)
    }
}

fn generate_kek(
    src: &[u8; 16],
    master_key: &[u8; 16],
    aes_kek_gen_src: &[u8; 16],
    aes_key_gen_src: &[u8; 16],
) -> [u8; 16] {
    let kek = aes_ecb_decrypt_block(master_key, aes_kek_gen_src);
    let src_kek = aes_ecb_decrypt_block(&kek, src);
    if !is_zero(aes_key_gen_src) {
        aes_ecb_decrypt_block(&src_kek, aes_key_gen_src)
    } else {
        src_kek
    }
}

fn parse_indexed(key_name: &str, prefix: &str) -> Option<usize> {
    let suffix = key_name.strip_prefix(prefix)?;
    let idx = usize::from_str_radix(suffix, 16).ok()?;
    (idx < KEY_GEN_COUNT).then_some(idx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aes_xts_roundtrip() {
        let key = [0x42u8; 32];
        let original: Vec<u8> = (0..0xC00).map(|i| (i * 37 % 251) as u8).collect();
        let mut buf = original.clone();
        aes_xts_nintendo(&key, &mut buf, 0x200, 0, false);
        assert_ne!(buf, original);
        aes_xts_nintendo(&key, &mut buf, 0x200, 0, true);
        assert_eq!(buf, original);
    }

    #[test]
    fn aes_ctr_unaligned_matches_aligned() {
        let key = [0x11u8; 16];
        let ctr_base = [1, 2, 3, 4, 5, 6, 7, 8];
        let mut full = vec![0xAAu8; 64];
        aes_ctr_xor(&key, &ctr_base, &mut full, 0x4000);

        let mut slice = vec![0xAAu8; 29];
        aes_ctr_xor(&key, &ctr_base, &mut slice, 0x4005);
        assert_eq!(&slice[..], &full[5..34]);
    }

    #[test]
    fn keyset_derives_keys_from_master_key() {
        let text = "\
            master_key_00 = 0102030405060708090a0b0c0d0e0f10\n\
            aes_kek_generation_source = 1112131415161718191a1b1c1d1e1f20\n\
            aes_key_generation_source = 2122232425262728292a2b2c2d2e2f30\n\
            key_area_key_application_source = 3132333435363738393a3b3c3d3e3f40\n\
            titlekek_source = 4142434445464748494a4b4c4d4e4f50\n\
            header_kek_source = 5152535455565758595a5b5c5d5e5f60\n\
            header_key_source = 6162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f80\n\
        ";
        let mut ks = KeySet::default();
        ks.parse_prod_keys(text);
        ks.derive_keys();
        assert!(!is_zero(&ks.header_key));
        assert!(!is_zero(&ks.titlekeks[0]));
        assert!(!is_zero(&ks.key_area_keys[0][0]));
    }
}
