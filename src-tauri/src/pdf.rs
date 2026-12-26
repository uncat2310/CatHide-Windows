//! PDF support: pages are rendered to images (Windows.Data.Pdf, built into Windows) and masked like
//! any picture; the result is written back as a PDF made only of those page images, so masked text
//! is gone from the file rather than hidden under a box.

use serde::Serialize;

#[derive(Serialize)]
pub struct PageSize {
    /// Inches × 96 (device-independent pixels), after the page's own rotation.
    pub w: f32,
    pub h: f32,
}

#[derive(Serialize)]
pub struct Opened {
    pub id: u32,
    pub pages: Vec<PageSize>,
}

/// One page of the PDF being written: a JPEG and its size in points (1/72 inch).
pub struct OutPage<'a> {
    pub jpeg: &'a [u8],
    pub px_w: u32,
    pub px_h: u32,
    pub pt_w: f32,
    pub pt_h: f32,
}

/// Stream the JPEGs directly from the IPC payload. Only object offsets grow with page count.
pub fn write_image_pdf(dst: impl std::io::Write, pages: &[OutPage]) -> std::io::Result<()> {
    use std::io::{BufWriter, Error, ErrorKind, Write};
    let n = pages.len();
    let invalid = || Error::new(ErrorKind::InvalidData, "页面数据不完整");
    if n == 0 { return Err(invalid()); }
    let mut out = BufWriter::new(dst);
    let header = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n";
    out.write_all(header)?;
    let mut pos = header.len() as u64;
    let mut offsets = Vec::with_capacity(2 + 3 * n);
    let mut obj = |body: &str, jpeg: Option<&[u8]>| -> std::io::Result<()> {
        offsets.push(pos);
        let start = format!("{} 0 obj\n", offsets.len());
        let end = if jpeg.is_some() { "\nendstream\nendobj\n" } else { "\nendobj\n" };
        for bytes in [start.as_bytes(), body.as_bytes(), jpeg.unwrap_or_default(), end.as_bytes()] {
            out.write_all(bytes)?;
            pos += bytes.len() as u64;
        }
        Ok(())
    };
    obj("<< /Type /Catalog /Pages 2 0 R >>", None)?;
    let kids: Vec<_> = (0..n).map(|i| format!("{} 0 R", 3 + i * 3)).collect();
    obj(&format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")), None)?;
    for (i, p) in pages.iter().enumerate() {
        let (w, h) = (p.pt_w, p.pt_h);
        if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 && p.px_w > 0 && p.px_h > 0)
            || !p.jpeg.starts_with(&[0xff, 0xd8]) || !p.jpeg.ends_with(&[0xff, 0xd9]) {
            return Err(invalid());
        }
        let (content, image) = (4 + i * 3, 5 + i * 3);
        obj(&format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w:.2} {h:.2}] /Resources << /XObject << /Im0 {image} 0 R >> >> /Contents {content} 0 R >>"
        ), None)?;
        let draw = format!("q {w:.2} 0 0 {h:.2} 0 0 cm /Im0 Do Q");
        obj(&format!("<< /Length {} >>\nstream\n{draw}\nendstream", draw.len()), None)?;
        obj(&format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
            p.px_w, p.px_h, p.jpeg.len()
        ), Some(p.jpeg))?;
    }
    let size = offsets.len() + 1;
    writeln!(out, "xref\n0 {size}\n0000000000 65535 f ")?;
    for o in offsets { writeln!(out, "{o:010} 00000 n ")?; }
    writeln!(out, "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{pos}\n%%EOF")?;
    out.flush()
}

