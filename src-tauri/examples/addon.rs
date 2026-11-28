//! `cargo run --example addon -- <folder>`: download the 增强识别 add-on there (debugging).
fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("usage: addon <folder>"));
    let t = std::time::Instant::now();
    let r = cathide_lib::paddle::install(&dir, |done, total| eprintln!("{:>6.1}s {done}/{total}", t.elapsed().as_secs_f32()));
    println!("{r:?} in {:?}", t.elapsed());
}
