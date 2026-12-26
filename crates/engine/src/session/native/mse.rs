//! TCP MSE/PE interoperability. Legacy stream obfuscation, no authentication.
use super::*;
use aws_lc_sys as lc;
use bytes::{Buf, Bytes, BytesMut};
use network::Socket;
use rand::Rng;
use std::ptr::null_mut;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zeroize::Zeroizing;

const PRIME: [u8; 96] = [
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xc9, 0xf, 0xda, 0xa2, 0x21, 0x68, 0xc2, 0x34,
    0xc4, 0xc6, 0x62, 0x8b, 0x80, 0xdc, 0x1c, 0xd1, 0x29, 0x2, 0x4e, 0x8, 0x8a, 0x67, 0xcc, 0x74,
    0x2, 0xb, 0xbe, 0xa6, 0x3b, 0x13, 0x9b, 0x22, 0x51, 0x4a, 0x8, 0x79, 0x8e, 0x34, 0x4, 0xdd,
    0xef, 0x95, 0x19, 0xb3, 0xcd, 0x3a, 0x43, 0x1b, 0x30, 0x2b, 0xa, 0x6d, 0xf2, 0x5f, 0x14, 0x37,
    0x4f, 0xe1, 0x35, 0x6d, 0x6d, 0x51, 0xc2, 0x45, 0xe4, 0x85, 0xb5, 0x76, 0x62, 0x5e, 0x7e, 0xc6,
    0xf4, 0x4c, 0x42, 0xe9, 0xa6, 0x3a, 0x36, 0x21, 0x0, 0x0, 0x0, 0x0, 0x0, 0x9, 0x5, 0x63,
];

struct Dh(*mut lc::DH);
// The object has a single owner and is never accessed concurrently.
unsafe impl Send for Dh {}
impl Drop for Dh {
    fn drop(&mut self) {
        unsafe { lc::DH_free(self.0) }
    }
}

impl Dh {
    fn generate() -> Result<(Self, [u8; 96])> {
        // DH_set0_pqg takes ownership only on success. AWS-LC sizes the
        // padded secret to the modulus, which is exactly 96 bytes here.
        unsafe {
            let dh = Self(lc::DH_new());
            ensure!(!dh.0.is_null(), "DH allocation failed");
            let p = lc::BN_bin2bn(PRIME.as_ptr(), PRIME.len(), null_mut());
            let g = lc::BN_bin2bn([2u8].as_ptr(), 1, null_mut());
            if p.is_null() || g.is_null() || lc::DH_set0_pqg(dh.0, p, null_mut(), g) != 1 {
                lc::BN_free(p);
                lc::BN_free(g);
                bail!("MSE parameters rejected");
            }
            ensure!(lc::DH_generate_key(dh.0) == 1, "MSE key generation failed");
            let mut public = [0; 96];
            ensure!(
                lc::BN_bn2bin_padded(public.as_mut_ptr(), public.len(), lc::DH_get0_pub_key(dh.0))
                    == 1,
                "MSE public key failed"
            );
            Ok((dh, public))
        }
    }

    fn shared(self, peer: &[u8; 96]) -> Result<Zeroizing<[u8; 96]>> {
        let mut secret = Zeroizing::new([0; 96]);
        unsafe {
            let key = lc::BN_bin2bn(peer.as_ptr(), peer.len(), null_mut());
            ensure!(!key.is_null(), "invalid DH public key");
            let mut flags = 0;
            let ok = lc::DH_check_pub_key(self.0, key, &mut flags) == 1
                && flags == 0
                && lc::DH_compute_key_padded(secret.as_mut_ptr(), key, self.0) == 96;
            lc::BN_free(key);
            ensure!(ok, "invalid MSE public key");
        }
        Ok(secret)
    }
}

