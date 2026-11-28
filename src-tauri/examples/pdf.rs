//! `cargo run --example pdf -- file.pdf [password]`: page sizes, render timing, password handling.
fn main() {
    let path = std::env::args().nth(1).expect("usage: pdf <file> [password]");
    let pw = std::env::args().nth(2);
    let t = std::time::Instant::now();
    match cathide_lib::pdf::open(&path, pw.as_deref()) {
        Err(e) => println!("open error: {e}"),
        Ok(o) => {
            println!("{} pages, first {}x{} DIP, opened in {:?}", o.pages.len(), o.pages[0].w, o.pages[0].h, t.elapsed());
            let (w, h) = ((o.pages[0].w * 200.0 / 96.0) as u32, (o.pages[0].h * 200.0 / 96.0) as u32);
            let t = std::time::Instant::now();
            let page: u32 = std::env::var("PAGE").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
            let bytes = cathide_lib::pdf::render(o.id, page, w, h).unwrap();
            println!("png {w}x{h}: {} bytes in {:?}", bytes.len(), t.elapsed());
            if let Ok(out) = std::env::var("OUT") {
                std::fs::write(out, &bytes).unwrap();
            }
        }
    }
}
