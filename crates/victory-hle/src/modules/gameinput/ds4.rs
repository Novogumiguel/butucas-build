//! A DualShock 4 or a DualSense on USB, read as a HID device: XInput does
//! not list Sony pads, so without this one only reached the title through
//! Steam or a remapping driver. Its input report 0x01 (64 bytes) is decoded
//! into the console pad ([`decode`], [`decode_dualsense`]); a thread of its
//! own reads the reports and looks for the pad again a second after it is
//! gone. The prompts show PlayStation buttons while a Sony pad was the
//! last device used (`Host::sony`).
//!
//! shortcut: no rumble and no light bar (output report 0x05), no Bluetooth
//! for the DualShock 4 (report 0x11, two bytes further on). The DualSense
//! is decoded from the layout Sony's reports are documented with and has
//! not been tried on a pad here: its Bluetooth report 0x31 is read, and its
//! short Bluetooth report 0x01 as the DualShock 4's.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;

/// Sony's vendor number and the DualShock 4's products: first model, second
/// model, the wireless adapter.
const VENDOR: &str = "vid_054c";
const PRODUCTS: [&str; 3] = ["pid_05c4", "pid_09cc", "pid_0ba0"];
/// The DualSense and the DualSense Edge.
const DUALSENSE: [&str; 2] = ["pid_0ce6", "pid_0df2"];
/// Input reports on USB.
const REPORT_ID: u8 = 0x01;
const REPORT_LEN: usize = 64;
/// How long to wait before looking for a pad again.
const RESCAN: Duration = Duration::from_secs(1);

/// Face buttons in the high nibble of byte 5, the rest in byte 6 and 7:
/// (byte, bit, console button). Cross, circle, square and triangle stand
/// where A, B, X and Y do on a console pad; the touchpad's click is View, as
/// Share is.
const BUTTONS: [(usize, u8, u32); 11] = [
    (5, 0x10, X), // square
    (5, 0x20, A), // cross
    (5, 0x40, B), // circle
    (5, 0x80, Y), // triangle
    (6, 0x01, LEFT_SHOULDER),
    (6, 0x02, RIGHT_SHOULDER),
    (6, 0x10, VIEW), // share
    (6, 0x20, MENU), // options
    (6, 0x40, LEFT_STICK),
    (6, 0x80, RIGHT_STICK),
    (7, 0x02, VIEW), // touchpad click
];

/// The d-pad, a hat in the low nibble of byte 5: 0 up, clockwise in eighths,
/// 8 and above released.
const HAT: [u32; 8] = [
    UP,
    UP | RIGHT,
    RIGHT,
    DOWN | RIGHT,
    DOWN,
    DOWN | LEFT,
    LEFT,
    UP | LEFT,
];

/// One USB input report as a console pad, `None` for another report.
/// Sticks: 0 is left and up, 255 right and down, 128 the middle.
pub(super) fn decode(report: &[u8]) -> Option<PadState> {
    if report.len() < 10 || report[0] != REPORT_ID {
        return None;
    }
    let axis = |v: u8| ((f32::from(v) - 128.0) / 127.0).clamp(-1.0, 1.0);
    let hat = HAT.get(usize::from(report[5] & 0x0F)).copied().unwrap_or(0);
    let buttons = BUTTONS
        .iter()
        .filter(|&&(byte, bit, _)| report[byte] & bit != 0)
        .fold(hat, |all, &(_, _, button)| all | button);
    Some(PadState {
        buttons,
        left_trigger: f32::from(report[8]) / 255.0,
        right_trigger: f32::from(report[9]) / 255.0,
        left_x: axis(report[1]),
        left_y: -axis(report[2]),
        right_x: axis(report[3]),
        right_y: -axis(report[4]),
    })
}

/// Whether a HID interface path names a DualShock 4.
fn is_ds4(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    path.contains(VENDOR) && PRODUCTS.iter().any(|p| path.contains(p))
}

