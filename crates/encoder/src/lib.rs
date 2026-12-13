use qr_core::Settings;
/// Downscale only. Preserve the aspect ratio and give 4:2:0 encoders even dimensions.
pub fn output(s: &Settings, w: u32, h: u32) -> (u32, u32, u32) {
    let scale = if s.max_height == 0 {
        1.0
    } else {
        (s.max_height as f64 / h.max(1) as f64).min(1.0)
    };
    let w = ((w as f64 * scale).round() as u32 & !1).max(16);
    let h = ((h as f64 * scale).round() as u32 & !1).max(16);
    let bps = ((w as f64
        * h as f64
        * (s.frame_rate as f64 / 30.).sqrt()
        * [1.6, 3.2, 5.5][s.quality.min(2)]) as u32)
        .clamp(400_000, 80_000_000);
    (w, h, bps)
}
pub fn attempts(mode: usize) -> &'static [bool] {
    match mode {
        1 => &[true],
        2 => &[false],
        _ => &[true, false],
    }
}
#[test]
fn presets() {
    assert_eq!(
        output(&Settings::default(), 3840, 2160),
        (1920, 1080, 6635520)
    );
    assert_eq!(output(&Settings::default(), 641, 481).0, 640);
    assert_eq!(attempts(2), &[false]);
}
