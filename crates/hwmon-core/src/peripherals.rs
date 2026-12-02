use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::time::{Duration, Instant};

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    DIGCF_ALLCLASSES, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA,
    SP_DEVICE_INTERFACE_DETAIL_DATA_W, SP_DEVINFO_DATA, SetupDiDestroyDeviceInfoList,
    SetupDiEnumDeviceInfo, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInstanceIdW, SetupDiGetDeviceInterfaceDetailW, SetupDiGetDevicePropertyW,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    HIDD_ATTRIBUTES, HIDP_CAPS, HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetHidGuid,
    HidD_GetManufacturerString, HidD_GetPreparsedData, HidD_GetProductString, HidP_GetCaps,
    PHIDP_PREPARSED_DATA,
};
use windows::Win32::Devices::Properties::{
    DEVPROP_TYPE_BYTE, DEVPROP_TYPE_GUID, DEVPROP_TYPE_STRING, DEVPROP_TYPE_UINT32, DEVPROPTYPE,
    DEVPKEY_Device_Class, DEVPKEY_Device_ContainerId, DEVPKEY_Device_DeviceDesc,
    DEVPKEY_Device_EnumeratorName, DEVPKEY_Device_FriendlyName, DEVPKEY_Device_Manufacturer,
};
use windows::Win32::Foundation::{
    CloseHandle, DEVPROPKEY, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING, ReadFile, WriteFile,
};
use windows::Win32::System::IO::{CancelIo, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{GUID, PCWSTR};

/// Windows PnP battery level property key (`DEVPKEY_Device_BatteryPlusCharging`).
const DEVPKEY_BT_BATTERY: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_values(
        0x104EA319,
        0x6EE2,
        0x4701,
        [0xBD, 0x47, 0x8D, 0xDB, 0xF4, 0x25, 0xBB, 0xE5],
    ),
    pid: 2,
};

/// Standard PCI-SIG / USB-IF vendor ID for ASUSTeK vendor HID receiver protocol.
const VENDOR_ID_ASUS: u16 = 0x0B05;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeripheralKind {
    Mouse,
    Keyboard,
    Headset,
    Microphone,
    RgbController,
    Other,
}

