use base64::{Engine, engine::general_purpose::STANDARD};
use std::ptr::null_mut;
use windows_sys::Win32::{
    Graphics::Gdi::*,
    Storage::FileSystem::GetDriveTypeW,
    UI::{Shell::ExtractIconExW, WindowsAndMessaging::*},
};

pub(super) fn load(path: &str) -> Option<String> {
    let file: Vec<u16> = path.encode_utf16().chain([0]).collect();
    if file.len() < 5
        || file[1] != 58
        || file[2] != 92
        || unsafe { GetDriveTypeW([file[0], 58, 92, 0].as_ptr()) } != 3
    {
        return None;
    }
    let mut icon = null_mut();
    let mut pixels = [0u8; 32 * 32 * 4];
    unsafe {
        if ExtractIconExW(file.as_ptr(), 0, &mut icon, null_mut(), 1) != 1 || icon.is_null() {
            return None;
        }
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            DestroyIcon(icon);
            return None;
        }
        let mut bits = null_mut();
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = 32;
        info.bmiHeader.biHeight = -32;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !bmp.is_null() {
            let old = SelectObject(dc, bmp);
            if !old.is_null() && !bits.is_null() {
                bits.cast::<u8>().write_bytes(0, pixels.len());
                if DrawIconEx(dc, 0, 0, icon, 32, 32, 0, null_mut(), DI_NORMAL) != 0 {
                    GdiFlush();
                    std::ptr::copy_nonoverlapping(
                        bits.cast::<u8>(),
                        pixels.as_mut_ptr(),
                        pixels.len(),
                    );
                }
                SelectObject(dc, old);
            }
            DeleteObject(bmp);
        }
        DeleteDC(dc);
        DestroyIcon(icon);
    }
    if pixels.chunks_exact(4).all(|p| p[3] == 0) {
        return None;
    }
    for p in pixels.chunks_exact_mut(4) {
        p.swap(0, 2);
        let a = p[3] as u16;
        if a > 0 {
            for x in &mut p[..3] {
                *x = ((*x as u16 * 255 / a).min(255)) as u8;
            }
        }
    }
    let mut bytes = Vec::new();
    let mut enc = png::Encoder::new(&mut bytes, 32, 32);
    enc.set_color(png::ColorType::Rgba);
    enc.write_header().ok()?.write_image_data(&pixels).ok()?;
    Some(format!("data:image/png;base64,{}", STANDARD.encode(bytes)))
}
