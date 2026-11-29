use std::time::{Duration, Instant};

use flexaudio_os_windows::list_output_devices;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    eCommunications, eConsole, eRender, ERole, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED, STGM_READ,
};

const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// 一个渲染端点。`native_id` 同时是 flexaudio 的 `device_id` 可接受的形式。
#[derive(Debug, Clone)]
pub(super) struct RenderEndpoint {
    pub(super) native_id: String,
    pub(super) name: String,
}

#[derive(Debug, Clone, Default)]
pub(super) struct DefaultRenderEndpoints {
    pub(super) console: Option<RenderEndpoint>,
    pub(super) communications: Option<RenderEndpoint>,
}

/// 在当前线程初始化 COM，`Drop` 时只清理自己成功初始化的那一次。
/// `RPC_E_CHANGED_MODE` 说明该线程已被其他组件以另一种套间初始化，直接复用。
struct ComGuard {
    uninit_on_drop: bool,
}

impl ComGuard {
    fn new() -> Self {
        let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        Self {
            uninit_on_drop: initialized,
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninit_on_drop {
            unsafe { CoUninitialize() };
        }
    }
}

/// 读取 Windows 的默认输出端点与默认通讯端点。
///
/// 通话软件（Teams / Zoom 等）把音频送到「默认通讯设备」，它可能与默认输出设备
/// 不是同一个端点；只采集默认输出会得到静音。
pub(super) fn default_render_endpoints() -> DefaultRenderEndpoints {
    let _com = ComGuard::new();
    unsafe { collect_default_render_endpoints() }
}

unsafe fn collect_default_render_endpoints() -> DefaultRenderEndpoints {
    let enumerator: IMMDeviceEnumerator =
        match CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) {
            Ok(value) => value,
            Err(_) => return DefaultRenderEndpoints::default(),
        };
    DefaultRenderEndpoints {
        console: default_endpoint(&enumerator, eConsole),
        communications: default_endpoint(&enumerator, eCommunications),
    }
}

unsafe fn default_endpoint(
    enumerator: &IMMDeviceEnumerator,
    role: ERole,
) -> Option<RenderEndpoint> {
    let device = enumerator.GetDefaultAudioEndpoint(eRender, role).ok()?;
    endpoint_info(&device)
}

unsafe fn endpoint_info(device: &IMMDevice) -> Option<RenderEndpoint> {
    let native = device.GetId().ok()?;
    if native.is_null() {
        return None;
    }
    let native_id = native.to_string().ok()?;
    CoTaskMemFree(Some(native.0.cast()));

    let name = match device.OpenPropertyStore(STGM_READ) {
        Ok(store) => match store.GetValue(&PKEY_Device_FriendlyName) {
            Ok(value) => value.to_string(),
            Err(_) => native_id.clone(),
        },
        Err(_) => native_id.clone(),
    };
    let name = name.trim();
    let name = if name.is_empty() {
        native_id.clone()
    } else {
        name.to_owned()
    };

    Some(RenderEndpoint { native_id, name })
}

pub(super) struct DefaultEndpointFollower {
    last: Option<String>,
    next_poll: Instant,
}

impl DefaultEndpointFollower {
    pub(super) fn new() -> Self {
        Self {
            last: default_output_id(),
            next_poll: Instant::now() + POLL_INTERVAL,
        }
    }

    pub(super) fn changed(&mut self) -> Option<String> {
        let now = Instant::now();
        if now < self.next_poll {
            return None;
        }
        self.next_poll = now + POLL_INTERVAL;

        let current = default_output_id()?;
        if let Some(last) = &self.last {
            return (last != &current).then_some(current);
        }
        self.last = Some(current);
        None
    }

    pub(super) fn accept(&mut self) {
        if let Some(id) = default_output_id() {
            self.last = Some(id);
        }
    }
}

fn default_output_id() -> Option<String> {
    list_output_devices()
        .ok()?
        .into_iter()
        .find(|device| device.is_default)
        .map(|device| device.id)
}