fn hash(prefix: &[u8], data: &[u8], suffix: &[u8]) -> [u8; 20] {
    Sha1::new()
        .chain_update(prefix)
        .chain_update(data)
        .chain_update(suffix)
        .finalize()
        .into()
}

struct Cipher(lc::RC4_KEY);

impl Cipher {
    fn new(label: &[u8], secret: &[u8], swarm: Id20) -> Self {
        let key = Zeroizing::new(hash(label, secret, &swarm.0));
        let mut state = std::mem::MaybeUninit::uninit();
        // RC4_set_key initializes the entire key schedule.
        let mut this = unsafe {
            lc::RC4_set_key(state.as_mut_ptr(), 20, key.as_ptr());
            Self(state.assume_init())
        };
        this.apply(&mut [0; 1024]);
        this
    }
    fn apply(&mut self, data: &mut [u8]) {
        if !data.is_empty() {
            unsafe { lc::RC4(&mut self.0, data.len(), data.as_ptr(), data.as_mut_ptr()) }
        }
    }
}

impl Drop for Cipher {
    fn drop(&mut self) {
        unsafe {
            lc::OPENSSL_cleanse(
                (&mut self.0 as *mut lc::RC4_KEY).cast(),
                std::mem::size_of::<lc::RC4_KEY>(),
            )
        }
    }
}

struct Pair {
    rx: Cipher,
    tx: Cipher,
}

pub(super) struct Stream {
    io: Box<dyn Socket>,
    pair: Option<Box<Pair>>,
    buffered: Bytes,
    pub swarm: Option<Id20>,
}

impl Stream {
    pub fn plain(io: Box<dyn Socket>) -> Self {
        Self {
            io,
            pair: None,
            buffered: Bytes::new(),
            swarm: None,
        }
    }

