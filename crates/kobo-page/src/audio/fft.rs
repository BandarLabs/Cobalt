//! The discrete Fourier transform, for sizes that are powers of two.

use std::f64::consts::TAU;

/// Numbers with two parts, each part in a list of its own: that way the
/// compiler can work on several at once.
#[derive(Default, Clone, Debug)]
pub struct Parts {
    pub re: Vec<f32>,
    pub im: Vec<f32>,
}
impl Parts {
    pub fn new(n: usize) -> Parts {
        Parts {
            re: vec![0.0; n],
            im: vec![0.0; n],
        }
    }
    pub fn clear(&mut self) {
        self.re.fill(0.0);
        self.im.fill(0.0);
    }
    pub fn weigh(&self) -> usize {
        (self.re.capacity() + self.im.capacity()) * 4
    }
    /// Adds the products of two such lists, number by number.
    pub fn add_products(&mut self, a: &Parts, b: &Parts) {
        let out = self.re.iter_mut().zip(self.im.iter_mut());
        let a = a.re.iter().zip(&a.im);
        let b = b.re.iter().zip(&b.im);
        for ((re, im), ((ar, ai), (br, bi))) in out.zip(a.zip(b)) {
            *re += ar * br - ai * bi;
            *im += ar * bi + ai * br;
        }
    }
}

/// The tables for one size.
pub struct Fft {
    n: usize,
    /// The turns of every stage one after the other, so that each is read from
    /// its beginning to its end.
    turns: Parts,
}
impl Fft {
    /// `n` is made a power of two.
    pub fn new(n: usize) -> Fft {
        let n = n.next_power_of_two().max(2);
        let mut turns = Parts {
            re: Vec::with_capacity(n),
            im: Vec::with_capacity(n),
        };
        let mut half = 1;
        while half < n {
            for i in 0..half {
                let (sin, cos) = (TAU * i as f64 / (half * 2) as f64).sin_cos();
                turns.re.push(cos as f32);
                turns.im.push(-sin as f32);
            }
            half *= 2;
        }
        Fft { n, turns }
    }
    pub fn weigh(&self) -> usize {
        self.turns.weigh()
    }
    /// In place, without any scale. Does nothing to lists of another size.
    pub fn forward(&self, p: &mut Parts) {
        self.run(&mut p.re, &mut p.im);
    }
    /// The way back, also without a scale: it gives `n` times what was there.
    pub fn back(&self, p: &mut Parts) {
        self.run(&mut p.im, &mut p.re);
    }
    fn run(&self, re: &mut [f32], im: &mut [f32]) {
        let n = self.n;
        if re.len() != n || im.len() != n {
            return;
        }
        let shift = usize::BITS - n.trailing_zeros();
        for i in 0..n {
            let j = i.reverse_bits() >> shift;
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut half = 1;
        let mut at = 0;
        while half < n {
            let wr = &self.turns.re[at..at + half];
            let wi = &self.turns.im[at..at + half];
            let all = re.chunks_exact_mut(half * 2);
            for (re, im) in all.zip(im.chunks_exact_mut(half * 2)) {
                let (ar, br) = re.split_at_mut(half);
                let (ai, bi) = im.split_at_mut(half);
                let a = ar.iter_mut().zip(ai);
                let b = br.iter_mut().zip(bi);
                for (((ar, ai), (br, bi)), (wr, wi)) in a.zip(b).zip(wr.iter().zip(wi)) {
                    let tr = *br * wr - *bi * wi;
                    let ti = *br * wi + *bi * wr;
                    (*br, *bi) = (*ar - tr, *ai - ti);
                    (*ar, *ai) = (*ar + tr, *ai + ti);
                }
            }
            at += half;
            half *= 2;
        }
    }
}
