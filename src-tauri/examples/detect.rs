//! `cargo run --example detect -- image.png`: prints what 自动识别 finds, as JSON.
fn main() {
    let path = std::env::args().nth(1).expect("usage: detect <image>");
    let img = image::open(&path).expect("open image").to_rgba8();
    let (w, h) = img.dimensions();
    let mut bgra = img.into_raw();
    bgra.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
    let t = std::time::Instant::now();
    // ENHANCED=<add-on folder> also runs PaddleOCR.
    let enhanced = std::env::var_os("ENHANCED").map(std::path::PathBuf::from);
    let found = cathide_lib::detect::detect(&bgra, w, h, enhanced.as_deref());
    eprintln!("{w}x{h} in {:?}", t.elapsed());
    println!("{}", serde_json::to_string_pretty(&found).unwrap());
}
