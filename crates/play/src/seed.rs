//! Randomness for table seeds, join links and browser cookies. Production uses OS randomness; tests
//! may pass a seed so runs repeat. Seeds and tokens are never written to any record or log.

/// Source of seeds and unguessable tokens.
pub enum SeedSource {
    System,
    Fixed(u64),
}

impl SeedSource {
    pub fn from_option(seed: Option<u64>) -> Self {
        match seed {
            Some(s) => Self::Fixed(s),
            None => Self::System,
        }
    }

    pub fn next_u64(&mut self) -> u64 {
        match self {
            Self::System => {
                let mut buf = [0u8; 8];
                getrandom::fill(&mut buf).expect("system randomness unavailable");
                u64::from_le_bytes(buf)
            }
            Self::Fixed(state) => {
                *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let mut z = *state;
                z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                z ^ (z >> 31)
            }
        }
    }

    pub fn hex_token(&mut self, bytes: usize) -> String {
        let mut raw = vec![0u8; bytes];
        match self {
            Self::System => {
                getrandom::fill(&mut raw).expect("system randomness unavailable");
            }
            Self::Fixed(_) => {
                for chunk in raw.chunks_mut(8) {
                    let v = self.next_u64().to_le_bytes();
                    chunk.copy_from_slice(&v[..chunk.len()]);
                }
            }
        }
        hex(&raw)
    }
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 0x0f) as usize] as char);
    }
    out
}
