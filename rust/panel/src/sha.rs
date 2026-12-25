//! SHA-256 без внешних зависимостей: нужен для `restart_needed` (сверка
//! `_key_sha`) и для проверки SHA256SUMS при обновлении движка (партия 4).
/// Константы SHA-256 (FIPS 180-4): первые 32 бита дробной части кубических
/// корней первых 64 простых. Проверены тестом `известный_вектор`.
const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    // Дополнение по FIPS 180-4: 0x80, нули, длина в битах.
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_be_bytes());

    for chunk in msg.chunks(64) {
        compress(&mut h, chunk);
    }
    let mut out = [0u8; 32];
    for i in 0..8 {
        out[i * 4..i * 4 + 4].copy_from_slice(&h[i].to_be_bytes());
    }
    out
}

/// Один раунд сжатия блока 64 байта — общий для одноразового и потокового хэша.
fn compress(h: &mut [u32; 8], chunk: &[u8]) {
    let mut w = [0u32; 64];
    for i in 0..16 {
        w[i] = u32::from_be_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }
    let mut a = [h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]];
    for i in 0..64 {
        let s1 = a[4].rotate_right(6) ^ a[4].rotate_right(11) ^ a[4].rotate_right(25);
        let ch = (a[4] & a[5]) ^ ((!a[4]) & a[6]);
        let t1 = a[7]
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(K[i])
            .wrapping_add(w[i]);
        let s0 = a[0].rotate_right(2) ^ a[0].rotate_right(13) ^ a[0].rotate_right(22);
        let maj = (a[0] & a[1]) ^ (a[0] & a[2]) ^ (a[1] & a[2]);
        let t2 = s0.wrapping_add(maj);
        a = [
            t1.wrapping_add(t2),
            a[0], a[1], a[2],
            a[3].wrapping_add(t1),
            a[4], a[5], a[6],
        ];
    }
    for i in 0..8 {
        h[i] = h[i].wrapping_add(a[i]);
    }
}

/// Потоковый SHA-256: для больших файлов (детекция патча хэширует
/// bin/basalt-vision — сотни МБ, одноразовое fs::read выгребает всё в память).
/// Байты те же, что у sha256(data) — проверено тестом.
pub(crate) struct Sha256 {
    h: [u32; 8],
    buf: [u8; 64],
    buffered: usize,
    total: u64,
}

impl Sha256 {
    pub(crate) fn new() -> Self {
        Self {
            h: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
                0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0u8; 64],
            buffered: 0,
            total: 0,
        }
    }

    pub(crate) fn update(&mut self, mut data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        if self.buffered > 0 {
            let take = (64 - self.buffered).min(data.len());
            self.buf[self.buffered..self.buffered + take].copy_from_slice(&data[..take]);
            self.buffered += take;
            data = &data[take..];
            if self.buffered == 64 {
                let block = self.buf;
                compress(&mut self.h, &block);
                self.buffered = 0;
            }
            if data.is_empty() {
                return; // буфер ещё не полон — ждать следующих байт
            }
        }
        while data.len() >= 64 {
            let (block, rest) = data.split_at(64);
            compress(&mut self.h, block);
            data = rest;
        }
        self.buf[..data.len()].copy_from_slice(data);
        self.buffered = data.len();
    }

    pub(crate) fn finish(self) -> [u8; 32] {
        // дополнение FIPS 180-4 поверх буфера: 0x80, нули до 56 mod 64, длина в битах
        let b = self.buffered;
        let zeros = (120 - ((b + 1) % 64)) % 64;
        let mut tail = Vec::with_capacity(b + 1 + zeros + 8);
        tail.extend_from_slice(&self.buf[..b]);
        tail.push(0x80);
        tail.resize(b + 1 + zeros, 0);
        tail.extend_from_slice(&self.total.wrapping_mul(8).to_be_bytes());
        let mut h = self.h;
        for chunk in tail.chunks(64) {
            compress(&mut h, chunk);
        }
        let mut out = [0u8; 32];
        for i in 0..8 {
            out[i * 4..i * 4 + 4].copy_from_slice(&h[i].to_be_bytes());
        }
        out
    }
}

pub(crate) fn hex(data: &[u8]) -> String {
    let mut s = String::with_capacity(data.len() * 2);
    for b in data {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Python: `_key_sha(key)` — короткие 16 символов хэша ключа: для сравнения
/// «до/после» без хранения ключа (сам ключ при этом никуда не попадает).
pub(crate) fn key_sha(key: &str) -> String {
    if key.is_empty() {
        return String::new();
    }
    let h = hex(&sha256(key.as_bytes()));
    h.chars().take(16).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn известный_вектор() {
        assert_eq!(hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }

    #[test]
    fn отпечаток_ключа_короткий() {
        // Python: hashlib.sha256(key).hexdigest()[:16]
        assert_eq!(key_sha(""), "");
        assert_eq!(key_sha("basalt-000000000000").len(), 16);
        let full = hex(&sha256(b"abc"));
        assert_eq!(key_sha("abc"), full.chars().take(16).collect::<String>());
    }

    #[test]
    fn потоковый_совпадает_с_одноразовым() {
        // на любых размерах и любых границах чанков хэш тот же, что у sha256(data):
        // пограничные длины 0..=200 (вокруг 55/56 — граница дополнения FIPS)
        for len in 0..=200usize {
            let data: Vec<u8> = (0..len).map(|i| ((i * 7 + 31) % 251) as u8).collect();
            for chunk in [1usize, 7, 63, 64, 65, 128, 1000] {
                let mut s = Sha256::new();
                for part in data.chunks(chunk) {
                    s.update(part);
                }
                assert_eq!(s.finish(), sha256(&data), "len {len} chunk {chunk}");
            }
        }
        // 1 МБ + 55: проверка дополнения с длиной в битах на большом потоке
        let big: Vec<u8> = vec![0xa5u8; 1024 * 1024 + 55];
        let mut s = Sha256::new();
        for part in big.chunks(65536) {
            s.update(part);
        }
        assert_eq!(s.finish(), sha256(&big));
    }
}
