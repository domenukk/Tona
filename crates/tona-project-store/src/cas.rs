//! Content-Addressed Storage (CAS) for audio sample blobs.
//!
//! Stores imported and recorded WAV sample assets keyed by their cryptographic SHA-256
//! digest in `.tona/samples/sha256/<xx>/<hash>.wav`. Guarantees bit-exact deduplication,
//! tamper-evident verification upon retrieval, and safe atomic writes.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::{atomic::atomic_write_durable, error::StoreError};

/// Default subdirectory for sample blobs relative to project root.
pub const SAMPLES_CAS_RELATIVE_PATH: &str = ".tona/samples/sha256";

/// Result of inserting an audio sample blob into the content-addressed store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CasInsertResult {
    /// Cryptographic SHA-256 digest hex string (64 characters).
    pub sha256_hex: String,
    /// Absolute or relative destination filesystem path where the blob resides.
    pub path: PathBuf,
    /// Whether this exact blob already existed in the store (deduplicated).
    pub already_existed: bool,
    /// Number of bytes actually written to disk (0 if deduplicated).
    pub bytes_written: usize,
}

/// Filesystem content-addressed storage manager for WAV sample blobs.
#[derive(Debug, Clone)]
pub struct CasStore {
    base_dir: PathBuf,
}

impl CasStore {
    /// Constructs a [`CasStore`] rooted at `base_dir`.
    #[must_use]
    pub fn new(base_dir: impl AsRef<Path>) -> Self {
        Self {
            base_dir: base_dir.as_ref().to_path_buf(),
        }
    }

    /// Constructs a [`CasStore`] for a project directory, resolving `.tona/samples/sha256`.
    #[must_use]
    pub fn for_project_root(project_root: impl AsRef<Path>) -> Self {
        let p = project_root.as_ref();
        let base_dir = if p.ends_with(".tona") {
            p.join("samples").join("sha256")
        } else {
            p.join(SAMPLES_CAS_RELATIVE_PATH)
        };
        Self::new(base_dir)
    }

    /// Reference to the base directory of this content-addressed store.
    #[must_use]
    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    /// Resolves the filesystem path for a given SHA-256 hash.
    ///
    /// Path format: `<base_dir>/<xx>/<hash>.wav` where `<xx>` is the first 2 hex digits.
    ///
    /// # Errors
    /// Returns [`StoreError::InvalidPath`] if `sha256_hex` is not a 64-character hex string.
    pub fn resolve_blob_path(&self, sha256_hex: &str) -> Result<PathBuf, StoreError> {
        let trimmed = sha256_hex.trim();
        if trimmed.len() != 64 || !trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(StoreError::InvalidPath(PathBuf::from(sha256_hex)));
        }

