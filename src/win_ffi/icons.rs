//! Window icons made from a picture.

use super::*;

pub fn create_hicon_from_rgba(
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};

    let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    if rgba.len() < expected || width == 0 || height == 0 {
        return None;
    }

    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(hbm_color) = CreateDIBSection(HDC::default(), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            return None;
        };
        if bits.is_null() {
            let _ = DeleteObject(HGDIOBJ(hbm_color.0));
            return None;
        }

        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, expected);
        for (src_px, dst_px) in rgba[..expected]
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst.as_chunks_mut::<4>().0)
        {
            dst_px[0] = src_px[2];
            dst_px[1] = src_px[1];
            dst_px[2] = src_px[0];
            dst_px[3] = src_px[3];
        }

        let mask_stride = (width as usize).div_ceil(16) * 2;
        let mask = vec![0_u8; mask_stride * height as usize];
        let hbm_mask = CreateBitmap(
            width as i32,
            height as i32,
            1,
            1,
            Some(mask.as_ptr().cast()),
        );
        if hbm_mask.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(hbm_color.0));
            return None;
        }

        let info = ICONINFO {
            fIcon: TRUE,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let icon = CreateIconIndirect(&info).ok();
        let _ = DeleteObject(HGDIOBJ(hbm_color.0));
        let _ = DeleteObject(HGDIOBJ(hbm_mask.0));
        icon
    }
}

pub fn destroy_hicon(icon: windows::Win32::UI::WindowsAndMessaging::HICON) {
    if !icon.is_invalid() {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(icon);
        }
    }
}

/// Gives our window its icon, from RGBA pictures for the title bar and for the
/// taskbar. False while there is no window yet. The icons stay until the
/// program ends, so this is for once.
pub fn set_window_icon(small: &[u8], small_px: u32, big: &[u8], big_px: u32) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, SetClassLongPtrW, GCLP_HICON, GCLP_HICONSM, ICON_BIG, ICON_SMALL, WM_SETICON,
    };
    let Some(window) = find_own_main_hwnd() else { return false };
    let small = create_hicon_from_rgba(small, small_px, small_px);
    let big = create_hicon_from_rgba(big, big_px, big_px);
    for (icon, class, kind) in [(small, GCLP_HICONSM, ICON_SMALL), (big, GCLP_HICON, ICON_BIG)] {
        let Some(icon) = icon else { continue };
        unsafe {
            SetClassLongPtrW(window, class, icon.0 as isize);
            SendMessageW(window, WM_SETICON, WPARAM(kind as usize), LPARAM(icon.0 as isize));
        }
    }
    true
}
