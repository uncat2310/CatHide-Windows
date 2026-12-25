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

#[cfg(test)]
mod tests {
    use super::*;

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

    /// The page as a PNG of exactly w×h px (PNG beats BMP here: smaller and, measured, faster).
    pub fn render(id: u32, index: u32, w: u32, h: u32) -> Result<Vec<u8>, String> {
        init();
        let doc = DOCS.lock().unwrap().as_ref().and_then(|m| m.get(&id).cloned()).ok_or("PDF 已关闭")?;
        let run = || -> windows::core::Result<Vec<u8>> {
            let page = doc.GetPage(index)?;
            let opts = PdfPageRenderOptions::new()?;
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
            let _ = page.Close();
            let _ = stream.Close();
            Ok(bytes)
        };
        run().map_err(|e| format!("渲染第 {} 页失败：{}", index + 1, e.message()))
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
