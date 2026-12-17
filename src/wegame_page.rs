//! Recognize only the public page-switch label using Windows' local OCR.
//! No credentials, full-window captures, files, or network requests are used.
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};
use std::{mem::size_of, thread::sleep, time::Duration};
use windows::core::HRESULT;
use windows::Foundation::AsyncStatus;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::Win32::Foundation::{HANDLE, HWND, POINT, RPC_E_CHANGED_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GetForegroundWindow, WindowFromPoint, GA_ROOT};

type Result<T> = std::result::Result<T, String>;
const UNAVAILABLE: &str = "无法识别 WeGame 登录方式，请手动切到 QQ 账号密码登录后重试";

struct Apartment {
    initialized: bool,
}
impl Apartment {
    fn init_mta() -> Result<Self> {
        match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
            Ok(()) => Ok(Self { initialized: true }),
            Err(err) if is_changed_mode(err.code()) => Ok(Self { initialized: false }),
            Err(_) => Err(UNAVAILABLE.to_string()),
        }
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.initialized {
            unsafe { RoUninitialize(); }
        }
    }
}

fn is_changed_mode(code: HRESULT) -> bool {
    code == RPC_E_CHANGED_MODE
}
struct Capture { root: HWND, source: HDC, memory: HDC, bitmap: HBITMAP, old: HGDIOBJ }
impl Drop for Capture {
    fn drop(&mut self) { unsafe {
        if !self.old.is_invalid() { SelectObject(self.memory, self.old); }
        if !self.bitmap.is_invalid() { let _ = DeleteObject(self.bitmap); }
        if !self.memory.is_invalid() { let _ = DeleteDC(self.memory); }
        if !self.source.is_invalid() { ReleaseDC(self.root, self.source); }
    } }
}
fn matches_label(text: &str) -> bool {
    text.chars().filter(|ch| !ch.is_whitespace()).collect::<String>() == "QQ账号密码登录"
}

fn run_ocr_on_pixels(pixels: Vec<u8>, width: i32, height: i32, cancel: Arc<AtomicBool>) -> Result<String> {
    let _apartment = Apartment::init_mta()?;
    let languages = OcrEngine::AvailableRecognizerLanguages().map_err(|_| UNAVAILABLE.to_string())?;
    let language = (0..languages.Size().unwrap_or(0)).filter_map(|i| languages.GetAt(i).ok())
        .find(|language| language.LanguageTag().is_ok_and(|tag| tag.to_string().starts_with("zh")))
        .ok_or(UNAVAILABLE)?;
    let engine = OcrEngine::TryCreateFromLanguage(&language).map_err(|_| UNAVAILABLE.to_string())?;
    let writer = DataWriter::new().map_err(|_| UNAVAILABLE.to_string())?;
    writer.WriteBytes(&pixels).map_err(|_| UNAVAILABLE.to_string())?;
    let bitmap = SoftwareBitmap::CreateWithAlpha(BitmapPixelFormat::Bgra8, width, height, BitmapAlphaMode::Ignore)
        .map_err(|_| UNAVAILABLE.to_string())?;
    bitmap.CopyFromBuffer(&writer.DetachBuffer().map_err(|_| UNAVAILABLE.to_string())?).map_err(|_| UNAVAILABLE.to_string())?;
    let operation = engine.RecognizeAsync(&bitmap).map_err(|_| UNAVAILABLE.to_string())?;
    loop {
        if cancel.load(Ordering::Acquire) {
            let _ = operation.Cancel();
            return Err(UNAVAILABLE.into());
        }
        match operation.Status().map_err(|_| UNAVAILABLE.to_string())? {
            AsyncStatus::Completed => break,
            AsyncStatus::Started => sleep(Duration::from_millis(5)),
            _ => return Err(UNAVAILABLE.into()),
        }
    }
    let text = operation.GetResults().and_then(|result| result.Text()).map_err(|_| UNAVAILABLE.to_string())?;
    Ok(text.to_string())
}

