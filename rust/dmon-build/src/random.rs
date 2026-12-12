//! The Mersenne Twister as Python seeds and reads it. The wallpapers were
//! designed with its numbers, so their patterns depend on it.

const N: usize = 624;

pub struct Random {
    state: [u32; N],
    at: usize,
}

impl Random {
    /// `random.Random(seed)` for a seed below 2^32.
    pub fn new(seed: u32) -> Random {
        let mut s = [0u32; N];
        s[0] = 19_650_218;
        for i in 1..N {
            s[i] = 1_812_433_253u32.wrapping_mul(s[i - 1] ^ (s[i - 1] >> 30)).wrapping_add(i as u32);
        }
        let mut i = 1;
        let mut next = |s: &mut [u32; N], factor: u32, add: &dyn Fn(usize) -> u32| {
            s[i] = (s[i] ^ (s[i - 1] ^ (s[i - 1] >> 30)).wrapping_mul(factor)).wrapping_add(add(i));
            i += 1;
            if i == N {
                s[0] = s[N - 1];
                i = 1;
            }
        };
        for _ in 0..N {
            next(&mut s, 1_664_525, &|_| seed);
        }
        for _ in 1..N {
            next(&mut s, 1_566_083_941, &|i| (i as u32).wrapping_neg());
        }
        s[0] = 0x8000_0000;
        Random { state: s, at: N }
    }

    fn next(&mut self) -> u32 {
        if self.at == N {
            for i in 0..N {
                let y = (self.state[i] & 0x8000_0000) | (self.state[(i + 1) % N] & 0x7fff_ffff);
                self.state[i] = self.state[(i + 397) % N] ^ (y >> 1) ^ if y & 1 == 1 { 0x9908_b0df } else { 0 };
            }
            self.at = 0;
        }
        let mut y = self.state[self.at];
        self.at += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^ (y >> 18)
    }

    /// From 0 up to but not including 1.
    pub fn random(&mut self) -> f64 {
        let (a, b) = (self.next() >> 5, self.next() >> 6);
        (f64::from(a) * 67_108_864.0 + f64::from(b)) / 9_007_199_254_740_992.0
    }

    pub fn choice(&mut self, values: &[f64]) -> f64 {
        let bits = usize::BITS - values.len().leading_zeros();
        loop {
            let pick = (self.next() >> (32 - bits)) as usize;
            if pick < values.len() {
                return values[pick];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gives_pythons_numbers() {
        let mut rng = Random::new(7);
        assert_eq!([rng.random(), rng.random(), rng.random()], [0.32383276483316237, 0.15084917392450192, 0.6509344730398537]);
        let picks: Vec<f64> = (0..6).map(|_| rng.choice(&[0.0, 1.0, 2.0, 3.0])).collect();
        assert_eq!(picks, [0.0, 0.0, 2.0, 0.0, 1.0, 0.0]);
    }
}