/// Whether a HID interface path names a DualSense.
fn is_dualsense(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    path.contains(VENDOR) && DUALSENSE.iter().any(|p| path.contains(p))
}

/// Whether a HID interface path names a Sony pad this module reads.
fn is_sony_pad(path: &str) -> bool {
    is_ds4(path) || is_dualsense(path)
}

/// A DualSense's input report as a console pad, `None` for another report:
/// 0x01 on USB (64 bytes: sticks and triggers from byte 1, the hat and face
/// buttons in byte 8, the shoulders and sticks in byte 9, the PlayStation and
/// touchpad buttons in byte 10), 0x31 on Bluetooth (the same one byte on),
/// and the short 0x01 of Bluetooth as a DualShock 4's.
pub(super) fn decode_dualsense(report: &[u8]) -> Option<PadState> {
    const BUTTONS: [(usize, u8, u32); 12] = [
        (0, 0x10, X), // square
        (0, 0x20, A), // cross
        (0, 0x40, B), // circle
        (0, 0x80, Y), // triangle
        (1, 0x01, LEFT_SHOULDER),
        (1, 0x02, RIGHT_SHOULDER),
        (1, 0x10, VIEW), // create
        (1, 0x20, MENU), // options
        (1, 0x40, LEFT_STICK),
        (1, 0x80, RIGHT_STICK),
        (2, 0x02, VIEW), // touchpad click
        (2, 0x01, MENU), // PS button
    ];
    let body = match (report.first()?, report.len()) {
        (0x01, 64..) => &report[1..],
        (0x31, 12..) => &report[2..],
        (0x01, _) => return decode(report),
        _ => return None,
    };
    if body.len() < 10 {
        return None;
    }
    let axis = |v: u8| ((f32::from(v) - 128.0) / 127.0).clamp(-1.0, 1.0);
    let hat = HAT.get(usize::from(body[7] & 0x0F)).copied().unwrap_or(0);
    let buttons = BUTTONS
        .iter()
        .filter(|&&(byte, bit, _)| body[7 + byte] & bit != 0)
        .fold(hat, |all, &(_, _, button)| all | button);
    Some(PadState {
        buttons,
        left_trigger: f32::from(body[4]) / 255.0,
        right_trigger: f32::from(body[5]) / 255.0,
        left_x: axis(body[0]),
        left_y: -axis(body[1]),
        right_x: axis(body[2]),
        right_y: -axis(body[3]),
    })
}

/// A Sony pad's report as a console pad: the DualSense by its path.
fn decode_for(dualsense: bool, report: &[u8]) -> Option<PadState> {
    if dualsense { decode_dualsense(report) } else { decode(report) }
}

/// The latest state of a connected DualShock 4, kept by its thread.
pub(super) struct Reader {
    latest: Arc<Mutex<Option<PadState>>>,
}

impl Reader {
    /// Starts the thread that looks for a pad and reads it.
    pub(super) fn start() -> Reader {
        let latest = Arc::new(Mutex::new(None));
        let shared = Arc::clone(&latest);
        let spawned = std::thread::Builder::new()
            .name("victory dualshock 4".into())
            .spawn(move || {
                loop {
                    if let Some(path) = windows::find(is_sony_pad) {
                        let dualsense = is_dualsense(&path);
                        tracing::info!(%path, dualsense, "Sony pad connected");
                        windows::read(&path, |report| {
                            if let Some(pad) = decode_for(dualsense, report) {
                                *lock(&shared) = Some(pad);
                            }
                            true
                        });
                        *lock(&shared) = None;
                        tracing::info!("Sony pad disconnected");
                    }
                    std::thread::sleep(RESCAN);
                }
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, id = "E-HLE-GAMEINPUT-DS4-DUALSHOCK-4-THREAD", "no DualShock 4 thread");
        }
        Reader { latest }
    }

    /// The pad as it was last read; `None` while none is connected.
    pub(super) fn pad(&self) -> Option<PadState> {
        *lock(&self.latest)
    }
}

