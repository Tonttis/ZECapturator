//! Speakers and microphones: their names for the settings, and finding the
//! chosen one again.

use windows::core::{BSTR, GUID};
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eMultimedia, eRender, EDataFlow, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;

use crate::mf::Com;

pub const DEFAULT_OUTPUT: &str = "Default System Output";
pub const DEFAULT_INPUT: &str = "Default Input Device";

const FRIENDLY_NAME: PROPERTYKEY =
    PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };

/// Which way the sound goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Way {
    Out,
    In,
}

impl Way {
    fn flow(self) -> EDataFlow {
        if self == Way::Out { eRender } else { eCapture }
    }

    fn default_name(self) -> &'static str {
        if self == Way::Out { DEFAULT_OUTPUT } else { DEFAULT_INPUT }
    }
}

/// Names for the settings, "default" first.
pub fn enumerate_output_devices() -> Vec<String> {
    names(Way::Out)
}

pub fn enumerate_input_devices() -> Vec<String> {
    names(Way::In)
}

fn names(way: Way) -> Vec<String> {
    let mut out = vec![way.default_name().to_owned()];
    for name in with_enumerator(|e| Some(list(e, way))).unwrap_or_default().into_iter().map(|(_, n)| n) {
        if !name.is_empty() && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// The full name of a device whose name was saved shortened: earlier versions
/// knew only the first 31 letters.
pub fn full_name(devices: &[String], saved: &str) -> Option<String> {
    let full = |d: &&String| d.len() > saved.len() && d.starts_with(saved);
    if saved.len() < 20 || devices.iter().any(|d| d == saved) {
        return None;
    }
    devices.iter().find(full).cloned()
}

pub(super) fn with_enumerator<T>(run: impl FnOnce(&IMMDeviceEnumerator) -> Option<T>) -> Option<T> {
    let _com = Com::start();
    // SAFETY: COM runs on this thread until after `run`.
    let e: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()?;
    run(&e)
}

fn list(e: &IMMDeviceEnumerator, way: Way) -> Vec<(IMMDevice, String)> {
    // SAFETY: plain calls into Windows, here and below.
    unsafe {
        let Ok(devices) = e.EnumAudioEndpoints(way.flow(), DEVICE_STATE_ACTIVE) else { return Vec::new() };
        (0..devices.GetCount().unwrap_or(0))
            .filter_map(|i| devices.Item(i).ok())
            .map(|d| {
                let name = name_of(&d);
                (d, name)
            })
            .collect()
    }
}

unsafe fn name_of(device: &IMMDevice) -> String {
    device
        .OpenPropertyStore(STGM_READ)
        .and_then(|store| store.GetValue(&FRIENDLY_NAME))
        .and_then(|v| BSTR::try_from(&v))
        .map(|s| s.to_string())
        .unwrap_or_default()
}

pub(super) fn id_of(device: &IMMDevice) -> Option<String> {
    unsafe {
        let id = device.GetId().ok()?;
        let s = id.to_string().ok();
        CoTaskMemFree(Some(id.0.cast()));
        s
    }
}

/// The device to use now: the chosen one, or Windows' default when that is
/// unplugged or none was chosen.
pub(super) fn find(e: &IMMDeviceEnumerator, way: Way, chosen: &str) -> Option<IMMDevice> {
    let chosen = chosen.trim();
    if !chosen.is_empty() && !chosen.eq_ignore_ascii_case(way.default_name()) {
        let devices = list(e, way);
        let names: Vec<&str> = devices.iter().map(|(_, n)| n.as_str()).collect();
        if let Some(i) = best_match(&names, chosen) {
            return devices.into_iter().nth(i).map(|(d, _)| d);
        }
    }
    let roles = if way == Way::Out {
        [eConsole, eMultimedia, eCommunications]
    } else {
        [eMultimedia, eCommunications, eConsole]
    };
    roles.into_iter().find_map(|r| unsafe { e.GetDefaultAudioEndpoint(way.flow(), r) }.ok())
}

/// `find`, but only which one it is.
pub(super) fn wanted(way: Way, chosen: &str) -> Option<String> {
    with_enumerator(|e| id_of(&find(e, way, chosen)?))
}

/// The default output of each role — console, multimedia, communications — by
/// name and id. They can be different devices; diagnostics and the record need
/// to see that.
#[cfg(test)]
pub(super) fn role_defaults() -> Vec<(String, String)> {
    with_enumerator(|e| unsafe {
        let roles = [eConsole, eMultimedia, eCommunications];
        Some(
            roles
                .iter()
                .filter_map(|r| e.GetDefaultAudioEndpoint(eRender, *r).ok())
                .map(|d| (name_of(&d), id_of(&d).unwrap_or_default()))
                .collect::<Vec<(String, String)>>(),
        )
    })
    .unwrap_or_default()
}

/// Every output by name and id.
#[cfg(test)]
pub(super) fn outputs() -> Vec<(String, String)> {
    with_enumerator(|e| {
        Some(
            list(e, Way::Out)
                .into_iter()
                .map(|(d, name)| (name, id_of(&d).unwrap_or_default()))
                .collect::<Vec<(String, String)>>(),
        )
    })
    .unwrap_or_default()
}

/// The device with exactly this id, when it is still there. Sound can move to
/// another endpoint while we hold the old one; this is how we follow it.
pub(super) fn find_by_id(e: &IMMDeviceEnumerator, way: Way, id: &str) -> Option<IMMDevice> {
    let id = id.trim();
    if id.is_empty() {
        return None;
    }
    list(e, way).into_iter().find(|(d, _)| id_of(d).is_some_and(|d| d == id)).map(|(d, _)| d)
}

fn best_match(names: &[&str], chosen: &str) -> Option<usize> {
    let chosen = chosen.to_lowercase();
    let names: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
    let find = |fits: &dyn Fn(&String) -> bool| names.iter().position(|n| !n.is_empty() && fits(n));
    find(&|n| *n == chosen)
        .or_else(|| find(&|n| n.starts_with(&chosen)))
        .or_else(|| find(&|n| n.contains(&chosen) || chosen.contains(n.as_str())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_are_found_by_old_short_names() {
        let names = ["Headset (2- Wireless Controller)", "Headset", "Speakers (Realtek High Definition Audio)"];
        assert_eq!(best_match(&names, "headset"), Some(1));
        assert_eq!(best_match(&names, "Speakers (Realtek High Definiti"), Some(2));
        assert_eq!(best_match(&names, "Monitor"), None);

        let names = names.map(str::to_owned);
        assert_eq!(full_name(&names, "Speakers (Realtek High Definiti").as_ref(), Some(&names[2]));
        assert_eq!(full_name(&names, "Headset"), None);
        assert_eq!(full_name(&names, DEFAULT_OUTPUT), None);
    }
}
