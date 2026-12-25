use crate::core::crypto::{KeySet, aes_ecb_decrypt_block, is_zero};
use crate::core::{CoreError, CoreResult};

/// Parsed Nintendo Switch eShop/cartridge Ticket (`.tik`).
#[derive(Debug, Clone)]
pub struct Ticket {
    pub rights_id: [u8; 16],
    pub title_key_type: u8,
    pub master_key_rev: u8,
    pub encrypted_title_key: [u8; 16],
}

impl Ticket {
    pub fn parse(data: &[u8]) -> CoreResult<Self> {
        if data.len() < 4 {
            return Err(CoreError::Message("Ticket too small".into()));
        }
        let sig_type = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
        let data_off = match sig_type {
            0x0001_0000 | 0x0001_0003 => 0x240usize, // RSA-4096
            0x0001_0001 | 0x0001_0004 => 0x140usize, // RSA-2048
            0x0001_0002 | 0x0001_0005 => 0x080usize, // ECDSA
            other => {
                return Err(CoreError::Message(format!(
                    "Unsupported ticket signature type: 0x{other:08x}"
                )));
            }
        };

        if data.len() < data_off + 0x170 {
            return Err(CoreError::Message("Truncated ticket data".into()));
        }

        let body = &data[data_off..];
        let mut encrypted_title_key = [0u8; 16];
        encrypted_title_key.copy_from_slice(&body[0x40..0x50]);

        let title_key_type = body[0x141];
        let master_key_rev = body[0x145];

        let mut rights_id = [0u8; 16];
        rights_id.copy_from_slice(&body[0x160..0x170]);

        Ok(Self {
            rights_id,
            title_key_type,
            master_key_rev,
            encrypted_title_key,
        })
    }

    /// Decrypt the common titlekey using the matching `titlekek_XX` in `keys`.
    pub fn decrypt_title_key(&self, keys: &KeySet) -> Option<[u8; 16]> {
        // Only common tickets (type 0) can be decrypted with titlekek.
        if self.title_key_type != 0 {
            return None;
        }
        let idx = if self.master_key_rev > 0 {
            (self.master_key_rev - 1) as usize
        } else {
            0
        };
        if idx >= keys.titlekeks.len() || is_zero(&keys.titlekeks[idx]) {
            return None;
        }
        Some(aes_ecb_decrypt_block(
            &keys.titlekeks[idx],
            &self.encrypted_title_key,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::crypto::aes_ecb_encrypt_block;

    #[test]
    fn parses_and_decrypts_common_ticket() {
        let mut ks = KeySet::default();
        ks.titlekeks[2] = [0x5Au8; 16];
        let plain_tk = [0x99u8; 16];
        let enc_tk = aes_ecb_encrypt_block(&ks.titlekeks[2], &plain_tk);

        let mut raw = vec![0u8; 0x140 + 0x180];
        raw[0..4].copy_from_slice(&0x0001_0004u32.to_le_bytes());
        raw[0x140 + 0x40..0x140 + 0x50].copy_from_slice(&enc_tk);
        raw[0x140 + 0x141] = 0; // common
        raw[0x140 + 0x145] = 3; // keygen 3 -> titlekek index 2
        raw[0x140 + 0x160..0x140 + 0x170].copy_from_slice(&[0xABu8; 16]);

        let tik = Ticket::parse(&raw).unwrap();
        assert_eq!(tik.rights_id, [0xABu8; 16]);
        assert_eq!(tik.decrypt_title_key(&ks), Some(plain_tk));
    }
}