/// The host's side: finding the pad among HID interfaces, reading it.
mod windows {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_Device_Interface_List_SizeW,
        CM_Get_Device_Interface_ListW, CR_SUCCESS,
    };
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile,
    };
    use windows_sys::core::GUID;

    use super::REPORT_LEN;

    /// `GUID_DEVINTERFACE_HID`.
    const HID: GUID = GUID::from_u128(0x4d1e55b2_f16f_11cf_88cb_001111000030);

    /// The first present HID interface whose path `wanted` takes.
    pub(super) fn find(wanted: impl Fn(&str) -> bool) -> Option<String> {
        let mut len = 0u32;
        // SAFETY: plain queries into a buffer of the length asked for.
        let list = unsafe {
            if CM_Get_Device_Interface_List_SizeW(
                &mut len,
                &HID,
                std::ptr::null(),
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            ) != CR_SUCCESS
            {
                return None;
            }
            let mut list = vec![0u16; len as usize];
            if CM_Get_Device_Interface_ListW(
                &HID,
                std::ptr::null(),
                list.as_mut_ptr(),
                len,
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            ) != CR_SUCCESS
            {
                return None;
            }
            list
        };
        // Paths one after another, each ended by a 0, the list by another.
        list.split(|&c| c == 0)
            .filter(|p| !p.is_empty())
            .map(String::from_utf16_lossy)
            .find(|p| wanted(p))
    }

    /// Reads input reports from the interface at `path` while `each` says
    /// so and the reads work (they fail once the pad is unplugged).
    pub(super) fn read(path: &str, mut each: impl FnMut(&[u8]) -> bool) {
        let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
        // SAFETY: a 0-ended path; the handle is closed below.
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            tracing::warn!(error = %std::io::Error::last_os_error(), id = "E-HLE-GAMEINPUT-DS4-SONY-PAD-OPENED", "Sony pad not opened");
            return;
        }
        let mut report = [0u8; REPORT_LEN];
        loop {
            let mut got = 0u32;
            // SAFETY: room for `REPORT_LEN` bytes; a synchronous handle.
            let ok = unsafe {
                ReadFile(
                    handle,
                    report.as_mut_ptr(),
                    REPORT_LEN as u32,
                    &mut got,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 || !each(&report[..got as usize]) {
                break;
            }
        }
        // SAFETY: ours, opened above.
        unsafe { CloseHandle(handle) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A report with everything released: sticks in the middle, hat 8.
    fn idle() -> [u8; REPORT_LEN] {
        let mut r = [0u8; REPORT_LEN];
        r[0] = REPORT_ID;
        r[1..5].copy_from_slice(&[128; 4]);
        r[5] = 0x08;
        r
    }

    #[test]
    fn a_released_pad_reads_as_nothing_pressed() {
        assert_eq!(decode(&idle()), Some(PadState::default()));
    }

    #[test]
    fn buttons_hat_triggers_and_sticks_map_to_the_console_pad() {
        let mut r = idle();
        r[5] = 0x20 | 0x80 | 0x01; // cross, triangle, hat up-right
        r[6] = 0x01 | 0x20 | 0x80; // L1, options, R3
        r[7] = 0x02; // touchpad click
        r[8] = 255;
        r[9] = 51;
        r[1] = 255; // left stick right
        r[2] = 0; // left stick up
        r[3] = 0; // right stick left
        r[4] = 255; // right stick down
        let pad = decode(&r).unwrap();
        assert_eq!(
            pad.buttons,
            A | Y | UP | RIGHT | LEFT_SHOULDER | MENU | RIGHT_STICK | VIEW
        );
        assert_eq!((pad.left_trigger, pad.right_trigger), (1.0, 0.2));
        assert_eq!((pad.left_x, pad.left_y), (1.0, 1.0));
        assert_eq!((pad.right_x, pad.right_y), (-1.0, -1.0));
    }

    /// A DualSense report with everything released.
    fn idle_dualsense() -> [u8; 64] {
        let mut r = [0u8; 64];
        r[0] = REPORT_ID;
        r[1..5].copy_from_slice(&[128; 4]);
        r[8] = 0x08;
        r
    }

    #[test]
    fn a_dualsense_reads_as_the_console_pad() {
        assert_eq!(decode_dualsense(&idle_dualsense()), Some(PadState::default()));
        let mut r = idle_dualsense();
        r[5] = 255; // L2
        r[6] = 102; // R2
        r[8] = 0x20 | 0x40 | 0x02; // cross, circle, hat right
        r[9] = 0x01 | 0x02 | 0x20 | 0x40; // L1, R1, options, L3
        r[10] = 0x02; // touchpad
        r[1] = 0; // left stick left
        r[2] = 0; // left stick up
        let pad = decode_dualsense(&r).unwrap();
        assert_eq!(pad.buttons, A | B | RIGHT | LEFT_SHOULDER | RIGHT_SHOULDER | MENU | LEFT_STICK | VIEW);
        assert_eq!((pad.left_trigger, pad.right_trigger), (1.0, 0.4));
        assert_eq!((pad.left_x, pad.left_y), (-1.0, 1.0));
    }

    #[test]
    fn a_dualsense_over_bluetooth_reads_the_same() {
        let usb = idle_dualsense();
        let mut bt = [0u8; 78];
        bt[0] = 0x31;
        bt[2..2 + 63].copy_from_slice(&usb[1..]);
        bt[2 + 7] = 0x08 | 0x80; // triangle
        let pad = decode_dualsense(&bt).unwrap();
        assert_eq!(pad.buttons, Y);
        // The short report is a DualShock 4's.
        let mut short = [0u8; 10];
        short[0] = 0x01;
        short[1..5].copy_from_slice(&[128; 4]);
        short[5] = 0x08 | 0x10;
        assert_eq!(decode_dualsense(&short).unwrap().buttons, X);
        assert_eq!(decode_dualsense(&[0x05, 0, 0]), None);
    }

    #[test]
    fn other_reports_and_short_ones_are_not_read() {
        let mut r = idle();
        r[0] = 0x11;
        assert_eq!(decode(&r), None);
        assert_eq!(decode(&idle()[..9]), None);
    }

    /// With a DualShock 4 on USB: `cargo test -p victory-hle --lib ds4::tests::a_connected -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn a_connected_pad_is_found_and_read() {
        let path = windows::find(is_ds4).expect("no DualShock 4 on USB");
        let mut n = 0;
        let mut last = None;
        let started = std::time::Instant::now();
        windows::read(&path, |report| {
            n += 1;
            last = decode(report);
            n < 250 && started.elapsed() < Duration::from_secs(3)
        });
        eprintln!("{path}: {n} reports, last {last:?}");
    }

    #[test]
    fn only_dualshock_4_paths_are_taken() {
        assert!(is_ds4(
            r"\\?\HID#VID_054C&PID_09CC&MI_03#a&31b579ab&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}"
        ));
        assert!(is_ds4(
            r"\\?\hid#vid_054c&pid_05c4#7&1&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}"
        ));
        assert!(!is_ds4(
            r"\\?\HID#VID_054C&PID_0CE6&MI_03#x#{4d1e55b2-f16f-11cf-88cb-001111000030}"
        ));
        assert!(is_dualsense(
            r"\\?\HID#VID_054C&PID_0CE6&MI_03#x#{4d1e55b2-f16f-11cf-88cb-001111000030}"
        ));
        assert!(is_sony_pad(
            r"\\?\HID#VID_054C&PID_0DF2#x#{4d1e55b2-f16f-11cf-88cb-001111000030}"
        ));
        assert!(!is_sony_pad(
            r"\\?\HID#VID_054C&PID_0000#x#{4d1e55b2-f16f-11cf-88cb-001111000030}"
        ));
        assert!(!is_ds4(
            r"\\?\HID#VID_046D&PID_C545&MI_02#x#{4d1e55b2-f16f-11cf-88cb-001111000030}"
        ));
    }
}
