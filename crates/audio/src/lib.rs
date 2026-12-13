//! One bounded input ring per device. The output clock never waits on a missing microphone.
use std::collections::VecDeque;
#[derive(Default)]
pub struct Ring {
    frames: VecDeque<[f32; 2]>,
    phase: u64,
}
impl Ring {
    pub fn push(&mut self, input: &[f32], channels: usize, rate: u32) {
        if channels == 0 || rate == 0 {
            return;
        }
        for f in input.chunks_exact(channels) {
            self.phase += 48000;
            while self.phase >= rate as u64 {
                self.phase -= rate as u64;
                if self.frames.len() >= 12000 {
                    self.frames.pop_front();
                }
                self.frames.push_back([f[0], f[1.min(channels - 1)]]);
            }
        }
    }
    pub fn clear(&mut self) {
        self.frames.clear();
        self.phase = 0;
    }
    pub fn mix(&mut self, buf: &mut [f32], percent: u32) {
        let gain = percent.min(100) as f32 * 0.01;
        for f in buf.chunks_exact_mut(2) {
            let p = self.frames.pop_front().unwrap_or_default();
            f[0] += p[0] * gain;
            f[1] += p[1] * gain;
        }
    }
}
pub fn pcm(mix: &[f32]) -> Vec<i16> {
    mix.iter()
        .map(|x| (x.clamp(-1., 1.) * 32767.).round() as i16)
        .collect()
}
#[test]
fn bounded() {
    let mut r = Ring::default();
    r.push(&[1.; 44100], 1, 44100);
    assert_eq!(r.frames.len(), 12000);
    let mut v = [0.5; 4];
    r.mix(&mut v, 100);
    assert_eq!(pcm(&v), [32767; 4]);
    r.clear();
    let mut v = [0.; 4];
    r.mix(&mut v, 100);
    assert_eq!(pcm(&v), [0; 4]);
}