    pub fn transport(&self) -> &'static str {
        self.io.transport()
    }

    pub async fn send_in_place(&mut self, data: &mut [u8]) -> Result<()> {
        if let Some(keys) = &mut self.pair {
            keys.tx.apply(data);
        }
        self.io.write_all(data).await?;
        Ok(())
    }

    pub async fn read_exact(&mut self, data: &mut [u8]) -> Result<()> {
        let n = self.buffered.len().min(data.len());
        self.buffered.copy_to_slice(&mut data[..n]);
        self.io.read_exact(&mut data[n..]).await?;
        if let Some(keys) = &mut self.pair {
            keys.rx.apply(data);
        }
        Ok(())
    }

    pub async fn read_buf(&mut self, data: &mut BytesMut) -> Result<usize> {
        let start = data.len();
        if self.buffered.is_empty() {
            self.io.read_buf(data).await?;
        } else {
            data.extend_from_slice(&self.buffered);
            self.buffered = Bytes::new();
        }
        if let Some(keys) = &mut self.pair {
            keys.rx.apply(&mut data[start..]);
        }
        Ok(data.len() - start)
    }

    async fn sync(&mut self, marker: &[u8]) -> Result<()> {
        let mut data = [0; 1024];
        let mut end = 0;
        loop {
            let start: usize = end;
            let read = self.io.read(&mut data[start..]).await?;
            ensure!(read != 0, "MSE handshake closed");
            end += read;
            let first = start.saturating_sub(marker.len() - 1);
            if let Some(at) = data[first..end]
                .windows(marker.len())
                .position(|v| v == marker)
            {
                ensure!(first + at <= 512, "excessive MSE padding");
                self.buffered = Bytes::copy_from_slice(&data[first + at + marker.len()..end]);
                return Ok(());
            }
            ensure!(end < 512 + marker.len(), "missing MSE sync");
        }
    }

    async fn send_key(&mut self) -> Result<Dh> {
        let (key, public) = Dh::generate()?;
        let mut packet = vec![0; 96 + rand::rng().random_range(0..=512)];
        packet[..96].copy_from_slice(&public);
        rand::rng().fill(&mut packet[96..]);
        self.io.write_all(&packet).await?;
        Ok(key)
    }

    async fn padding(&mut self, size: &[u8]) -> Result<()> {
        let len = u16::from_be_bytes([size[0], size[1]]) as usize;
        ensure!(len <= 512, "invalid MSE padding");
        self.read_exact(&mut [0; 512][..len]).await
    }

    pub async fn initiate(io: Box<dyn Socket>, swarm: Id20) -> Result<Self> {
        let mut stream = Self::plain(io);
        let dh = stream.send_key().await?;
        let mut peer = [0; 96];
        stream.io.read_exact(&mut peer).await?;
        let secret = dh.shared(&peer)?;
        let mut tx = Cipher::new(b"keyA", &secret[..], swarm);
        let mut rx = Cipher::new(b"keyB", &secret[..], swarm);
        let mut offer = [0u8; 56];
        offer[..20].copy_from_slice(&hash(b"req1", &secret[..], &[]));
        let mask = hash(b"req3", &secret[..], &[]);
        let key = hash(b"req2", &swarm.0, &[]);
        for i in 0..20 {
            offer[20 + i] = mask[i] ^ key[i];
        }
        offer[51] = 2;
        tx.apply(&mut offer[40..]);
        stream.io.write_all(&offer).await?;
        let mut marker = [0; 8];
        rx.apply(&mut marker);
        stream.sync(&marker).await?;
        stream.pair = Some(Box::new(Pair { rx, tx }));
        let mut response = [0; 6];
        stream.read_exact(&mut response).await?;
        ensure!(response[..4] == [0, 0, 0, 2], "peer did not select MSE RC4");
        stream.padding(&response[4..]).await?;
        stream.swarm = Some(swarm);
        Ok(stream)
    }

    pub async fn accept(io: Box<dyn Socket>, n: &Native) -> Result<Self> {
        let mut stream = Self::plain(io);
        if n.encryption == Encryption::Off || stream.transport() != "tcp" {
            return Ok(stream);
        }
        let mut peer = [0; 96];
        stream.io.read_exact(&mut peer[..20]).await?;
        if &peer[..20] == b"\x13BitTorrent protocol" {
            ensure!(
                n.encryption != Encryption::Required,
                "plaintext TCP disabled"
            );
            stream.buffered = Bytes::copy_from_slice(&peer[..20]);
            return Ok(stream);
        }
        stream.io.read_exact(&mut peer[20..]).await?;
        let dh = stream.send_key().await?;
        let secret = dh.shared(&peer)?;
        stream.sync(&hash(b"req1", &secret[..], &[])).await?;
        let mut key = hash(b"req3", &secret[..], &[]);
        let mut masked = [0; 20];
        stream.read_exact(&mut masked).await?;
        for i in 0..20 {
            key[i] ^= masked[i];
        }
        let swarm = n
            .torrents
            .lock()
            .values()
            .flat_map(|t| {
                let l = &t.store.layout;
                std::iter::once(l.hash).chain(l.other_swarm())
            })
            .find(|h| hash(b"req2", &h.0, &[]) == key)
            .context("unknown MSE swarm")?;
        stream.pair = Some(Box::new(Pair {
            rx: Cipher::new(b"keyA", &secret[..], swarm),
            tx: Cipher::new(b"keyB", &secret[..], swarm),
        }));
        let mut offer = [0; 14];
        stream.read_exact(&mut offer).await?;
        ensure!(
            offer[..8] == [0; 8] && offer[11] & 2 != 0,
            "invalid MSE offer"
        );
        stream.padding(&offer[12..]).await?;
        let mut len = [0; 2];
        stream.read_exact(&mut len).await?;
        // IA is already encrypted with the application stream. Leave it in
        // order for handshake(), whether it is empty, partial or pipelined.
        stream
            .send_in_place(&mut [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0])
            .await?;
        stream.swarm = Some(swarm);
        Ok(stream)
    }
}