        let prefix = &trimmed[..2];
        let filename = format!("{trimmed}.wav");
        Ok(self.base_dir.join(prefix).join(filename))
    }

    /// Stores a WAV sample buffer in the content-addressed store.
    ///
    /// Computes the SHA-256 hash. If the blob already exists with identical size,
    /// skips disk writes and returns `already_existed: true`. Otherwise, atomically writes
    /// the buffer to `<base_dir>/<xx>/<hash>.wav`.
    ///
    /// # Errors
    /// Returns [`StoreError`] if hashing or disk writing fails.
    pub fn insert_blob(&self, wav_bytes: &[u8]) -> Result<CasInsertResult, StoreError> {
        let sha256_hex = compute_sha256_hex(wav_bytes);
        let blob_path = self.resolve_blob_path(&sha256_hex)?;

        if blob_path.exists() {
            match fs::metadata(&blob_path) {
                Ok(meta) if meta.len() == wav_bytes.len() as u64 => {
                    return Ok(CasInsertResult {
                        sha256_hex,
                        path: blob_path,
                        already_existed: true,
                        bytes_written: 0,
                    });
                }
                Ok(_) => {
                    // Size mismatch: overwrite with new valid content
                }
                Err(err) => {
                    tracing::warn!(?err, path = %blob_path.display(), "Failed reading existing blob metadata");
                }
            }
        }

        atomic_write_durable(&blob_path, wav_bytes)?;

        Ok(CasInsertResult {
            sha256_hex,
            path: blob_path,
            already_existed: false,
            bytes_written: wav_bytes.len(),
        })
    }

    /// Retrieves and verifies a WAV sample buffer by SHA-256 hash.
    ///
    /// # Errors
    /// Returns [`StoreError`] if the blob is missing, unreadable, or fails SHA-256 verification.
    pub fn get_blob(&self, sha256_hex: &str) -> Result<Vec<u8>, StoreError> {
        let blob_path = self.resolve_blob_path(sha256_hex)?;
        if !blob_path.exists() {
            return Err(StoreError::Io(io::Error::new(
                io::ErrorKind::NotFound,
                format!("Sample blob not found: {}", blob_path.display()),
            )));
        }

        let bytes = fs::read(&blob_path)?;
        let actual_hash = compute_sha256_hex(&bytes);

        if !actual_hash.eq_ignore_ascii_case(sha256_hex.trim()) {
            return Err(StoreError::Other(format!(
                "CAS blob corruption detected: expected {sha256_hex}, computed {actual_hash}"
            )));
        }

        Ok(bytes)
    }

    /// Stores a WAV sample buffer in `.tona/samples/sha256/<xx>/<hash>.wav` (`MC.10`).
    ///
    /// # Errors
    /// Returns [`StoreError`] if hashing or disk writing fails.
    pub fn store_wav(&self, wav_bytes: &[u8]) -> Result<CasInsertResult, StoreError> {
        self.insert_blob(wav_bytes)
    }

    /// Loads and verifies a WAV sample buffer by SHA-256 digest (`MC.10`).
    ///
    /// # Errors
    /// Returns [`StoreError`] if the blob is missing or fails SHA-256 verification.
    pub fn load_wav(&self, sha256_hex: &str) -> Result<Vec<u8>, StoreError> {
        self.get_blob(sha256_hex)
    }

    /// Checks if a blob exists in the store without loading it into memory.
    #[must_use]
    pub fn has_blob(&self, sha256_hex: &str) -> bool {
        match self.resolve_blob_path(sha256_hex) {
            Ok(path) => path.exists(),
            Err(err) => {
                tracing::debug!("CAS has_blob path error: {err}");
                false
            }
        }
    }

    /// Lists all valid SHA-256 blob hashes currently stored in this CAS directory.
    ///
    /// # Errors
    /// Returns [`StoreError`] if directory traversal fails.
    pub fn list_blobs(&self) -> Result<Vec<String>, StoreError> {
        let mut hashes = Vec::new();
        if !self.base_dir.exists() {
            return Ok(hashes);
        }

        for prefix_entry_res in fs::read_dir(&self.base_dir)? {
            let prefix_entry = prefix_entry_res?;
            let prefix_path = prefix_entry.path();
            if !prefix_path.is_dir() {
                continue;
            }

            for file_entry_res in fs::read_dir(&prefix_path)? {
                let file_entry = file_entry_res?;
                let file_path = file_entry.path();
                if !file_path.is_file() {
                    continue;
                }

                if let Some(stem) = file_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|s| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()))
                {
                    hashes.push(String::from(stem));
                }
            }
        }

        hashes.sort();
        Ok(hashes)
    }

    /// Removes a blob from the content-addressed store.
    ///
    /// Returns `true` if the file was found and removed, `false` if it did not exist.
    ///
    /// # Errors
    /// Returns [`StoreError`] if deletion encounters an I/O failure.
    pub fn delete_blob(&self, sha256_hex: &str) -> Result<bool, StoreError> {
        let path = self.resolve_blob_path(sha256_hex)?;
        if !path.exists() {
            return Ok(false);
        }

        fs::remove_file(&path)?;
        Ok(true)
    }
}

// Round constants (FIPS 180-4 §4.2.2)
const SHA256_K: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];

/// Standard NIST FIPS 180-4 SHA-256 hash implementation.
///
/// Produces a lowercase 64-character hexadecimal digest string without external crate dependencies.
#[must_use]
pub fn compute_sha256_hex(data: &[u8]) -> String {
    let digest = sha256_digest(data);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use core::fmt::Write;
        let write_result = write!(&mut hex, "{byte:02x}");
        if let Err(err) = write_result {
            tracing::warn!(?err, "Failed formatting hex digit in SHA-256");
        }
    }
    hex
}

/// Computes the 32-byte SHA-256 digest of arbitrary input bytes.
fn sha256_digest(data: &[u8]) -> [u8; 32] {
    // Initial hash values (FIPS 180-4 §5.3.3)
    let mut h: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];

    // Pre-processing (Padding): data || 0x80 || zeroes || 64-bit length in bits
    let total_len = data.len();
    let bit_len = (total_len as u64).wrapping_mul(8);

    let mut padded = Vec::with_capacity(total_len + 64);
    padded.extend_from_slice(data);
    padded.push(0x80);

    while (padded.len() % 64) != 56 {
        padded.push(0x00);
    }

    padded.extend_from_slice(&bit_len.to_be_bytes());

    // Process each 512-bit (64-byte) chunk
    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];

        for (i, slot) in w.iter_mut().enumerate().take(16) {
            let offset = i * 4;
            *slot = u32::from_be_bytes([
                chunk[offset],
                chunk[offset + 1],
                chunk[offset + 2],
                chunk[offset + 3],
            ]);
        }

        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let mut a = h[0];
        let mut b = h[1];
        let mut c = h[2];
        let mut d = h[3];
        let mut e = h[4];
        let mut f = h[5];
        let mut g = h[6];
        let mut hh = h[7];

        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut result = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        let bytes = word.to_be_bytes();
        let start = i * 4;
        result[start..start + 4].copy_from_slice(&bytes);
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sha256_nist_vectors() {
        // Empty string vector
        assert_eq!(
            compute_sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        // "abc" vector
        assert_eq!(
            compute_sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        // 448-bit edge vector
        assert_eq!(
            compute_sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }
}
