use serde::{Deserialize, Serialize};
use typeshare::typeshare;

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OutputRoute {
    Headphones,
    Speakers,
    Unknown,
}

fn name_route(lower: &str) -> Option<OutputRoute> {
    const HEADPHONES: [&str; 8] = [
        "headphone",
        "headset",
        "earphone",
        "earbud",
        "airpods",
        "buds",
        "beats",
        "hearing aid",
    ];
    const SPEAKERS: [&str; 6] = ["speaker", "homepod", "soundbar", "display", "monitor", "tv"];
    if HEADPHONES.iter().any(|word| lower.contains(word)) {
        return Some(OutputRoute::Headphones);
    }
    if SPEAKERS.iter().any(|word| lower.contains(word)) {
        return Some(OutputRoute::Speakers);
    }
    None
}

pub fn classify_device_name(name: &str) -> OutputRoute {
    name_route(&name.to_lowercase()).unwrap_or(OutputRoute::Unknown)
}

pub fn classify_transport(code: [u8; 4], name: &str) -> OutputRoute {
    let lower = name.to_lowercase();
    if let Some(route) = name_route(&lower) {
        return route;
    }
    match &code {
        b"head" | b"blue" | b"airp" => OutputRoute::Headphones,
        b"bltn" | b"hdmi" | b"dprt" | b"spkr" | b"usb " => OutputRoute::Speakers,
        _ => OutputRoute::Unknown,
    }
}

pub fn current_output_route() -> OutputRoute {
    platform::current_output_route()
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::c_void;

    use core_foundation::base::TCFType;
    use core_foundation::string::{CFString, CFStringRef};

    use super::{classify_device_name, classify_transport, OutputRoute};

    #[repr(C)]
    struct PropertyAddress {
        selector: u32,
        scope: u32,
        element: u32,
    }

    const SYSTEM_OBJECT: u32 = 1;
    const SCOPE_GLOBAL: u32 = 0x676c_6f62;
    const ELEMENT_MAIN: u32 = 0;
    const DEFAULT_OUTPUT_DEVICE: u32 = 0x644f_7574;
    const TRANSPORT_TYPE: u32 = 0x7472_616e;
    const OBJECT_NAME: u32 = 0x6c6e_616d;

    #[link(name = "CoreAudio", kind = "framework")]
    extern "C" {
        fn AudioObjectGetPropertyData(
            object: u32,
            address: *const PropertyAddress,
            qualifier_size: u32,
            qualifier: *const c_void,
            data_size: *mut u32,
            data: *mut c_void,
        ) -> i32;
    }

    fn get_u32(object: u32, selector: u32, scope: u32) -> Option<u32> {
        let address = PropertyAddress {
            selector,
            scope,
            element: ELEMENT_MAIN,
        };
        let mut value = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            AudioObjectGetPropertyData(
                object,
                &address,
                0,
                std::ptr::null(),
                &mut size,
                (&mut value as *mut u32).cast::<c_void>(),
            )
        };
        (status == 0 && size as usize == std::mem::size_of::<u32>()).then_some(value)
    }

    fn get_name(object: u32) -> Option<String> {
        let address = PropertyAddress {
            selector: OBJECT_NAME,
            scope: SCOPE_GLOBAL,
            element: ELEMENT_MAIN,
        };
        let mut value: *mut c_void = std::ptr::null_mut();
        let mut size = std::mem::size_of::<*mut c_void>() as u32;
        let status = unsafe {
            AudioObjectGetPropertyData(
                object,
                &address,
                0,
                std::ptr::null(),
                &mut size,
                (&mut value as *mut *mut c_void).cast::<c_void>(),
            )
        };
        if status != 0 || value.is_null() {
            return None;
        }
        let string = unsafe { CFString::wrap_under_create_rule(value as CFStringRef) };
        Some(string.to_string())
    }

    pub fn current_output_route() -> OutputRoute {
        let Some(device) = get_u32(SYSTEM_OBJECT, DEFAULT_OUTPUT_DEVICE, SCOPE_GLOBAL) else {
            return OutputRoute::Unknown;
        };
        let name = get_name(device).unwrap_or_default();
        match get_u32(device, TRANSPORT_TYPE, SCOPE_GLOBAL) {
            Some(code) => classify_transport(code.to_be_bytes(), &name),
            None => classify_device_name(&name),
        }
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::{classify_device_name, OutputRoute};

    pub fn current_output_route() -> OutputRoute {
        let endpoints = super::super::windows_endpoint::default_render_endpoints();
        match endpoints.console {
            Some(endpoint) => classify_device_name(&endpoint.name),
            None => OutputRoute::Unknown,
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::process::Command;

    use super::{classify_device_name, OutputRoute};

    pub fn current_output_route() -> OutputRoute {
        let Ok(sink) = Command::new("pactl").args(["get-default-sink"]).output() else {
            return OutputRoute::Unknown;
        };
        let sink = String::from_utf8_lossy(&sink.stdout).trim().to_owned();
        if sink.is_empty() {
            return OutputRoute::Unknown;
        }
        let Ok(list) = Command::new("pactl").args(["list", "sinks"]).output() else {
            return OutputRoute::Unknown;
        };
        let text = String::from_utf8_lossy(&list.stdout);
        let needle = format!("Name: {sink}");
        let block = text
            .split("\n\n")
            .find(|block| block.lines().any(|line| line.trim() == needle));
        let Some(block) = block else {
            return OutputRoute::Unknown;
        };
        for line in block.lines() {
            let lowered = line.to_lowercase();
            if lowered.contains("active port:") || lowered.contains("description:") {
                let route = classify_device_name(&lowered);
                if route != OutputRoute::Unknown {
                    return route;
                }
            }
        }
        OutputRoute::Unknown
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
mod platform {
    use super::OutputRoute;

    pub fn current_output_route() -> OutputRoute {
        OutputRoute::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_code_maps_builtin_and_headphones() {
        assert_eq!(
            classify_transport(*b"head", "MacBook Pro"),
            OutputRoute::Headphones
        );
        assert_eq!(
            classify_transport(*b"bltn", "MacBook Pro"),
            OutputRoute::Speakers
        );
        assert_eq!(
            classify_transport(*b"hdmi", "DELL U2720Q"),
            OutputRoute::Speakers
        );
        assert_eq!(
            classify_transport(*b"blue", "AirPods Pro"),
            OutputRoute::Headphones
        );
        assert_eq!(
            classify_transport(*b"virt", "ZoomAudioDevice"),
            OutputRoute::Unknown
        );
    }

    #[test]
    fn device_name_overrides_ambiguous_transport() {
        assert_eq!(
            classify_transport(*b"blue", "JBL Flip Speaker"),
            OutputRoute::Speakers
        );
        assert_eq!(
            classify_transport(*b"usb ", "USB Headset"),
            OutputRoute::Headphones
        );
        assert_eq!(
            classify_transport(*b"usb ", "USB Audio DAC"),
            OutputRoute::Speakers
        );
        assert_eq!(
            classify_device_name("External Headphones"),
            OutputRoute::Headphones
        );
        assert_eq!(classify_device_name("Living Room"), OutputRoute::Unknown);
    }
}