pub fn has_password_login_link(root: HWND, width: i32, height: i32, check: impl FnMut() -> Result<()>) -> Result<bool> {
    Ok(matches_label(&password_login_link_text(root, width, height, check)?))
}
pub fn password_login_link_text(root: HWND, width: i32, height: i32, mut check: impl FnMut() -> Result<()>) -> Result<String> {
    check()?;
    let (output_width, output_height) = (900, 120);
    let mut origin = POINT { x: width * 330 / 960, y: height * 480 / 540 };
    if !unsafe { ClientToScreen(root, &mut origin).as_bool() } { return Err(UNAVAILABLE.into()); }
    let (source_width, source_height) = (width * 300 / 960, height * 40 / 540);
    for point in [origin, POINT { x: origin.x + source_width - 1, y: origin.y + source_height - 1 }] {
        if unsafe { GetForegroundWindow() } != root || unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) } != root { return Err(UNAVAILABLE.into()); }
    }
    let mut capture = Capture { root: HWND::default(), source: unsafe { GetDC(HWND::default()) }, memory: HDC::default(), bitmap: HBITMAP::default(), old: HGDIOBJ::default() };
    if capture.source.is_invalid() { return Err(UNAVAILABLE.into()); }
    capture.memory = unsafe { CreateCompatibleDC(capture.source) };
    if capture.memory.is_invalid() { return Err(UNAVAILABLE.into()); }
    let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: output_width, biHeight: -output_height, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
    let mut bits = std::ptr::null_mut();
    capture.bitmap = unsafe { CreateDIBSection(capture.source, &info, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0) }
        .map_err(|_| UNAVAILABLE.to_string())?;
    if bits.is_null() { return Err(UNAVAILABLE.into()); }
    capture.old = unsafe { SelectObject(capture.memory, capture.bitmap) };
    if capture.old.is_invalid() { return Err(UNAVAILABLE.into()); }
    // The supported 960x540 login profile keeps this strip below all fields and login buttons.
    check()?;
    if !unsafe { StretchBlt(capture.memory, 0, 0, output_width, output_height, capture.source,
        origin.x, origin.y, source_width, source_height, SRCCOPY) }.as_bool() { return Err(UNAVAILABLE.into()); }
    unsafe { let _ = GdiFlush(); }
    let raw = unsafe { std::slice::from_raw_parts_mut(bits.cast::<u8>(), (output_width * output_height * 4) as usize) };
    for pixel in raw.chunks_exact_mut(4) {
        let gray = ((u16::from(pixel[0]) + u16::from(pixel[1]) + u16::from(pixel[2])) / 3) as u8;
        pixel.copy_from_slice(&[gray, gray, gray, 255]);
    }
    let pixels = raw.to_vec();
    drop(capture);

    // 在独立短生命周期线程执行 WinRT OCR，彻底隔离 Tokio blocking 线程池中 ShellExecuteExW 遗留的 COM STA 套间。
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let (tx, rx) = mpsc::sync_channel(1);
    let handle = std::thread::Builder::new()
        .name("wegame-ocr".into())
        .spawn(move || {
            let _ = tx.send(run_ocr_on_pixels(pixels, output_width, output_height, worker_cancel));
        })
        .map_err(|_| UNAVAILABLE.to_string())?;

    loop {
        if let Err(error) = check() {
            cancel.store(true, Ordering::Release);
            return Err(error);
        }
        match rx.recv_timeout(Duration::from_millis(5)) {
            Ok(result) => {
                let _ = handle.join();
                return result;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let _ = handle.join();
                return Err(UNAVAILABLE.into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_full_password_page_switch_label_is_accepted() {
        assert!(matches_label("QQ 账号密码登录"));
        assert!(matches_label("QQ 账 号 密 码 登 录\n"));
        for other in ["登录", "快捷安全登录", "QQ 扫码登录", "微信登录", "", "加载中", "不是QQ账号密码登录"] { assert!(!matches_label(other)); }
    }
    #[test]
    fn changed_mode_hresult_is_recognized_and_mta_apartment_initializes_on_fresh_thread() {
        assert!(is_changed_mode(RPC_E_CHANGED_MODE));
        assert!(!is_changed_mode(HRESULT(0)));
        std::thread::spawn(|| {
            let apartment = Apartment::init_mta().unwrap();
            assert!(apartment.initialized);
        })
        .join()
        .unwrap();
    }
}
