#![cfg_attr(not(windows), allow(dead_code))]

use crate::tray::BatteryStatus;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Reading {
    percent: u8,
    charging: bool,
    keyboard: bool,
    low: bool,
    name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

pub fn show(statuses: &[(String, BatteryStatus)]) {
    #[cfg(windows)]
    imp::set(readings(statuses));
    #[cfg(not(windows))]
    let _ = statuses;
}

fn readings(statuses: &[(String, BatteryStatus)]) -> Vec<Reading> {
    statuses
        .iter()
        .map(|(_, b)| Reading {
            percent: b.percent.min(100),
            charging: b.charging,
            keyboard: b.keyboard,
            low: !b.charging && b.percent <= b.alert_threshold,
            name: b.name.clone(),
        })
        .collect()
}

fn label(reading: &Reading) -> String {
    format!("{}%", reading.percent)
}

fn tooltip(readings: &[Reading]) -> String {
    readings
        .iter()
        .map(|r| format!("{}: {}%{}", r.name, r.percent, if r.charging { " (Charging)" } else { "" }))
        .collect::<Vec<_>>()
        .join("\r\n")
}

fn text_rgb(low: bool, light: bool) -> [u8; 3] {
    if low {
        [239, 68, 68]
    } else if light {
        [28, 28, 28]
    } else {
        [255, 255, 255]
    }
}

fn scaled(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}

fn rgb(color: [u8; 4]) -> [u8; 3] {
    [color[0], color[1], color[2]]
}

fn highlight(light: bool) -> ([u8; 3], u32) {
    if light {
        ([0, 0, 0], 20)
    } else {
        ([255, 255, 255], 32)
    }
}

fn highlight_rect(width: i32, height: i32, dpi: u32) -> Rect {
    let (x, y) = (scaled(2, dpi), scaled(4, dpi));
    Rect { left: x, top: y, right: width - x, bottom: height - y }
}

fn coverage(x: i32, y: i32, area: Rect, radius: i32) -> u32 {
    if x < area.left || x >= area.right || y < area.top || y >= area.bottom {
        return 0;
    }
    let radius = radius.min((area.right - area.left) / 2).min((area.bottom - area.top) / 2);
    let (px, py, r) = (x as f32 + 0.5, y as f32 + 0.5, radius as f32);
    let cx = px.clamp(area.left as f32 + r, area.right as f32 - r);
    let cy = py.clamp(area.top as f32 + r, area.bottom as f32 - r);
    ((r + 0.5 - (px - cx).hypot(py - cy)).clamp(0.0, 1.0) * 255.0).round() as u32
}

fn pixel(color: [u8; 3], alpha: u32, shade: [u8; 3], under: u32) -> u32 {
    let under = under * (255 - alpha) / 255;
    let [red, green, blue] = std::array::from_fn(|i| (color[i] as u32 * alpha + shade[i] as u32 * under) / 255);
    ((alpha + under).max(1) << 24) | (red << 16) | (green << 8) | blue
}

fn layout(widths: &[(i32, i32, i32)], dpi: u32) -> (Vec<[i32; 4]>, i32) {
    if widths.is_empty() {
        return (Vec::new(), 0);
    }
    let (pad, gap, between) = (scaled(8, dpi), scaled(4, dpi), scaled(18, dpi));
    let mut x = pad;
    let slots = widths
        .iter()
        .map(|&(glyph, text, bolt)| {
            let text_x = x + glyph + gap;
            let bolt_x = text_x + text + if bolt > 0 { scaled(2, dpi) } else { 0 };
            let slot = [x, text_x, bolt_x, bolt_x + bolt];
            x = slot[3] + between;
            slot
        })
        .collect();
    (slots, x - between + pad)
}

fn place(taskbar: Rect, buttons: Rect, notify: Rect, monitor: Rect, width: i32) -> Option<Rect> {
    let height = taskbar.bottom - taskbar.top;
    let at_bottom = taskbar.bottom == monitor.bottom
        && height > 0
        && height * 2 < monitor.bottom - monitor.top
        && taskbar.right - taskbar.left > height;
    let left = notify.left - width;
    let fits = notify.left <= taskbar.right && left >= taskbar.left.max(buttons.right) && width > 0;
    (at_bottom && fits).then_some(Rect { left, top: taskbar.top, right: notify.left, bottom: taskbar.bottom })
}

fn covers(window: Rect, monitor: Rect) -> bool {
    window.left <= monitor.left && window.top <= monitor.top && window.right >= monitor.right && window.bottom >= monitor.bottom
}

#[cfg(windows)]
mod imp {
    use super::{coverage, covers, highlight, highlight_rect, label, layout, pixel, place, rgb, scaled, text_rgb, tooltip, Reading, Rect};
    use std::cell::Cell;
    use std::ptr::{null, null_mut};
    use std::sync::{Mutex, MutexGuard, PoisonError};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
    use windows_sys::Win32::UI::Controls::*;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    struct Shared {
        readings: Vec<Reading>,
        hwnd: usize,
        running: bool,
    }

    static SHARED: Mutex<Shared> = Mutex::new(Shared { readings: Vec::new(), hwnd: 0, running: false });
    const WM_REFRESH: u32 = WM_APP + 1;
    const TICK: usize = 1;

    thread_local! {
        static WINDOW: Cell<usize> = const { Cell::new(0) };
        static TIP: Cell<usize> = const { Cell::new(0) };
        static TOOL: Cell<bool> = const { Cell::new(false) };
        static HOVER: Cell<bool> = const { Cell::new(false) };
        static LAST: std::cell::RefCell<Option<(Vec<Reading>, [Rect; 4], u32, bool)>> = const { std::cell::RefCell::new(None) };
    }

    fn lock() -> MutexGuard<'static, Shared> {
        SHARED.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    pub fn set(readings: Vec<Reading>) {
        let mut shared = lock();
        if shared.readings == readings {
            return;
        }
        shared.readings = readings;
        if shared.hwnd != 0 {
            unsafe { PostMessageW(shared.hwnd as HWND, WM_REFRESH, 0, 0) };
        } else if !shared.running && !shared.readings.is_empty() {
            shared.running = std::thread::Builder::new().name("taskbar-widget".into()).spawn(run).is_ok();
            if !shared.running {
                shared.readings.clear();
            }
        }
    }

    fn run() {
        unsafe {
            let class = wide("OpenMouse.TaskbarBatteries");
            let instance = GetModuleHandleW(null());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                ..Default::default()
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                class.as_ptr(),
                class.as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                let mut shared = lock();
                shared.running = false;
                shared.readings.clear();
                return;
            }
            lock().hwnd = hwnd as usize;
            WINDOW.with(|w| w.set(hwnd as usize));
            let controls = INITCOMMONCONTROLSEX { dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_WIN95_CLASSES };
            InitCommonControlsEx(&controls);
            let tip = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                TOOLTIPS_CLASSW,
                null(),
                WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                hwnd,
                null_mut(),
                instance,
                null(),
            );
            TIP.with(|t| t.set(tip as usize));
            SendMessageW(tip, TTM_SETMAXTIPWIDTH, 0, 4096);
            SetTimer(hwnd, TICK, 250, None);
            let hook = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                null_mut(),
                Some(on_foreground),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
            tick(hwnd, true);
            let mut message = MSG::default();
            while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            if !hook.is_null() {
                UnhookWinEvent(hook);
            }
        }
    }

    unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
        let hwnd = WINDOW.with(Cell::get);
        if hwnd != 0 {
            PostMessageW(hwnd as HWND, WM_REFRESH, 0, 0);
        }
    }

    unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match message {
            WM_TIMER | WM_REFRESH => {
                tick(hwnd, message == WM_REFRESH);
                0
            }
            WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
            WM_MOUSEMOVE => {
                if !HOVER.with(|h| h.replace(true)) {
                    let mut track = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    TrackMouseEvent(&mut track);
                    tick(hwnd, true);
                }
                0
            }
            WM_MOUSELEAVE => {
                HOVER.with(|h| h.set(false));
                tick(hwnd, true);
                0
            }
            WM_LBUTTONUP => {
                crate::tray::request_show();
                0
            }
            WM_DESTROY => {
                WINDOW.with(|w| w.set(0));
                TIP.with(|t| t.set(0));
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }

    fn rect_of(hwnd: HWND) -> Option<Rect> {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        (unsafe { GetWindowRect(hwnd, &mut r) } != 0).then_some(Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
    }

    unsafe fn class_is(hwnd: HWND, names: &[&str]) -> bool {
        let mut buffer = [0u16; 64];
        let length = GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32).max(0) as usize;
        let class = String::from_utf16_lossy(&buffer[..length]);
        names.contains(&class.as_str())
    }

    unsafe fn tick(hwnd: HWND, force: bool) {
        let readings = {
            let mut shared = lock();
            if shared.readings.is_empty() {
                shared.hwnd = 0;
                shared.running = false;
                None
            } else {
                Some(shared.readings.clone())
            }
        };
        let Some(readings) = readings else {
            DestroyWindow(hwnd);
            return;
        };
        let key = geometry().map(|(taskbar, bar, buttons, notify, monitor)| {
            (readings.clone(), [bar, buttons, notify, monitor], GetDpiForWindow(taskbar), crate::tray::light_taskbar())
        });
        if !force && key.is_some() && LAST.with(|last| *last.borrow() == key) {
            return;
        }
        let shown = draw(hwnd, &readings);
        if !shown {
            ShowWindow(hwnd, SW_HIDE);
        }
        LAST.with(|last| *last.borrow_mut() = if shown { key } else { None });
    }

    unsafe fn geometry() -> Option<(HWND, Rect, Rect, Rect, Rect)> {
        let taskbar = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
        if taskbar.is_null() || IsWindowVisible(taskbar) == 0 {
            return None;
        }
        let notify = FindWindowExW(taskbar, null_mut(), wide("TrayNotifyWnd").as_ptr(), null());
        if notify.is_null() {
            return None;
        }
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..std::mem::zeroed() };
        if GetMonitorInfoW(MonitorFromWindow(taskbar, MONITOR_DEFAULTTONEAREST), &mut info) == 0 {
            return None;
        }
        let m = info.rcMonitor;
        let monitor = Rect { left: m.left, top: m.top, right: m.right, bottom: m.bottom };
        let foreground = GetForegroundWindow();
        if !foreground.is_null()
            && foreground != taskbar
            && !class_is(foreground, &["Progman", "WorkerW"])
            && rect_of(foreground).is_some_and(|r| covers(r, monitor))
        {
            return None;
        }
        let bar = rect_of(taskbar)?;
        let rebar = FindWindowExW(taskbar, null_mut(), wide("ReBarWindow32").as_ptr(), null());
        let buttons = if rebar.is_null() { None } else { rect_of(rebar) }.unwrap_or(Rect { right: bar.left, ..bar });
        Some((taskbar, bar, buttons, rect_of(notify)?, monitor))
    }

    unsafe fn font(height: i32, face: &str, weight: u32) -> HFONT {
        CreateFontW(
            -height,
            0,
            0,
            0,
            weight as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            0,
            wide(face).as_ptr(),
        )
    }

    unsafe fn measure(dc: HDC, text: &[u16]) -> SIZE {
        let mut size = SIZE { cx: 0, cy: 0 };
        GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut size);
        size
    }

    unsafe fn retool(hwnd: HWND, text: &str, width: i32, height: i32) {
        let tip = TIP.with(Cell::get) as HWND;
        if tip.is_null() {
            return;
        }
        let mut text = wide(text);
        let info = TTTOOLINFOW {
            cbSize: std::mem::offset_of!(TTTOOLINFOW, lpReserved) as u32,
            uFlags: TTF_SUBCLASS,
            hwnd,
            rect: RECT { left: 0, top: 0, right: width, bottom: height },
            lpszText: text.as_mut_ptr(),
            ..Default::default()
        };
        let message = if TOOL.with(|t| t.replace(true)) {
            SendMessageW(tip, TTM_NEWTOOLRECTW, 0, &info as *const _ as LPARAM);
            TTM_UPDATETIPTEXTW
        } else {
            TTM_ADDTOOLW
        };
        SendMessageW(tip, message, 0, &info as *const _ as LPARAM);
    }

    unsafe fn draw(hwnd: HWND, readings: &[Reading]) -> bool {
        let Some((taskbar, bar, buttons, notify, monitor)) = geometry() else { return false };
        let dpi = GetDpiForWindow(taskbar).max(96);
        let light = crate::tray::light_taskbar();
        let screen = GetDC(null_mut());
        let dc = CreateCompatibleDC(screen);
        let fonts = [
            font(scaled(16, dpi), "Segoe MDL2 Assets", FW_NORMAL),
            font(scaled(12, dpi), "Segoe UI", FW_SEMIBOLD),
            font(scaled(12, dpi), "Segoe MDL2 Assets", FW_NORMAL),
        ];
        let old_font = SelectObject(dc, fonts[0] as HGDIOBJ);
        let texts: Vec<[Vec<u16>; 3]> = readings
            .iter()
            .map(|r| {
                let glyph = if r.keyboard { "\u{E765}" } else { "\u{E962}" };
                let bolt = if r.charging { "\u{E945}" } else { "" };
                [glyph.encode_utf16().collect(), label(r).encode_utf16().collect(), bolt.encode_utf16().collect()]
            })
            .collect();
        let sizes: Vec<[SIZE; 3]> = texts
            .iter()
            .map(|t| {
                std::array::from_fn(|i| {
                    SelectObject(dc, fonts[i] as HGDIOBJ);
                    measure(dc, &t[i])
                })
            })
            .collect();
        let widths: Vec<(i32, i32, i32)> = sizes.iter().map(|s| (s[0].cx, s[1].cx, s[2].cx)).collect();
        let (slots, width) = layout(&widths, dpi);
        let placed = place(bar, buttons, notify, monitor, width);
        let mut shown = false;
        if let Some(at) = placed {
            let height = at.bottom - at.top;
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut bits: *mut core::ffi::c_void = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if !bitmap.is_null() && !bits.is_null() {
                let old_bitmap = SelectObject(dc, bitmap as HGDIOBJ);
                let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (width * height) as usize);
                pixels.fill(0);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, 0x00FF_FFFF);
                for ((text, size), slot) in texts.iter().zip(&sizes).zip(&slots) {
                    let top = (height - size[1].cy) / 2;
                    let rows = [(height - size[0].cy) / 2, top, top + (size[1].cy - size[2].cy) / 2];
                    for i in 0..3 {
                        SelectObject(dc, fonts[i] as HGDIOBJ);
                        TextOutW(dc, slot[i], rows[i], text[i].as_ptr(), text[i].len() as i32);
                    }
                }
                GdiFlush();
                let span = |start: i32, end: i32| start.clamp(0, width) as usize..end.clamp(0, width) as usize;
                let mut row = vec![text_rgb(false, light); width as usize];
                for (r, slot) in readings.iter().zip(&slots) {
                    if r.low {
                        row[span(slot[1], slot[2])].fill(text_rgb(true, light));
                    }
                    row[span(slot[2], slot[3])].fill(rgb(crate::tray::level_color(r.percent, true)));
                }
                let (shade, strength) = highlight(light);
                let area = highlight_rect(width, height, dpi);
                let hover = HOVER.with(Cell::get);
                for (i, p) in pixels.iter_mut().enumerate() {
                    let (x, y) = (i as i32 % width, i as i32 / width);
                    let under = if hover { strength * coverage(x, y, area, scaled(4, dpi)) / 255 } else { 0 };
                    *p = pixel(row[x as usize], (*p >> 8) & 0xFF, shade, under);
                }
                let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
                let origin = POINT { x: 0, y: 0 };
                let position = POINT { x: at.left, y: at.top };
                let size = SIZE { cx: width, cy: height };
                shown = UpdateLayeredWindow(hwnd, screen, &position, &size, dc, &origin, 0, &blend, ULW_ALPHA) != 0;
                if shown {
                    SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                    retool(hwnd, &tooltip(readings), width, height);
                }
                SelectObject(dc, old_bitmap);
            }
            if !bitmap.is_null() {
                DeleteObject(bitmap as HGDIOBJ);
            }
        }
        SelectObject(dc, old_font);
        for f in fonts {
            DeleteObject(f as HGDIOBJ);
        }
        DeleteDC(dc);
        ReleaseDC(null_mut(), screen);
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray::TrayBatteryTheme;

    fn status(percent: u8, charging: bool, keyboard: bool) -> (String, BatteryStatus) {
        (
            format!("key-{percent}"),
            BatteryStatus {
                name: "Device".into(),
                percent,
                charging,
                theme: TrayBatteryTheme::Classic,
                alert_threshold: 20,
                estimate: None,
                light_taskbar: false,
                keyboard,
            },
        )
    }

    #[test]
    fn readings_keep_order_kind_name_and_flag_low_only_when_draining() {
        let got = readings(&[status(93, false, false), status(20, false, true), status(10, true, false)]);
        assert_eq!(
            got,
            [
                Reading { percent: 93, charging: false, keyboard: false, low: false, name: "Device".into() },
                Reading { percent: 20, charging: false, keyboard: true, low: true, name: "Device".into() },
                Reading { percent: 10, charging: true, keyboard: false, low: false, name: "Device".into() },
            ]
        );
        assert!(readings(&[]).is_empty());
    }

    #[test]
    fn tooltip_lists_every_device_in_order_with_charging() {
        let mut headset = status(10, false, false);
        headset.1.name = "EDIFIER WH950NB".into();
        let mut mouse = status(53, true, false);
        mouse.1.name = "Razer DeathAdder V3 Pro".into();
        assert_eq!(tooltip(&readings(&[headset, mouse])), "EDIFIER WH950NB: 10%\r\nRazer DeathAdder V3 Pro: 53% (Charging)");
        assert_eq!(tooltip(&readings(&[status(7, false, true)])), "Device: 7%");
        assert_eq!(tooltip(&[]), "");
    }

    #[test]
    fn labels_and_colors_follow_level_and_taskbar_theme() {
        assert_eq!(label(&readings(&[status(7, false, false)])[0]), "7%");
        assert_eq!(label(&readings(&[status(100, true, false)])[0]), "100%");
        assert_eq!(text_rgb(false, false), [255, 255, 255]);
        assert_eq!(text_rgb(false, true), [28, 28, 28]);
        assert_eq!(text_rgb(true, true), text_rgb(true, false));
    }

    #[test]
    fn layout_pads_scales_and_puts_the_bolt_after_the_percent() {
        assert_eq!(layout(&[], 96), (Vec::new(), 0));
        let (slots, width) = layout(&[(16, 24, 0), (16, 30, 10)], 96);
        assert_eq!(slots, [[8, 28, 52, 52], [70, 90, 122, 132]]);
        assert_eq!(width, 132 + 8);
        let area = highlight_rect(width, 48, 96);
        assert_eq!(area, Rect { left: 2, top: 4, right: 138, bottom: 44 });
        assert!(area.left < slots[0][0] && area.right > slots[1][3]);
        assert_eq!(highlight_rect(70, 72, 144), Rect { left: 3, top: 6, right: 67, bottom: 66 });
        let (slots, width) = layout(&[(16, 24, 0)], 144);
        assert_eq!(slots, [[12, 34, 58, 58]]);
        assert_eq!(width, 58 + 12);
    }

    #[test]
    fn highlight_is_a_rounded_translucent_rect_under_the_text() {
        let area = Rect { left: 2, top: 4, right: 138, bottom: 44 };
        assert_eq!(coverage(70, 24, area, 4), 255);
        assert_eq!(coverage(2, 24, area, 4), 255);
        assert_eq!(coverage(1, 24, area, 4), 0);
        assert_eq!(coverage(70, 44, area, 4), 0);
        assert_eq!(coverage(2, 4, area, 4), 0);
        assert!((1..255).contains(&coverage(3, 5, area, 4)));
        assert_eq!(highlight(false), ([255, 255, 255], 32));
        assert_eq!(highlight(true), ([0, 0, 0], 20));
        assert_eq!(pixel([255, 255, 255], 0, [255, 255, 255], 0), 1 << 24);
        assert_eq!(pixel([255, 255, 255], 0, [255, 255, 255], 32), 0x2020_2020);
        assert_eq!(pixel([239, 68, 68], 255, [255, 255, 255], 32), 0xFFEF_4444);
        assert_eq!(pixel([0, 0, 0], 128, [255, 255, 255], 32), (143 << 24) | 0x000F_0F0F);
    }

    #[test]
    fn places_left_of_the_tray_only_on_a_visible_bottom_taskbar() {
        let monitor = Rect { left: 0, top: 0, right: 1920, bottom: 1080 };
        let bar = Rect { left: 0, top: 1032, right: 1920, bottom: 1080 };
        let notify = Rect { left: 1700, top: 1032, right: 1920, bottom: 1080 };
        let buttons = Rect { left: 851, top: 1032, right: 1027, bottom: 1080 };
        assert_eq!(place(bar, buttons, notify, monitor, 120), Some(Rect { left: 1580, top: 1032, right: 1700, bottom: 1080 }));
        let hidden = Rect { top: 1078, bottom: 1126, ..bar };
        assert_eq!(place(hidden, buttons, notify, monitor, 120), None);
        let top = Rect { top: 0, bottom: 48, ..bar };
        assert_eq!(place(top, buttons, notify, monitor, 120), None);
        let side = Rect { left: 0, top: 0, right: 60, bottom: 1080 };
        assert_eq!(place(side, buttons, notify, monitor, 120), None);
        assert_eq!(place(bar, buttons, Rect { left: 50, ..notify }, monitor, 120), None);
        assert_eq!(place(bar, buttons, notify, monitor, 0), None);
        let crowded = Rect { right: 1620, ..buttons };
        assert_eq!(place(bar, crowded, notify, monitor, 120), None);
        assert_eq!(place(bar, Rect { right: 1580, ..buttons }, notify, monitor, 120).map(|r| r.left), Some(1580));
    }

    #[test]
    fn only_a_window_covering_the_whole_monitor_counts_as_fullscreen() {
        let monitor = Rect { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert!(covers(monitor, monitor));
        assert!(covers(Rect { left: -8, top: -8, right: 1928, bottom: 1088 }, monitor));
        assert!(!covers(Rect { bottom: 1032, ..monitor }, monitor));
    }
}
