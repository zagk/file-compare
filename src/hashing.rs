//! 파일 해시 계산 (CRC32 / MD5 / SHA-1 / SHA-256 / SHA-512)
//!
//! 큰 파일도 UI를 막지 않도록 별도 스레드에서 계산하고,
//! 결과는 mpsc 채널로 돌려준다.

use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::Instant;

use crc32fast::Hasher as Crc32Hasher;
use md5::{Digest, Md5};
use sha1::Sha1;
use sha2::{Sha256, Sha512};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Algo {
    Crc32,
    Md5,
    Sha1,
    Sha256,
    Sha512,
}

impl Algo {
    pub const ALL: [Algo; 5] = [
        Algo::Crc32,
        Algo::Md5,
        Algo::Sha1,
        Algo::Sha256,
        Algo::Sha512,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Algo::Crc32 => "CRC32",
            Algo::Md5 => "MD5",
            Algo::Sha1 => "SHA-1",
            Algo::Sha256 => "SHA-256",
            Algo::Sha512 => "SHA-512",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Hashes {
    pub crc32: String,
    pub md5: String,
    pub sha1: String,
    pub sha256: String,
    pub sha512: String,
}

impl Hashes {
    pub fn get(&self, algo: Algo) -> &str {
        match algo {
            Algo::Crc32 => &self.crc32,
            Algo::Md5 => &self.md5,
            Algo::Sha1 => &self.sha1,
            Algo::Sha256 => &self.sha256,
            Algo::Sha512 => &self.sha512,
        }
    }
}

pub struct HashEvent {
    pub seq: u64,
    pub side: u8,
    pub result: Result<Hashes, String>,
    pub elapsed_ms: u128,
}

/// 해시 계산 스레드를 띄운다. 결과는 `tx`로 전달된다.
pub fn spawn_hash_job<F>(path: PathBuf, seq: u64, side: u8, tx: Sender<HashEvent>, wake: F)
where
    F: FnOnce() + Send + 'static,
{
    std::thread::spawn(move || {
        let started = Instant::now();
        let result = hash_file(&path).map_err(|e| format!("해시 계산 실패: {e}"));
        let _ = tx.send(HashEvent {
            seq,
            side,
            result,
            elapsed_ms: started.elapsed().as_millis(),
        });
        wake();
    });
}

/// 파일을 256 KiB씩 읽으면서 모든 해시를 한 번의 I/O로 계산한다.
fn hash_file(path: &std::path::Path) -> std::io::Result<Hashes> {
    let mut file = File::open(path)?;
    let mut buf = vec![0u8; 256 * 1024];

    let mut crc = Crc32Hasher::new();
    let mut md5 = Md5::new();
    let mut sha1 = Sha1::new();
    let mut sha256 = Sha256::new();
    let mut sha512 = Sha512::new();

    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        let chunk = &buf[..n];
        crc.update(chunk);
        md5.update(chunk);
        sha1.update(chunk);
        sha256.update(chunk);
        sha512.update(chunk);
    }

    Ok(Hashes {
        crc32: format!("{:08x}", crc.finalize()),
        md5: hex::encode(md5.finalize()),
        sha1: hex::encode(sha1.finalize()),
        sha256: hex::encode(sha256.finalize()),
        sha512: hex::encode(sha512.finalize()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn hashes_match_known_values() {
        let dir = std::env::temp_dir().join("file-compare-hash-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("hello.txt");
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(b"hello\n").unwrap();
        drop(f);

        let h = hash_file(&path).unwrap();
        // echo "hello" 기준으로 널리 알려진 값들
        assert_eq!(h.md5, "b1946ac92492d2347c6235b4d2611184");
        assert_eq!(h.sha1, "f572d396fae9206628714fb2ce00f72e94f2258f");
        assert_eq!(
            h.sha256,
            "5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03"
        );
        assert!(!h.crc32.is_empty());
        assert_eq!(h.sha512.len(), 128);
        let _ = std::fs::remove_file(path);
    }
}
