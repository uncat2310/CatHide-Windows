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

/// A PDF whose pages each show one full-page JPEG.
pub fn write_image_pdf(pages: &[OutPage]) -> Vec<u8> {
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets: Vec<usize> = Vec::new();
    // Objects: 1 catalog, 2 page tree, then per page: page, content, image.
    let n = pages.len();
    let obj = |out: &mut Vec<u8>, offsets: &mut Vec<usize>, body: &[u8]| {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", offsets.len()).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    };
    obj(&mut out, &mut offsets, b"<< /Type /Catalog /Pages 2 0 R >>");
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + i * 3)).collect();
    obj(&mut out, &mut offsets, format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")).as_bytes());
    for (i, p) in pages.iter().enumerate() {
        let (page, content, image) = (3 + i * 3, 4 + i * 3, 5 + i * 3);
        debug_assert_eq!(offsets.len() + 1, page);
        obj(
            &mut out,
            &mut offsets,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w:.2} {h:.2}] /Resources << /XObject << /Im0 {image} 0 R >> >> /Contents {content} 0 R >>",
                w = p.pt_w,
                h = p.pt_h
            )
            .as_bytes(),
        );
        let draw = format!("q {w:.2} 0 0 {h:.2} 0 0 cm /Im0 Do Q", w = p.pt_w, h = p.pt_h);
        obj(&mut out, &mut offsets, format!("<< /Length {} >>\nstream\n{draw}\nendstream", draw.len()).as_bytes());
        let mut img = format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
            p.px_w,
            p.px_h,
            p.jpeg.len()
        )
        .into_bytes();
        img.extend_from_slice(p.jpeg);
        img.extend_from_slice(b"\nendstream");
        obj(&mut out, &mut offsets, &img);
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
    for o in &offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1).as_bytes());
    out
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