impl PeripheralKind {
    pub fn label(self, is_english: bool) -> &'static str {
        match self {
            Self::Mouse => if is_english { "Mouse" } else { "Мышь" },
            Self::Keyboard => if is_english { "Keyboard" } else { "Клавиатура" },
            Self::Headset => if is_english { "Headphones / Headset" } else { "Наушники / Гарнитура" },
            Self::Microphone => if is_english { "Microphone" } else { "Микрофон" },
            Self::RgbController => if is_english { "RGB Controller" } else { "RGB-контроллер" },
            Self::Other => if is_english { "Device" } else { "Устройство" },
        }
    }

    pub fn primary_sensor_id(self) -> &'static str {
        match self {
            Self::Mouse => "periph.mouse.battery",
            Self::Keyboard => "periph.keyboard.battery",
            Self::Headset => "periph.headset.battery",
            Self::Microphone => "periph.mic.battery",
            Self::RgbController => "periph.rgb.state",
            Self::Other => "periph.other.battery",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionTransport {
    Cable,
    Bluetooth,
    Radio24Ghz,
}

impl ConnectionTransport {
    pub fn label(self, is_english: bool) -> &'static str {
        match self {
            Self::Cable => if is_english { "Cable (USB)" } else { "Кабель (USB)" },
            Self::Bluetooth => "Bluetooth",
            Self::Radio24Ghz => if is_english { "2.4 GHz Radio" } else { "Радиоканал 2.4 ГГц" },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportPreference {
    Auto,
    Cable,
    Bluetooth,
    Radio24Ghz,
}

impl TransportPreference {
    pub fn label(self, is_english: bool) -> &'static str {
        match self {
            Self::Auto => if is_english { "Auto" } else { "Авто" },
            Self::Cable => if is_english { "Cable" } else { "Кабель" },
            Self::Bluetooth => "Bluetooth",
            Self::Radio24Ghz => if is_english { "2.4 GHz" } else { "2.4 ГГц" },
        }
    }

    pub fn resolve(self, auto: ConnectionTransport) -> ConnectionTransport {
        match self {
            Self::Auto => auto,
            Self::Cable => ConnectionTransport::Cable,
            Self::Bluetooth => ConnectionTransport::Bluetooth,
            Self::Radio24Ghz => ConnectionTransport::Radio24Ghz,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilitySupport {
    Supported,
    Conditional,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceCapability {
    pub support: CapabilitySupport,
    pub label_ru: String,
    pub label_en: String,
    pub detail_ru: String,
    pub detail_en: String,
}

impl DeviceCapability {
    pub fn label(&self, is_english: bool) -> &str {
        if is_english { &self.label_en } else { &self.label_ru }
    }

    pub fn detail(&self, is_english: bool) -> &str {
        if is_english { &self.detail_en } else { &self.detail_ru }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeripheralBattery {
    pub percent: Option<u8>,
    pub charging: bool,
    pub standby: bool,
    pub source_ru: &'static str,
    pub source_en: &'static str,
}

#[derive(Debug, Clone)]
pub struct PeripheralDevice {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub vid: u16,
    pub pid: u16,
    pub kind: PeripheralKind,
    pub auto_transport: ConnectionTransport,
    pub transport_pref: TransportPreference,
    pub effective_transport: ConnectionTransport,
    pub has_vendor_hid_battery: bool,
    pub battery: Option<PeripheralBattery>,
    pub capabilities: Vec<DeviceCapability>,
    pub tray_sensor_id: String,
    pub supports_tray_battery: bool,
}

#[derive(Debug, Clone)]
struct RawPnpNode {
    instance_id: String,
    class_name: String,
    friendly_name: String,
    desc: String,
    enumerator: String,
    manufacturer: String,
    container_id: String,
    bt_battery: Option<u8>,
    vid: Option<u16>,
    pid: Option<u16>,
}

#[derive(Debug, Clone)]
struct HidEndpoint {
    path: String,
    vid: u16,
    pid: u16,
    usage_page: u16,
    usage: u16,
    product_name: String,
    manufacturer: String,
    output_len: u16,
}

pub struct PeripheralMonitor {
    last_scan: Option<Instant>,
    last_battery_poll: Option<Instant>,
    overrides: HashMap<String, TransportPreference>,
    hid_endpoints: Vec<HidEndpoint>,
    cached_devices: Vec<PeripheralDevice>,
}

impl PeripheralMonitor {
    pub fn new() -> Self {
        Self {
            last_scan: None,
            last_battery_poll: None,
            overrides: HashMap::new(),
            hid_endpoints: Vec::new(),
            cached_devices: Vec::new(),
        }
    }

    pub fn set_transport_overrides(&mut self, map: HashMap<String, TransportPreference>) {
        if self.overrides != map {
            self.overrides = map;
            self.apply_overrides_and_rebuild_caps();
        }
    }

    pub fn devices(&self) -> &[PeripheralDevice] {
        &self.cached_devices
    }

    pub fn force_refresh(&mut self) -> &[PeripheralDevice] {
        self.last_scan = None;
        self.last_battery_poll = None;
        self.poll()
    }

    pub fn poll(&mut self) -> &[PeripheralDevice] {
        let need_rescan = self
            .last_scan
            .map(|t| t.elapsed() >= Duration::from_secs(6))
            .unwrap_or(true);
        if need_rescan {
            self.rescan_hardware();
            self.last_scan = Some(Instant::now());
        }

        let need_battery = self
            .last_battery_poll
            .map(|t| t.elapsed() >= Duration::from_secs(3))
            .unwrap_or(true);
        if need_battery {
            self.poll_hid_batteries();
            self.last_battery_poll = Some(Instant::now());
        }

        &self.cached_devices
    }

    fn apply_overrides_and_rebuild_caps(&mut self) {
        for dev in &mut self.cached_devices {
            let pref = self
                .overrides
                .get(&dev.id)
                .copied()
                .unwrap_or(TransportPreference::Auto);
            dev.transport_pref = pref;
            dev.effective_transport = pref.resolve(dev.auto_transport);
            dev.capabilities = build_capabilities(dev);
        }
    }

    fn rescan_hardware(&mut self) {
        let pnp_nodes = enumerate_present_pnp_nodes();
        self.hid_endpoints = enumerate_hid_endpoints();

        let prev_bat: HashMap<String, PeripheralBattery> = self
            .cached_devices
            .iter()
            .filter_map(|d| d.battery.clone().map(|b| (d.id.clone(), b)))
            .collect();

        let mut raw_list = build_peripheral_list(&pnp_nodes, &self.hid_endpoints);

        // Assign stable primary/numbered tray sensor IDs per PeripheralKind
        let mut kind_counts: HashMap<u8, usize> = HashMap::new();
        for dev in &mut raw_list {
            let idx_ref = kind_counts.entry(dev.kind as u8).or_insert(0);
            *idx_ref += 1;
            let n = *idx_ref;
            dev.tray_sensor_id = if n == 1 {
                dev.kind.primary_sensor_id().to_string()
            } else {
                format!("{}.{}", dev.kind.primary_sensor_id(), n)
            };

            if dev.battery.is_none()
                && let Some(old_b) = prev_bat.get(&dev.id)
            {
                dev.battery = Some(old_b.clone());
            }

            let pref = self
                .overrides
                .get(&dev.id)
                .copied()
                .unwrap_or(TransportPreference::Auto);
            dev.transport_pref = pref;
            dev.effective_transport = pref.resolve(dev.auto_transport);
            dev.supports_tray_battery = matches!(
                dev.kind,
                PeripheralKind::Mouse | PeripheralKind::Keyboard | PeripheralKind::Headset
            );
            dev.capabilities = build_capabilities(dev);
        }

        self.cached_devices = raw_list;
    }

    fn poll_hid_batteries(&mut self) {
        for dev in &mut self.cached_devices {
            if !dev.has_vendor_hid_battery
                || dev.effective_transport == ConnectionTransport::Bluetooth
            {
                continue;
            }
            if dev.vid == VENDOR_ID_ASUS {
                match dev.kind {
                    PeripheralKind::Mouse => {
                        if let Some(b) = query_asus_receiver_mouse_battery(dev.vid, dev.pid, &self.hid_endpoints) {
                            dev.battery = Some(b);
                            dev.capabilities = build_capabilities(dev);
                        }
                    }
                    PeripheralKind::Keyboard => {
                        if let Some(b) = query_asus_receiver_keyboard_battery(dev.vid, dev.pid, &self.hid_endpoints) {
                            dev.battery = Some(b);
                            dev.capabilities = build_capabilities(dev);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

impl Default for PeripheralMonitor {
    fn default() -> Self {
        Self::new()
    }
}

/// Parses `VID_xxxx` and `PID_yyyy` (or `VID&0002xxxx_PID&yyyy`) from a Windows PnP Instance ID.
pub fn parse_vid_pid(instance_id: &str) -> (Option<u16>, Option<u16>) {
    let upper = instance_id.to_ascii_uppercase();
    let vid = extract_hex_after(&upper, "VID_").or_else(|| extract_bt_vid(&upper));
    let pid = extract_hex_after(&upper, "PID_").or_else(|| extract_hex_after(&upper, "PID&"));
    (vid, pid)
}

fn extract_hex_after(haystack: &str, marker: &str) -> Option<u16> {
    let pos = haystack.find(marker)?;
    let slice = &haystack[pos + marker.len()..];
    if slice.len() < 4 {
        return None;
    }
    u16::from_str_radix(&slice[..4], 16).ok()
}

fn extract_bt_vid(haystack: &str) -> Option<u16> {
    let pos = haystack.find("VID&")?;
    let slice = &haystack[pos + 4..];
    let hex_len = slice.bytes().take_while(|b| b.is_ascii_hexdigit()).count();
    if hex_len < 4 {
        return None;
    }
    let tail = &slice[hex_len - 4..hex_len];
    u16::from_str_radix(tail, 16).ok()
}

/// Classifies auto-detected connection transport purely from PnP enumerator and USB/HID strings.
pub fn detect_auto_transport(enumerator: &str, name: &str) -> ConnectionTransport {
    let enum_u = enumerator.to_ascii_uppercase();
    if enum_u.starts_with("BTH") {
        return ConnectionTransport::Bluetooth;
    }

    let lower = name.to_ascii_lowercase();
    const RADIO_HINTS: &[&str] = &[
        "receiver",
        "dongle",
        "wireless",
        "omni",
        "lightspeed",
        "slipstream",
        "hyperspeed",
        "2.4g",
        "2.4 ghz",
        "unifying",
        "bolt",
        "speednova",
    ];
    if RADIO_HINTS.iter().any(|h| lower.contains(h)) {
        return ConnectionTransport::Radio24Ghz;
    }

    ConnectionTransport::Cable
}

fn generic_vendor_label(vid: u16, fallback: &str) -> String {
    let trimmed = fallback.trim();
    if !trimmed.is_empty() && !trimmed.starts_with('(') {
        return trimmed.to_string();
    }
    if vid != 0 {
        format!("VID {vid:04X}")
    } else {
        "Generic".to_string()
    }
}

fn build_peripheral_list(nodes: &[RawPnpNode], hid_eps: &[HidEndpoint]) -> Vec<PeripheralDevice> {
    let mut devices = Vec::new();

    // Map Windows AudioEndpoint (`SWD\MMDEVAPI`) nodes by ContainerId for universal Headset vs Mic classification
    let mut audio_by_container: HashMap<String, Vec<&RawPnpNode>> = HashMap::new();
    let mut usb_groups: HashMap<(u16, u16), Vec<&RawPnpNode>> = HashMap::new();
    let mut bt_groups: HashMap<String, Vec<&RawPnpNode>> = HashMap::new();

    for node in nodes {
        let enum_u = node.enumerator.to_ascii_uppercase();
        if enum_u == "SWD"
            && node.class_name.eq_ignore_ascii_case("AudioEndpoint")
            && !node.container_id.is_empty()
        {
            audio_by_container
                .entry(node.container_id.clone())
                .or_default()
                .push(node);
            continue;
        }
        if enum_u.starts_with("BTH") {
            let key = if !node.container_id.is_empty() {
                format!("bt:{}", node.container_id)
            } else {
                let norm = normalize_bt_name(best_node_name(node));
                if norm.is_empty() {
                    continue;
                }
                format!("bt:{norm}")
            };
            bt_groups.entry(key).or_default().push(node);
            continue;
        }
        if let (Some(vid), Some(pid)) = (node.vid, node.pid)
            && (enum_u == "USB" || enum_u == "HID")
        {
            usb_groups.entry((vid, pid)).or_default().push(node);
        }
    }

    let mut sorted_keys: Vec<(u16, u16)> = usb_groups.keys().copied().collect();
    sorted_keys.sort_unstable();

    for (vid, pid) in sorted_keys {
        let group = &usb_groups[&(vid, pid)];

        // Generic wireless multi-role vendor receiver check (e.g. ASUS 0x0B05 vendor HID collections 0xFF00/0xFF01/0xFF02)
        if let Some(multi) = try_build_vendor_receiver_devices(vid, pid, group, hid_eps) {
            devices.extend(multi);
            continue;
        }

        let Some(kind) = classify_usb_group(vid, pid, group, hid_eps, &audio_by_container) else {
            continue;
        };

        let hid_product = hid_eps
            .iter()
            .find(|e| e.vid == vid && e.pid == pid && !e.product_name.trim().is_empty())
            .map(|e| e.product_name.trim().to_string());

        let name = choose_usb_display_name(vid, pid, group, hid_product.as_deref(), kind);
        let mfg_raw = hid_eps
            .iter()
            .find(|e| e.vid == vid && e.pid == pid && !e.manufacturer.trim().is_empty())
            .map(|e| e.manufacturer.as_str())
            .unwrap_or_else(|| {
                group
                    .iter()
                    .find(|n| !n.manufacturer.is_empty() && !n.manufacturer.starts_with('('))
                    .map(|n| n.manufacturer.as_str())
                    .unwrap_or("")
            });
        let vendor = generic_vendor_label(vid, mfg_raw);
        let auto_transport = detect_auto_transport("USB", &name);

        devices.push(PeripheralDevice {
            id: format!("{vid:04x}:{pid:04x}"),
            name,
            vendor,
            vid,
            pid,
            kind,
            auto_transport,
            transport_pref: TransportPreference::Auto,
            effective_transport: auto_transport,
            has_vendor_hid_battery: false,
            battery: None,
            capabilities: Vec::new(),
            tray_sensor_id: String::new(),
            supports_tray_battery: false,
        });
    }

    let mut bt_keys: Vec<String> = bt_groups.keys().cloned().collect();
    bt_keys.sort();
    for key in bt_keys {
        let group = &bt_groups[&key];
        if let Some(dev) = build_bluetooth_device(&key, group, &audio_by_container) {
            devices.push(dev);
        }
    }

    devices.sort_by_key(|d| match d.kind {
        PeripheralKind::Mouse => 0,
        PeripheralKind::Keyboard => 1,
        PeripheralKind::Headset => 2,
        PeripheralKind::Microphone => 3,
        PeripheralKind::RgbController => 4,
        PeripheralKind::Other => 5,
    });
    devices
}

/// Detects any ASUS vendor HID wireless receiver exposing 64-byte vendor collections (`0xFF01`/`0xFF00`)
/// without hardcoding personal device PIDs or model names.
fn try_build_vendor_receiver_devices(
    vid: u16,
    pid: u16,
    group: &[&RawPnpNode],
    hid_eps: &[HidEndpoint],
) -> Option<Vec<PeripheralDevice>> {
    if vid != VENDOR_ID_ASUS {
        return None;
    }
    let has_mouse_ctrl = hid_eps.iter().any(|e| {
        e.vid == vid && e.pid == pid && e.usage_page == 0xFF01 && e.output_len >= 64
    });
    let has_pair_ctrl = hid_eps.iter().any(|e| {
        e.vid == vid && e.pid == pid && e.usage_page == 0xFF02 && e.output_len >= 64
    });
    if !has_mouse_ctrl && !has_pair_ctrl {
        return None;
    }

    let base_name = hid_eps
        .iter()
        .find(|e| e.vid == vid && e.pid == pid && !e.product_name.trim().is_empty())
        .map(|e| e.product_name.trim().to_string())
        .unwrap_or_else(|| "ASUS Wireless Receiver".to_string());
    let mfg = hid_eps
        .iter()
        .find(|e| e.vid == vid && e.pid == pid && !e.manufacturer.trim().is_empty())
        .map(|e| e.manufacturer.as_str())
        .unwrap_or("ASUSTeK");

    let has_mouse_node = group.iter().any(|n| n.class_name.eq_ignore_ascii_case("Mouse"));
    let has_kb_node = group
        .iter()
        .any(|n| n.class_name.eq_ignore_ascii_case("Keyboard"));

    let pair_count = query_asus_receiver_pair_count(vid, pid, hid_eps);
    let mouse_bat = if has_mouse_node {
        query_asus_receiver_mouse_battery(vid, pid, hid_eps)
    } else {
        None
    };
    let kb_bat = if has_kb_node {
        query_asus_receiver_keyboard_battery(vid, pid, hid_eps)
    } else {
        None
    };

    let mut out = Vec::new();
    // Emit Mouse slot when mouse HID answers live telemetry or pair list / PnP indicates active mouse
    let include_mouse = has_mouse_node
        && (mouse_bat.as_ref().is_some_and(|b| b.percent.is_some())
            || pair_count == Some(1)
            || !has_kb_node
            || kb_bat.as_ref().is_none_or(|b| b.standby));
    // Emit Keyboard slot only if keyboard actually answers non-standby data or pair_count >= 2 (or no mouse)
    let include_kb = has_kb_node
        && (kb_bat.as_ref().is_some_and(|b| b.percent.is_some() || b.charging)
            || pair_count.is_some_and(|c| c >= 2)
            || !has_mouse_node);

    if include_mouse {
        out.push(PeripheralDevice {
            id: format!("{vid:04x}:{pid:04x}:mouse"),
            name: format!("{base_name} (Mouse)"),
            vendor: generic_vendor_label(vid, mfg),
            vid,
            pid,
            kind: PeripheralKind::Mouse,
            auto_transport: ConnectionTransport::Radio24Ghz,
            transport_pref: TransportPreference::Auto,
            effective_transport: ConnectionTransport::Radio24Ghz,
            has_vendor_hid_battery: true,
            battery: mouse_bat,
            capabilities: Vec::new(),
            tray_sensor_id: String::new(),
            supports_tray_battery: true,
        });
    }
    if include_kb {
        out.push(PeripheralDevice {
            id: format!("{vid:04x}:{pid:04x}:keyboard"),
            name: format!("{base_name} (Keyboard)"),
            vendor: generic_vendor_label(vid, mfg),
            vid,
            pid,
            kind: PeripheralKind::Keyboard,
            auto_transport: ConnectionTransport::Radio24Ghz,
            transport_pref: TransportPreference::Auto,
            effective_transport: ConnectionTransport::Radio24Ghz,
            has_vendor_hid_battery: true,
            battery: kb_bat,
            capabilities: Vec::new(),
            tray_sensor_id: String::new(),
            supports_tray_battery: true,
        });
    }

    if out.is_empty() { None } else { Some(out) }
}

fn classify_usb_group(
    vid: u16,
    pid: u16,
    group: &[&RawPnpNode],
    hid_eps: &[HidEndpoint],
    audio_by_container: &HashMap<String, Vec<&RawPnpNode>>,
) -> Option<PeripheralKind> {
    let has_class = |cls: &str| group.iter().any(|n| n.class_name.eq_ignore_ascii_case(cls));
    let all_text = group
        .iter()
        .map(|n| format!("{} {}", n.friendly_name, n.desc).to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    let hid_text = hid_eps
        .iter()
        .filter(|e| e.vid == vid && e.pid == pid)
        .map(|e| e.product_name.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    let combined = format!("{all_text} {hid_text}");

    if has_class("MEDIA") {
        // Inspect real Windows AudioEndpoint nodes sharing the same ContainerId
        let mut endpoint_has_headphone_label = false;
        let mut endpoint_has_render = false;
        let mut endpoint_has_capture = false;

        for n in group {
            if let Some(eps) = audio_by_container.get(&n.container_id) {
                for ep in eps {
                    let ep_name = best_node_name(ep).to_lowercase();
                    if ep.instance_id.contains("{0.0.0.") {
                        endpoint_has_render = true;
                    } else if ep.instance_id.contains("{0.0.1.") {
                        endpoint_has_capture = true;
                    }
                    if ep_name.contains("наушник")
                        || ep_name.contains("гарнитур")
                        || ep_name.contains("headphone")
                        || ep_name.contains("headset")
                        || ep_name.contains("ear")
                    {
                        endpoint_has_headphone_label = true;
                    }
                }
            }
        }

        if endpoint_has_headphone_label {
            return Some(PeripheralKind::Headset);
        }
        if combined.contains("microphone") || combined.contains("mic ") || combined.contains("микрофон") {
            return Some(PeripheralKind::Microphone);
        }
        if combined.contains("headset")
            || combined.contains("headphone")
            || combined.contains("ear")
            || endpoint_has_render
        {
            return Some(PeripheralKind::Headset);
        }
        if endpoint_has_capture {
            return Some(PeripheralKind::Microphone);
        }
        return Some(PeripheralKind::Headset);
    }

    if combined.contains("microphone") || combined.contains("mic ") || combined.contains("микрофон") {
        return Some(PeripheralKind::Microphone);
    }
    if combined.contains("keyboard") && !combined.contains("mouse") {
        return Some(PeripheralKind::Keyboard);
    }
    if has_class("Mouse") || combined.contains("mouse") {
        return Some(PeripheralKind::Mouse);
    }
    if has_class("Keyboard") {
        return Some(PeripheralKind::Keyboard);
    }
    if combined.contains("aura") || combined.contains("led") || combined.contains("rgb") {
        return Some(PeripheralKind::RgbController);
    }

    None
}

fn choose_usb_display_name(
    vid: u16,
    pid: u16,
    group: &[&RawPnpNode],
    hid_product: Option<&str>,
    kind: PeripheralKind,
) -> String {
    if let Some(prod) = hid_product {
        let low = prod.to_ascii_lowercase();
        if !low.is_empty() && !low.contains("usb-устройство") && !low.contains("hid") {
            return prod.to_string();
        }
    }

    let mut best: Option<&str> = None;
    let mut best_score = -1i32;
    for n in group {
        let candidate = best_node_name(n);
        if candidate.is_empty() {
            continue;
        }
        let low = candidate.to_ascii_lowercase();
        let mut score = 0;
        if !low.contains("составное usb")
            && !low.contains("composite device")
            && !low.contains("usb-устройство ввода")
            && !low.contains("usb input device")
            && !low.contains("hid-совмест")
            && !low.contains("hid-compliant")
            && !low.contains("клавиатура hid")
            && !low.contains("hid keyboard")
        {
            score += 100;
        }
        if n.class_name.eq_ignore_ascii_case("MEDIA") || n.class_name.eq_ignore_ascii_case("USBDevice") {
            score += 20;
        }
        if score > best_score {
            best_score = score;
            best = Some(candidate);
        }
    }

    if let Some(b) = best
        && best_score >= 50
    {
        return b.to_string();
    }

    if let Some(prod) = hid_product
        && !prod.is_empty()
    {
        return prod.to_string();
    }

    format!("{} ({:04X}:{:04X})", kind.label(false), vid, pid)
}

fn build_bluetooth_device(
    key: &str,
    group: &[&RawPnpNode],
    audio_by_container: &HashMap<String, Vec<&RawPnpNode>>,
) -> Option<PeripheralDevice> {
    let mut best_name = String::new();
    let mut bt_battery: Option<u8> = None;
    let mut vid = 0u16;
    let mut pid = 0u16;
    let mut has_mouse = false;
    let mut has_kb = false;
    let mut has_audio = false;
    let mut is_real_peripheral = false;

    for n in group {
        if let Some(b) = n.bt_battery {
            bt_battery = Some(bt_battery.map_or(b, |prev| prev.max(b)));
            is_real_peripheral = true;
        }
        if !n.container_id.is_empty() && audio_by_container.contains_key(&n.container_id) {
            has_audio = true;
            is_real_peripheral = true;
        }
        if vid == 0
            && let (Some(v), Some(p)) = (n.vid, n.pid)
        {
            vid = v;
            pid = p;
        }
        let cls = n.class_name.as_str();
        if cls.eq_ignore_ascii_case("Mouse") {
            has_mouse = true;
            is_real_peripheral = true;
        } else if cls.eq_ignore_ascii_case("Keyboard") {
            has_kb = true;
            is_real_peripheral = true;
        } else if cls.eq_ignore_ascii_case("MEDIA") || cls.eq_ignore_ascii_case("AudioEndpoint") {
            has_audio = true;
            is_real_peripheral = true;
        } else if n.enumerator.to_ascii_uppercase().starts_with("BTHENUM")
            && (n.instance_id.contains("DEV_") || n.instance_id.contains("VID&"))
        {
            is_real_peripheral = true;
        }

        let cand = normalize_bt_name(best_node_name(n));
        if !cand.is_empty()
            && !cand.to_ascii_lowercase().contains("bluetooth device")
            && !cand.to_ascii_lowercase().contains("microsoft bluetooth")
            && cand.len() > best_name.len()
        {
            best_name = cand;
        }
    }

    if !is_real_peripheral || best_name.is_empty() {
        return None;
    }

    let low = best_name.to_ascii_lowercase();
    let kind = if has_mouse || low.contains("mouse") {
        PeripheralKind::Mouse
    } else if has_kb || low.contains("keyboard") {
        PeripheralKind::Keyboard
    } else if has_audio
        || low.contains("headset")
        || low.contains("headphone")
        || low.contains("buds")
        || low.contains("pods")
        || low.contains("ear")
    {
        PeripheralKind::Headset
    } else {
        PeripheralKind::Other
    };

    let battery = Some(PeripheralBattery {
        percent: bt_battery,
        charging: false,
        standby: false,
        source_ru: if bt_battery.is_some() {
            "Windows Bluetooth PnP"
        } else {
            "BT устройство не отдало %"
        },
        source_en: if bt_battery.is_some() {
            "Windows Bluetooth PnP"
        } else {
            "BT battery level unavailable"
        },
    });

    Some(PeripheralDevice {
        id: key.to_string(),
        name: best_name,
        vendor: generic_vendor_label(vid, "Bluetooth"),
        vid,
        pid,
        kind,
        auto_transport: ConnectionTransport::Bluetooth,
        transport_pref: TransportPreference::Auto,
        effective_transport: ConnectionTransport::Bluetooth,
        has_vendor_hid_battery: false,
        battery,
        capabilities: Vec::new(),
        tray_sensor_id: String::new(),
        supports_tray_battery: matches!(
            kind,
            PeripheralKind::Mouse | PeripheralKind::Keyboard | PeripheralKind::Headset
        ),
    })
}

fn best_node_name(n: &RawPnpNode) -> &str {
    let f = n.friendly_name.trim();
    if !f.is_empty() { f } else { n.desc.trim() }
}

fn normalize_bt_name(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for suffix in [
        " Hands-Free AG Audio",
        " Hands-Free",
        " Stereo",
        " Avrcp Transport",
        " A2DP SNK",
        " Головной телефон",
    ] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            s = stripped.trim().to_string();
        }
    }
    s
}

fn build_capabilities(dev: &PeripheralDevice) -> Vec<DeviceCapability> {
    let mut caps = Vec::new();

    if dev.has_vendor_hid_battery {
        match dev.effective_transport {
            ConnectionTransport::Radio24Ghz | ConnectionTransport::Cable => {
                caps.push(DeviceCapability {
                    support: CapabilitySupport::Supported,
                    label_ru: "Заряд батареи (HID-протокол ресивера)".to_string(),
                    label_en: "Battery Telemetry (Receiver HID)".to_string(),
                    detail_ru: "Чтение процента заряда и статуса зарядки напрямую по каналу HID."
                        .to_string(),
                    detail_en: "Reads battery % and charging state directly via vendor HID reports."
                        .to_string(),
                });
            }
            ConnectionTransport::Bluetooth => {
                caps.push(DeviceCapability {
                    support: CapabilitySupport::Conditional,
                    label_ru: "Заряд батареи: режим Bluetooth".to_string(),
                    label_en: "Battery Telemetry: Bluetooth mode".to_string(),
                    detail_ru: "В режиме Bluetooth Windows читает заряд из отдельного BT-узла."
                        .to_string(),
                    detail_en: "In Bluetooth mode, Windows exposes battery on the paired BT node."
                        .to_string(),
                });
            }
        }
    } else if dev.effective_transport == ConnectionTransport::Bluetooth {
        let supported = dev.battery.as_ref().and_then(|b| b.percent).is_some();
        caps.push(DeviceCapability {
            support: if supported {
                CapabilitySupport::Supported
            } else {
                CapabilitySupport::Conditional
            },
            label_ru: "Заряд по Bluetooth (Windows GATT/HFP)".to_string(),
            label_en: "Bluetooth Battery (Windows GATT/HFP)".to_string(),
            detail_ru: if supported {
                "Уровень заряда считывается напрямую через системное свойство Bluetooth."
            } else {
                "Bluetooth-канал активен; устройство не сообщило текущий % заряда Windows."
            }
            .to_string(),
            detail_en: if supported {
                "Battery level is read directly from the Windows Bluetooth device property."
            } else {
                "Bluetooth connected, but this device does not currently publish battery % to Windows."
            }
            .to_string(),
        });
    } else if dev.effective_transport == ConnectionTransport::Radio24Ghz {
        caps.push(DeviceCapability {
            support: CapabilitySupport::Unsupported,
            label_ru: "Заряд по 2.4 ГГц: не отдаётся донглом в Windows".to_string(),
            label_en: "2.4 GHz Battery: Not exposed by dongle".to_string(),
            detail_ru: "Большинство 2.4 ГГц USB-донглов не публикуют заряд в Windows без проприетарного протокола или Bluetooth."
                .to_string(),
            detail_en: "Generic 2.4 GHz USB dongles rarely expose standard Windows battery telemetry without Bluetooth or a vendor protocol."
                .to_string(),
        });
    } else if dev.kind == PeripheralKind::RgbController {
        caps.push(DeviceCapability {
            support: CapabilitySupport::Conditional,
            label_ru: "USB-контроллер подсветки".to_string(),
            label_en: "USB RGB Lighting Controller".to_string(),
            detail_ru: "Управляется через Windows Dynamic Lighting или фирменную утилиту производителя."
                .to_string(),
            detail_en: "Managed via Windows Dynamic Lighting or the manufacturer's lighting software."
                .to_string(),
        });
    } else if dev.kind == PeripheralKind::Microphone {
        caps.push(DeviceCapability {
            support: CapabilitySupport::Supported,
            label_ru: "USB-аудиовход (питание от шины)".to_string(),
            label_en: "USB Audio Input (Bus-powered)".to_string(),
            detail_ru: "Аккумулятор отсутствует; аппаратная подсветка на корпусе регулируется кнопкой/софтом."
                .to_string(),
            detail_en: "No internal battery; onboard LEDs (if present) are controlled on the hardware."
                .to_string(),
        });
    } else {
        caps.push(DeviceCapability {
            support: CapabilitySupport::Unsupported,
            label_ru: "Заряд по кабелю USB не требуется".to_string(),
            label_en: "USB bus-powered (no wireless %)".to_string(),
            detail_ru: "Проводное подключение или USB-донгл без стандартного HID-датчика батареи."
                .to_string(),
            detail_en: "Wired USB device or dongle without a standard HID battery gauge."
                .to_string(),
        });
    }

    if matches!(
        dev.kind,
        PeripheralKind::Mouse | PeripheralKind::Keyboard | PeripheralKind::Headset
    ) {
        caps.push(DeviceCapability {
            support: CapabilitySupport::Conditional,
            label_ru: "Подсветка устройства".to_string(),
            label_en: "Device Lighting / RGB".to_string(),
            detail_ru: "Подсветка меняется через Windows Dynamic Lighting, клавиши Fn или ПО производителя."
                .to_string(),
            detail_en: "Controlled via Windows Dynamic Lighting, hardware Fn hotkeys, or vendor software."
                .to_string(),
        });
    }

    if dev.supports_tray_battery {
        caps.push(DeviceCapability {
            support: CapabilitySupport::Supported,
            label_ru: "Вывод значка в системный трей Windows".to_string(),
            label_en: "Pin badge to Windows system tray".to_string(),
            detail_ru: "Значок адаптируется к светлой или тёмной теме панели задач Windows."
                .to_string(),
            detail_en: "Tray icon adapts automatically to Windows light/dark taskbar theme."
                .to_string(),
        });
    }

    caps
}

/// Counts paired slots returned by ASUS receiver pair-list report (`01 A0 ...`).
pub fn count_asus_receiver_pair_slots(resp: &[u8]) -> Option<usize> {
    if resp.len() < 9 || resp[1] != 0xA0 {
        return None;
    }
    let mut count = 0usize;
    let mut offset = 5usize;
    while offset + 3 < resp.len() {
        let pid = u16::from_le_bytes([resp[offset], resp[offset + 1]]);
        if pid == 0 {
            break;
        }
        count += 1;
        offset += 4;
    }
    Some(count)
}

/// Parses ASUS vendor mouse battery response (`03 12 07 ...`).
pub fn parse_rog_mouse_battery(resp: &[u8]) -> Option<PeripheralBattery> {
    if resp.len() < 11 {
        return None;
    }
    if resp[1] == 0xFF && resp[2] == 0xAA {
        return Some(PeripheralBattery {
            percent: None,
            charging: false,
            standby: true,
            source_ru: "Сон (HID)",
            source_en: "Standby (HID)",
        });
    }
    if resp[1] != 0x12 || resp[2] != 0x07 {
        return None;
    }
    let level = resp[5];
    let charging = resp[10] > 0;
    if level == 0 && !charging {
        return Some(PeripheralBattery {
            percent: None,
            charging: false,
            standby: true,
            source_ru: "Сон (HID)",
            source_en: "Standby (HID)",
        });
    }
    if level > 100 {
        return None;
    }
    Some(PeripheralBattery {
        percent: Some(level),
        charging,
        standby: false,
        source_ru: "Vendor HID",
        source_en: "Vendor HID",
    })
}

/// Parses ASUS vendor keyboard battery response (`02 12 01 ...`).
pub fn parse_rog_keyboard_battery(resp: &[u8]) -> Option<PeripheralBattery> {
    if resp.len() < 12 {
        return None;
    }
    if resp[1] == 0xFF && resp[2] == 0xAA {
        return Some(PeripheralBattery {
            percent: None,
            charging: false,
            standby: true,
            source_ru: "Сон (HID)",
            source_en: "Standby (HID)",
        });
    }
    if resp[1] != 0x12 || resp[2] != 0x01 {
        return None;
    }
    let level = if resp[6] <= 10 && resp[11] > 10 && resp[11] <= 100 {
        resp[11]
    } else {
        resp[6]
    };
    let charging = resp[9] > 0;
    if level == 0 && !charging {
        return Some(PeripheralBattery {
            percent: None,
            charging: false,
            standby: true,
            source_ru: "Сон (HID)",
            source_en: "Standby (HID)",
        });
    }
    if level > 100 {
        return None;
    }
    Some(PeripheralBattery {
        percent: Some(level),
        charging,
        standby: false,
        source_ru: "Vendor HID",
        source_en: "Vendor HID",
    })
}

fn query_asus_receiver_pair_count(vid: u16, pid: u16, hid_eps: &[HidEndpoint]) -> Option<usize> {
    let ep = hid_eps.iter().find(|e| {
        e.vid == vid && e.pid == pid && e.usage_page == 0xFF02 && e.usage == 0x0001 && e.output_len >= 64
    })?;
    let mut cmd = [0u8; 65];
    let len = (ep.output_len as usize).clamp(32, 65);
    cmd[0] = 0x01;
    cmd[1] = 0xA0;
    let resp = hid_write_read_timeout(&ep.path, &cmd[..len], len, 100)?;
    count_asus_receiver_pair_slots(&resp)
}

fn query_asus_receiver_mouse_battery(
    vid: u16,
    pid: u16,
    hid_eps: &[HidEndpoint],
) -> Option<PeripheralBattery> {
    let ep = hid_eps.iter().find(|e| {
        e.vid == vid
            && e.pid == pid
            && ((e.usage_page == 0xFF01 && e.usage == 0x0003)
                || e.path.to_ascii_lowercase().contains("mi_02&col03"))
            && e.output_len >= 64
    })?;
    let mut cmd = [0u8; 65];
    let len = (ep.output_len as usize).clamp(32, 65);
    cmd[0] = 0x03;
    cmd[1] = 0x12;
    cmd[2] = 0x07;
    let resp = hid_write_read_timeout(&ep.path, &cmd[..len], len, 100)?;
    parse_rog_mouse_battery(&resp)
}

fn query_asus_receiver_keyboard_battery(
    vid: u16,
    pid: u16,
    hid_eps: &[HidEndpoint],
) -> Option<PeripheralBattery> {
    let ep = hid_eps.iter().find(|e| {
        e.vid == vid
            && e.pid == pid
            && ((e.usage_page == 0xFF00 && e.usage == 0x0002)
                || e.path.to_ascii_lowercase().contains("mi_02&col02"))
            && e.output_len >= 64
    })?;
    let mut cmd = [0u8; 65];
    let len = (ep.output_len as usize).clamp(32, 65);
    cmd[0] = 0x02;
    cmd[1] = 0x12;
    cmd[2] = 0x01;
    let resp = hid_write_read_timeout(&ep.path, &cmd[..len], len, 100)?;
    parse_rog_keyboard_battery(&resp)
}

fn hid_write_read_timeout(path: &str, out_buf: &[u8], in_len: usize, timeout_ms: u32) -> Option<Vec<u8>> {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            (GENERIC_READ | GENERIC_WRITE).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
            None,
        )
        .ok()?
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }

    let result = unsafe { perform_overlapped_hid_io(handle, out_buf, in_len, timeout_ms) };
    unsafe {
        let _ = CloseHandle(handle);
    }
    result
}

unsafe fn perform_overlapped_hid_io(
    handle: HANDLE,
    out_buf: &[u8],
    in_len: usize,
    timeout_ms: u32,
) -> Option<Vec<u8>> {
    let evt_w = unsafe { CreateEventW(None, true, false, None).ok()? };
    let evt_r = match unsafe { CreateEventW(None, true, false, None) } {
        Ok(h) => h,
        Err(_) => {
            unsafe { let _ = CloseHandle(evt_w); }
            return None;
        }
    };

    let mut ov_r: OVERLAPPED = unsafe { zeroed() };
    ov_r.hEvent = evt_r;
    let mut in_buf = vec![0u8; in_len.max(64)];
    let mut read_bytes = 0u32;
    let r_ok = unsafe {
        ReadFile(
            handle,
            Some(in_buf.as_mut_slice()),
            Some(&mut read_bytes),
            Some(&mut ov_r),
        )
    };
    let r_pending = if r_ok.is_err() {
        unsafe { GetLastError() == ERROR_IO_PENDING }
    } else {
        true
    };
    if !r_pending {
        unsafe {
            let _ = CloseHandle(evt_w);
            let _ = CloseHandle(evt_r);
        }
        return None;
    }

    let mut ov_w: OVERLAPPED = unsafe { zeroed() };
    ov_w.hEvent = evt_w;
    let mut written = 0u32;
    let w_ok = unsafe {
        WriteFile(
            handle,
            Some(out_buf),
            Some(&mut written),
            Some(&mut ov_w),
        )
    };
    if w_ok.is_err() {
        if unsafe { GetLastError() == ERROR_IO_PENDING } {
            let wait_w = unsafe { WaitForSingleObject(evt_w, timeout_ms) };
            if wait_w != WAIT_OBJECT_0 {
                unsafe {
                    let _ = CancelIo(handle);
                    let _ = CloseHandle(evt_w);
                    let _ = CloseHandle(evt_r);
                }
                return None;
            }
        } else {
            unsafe {
                let _ = CancelIo(handle);
                let _ = CloseHandle(evt_w);
                let _ = CloseHandle(evt_r);
            }
            return None;
        }
    }

    let mut out = None;
    let wait_r = unsafe { WaitForSingleObject(evt_r, timeout_ms) };
    if wait_r == WAIT_OBJECT_0 {
        let mut xfer = 0u32;
        if unsafe { GetOverlappedResult(handle, &ov_r, &mut xfer, false).is_ok() } && xfer > 0 {
            in_buf.truncate(xfer as usize);
            out = Some(in_buf);
        }
    } else {
        unsafe { let _ = CancelIo(handle); }
    }

    unsafe {
        let _ = CloseHandle(evt_w);
        let _ = CloseHandle(evt_r);
    }
    out
}

fn enumerate_hid_endpoints() -> Vec<HidEndpoint> {
    let mut endpoints = Vec::new();
    let hid_guid = unsafe { HidD_GetHidGuid() };
    let Ok(dev_info) = (unsafe {
        SetupDiGetClassDevsW(
            Some(&hid_guid),
            None,
            None,
            DIGCF_DEVICEINTERFACE | DIGCF_PRESENT,
        )
    }) else {
        return endpoints;
    };

    let mut idx = 0u32;
    loop {
        let mut iface_data = SP_DEVICE_INTERFACE_DATA {
            cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..Default::default()
        };
        let ok = unsafe { SetupDiEnumDeviceInterfaces(dev_info, None, &hid_guid, idx, &mut iface_data) };
        if ok.is_err() {
            break;
        }
        idx += 1;

        let mut req_bytes = 0u32;
        let _ = unsafe {
            SetupDiGetDeviceInterfaceDetailW(dev_info, &iface_data, None, 0, Some(&mut req_bytes), None)
        };
        if req_bytes < size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32 {
            continue;
        }

        let mut buf = vec![0u8; req_bytes as usize];
        let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
        unsafe {
            (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
        }
        if unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &iface_data,
                Some(detail),
                req_bytes,
                None,
                None,
            )
        }
        .is_err()
        {
            continue;
        }

        let path_ptr = unsafe { (*detail).DevicePath.as_ptr() };
        let path_len = unsafe {
            let mut n = 0usize;
            while *path_ptr.add(n) != 0 {
                n += 1;
            }
            n
        };
        let path_w = unsafe { std::slice::from_raw_parts(path_ptr, path_len) };
        let path = String::from_utf16_lossy(path_w);

        if let Some(ep) = probe_hid_metadata(&path) {
            endpoints.push(ep);
        }
    }

    unsafe {
        let _ = SetupDiDestroyDeviceInfoList(dev_info);
    }
    endpoints
}

fn probe_hid_metadata(path: &str) -> Option<HidEndpoint> {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
        .ok()?
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }

    let mut attrs = HIDD_ATTRIBUTES {
        Size: size_of::<HIDD_ATTRIBUTES>() as u32,
        ..Default::default()
    };
    let ok_attr = unsafe { HidD_GetAttributes(handle, &mut attrs) != 0 };
    if !ok_attr {
        unsafe { let _ = CloseHandle(handle); }
        return None;
    }

    let mut preparsed = PHIDP_PREPARSED_DATA::default();
    let mut caps = HIDP_CAPS::default();
    if unsafe { HidD_GetPreparsedData(handle, &mut preparsed) != 0 } {
        let _ = unsafe { HidP_GetCaps(preparsed, &mut caps) };
        let _ = unsafe { HidD_FreePreparsedData(preparsed) };
    }

    let mut prod_w = [0u16; 128];
    let prod = if unsafe {
        HidD_GetProductString(
            handle,
            prod_w.as_mut_ptr() as *mut c_void,
            (prod_w.len() * 2) as u32,
        ) != 0
    } {
        utf16_z(&prod_w)
    } else {
        String::new()
    };

    let mut mfg_w = [0u16; 128];
    let mfg = if unsafe {
        HidD_GetManufacturerString(
            handle,
            mfg_w.as_mut_ptr() as *mut c_void,
            (mfg_w.len() * 2) as u32,
        ) != 0
    } {
        utf16_z(&mfg_w)
    } else {
        String::new()
    };

    unsafe {
        let _ = CloseHandle(handle);
    }

    Some(HidEndpoint {
        path: path.to_string(),
        vid: attrs.VendorID,
        pid: attrs.ProductID,
        usage_page: caps.UsagePage,
        usage: caps.Usage,
        product_name: prod,
        manufacturer: mfg,
        output_len: caps.OutputReportByteLength,
    })
}

fn enumerate_present_pnp_nodes() -> Vec<RawPnpNode> {
    let mut nodes = Vec::new();
    let Ok(dev_info) = (unsafe { SetupDiGetClassDevsW(None, None, None, DIGCF_ALLCLASSES | DIGCF_PRESENT) })
    else {
        return nodes;
    };

    let mut idx = 0u32;
    loop {
        let mut dev_data = SP_DEVINFO_DATA {
            cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        if unsafe { SetupDiEnumDeviceInfo(dev_info, idx, &mut dev_data) }.is_err() {
            break;
        }
        idx += 1;

        let mut id_buf = [0u16; 512];
        if unsafe {
            SetupDiGetDeviceInstanceIdW(dev_info, &dev_data, Some(&mut id_buf), None)
        }
        .is_err()
        {
            continue;
        }
        let instance_id = utf16_z(&id_buf);
        let enumerator = get_devprop_string(dev_info, &dev_data, &DEVPKEY_Device_EnumeratorName);
        let enum_u = enumerator.to_ascii_uppercase();
        if !matches!(
            enum_u.as_str(),
            "USB" | "HID" | "BTHENUM" | "BTHLE" | "BTHLEDEVICE" | "BTH" | "SWD"
        ) {
            continue;
        }

        let class_name = get_devprop_string(dev_info, &dev_data, &DEVPKEY_Device_Class);
        if enum_u == "SWD" && !class_name.eq_ignore_ascii_case("AudioEndpoint") {
            continue;
        }

        let friendly_name = get_devprop_string(dev_info, &dev_data, &DEVPKEY_Device_FriendlyName);
        let desc = get_devprop_string(dev_info, &dev_data, &DEVPKEY_Device_DeviceDesc);
        let manufacturer = get_devprop_string(dev_info, &dev_data, &DEVPKEY_Device_Manufacturer);
        let container_id = get_devprop_guid_string(dev_info, &dev_data, &DEVPKEY_Device_ContainerId);
        let bt_battery = if enum_u.starts_with("BTH") {
            get_devprop_u8(dev_info, &dev_data, &DEVPKEY_BT_BATTERY).filter(|&v| v <= 100)
        } else {
            None
        };
        let (vid, pid) = parse_vid_pid(&instance_id);

        nodes.push(RawPnpNode {
            instance_id,
            class_name,
            friendly_name,
            desc,
            enumerator,
            manufacturer,
            container_id,
            bt_battery,
            vid,
            pid,
        });
    }

    unsafe {
        let _ = SetupDiDestroyDeviceInfoList(dev_info);
    }
    nodes
}

fn get_devprop_string(
    dev_info: windows::Win32::Devices::DeviceAndDriverInstallation::HDEVINFO,
    dev_data: &SP_DEVINFO_DATA,
    key: &DEVPROPKEY,
) -> String {
    let mut prop_type = DEVPROPTYPE::default();
    let mut buf = [0u8; 512];
    let mut req = 0u32;
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            dev_info,
            dev_data,
            key,
            &mut prop_type,
            Some(&mut buf),
            Some(&mut req),
            0,
        )
    };
    if ok.is_err() || prop_type != DEVPROP_TYPE_STRING {
        return String::new();
    }
    let words_len = (req as usize).min(buf.len()) / 2;
    let words: Vec<u16> = (0..words_len)
        .map(|i| u16::from_le_bytes([buf[i * 2], buf[i * 2 + 1]]))
        .collect();
    utf16_z(&words)
}

fn get_devprop_u8(
    dev_info: windows::Win32::Devices::DeviceAndDriverInstallation::HDEVINFO,
    dev_data: &SP_DEVINFO_DATA,
    key: &DEVPROPKEY,
) -> Option<u8> {
    let mut prop_type = DEVPROPTYPE::default();
    let mut buf = [0u8; 8];
    let mut req = 0u32;
    unsafe {
        SetupDiGetDevicePropertyW(
            dev_info,
            dev_data,
            key,
            &mut prop_type,
            Some(&mut buf),
            Some(&mut req),
            0,
        )
    }
    .ok()?;
    if prop_type == DEVPROP_TYPE_BYTE && req >= 1 {
        Some(buf[0])
    } else if prop_type == DEVPROP_TYPE_UINT32 && req >= 4 {
        let v = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
        u8::try_from(v).ok()
    } else {
        None
    }
}

fn get_devprop_guid_string(
    dev_info: windows::Win32::Devices::DeviceAndDriverInstallation::HDEVINFO,
    dev_data: &SP_DEVINFO_DATA,
    key: &DEVPROPKEY,
) -> String {
    let mut prop_type = DEVPROPTYPE::default();
    let mut buf = [0u8; 16];
    let mut req = 0u32;
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            dev_info,
            dev_data,
            key,
            &mut prop_type,
            Some(&mut buf),
            Some(&mut req),
            0,
        )
    };
    if ok.is_err() || prop_type != DEVPROP_TYPE_GUID || req < 16 {
        return String::new();
    }
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

fn utf16_z(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..end]).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vid_pid_usb_and_bluetooth() {
        assert_eq!(
            parse_vid_pid(r"HID\VID_1234&PID_ABCD&MI_02&COL03\A&11111111&0&0002"),
            (Some(0x1234), Some(0xABCD))
        );
        assert_eq!(
            parse_vid_pid(r"BTHENUM\{00001812-0000-1000-8000-00805f9b34fb}_VID&0002046D_PID&B369\8&1"),
            (Some(0x046D), Some(0xB369))
        );
    }

    #[test]
    fn detects_auto_transport_modes_generically() {
        assert_eq!(
            detect_auto_transport("USB", "Wireless Gaming Receiver"),
            ConnectionTransport::Radio24Ghz
        );
        assert_eq!(
            detect_auto_transport("BTHENUM", "Bluetooth Audio"),
            ConnectionTransport::Bluetooth
        );
        assert_eq!(
            detect_auto_transport("USB", "USB Studio Microphone"),
            ConnectionTransport::Cable
        );
    }

    #[test]
    fn parses_vendor_pair_slots_and_battery_packet() {
        let mut pair_pkt = [0u8; 64];
        pair_pkt[0] = 0x01;
        pair_pkt[1] = 0xA0;
        pair_pkt[5] = 0x11;
        pair_pkt[6] = 0x22;
        assert_eq!(count_asus_receiver_pair_slots(&pair_pkt), Some(1));

        let mut mouse_pkt = [0u8; 64];
        mouse_pkt[0] = 0x03;
        mouse_pkt[1] = 0x12;
        mouse_pkt[2] = 0x07;
        mouse_pkt[5] = 74;
        mouse_pkt[10] = 0;
        let bat = parse_rog_mouse_battery(&mouse_pkt).unwrap();
        assert_eq!(bat.percent, Some(74));
        assert!(!bat.charging);
        assert!(!bat.standby);
    }

    #[test]
    fn classifies_audio_devices_via_endpoints_without_hardcoded_ids() {
        let eps = AudioEndpointFixture::make();
        let kind_headset = classify_usb_group(0x9999, 0x0001, &eps.headset_nodes, &[], &eps.map);
        let kind_mic = classify_usb_group(0x9999, 0x0002, &eps.mic_nodes, &[], &eps.map);
        assert_eq!(kind_headset, Some(PeripheralKind::Headset));
        assert_eq!(kind_mic, Some(PeripheralKind::Microphone));
    }

    struct AudioEndpointFixture {
        headset_nodes: Vec<&'static RawPnpNode>,
        mic_nodes: Vec<&'static RawPnpNode>,
        map: HashMap<String, Vec<&'static RawPnpNode>>,
    }

    impl AudioEndpointFixture {
        fn make() -> Self {
            let h_media: &'static RawPnpNode = Box::leak(Box::new(RawPnpNode {
                instance_id: r"USB\VID_9999&PID_0001\1".into(),
                class_name: "MEDIA".into(),
                friendly_name: "Generic Pro Wireless".into(),
                desc: "USB Audio".into(),
                enumerator: "USB".into(),
                manufacturer: "Vendor".into(),
                container_id: "c1".into(),
                bt_battery: None,
                vid: Some(0x9999),
                pid: Some(0x0001),
            }));
            let h_ep: &'static RawPnpNode = Box::leak(Box::new(RawPnpNode {
                instance_id: r"SWD\MMDEVAPI\{0.0.0.00000000}.{111}".into(),
                class_name: "AudioEndpoint".into(),
                friendly_name: "Наушники (Generic Pro Wireless)".into(),
                desc: "".into(),
                enumerator: "SWD".into(),
                manufacturer: "".into(),
                container_id: "c1".into(),
                bt_battery: None,
                vid: None,
                pid: None,
            }));
            let m_media: &'static RawPnpNode = Box::leak(Box::new(RawPnpNode {
                instance_id: r"USB\VID_9999&PID_0002\2".into(),
                class_name: "MEDIA".into(),
                friendly_name: "Studio USB Microphone".into(),
                desc: "USB Audio".into(),
                enumerator: "USB".into(),
                manufacturer: "Vendor".into(),
                container_id: "c2".into(),
                bt_battery: None,
                vid: Some(0x9999),
                pid: Some(0x0002),
            }));
            let m_ep: &'static RawPnpNode = Box::leak(Box::new(RawPnpNode {
                instance_id: r"SWD\MMDEVAPI\{0.0.1.00000000}.{222}".into(),
                class_name: "AudioEndpoint".into(),
                friendly_name: "Микрофон (Studio USB Microphone)".into(),
                desc: "".into(),
                enumerator: "SWD".into(),
                manufacturer: "".into(),
                container_id: "c2".into(),
                bt_battery: None,
                vid: None,
                pid: None,
            }));
            let mut map = HashMap::new();
            map.insert("c1".to_string(), vec![h_ep]);
            map.insert("c2".to_string(), vec![m_ep]);
            Self {
                headset_nodes: vec![h_media],
                mic_nodes: vec![m_media],
                map,
            }
        }
    }

    #[test]
    fn live_peripheral_scan_uses_generic_detection() {
        let mut mon = PeripheralMonitor::new();
        let devs = mon.force_refresh();
        for d in devs {
            println!(
                "PERIPH [{}] {:?} VID={:04X} PID={:04X} auto={:?} bat={:?}",
                d.name, d.kind, d.vid, d.pid, d.auto_transport, d.battery
            );
        }
    }
}
