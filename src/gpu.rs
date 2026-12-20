//! Graphics devices. Capture, playback and encoding each have one of their own,
//! so that none waits for another.

use windows::core::{Interface, Result};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIDevice};
use windows::Win32::Media::MediaFoundation::{IMFDXGIDeviceManager, MFCreateDXGIDeviceManager};

/// The makers of graphics cards, by their number.
pub const NVIDIA: u32 = 0x10DE;
pub const AMD: u32 = 0x1002;
pub const INTEL: u32 = 0x8086;

/// A device on this card, or on the main one.
pub fn create_device(card: Option<&IDXGIAdapter>) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut device, mut context) = (None, None);
    // SAFETY: COM calls with checked results.
    unsafe {
        D3D11CreateDevice(
            card,
            if card.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE },
            None,
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
    }
    let (device, context): (ID3D11Device, ID3D11DeviceContext) = (device.ok_or(E_FAIL)?, context.ok_or(E_FAIL)?);
    use_from_any_thread(&device);
    Ok((device, context))
}

/// Media Foundation decodes and encodes on threads of its own.
pub fn use_from_any_thread(device: &ID3D11Device) {
    if let Ok(shared) = device.cast::<ID3D11Multithread>() {
        let _ = unsafe { shared.SetMultithreadProtected(true) };
    }
}

/// The maker of the card a device is on; 0 if unknown.
pub fn vendor_of(device: &ID3D11Device) -> u32 {
    let card = device.cast::<IDXGIDevice>().and_then(|d| unsafe { d.GetAdapter()?.GetDesc() });
    card.map_or(0, |c| c.VendorId)
}

/// Lets Media Foundation use the device.
pub fn share_with_media_foundation(device: &ID3D11Device) -> Result<IMFDXGIDeviceManager> {
    let (mut token, mut manager) = (0, None);
    // SAFETY: COM calls with checked results.
    unsafe {
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager: IMFDXGIDeviceManager = manager.ok_or(E_FAIL)?;
        manager.ResetDevice(device, token)?;
        Ok(manager)
    }
}
