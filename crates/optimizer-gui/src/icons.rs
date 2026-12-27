//! Read the large icon resource from a local executable without running it.
#![allow(unsafe_code)]
use windows::{
    core::HSTRING,
    Win32::{
        Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, SelectObject,
            BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
        },
        UI::{
            Shell::ExtractIconExW,
            WindowsAndMessaging::{DestroyIcon, DrawIconEx, DI_NORMAL, HICON},
        },
    },
};

pub fn pixels(path: &str) -> Option<Vec<u32>> {
    if path.contains('\0') {
        return None;
    }
    if path.as_bytes().get(1..3) != Some(b":\\") || !path.to_ascii_lowercase().ends_with(".exe") {
        return None;
    }
    let mut icon = HICON::default();
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: 32,
            biHeight: -32,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: One icon slot is supplied. The DC, bitmap and icon stay on this thread.
    // Copy the flushed, top-down 32x32 BGRA buffer before deselecting and freeing it.
    unsafe {
        if ExtractIconExW(&HSTRING::from(path), 0, Some(&mut icon), None, 1) != 1
            || icon.is_invalid()
        {
            return None;
        }
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let mut output = None;
        if !dc.is_invalid() {
            if let Ok(bitmap) = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                let prev = SelectObject(dc, bitmap);
                if !prev.is_invalid() && !bits.is_null() {
                    std::ptr::write_bytes(bits.cast::<u32>(), 0, 1024);
                    if DrawIconEx(dc, 0, 0, icon, 32, 32, 0, None, DI_NORMAL).is_ok()
                        && GdiFlush().as_bool()
                    {
                        let pixels = std::slice::from_raw_parts(bits.cast::<u32>(), 1024);
                        if pixels.iter().any(|p| p >> 24 != 0) {
                            output = Some(pixels.to_vec());
                        }
                    }
                    SelectObject(dc, prev);
                }
                let _ = DeleteObject(bitmap);
            }
            let _ = DeleteDC(dc);
        }
        let _ = DestroyIcon(icon);
        output
    }
}