// Windows.Data.Pdf accepts DIPs. Its output scale can even differ from the
// monitor DPI (e.g. 180% on a 200% desktop). Measure a small square once,
// then round up so that the final resize never has to invent detail.
#[cfg(any(windows, test))]
fn scaled_page<E>(
    scale: &std::sync::atomic::AtomicU32,
    w: u32,
    h: u32,
    mut render: impl FnMut(u32, u32) -> Result<Vec<u8>, E>,
) -> Result<Vec<u8>, E> {
    use std::sync::atomic::Ordering::Relaxed;

    fn size(png: &[u8]) -> Option<(u32, u32)> {
        if !png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") { return None; }
        Some((u32::from_be_bytes(png.get(16..20)?.try_into().ok()?),
              u32::from_be_bytes(png.get(20..24)?.try_into().ok()?)))
    }
    let mut percent = scale.load(Relaxed);
    if percent == 0 {
        let probe = render(100, 100)?;
        percent = match size(&probe) {
            Some((x, y)) if x == y && (100..=500).contains(&x) => x,
            _ => 100,
        };
        scale.store(percent, Relaxed);
    }
    let dips = |px: u32| (u64::from(px) * 100).div_ceil(u64::from(percent)) as u32;
    let png = render(dips(w), dips(h))?;
    if let Some((x, y)) = size(&png) {
        // A monitor or display setting changed while a document was open.
        if x.abs_diff(w) > 5 || y.abs_diff(h) > 5 { scale.store(0, Relaxed); }
        if percent > 100 && (x < w || y < h) {
            scale.store(0, Relaxed);
            drop(png);
            return render(w, h);
        }
    }
    Ok(png)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_raster_keeps_resolution_without_rendering_a_second_full_frame() {
        use std::sync::atomic::AtomicU32;
        let cached = AtomicU32::new(0);
        let mut draws = Vec::new();
        let mut run = |percent: u32, width: u32, height: u32| {
            scaled_page(&cached, width, height, |w, h| {
                draws.push((w, h));
                let px = |value: u32| (value * percent + 50) / 100;
                let mut data = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
                data.extend_from_slice(&px(w).to_be_bytes());
                data.extend_from_slice(&px(h).to_be_bytes());
                Ok::<_, ()>(data)
            }).unwrap()
        };
        let raw = run(180, 1653, 2339);
        assert_eq!(u32::from_be_bytes(raw[16..20].try_into().unwrap()), 1654);
        assert_eq!(u32::from_be_bytes(raw[20..24].try_into().unwrap()), 2340);
        run(180, 2339, 1653);
        run(100, 900, 1200);
        run(100, 800, 1000);
        assert_eq!(draws, [(100, 100), (919, 1300), (1300, 919), (500, 667),
                           (900, 1200), (100, 100), (800, 1000)]);
    }

    #[test]
    fn pdf_raster_falls_back_for_unknown_encodings_and_propagates_failures() {
        let scale = std::sync::atomic::AtomicU32::new(0);
        let fallback = scaled_page(&scale, 27, 14, |w, h| Ok::<_, ()>(vec![w as u8, h as u8]));
        assert_eq!(fallback, Ok(vec![27, 14]));
        assert_eq!(scaled_page(&scale, 200, 240, |_, _| Err(42)), Err(42));
    }

    #[test]
    fn streamed_objects_have_exact_cross_references_and_reject_truncated_images() {
        let page = |jpeg| OutPage { jpeg, pt_w: 595., pt_h: 842., px_w: 2, px_h: 3 };
        let jpeg = &[0xff, 0xd8, 10, 0x20, 0xff, 0xd9][..];
        let mut data = Vec::new();
        write_image_pdf(&mut data, &[page(jpeg), page(jpeg)]).unwrap();
        let trailer = String::from_utf8_lossy(&data);
        let xref: usize = trailer.split("startxref\n").nth(1).unwrap().lines().next().unwrap().parse().unwrap();
        let table = std::str::from_utf8(&data[xref..]).unwrap();
        assert!(table.starts_with("xref\n0 9\n"));
        for (i, row) in table.lines().skip(3).take(8).enumerate() {
            let offset = row[..10].parse::<usize>().unwrap();
            assert!(data[offset..].starts_with(format!("{} 0 obj\n", i + 1).as_bytes()));
        }
        assert!(write_image_pdf(Vec::new(), &[]).is_err());
        assert!(write_image_pdf(Vec::new(), &[page(jpeg), page(&jpeg[..4])]).is_err());
    }
}

#[cfg(windows)]
mod imp {
    use super::{Opened, PageSize};
    use std::collections::HashMap;
    use std::sync::Mutex;
    use windows::core::HSTRING;
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Storage::StorageFile;
    use windows::Storage::Streams::{Buffer, DataReader, InMemoryRandomAccessStream, InputStreamOptions};
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

