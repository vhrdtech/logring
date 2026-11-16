//! The random 32-bit session tag of a `SessionStart` (LOG-10).
//!
//! Session numbers count from 1 again on an erased card and the log id comes from the firmware's seed, so two lives
//! of one card under one firmware look alike. The tag tells their sessions apart: made fresh at every boot from a
//! [SessionTagSource], stored in the session's `SessionStart`. A `ww_tape` import of a logring session takes this
//! value as its session tag.

use crate::format::fnv1a;
use core::fmt;

/// A session tag: 32 random bits, never `0000_0000h` or `FFFF_FFFFh` (blank or erased bytes never match one).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionTag(u32);

impl SessionTag {
    /// `v` as a tag; `None` for `0000_0000h` and `FFFF_FFFFh`.
    pub const fn new(v: u32) -> Option<Self> {
        match v {
            0 | u32::MAX => None,
            v => Some(SessionTag(v)),
        }
    }

    /// A tag from 32 random bits: `0000_0000h` becomes `A5A5_A5A5h`, `FFFF_FFFFh` becomes `5A5A_5A5Ah`.
    pub const fn from_random(v: u32) -> Self {
        match v {
            0 => SessionTag(0xa5a5_a5a5),
            u32::MAX => SessionTag(0x5a5a_5a5a),
            v => SessionTag(v),
        }
    }

    /// A tag from a [SessionTagSource].
    pub fn generate(source: &mut impl SessionTagSource) -> Self {
        Self::from_random(source.random_u32())
    }

    /// The tag's value.
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl fmt::Display for SessionTag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:08x}", self.0)
    }
}

/// Where a session tag's randomness comes from, implemented by the firmware.
///
/// A target with a TRNG returns one of its words. A target without one uses [HashedEntropy]. On the host,
/// `OsRandom` (feature `std`) takes the operating system's random source.
pub trait SessionTagSource {
    /// 32 bits that differ from boot to boot; `0` and `FFFF_FFFFh` are allowed, [SessionTag::from_random] maps them.
    fn random_u32(&mut self) -> u32;
}

/// A [SessionTagSource] for a target without a TRNG: a hash of what differs between boots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HashedEntropy<'a> {
    /// The chip's unique id (96 bits on an STM32): tells devices apart.
    pub unique_id: &'a [u8],
    /// A free-running timer or cycle counter read at boot, after the card's first command (its latency varies).
    pub timer: u64,
    /// Raw reads of a floating or noisy ADC input (temperature sensor, VREFINT), low bits included.
    pub adc_noise: u32,
}

impl SessionTagSource for HashedEntropy<'_> {
    fn random_u32(&mut self) -> u32 {
        let h = fnv1a(&[
            b"logring session tag",
            self.unique_id,
            &self.timer.to_le_bytes(),
            &self.adc_noise.to_le_bytes(),
        ]);
        // FNV-1a's high bits mix poorly on short inputs: fold with a 64-bit finalizer (MurmurHash3 fmix64)
        let mut x = h;
        x ^= x >> 33;
        x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
        x ^= x >> 33;
        x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        x ^= x >> 33;
        (x ^ (x >> 32)) as u32
    }
}

/// A [SessionTagSource] from the operating system's random source (host side, `std`).
///
/// Keys of [std::collections::hash_map::RandomState] come from the OS random source; a fresh one per call, mixed
/// with the time and the process id, gives 32 fresh bits without another dependency.
#[cfg(feature = "std")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OsRandom;

#[cfg(feature = "std")]
impl SessionTagSource for OsRandom {
    fn random_u32(&mut self) -> u32 {
        use std::hash::{BuildHasher, Hasher};
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        h.write_u128(now);
        h.write_u32(std::process::id());
        let x = h.finish();
        (x ^ (x >> 32)) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_blank() {
        assert_eq!(SessionTag::new(0), None);
        assert_eq!(SessionTag::new(u32::MAX), None);
        assert_eq!(SessionTag::new(7).map(SessionTag::get), Some(7));
        for v in [0, u32::MAX, 1, 0xdead_beef] {
            let t = SessionTag::from_random(v);
            assert_eq!(SessionTag::new(t.get()), Some(t));
        }
        assert_eq!(SessionTag::from_random(0xdead_beef).get(), 0xdead_beef);
    }

    #[test]
    fn hashed_entropy_differs_per_input() {
        let id = [1u8; 12];
        let tag = |timer, adc_noise| {
            SessionTag::generate(&mut HashedEntropy {
                unique_id: &id,
                timer,
                adc_noise,
            })
        };
        assert_eq!(tag(100, 5), tag(100, 5));
        assert_ne!(tag(100, 5), tag(101, 5));
        assert_ne!(tag(100, 5), tag(100, 4));
        let other = SessionTag::generate(&mut HashedEntropy {
            unique_id: &[2u8; 12],
            timer: 100,
            adc_noise: 5,
        });
        assert_ne!(tag(100, 5), other);
    }

    #[cfg(feature = "std")]
    #[test]
    fn os_random_differs() {
        let mut src = OsRandom;
        let a = SessionTag::generate(&mut src);
        let b = SessionTag::generate(&mut src);
        assert_ne!(a, b);
    }
}