    static DOCS: Mutex<Option<HashMap<u32, PdfDocument>>> = Mutex::new(None);
    static NEXT: Mutex<u32> = Mutex::new(1);

    fn init() {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
    }

    /// "PASSWORD" when the file needs a (different) password.
    pub fn open(path: &str, password: Option<&str>) -> Result<Opened, String> {
        init();
        let run = || -> windows::core::Result<PdfDocument> {
            let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.join()?;
            match password {
                Some(p) => PdfDocument::LoadFromFileWithPasswordAsync(&file, &HSTRING::from(p))?.join(),
                None => PdfDocument::LoadFromFileAsync(&file)?.join(),
            }
        };
        let doc = run().map_err(|e| {
            // ERROR_WRONG_PASSWORD / ERROR_ENCRYPTION_FAILED-style codes all mean "ask for a password".
            let code = e.code().0 as u32;
            if code == 0x8007052B || code == 0x80070056 || e.message().to_lowercase().contains("password") {
                "PASSWORD".to_string()
            } else {
                format!("无法打开 PDF：{}", e.message())
            }
        })?;
        let count = doc.PageCount().map_err(|e| e.message())?;
        let mut pages = Vec::with_capacity(count as usize);
        for i in 0..count {
            // Close each page object right away: Windows keeps its resources until then.
            let s = doc
                .GetPage(i)
                .and_then(|p| {
                    let size = p.Size();
                    let _ = p.Close();
                    size
                })
                .map_err(|e| e.message())?;
            pages.push(PageSize { w: s.Width, h: s.Height });
        }
        let id = {
            let mut n = NEXT.lock().unwrap();
            *n += 1;
            *n
        };
        DOCS.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, doc);
        Ok(Opened { id, pages })
    }

    /// Return a PNG at full resolution. WebView2 handles the last sub-DIP of rounding.
    pub fn render(id: u32, index: u32, w: u32, h: u32) -> Result<Vec<u8>, String> {
        init();
        let doc = DOCS.lock().unwrap().as_ref().and_then(|m| m.get(&id).cloned()).ok_or("PDF 已关闭")?;
        static SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let page = doc.GetPage(index).map_err(|e| e.message())?;
        let result = super::scaled_page(&SCALE, w, h, |w, h| -> windows::core::Result<Vec<u8>> {
            let opts = PdfPageRenderOptions::new()?;
            opts.SetIsIgnoringHighContrast(true)?;
            opts.SetDestinationWidth(w)?;
            opts.SetDestinationHeight(h)?;
            opts.SetBackgroundColor(windows::UI::Color { A: 255, R: 255, G: 255, B: 255 })?;
            let stream = InMemoryRandomAccessStream::new()?;
            page.RenderWithOptionsToStreamAsync(&stream, &opts)?.join()?;
            let size = stream.Size()? as u32;
            let input = stream.GetInputStreamAt(0)?;
            let buf = Buffer::Create(size)?;
            let got = input.ReadAsync(&buf, size, InputStreamOptions::None)?.join()?;
            let mut bytes = vec![0u8; got.Length()? as usize];
            DataReader::FromBuffer(&got)?.ReadBytes(&mut bytes)?;
            let _ = stream.Close();
            Ok(bytes)
        });
        let _ = page.Close();
        result.map_err(|e| format!("渲染第 {} 页失败：{}", index + 1, e.message()))
    }

    pub fn close(id: u32) {
        if let Some(m) = DOCS.lock().unwrap().as_mut() {
            m.remove(&id);
        }
    }

    /// Every open document, e.g. when the window that used them is gone.
    pub fn close_all() {
        *DOCS.lock().unwrap() = None;
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Opened;
    pub fn open(_: &str, _: Option<&str>) -> Result<Opened, String> {
        Err("这个平台暂不支持 PDF".into())
    }
    pub fn render(_: u32, _: u32, _: u32, _: u32) -> Result<Vec<u8>, String> {
        Err("这个平台暂不支持 PDF".into())
    }
    pub fn close(_: u32) {}
    pub fn close_all() {}
}

pub use imp::{close, close_all, open, render};
