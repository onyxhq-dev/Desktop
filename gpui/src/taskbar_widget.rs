#![cfg_attr(not(windows), allow(dead_code))]

use crate::tray::BatteryStatus;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Reading {
    percent: u8,
    charging: bool,
    keyboard: bool,
    low: bool,
    name: String,
    estimate: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TaskbarSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl TaskbarSize {
    pub const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "small" => Self::Small,
            "large" => Self::Large,
            _ => Self::Medium,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Small => "Small",
            Self::Medium => "Medium",
            Self::Large => "Large",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Small => "Compact digits",
            Self::Medium => "Default",
            Self::Large => "Bigger digits",
        }
    }

    fn digits(self) -> u32 {
        match self {
            Self::Small => 10,
            Self::Medium => 12,
            Self::Large => 14,
        }
    }
}

pub fn show(statuses: &[(String, BatteryStatus)], size: TaskbarSize) {
    #[cfg(windows)]
    imp::set(readings(statuses), size);
    #[cfg(not(windows))]
    let _ = (statuses, size);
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
            estimate: b.estimate.clone(),
        })
        .collect()
}

const PERCENT_SIGN: [u8; 7] = [0b11000, 0b11001, 0b00010, 0b00100, 0b01000, 0b10011, 0b00011];

fn glyphs(percent: u8) -> Vec<(i32, &'static [u8; 7])> {
    use crate::tray::{DIGITS_5X7, NARROW_ONE, NARROW_ZERO};
    let mut glyphs = if percent >= 100 {
        vec![(3, &NARROW_ONE), (4, &NARROW_ZERO), (4, &NARROW_ZERO)]
    } else if percent >= 10 {
        vec![(5, &DIGITS_5X7[percent as usize / 10]), (5, &DIGITS_5X7[percent as usize % 10])]
    } else {
        vec![(5, &DIGITS_5X7[percent as usize])]
    };
    glyphs.push((5, &PERCENT_SIGN));
    glyphs
}

fn digit_height(dpi: u32) -> i32 {
    scaled(14, dpi).max(7)
}

fn percent_width(percent: u8, height: i32) -> i32 {
    let glyphs = glyphs(percent);
    ((glyphs.iter().map(|g| g.0).sum::<i32>() + glyphs.len() as i32 - 1) * height + 3) / 7
}

fn percent_mark(percent: u8, height: i32) -> Mark {
    let columns: Vec<Option<(&[u8; 7], i32)>> = glyphs(percent)
        .into_iter()
        .enumerate()
        .flat_map(|(i, (w, rows))| (i > 0).then_some(None).into_iter().chain((0..w).map(move |c| Some((rows, w - 1 - c)))))
        .collect();
    let width = percent_width(percent, height);
    let unit = |p: i32| ((2 * p + 1) * 7 / (2 * height)) as usize;
    let cells = (0..width * height)
        .map(|i| {
            let lit = columns.get(unit(i % width)).copied().flatten().is_some_and(|(rows, bit)| rows[unit(i / width)] >> bit & 1 != 0);
            (if lit { 255 } else { 0 }, 0)
        })
        .collect();
    Mark { width, height, cells }
}

fn tooltip(readings: &[Reading]) -> String {
    readings
        .iter()
        .map(|r| {
            let line = format!("{}: {}%{}", r.name, r.percent, if r.charging { " (Charging)" } else { "" });
            match &r.estimate {
                Some(estimate) => format!("{line} - {estimate}"),
                None => line,
            }
        })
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

fn mark_dpi(content: u32) -> u32 {
    content * 4 / 3
}

fn content_dpi(dpi: u32, size: TaskbarSize) -> u32 {
    dpi * size.digits() / 14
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

const GREEN: [u8; 3] = [0x69, 0xD2, 0x8D];

struct Mark {
    width: i32,
    height: i32,
    cells: Vec<(u8, u8)>,
}

fn rounded_box(x: f32, y: f32, center: (f32, f32), half: (f32, f32), radius: f32) -> f32 {
    let radius = radius.min(half.0).min(half.1);
    let qx = (x - center.0).abs() - half.0 + radius;
    let qy = (y - center.1).abs() - half.1 + radius;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius
}

fn fill(distance: f32) -> f32 {
    (0.5 - distance).clamp(0.0, 1.0)
}

fn snap(center: f32, size: f32) -> f32 {
    (center - size / 2.0).round() + size / 2.0
}

fn mark(keyboard: bool, dpi: u32) -> Mark {
    let scale = dpi as f32 / 96.0;
    let stroke = 1.4 * scale;
    let height = scaled(if keyboard { 13 } else { 15 }, dpi);
    let h = height as f32;
    let thin = (scale / 1.5).round().max(1.0);
    let mut width = if keyboard { (h * 1.55).round() as i32 } else { (h * 0.68).round() as i32 | 1 };
    let key = (0.1 * h).round().max(1.0);
    let pitch = ((width as f32 - 2.0 * stroke - 2.2 * scale - key) / 5.0).round().max(2.0 * key);
    let most = ((width as f32 - 2.0 * stroke - 2.2 * scale - key + 0.5) / pitch).floor().clamp(3.0, 5.0) as i32 + 1;
    let span = (most - 1) as f32 * pitch + key;
    if keyboard && (width - span as i32) % 2 != 0 {
        width += 1;
    }
    let w = width as f32;
    let body = ((w / 2.0, h / 2.0), ((w - stroke) / 2.0, (h - stroke) / 2.0), if keyboard { 2.5 * scale } else { w / 2.0 });
    let mut solids = Vec::new();
    let green;
    if keyboard {
        let x0 = (w - span) / 2.0;
        for i in 0..most {
            solids.push(((x0 + i as f32 * pitch + key / 2.0, snap(0.29 * h, key)), (key / 2.0, key / 2.0), 0.3 * scale));
        }
        let cy = snap(0.49 * h, key);
        for i in 0..most - 1 {
            let cx = snap(w / 2.0 + (i as f32 - (most - 2) as f32 / 2.0) * pitch, key);
            solids.push(((cx, cy), (key / 2.0, key / 2.0), 0.3 * scale));
        }
        let size = (0.19 * h).round().max(3.0);
        let size = if size % 2.0 == 0.0 { size + 1.0 } else { size };
        let bar = size / 2.0;
        let center = (w / 2.0, snap(0.73 * h, size));
        let mut bw = (0.42 * w).round();
        if (bw as i32 - width) % 2 != 0 {
            bw += 1.0;
        }
        let bx = bw / 2.0;
        solids.push((center, (bx, bar), bar));
        let ring = (size - 2.0 * thin) / 2.0;
        green = (center, (bx - (bar - ring), ring), ring);
    } else {
        let line = (2.0 * ((stroke - 1.0) / 2.0).round() + 1.0) / 2.0;
        solids.push(((w / 2.0, 0.155 * h), (line, 0.155 * h), 0.0));
        let housing = (2.0 * (0.14 * w - 0.5).round() + 1.0) / 2.0;
        solids.push(((w / 2.0, 0.355 * h), (housing, 0.163 * h), w));
        let half = (housing - thin).max(0.5);
        green = ((w / 2.0, 0.353 * h), (half, 0.101 * h), half);
    }
    let cells = (0..width * height)
        .map(|i| {
            let (x, y) = ((i % width) as f32 + 0.5, (i / width) as f32 + 0.5);
            let ring = fill(rounded_box(x, y, body.0, body.1, body.2).abs() - stroke / 2.0);
            let text = solids.iter().map(|s| fill(rounded_box(x, y, s.0, s.1, s.2))).fold(ring, f32::max);
            let wheel = fill(rounded_box(x, y, green.0, green.1, green.2));
            ((text * 255.0).round() as u8, (wheel * 255.0).round() as u8)
        })
        .collect();
    Mark { width, height, cells }
}

fn over(top: [u8; 3], top_alpha: u32, bottom: [u8; 3], bottom_alpha: u32) -> ([u8; 3], u32) {
    let bottom_alpha = bottom_alpha * (255 - top_alpha) / 255;
    let alpha = top_alpha + bottom_alpha;
    if alpha == 0 {
        return (bottom, 0);
    }
    (std::array::from_fn(|i| ((top[i] as u32 * top_alpha + bottom[i] as u32 * bottom_alpha) / alpha) as u8), alpha)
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

fn widths(readings: &[Reading], marks: &[Mark; 2], bolt: &Mark, digits: i32) -> Vec<(i32, i32, i32)> {
    readings
        .iter()
        .map(|r| (marks[r.keyboard as usize].width, percent_width(r.percent, digits), if r.charging { bolt.width } else { 0 }))
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn paint(readings: &[Reading], slots: &[[i32; 4]], marks: &[Mark; 2], bolt: &Mark, digits: i32, width: i32, height: i32, light: bool) -> (Vec<(u8, u8)>, Vec<[u8; 3]>) {
    let mut layer = vec![(0u8, 0u8); (width * height) as usize];
    let mut stamp = |m: &Mark, left: i32, top: i32| {
        for (j, &cell) in m.cells.iter().enumerate() {
            let (x, y) = (left + j as i32 % m.width, top + j as i32 / m.width);
            if (0..width).contains(&x) && (0..height).contains(&y) {
                layer[(y * width + x) as usize] = cell;
            }
        }
    };
    let span = |start: i32, end: i32| start.clamp(0, width) as usize..end.clamp(0, width) as usize;
    let mut row = vec![text_rgb(false, light); width as usize];
    for (r, slot) in readings.iter().zip(slots) {
        let m = &marks[r.keyboard as usize];
        let top = (height - m.height) / 2;
        stamp(m, slot[0], top);
        let text = percent_mark(r.percent, digits);
        let top = top + (m.height - text.height).div_euclid(2);
        stamp(&text, slot[1], top);
        if r.charging {
            stamp(bolt, slot[2], top + (text.height - bolt.height).div_euclid(2));
        }
        if r.low {
            row[span(slot[1], slot[2])].fill(text_rgb(true, light));
        }
        row[span(slot[2], slot[3])].fill(rgb(crate::tray::level_color(r.percent, true)));
    }
    (layer, row)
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
    use super::{content_dpi, mark_dpi, coverage, covers, digit_height, highlight, highlight_rect, layout, mark, over, paint, pixel, place, scaled, tooltip, widths, Mark, Reading, Rect, TaskbarSize, GREEN};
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
        size: TaskbarSize,
        hwnd: usize,
        running: bool,
    }

    static SHARED: Mutex<Shared> = Mutex::new(Shared { readings: Vec::new(), size: TaskbarSize::Medium, hwnd: 0, running: false });
    const WM_REFRESH: u32 = WM_APP + 1;
    const TICK: usize = 1;

    type Key = (Vec<Reading>, TaskbarSize, [Rect; 4], u32, bool);

    thread_local! {
        static WINDOW: Cell<usize> = const { Cell::new(0) };
        static TIP: Cell<usize> = const { Cell::new(0) };
        static TOOL: Cell<bool> = const { Cell::new(false) };
        static HOVER: Cell<bool> = const { Cell::new(false) };
        static LAST: std::cell::RefCell<Option<Key>> = const { std::cell::RefCell::new(None) };
    }

    fn lock() -> MutexGuard<'static, Shared> {
        SHARED.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    pub fn set(readings: Vec<Reading>, size: TaskbarSize) {
        let mut shared = lock();
        if shared.readings == readings && shared.size == size {
            return;
        }
        shared.readings = readings;
        shared.size = size;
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
        let current = {
            let mut shared = lock();
            if shared.readings.is_empty() {
                shared.hwnd = 0;
                shared.running = false;
                None
            } else {
                Some((shared.readings.clone(), shared.size))
            }
        };
        let Some((readings, size)) = current else {
            DestroyWindow(hwnd);
            return;
        };
        let key = geometry().map(|(taskbar, bar, buttons, notify, monitor)| {
            (readings.clone(), size, [bar, buttons, notify, monitor], GetDpiForWindow(taskbar), crate::tray::light_taskbar())
        });
        if !force && key.is_some() && LAST.with(|last| *last.borrow() == key) {
            return;
        }
        let shown = draw(hwnd, &readings, size);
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

    pub(super) fn bolt(dpi: u32) -> Mark {
        unsafe {
            let screen = GetDC(null_mut());
            let dc = CreateCompatibleDC(screen);
            let font = font(scaled(12, dpi), "Segoe MDL2 Assets", FW_NORMAL);
            let old_font = SelectObject(dc, font as HGDIOBJ);
            let text = wide("\u{E945}");
            let size = measure(dc, &text[..text.len() - 1]);
            let (width, height) = (size.cx.max(0), size.cy.max(0));
            let mut cells = Vec::new();
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut bits: *mut core::ffi::c_void = null_mut();
            let bitmap = if width > 0 && height > 0 { CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0) } else { null_mut() };
            if !bitmap.is_null() && !bits.is_null() {
                let old_bitmap = SelectObject(dc, bitmap as HGDIOBJ);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, 0x00FF_FFFF);
                TextOutW(dc, 0, 0, text.as_ptr(), text.len() as i32 - 1);
                GdiFlush();
                let pixels = std::slice::from_raw_parts(bits as *const u32, (width * height) as usize);
                cells = pixels.iter().map(|p| (((p >> 8) & 0xFF) as u8, 0)).collect();
                SelectObject(dc, old_bitmap);
            }
            if !bitmap.is_null() {
                DeleteObject(bitmap as HGDIOBJ);
            }
            SelectObject(dc, old_font);
            DeleteObject(font as HGDIOBJ);
            DeleteDC(dc);
            ReleaseDC(null_mut(), screen);
            let rows: Vec<i32> = (0..height).filter(|y| cells.get((y * width) as usize..((y + 1) * width) as usize).is_some_and(|r| r.iter().any(|c| c.0 > 0))).collect();
            let (first, last) = (rows.first().copied().unwrap_or(0), rows.last().map_or(0, |l| l + 1));
            Mark { width, height: last - first, cells: cells[(first * width) as usize..(last * width) as usize].to_vec() }
        }
    }

    unsafe fn draw(hwnd: HWND, readings: &[Reading], size: TaskbarSize) -> bool {
        let Some((taskbar, bar, buttons, notify, monitor)) = geometry() else { return false };
        let dpi = GetDpiForWindow(taskbar).max(96);
        let light = crate::tray::light_taskbar();
        let screen = GetDC(null_mut());
        let dc = CreateCompatibleDC(screen);
        let size = content_dpi(dpi, size);
        let marks = [mark(false, mark_dpi(size)), mark(true, mark_dpi(size))];
        let bolt = bolt(size);
        let digits = digit_height(size);
        let (slots, width) = layout(&widths(readings, &marks, &bolt, digits), size);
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
                let (layer, row) = paint(readings, &slots, &marks, &bolt, digits, width, height, light);
                let (shade, strength) = highlight(light);
                let area = highlight_rect(width, height, dpi);
                let hover = HOVER.with(Cell::get);
                for (i, p) in pixels.iter_mut().enumerate() {
                    let (x, y) = (i as i32 % width, i as i32 / width);
                    let under = if hover { strength * coverage(x, y, area, scaled(4, dpi)) / 255 } else { 0 };
                    let (text, green) = layer[i];
                    let (color, alpha) = over(GREEN, green as u32, row[x as usize], text as u32);
                    *p = pixel(color, alpha, shade, under);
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
                Reading { percent: 93, charging: false, keyboard: false, low: false, name: "Device".into(), estimate: None },
                Reading { percent: 20, charging: false, keyboard: true, low: true, name: "Device".into(), estimate: None },
                Reading { percent: 10, charging: true, keyboard: false, low: false, name: "Device".into(), estimate: None },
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
        let mut draining = status(76, false, false);
        draining.1.estimate = Some("about 1d 14h left".into());
        let mut filling = status(60, true, true);
        filling.1.estimate = Some("full in 1h".into());
        assert_eq!(tooltip(&readings(&[draining, filling])), "Device: 76% - about 1d 14h left\r\nDevice: 60% (Charging) - full in 1h");
    }

    #[test]
    fn colors_follow_level_and_taskbar_theme() {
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
    fn percent_width_counts_glyphs_and_scaled_gaps() {
        let cases = [(1, 11), (9, 11), (10, 17), (42, 17), (99, 17), (100, 19)];
        for (percent, width) in cases {
            assert_eq!(percent_width(percent, 7), width, "{percent}");
            assert_eq!(percent_width(percent, 14), 2 * width, "{percent}");
        }
        assert_eq!(digit_height(96), 14);
        assert_eq!(digit_height(144), 21);
        assert_eq!(digit_height(192), 28);
    }

    #[test]
    fn size_parses_round_trips_and_defaults_to_medium() {
        assert_eq!(TaskbarSize::default(), TaskbarSize::Medium);
        for size in TaskbarSize::ALL {
            assert_eq!(TaskbarSize::parse(size.as_str()), size);
        }
        assert_eq!(TaskbarSize::parse(""), TaskbarSize::Medium);
        assert_eq!(TaskbarSize::parse("huge"), TaskbarSize::Medium);
    }

    #[test]
    fn size_sets_content_dpi_and_digit_height() {
        let cases = [(TaskbarSize::Small, 68, 102, 10, 15), (TaskbarSize::Medium, 82, 123, 12, 18), (TaskbarSize::Large, 96, 144, 14, 21)];
        for (size, at96, at144, digits96, digits144) in cases {
            assert_eq!(content_dpi(96, size), at96);
            assert_eq!(content_dpi(144, size), at144);
            assert_eq!(digit_height(content_dpi(96, size)), digits96);
            assert_eq!(digit_height(content_dpi(144, size)), digits144);
            assert_eq!(percent_mark(42, digits96).height, digits96);
        }
    }

    #[test]
    fn marks_stand_taller_than_the_digits_at_every_size() {
        for size in [TaskbarSize::Small, TaskbarSize::Medium, TaskbarSize::Large] {
            let content = content_dpi(96, size);
            let digits = digit_height(content);
            for keyboard in [false, true] {
                assert!(mark(keyboard, mark_dpi(content)).height > digits, "{size:?} keyboard {keyboard}");
            }
        }
        assert_eq!(mark(false, mark_dpi(content_dpi(96, TaskbarSize::Large))).height, 20);
    }

    #[test]
    fn small_marks_are_not_empty() {
        let dpi = content_dpi(96, TaskbarSize::Small);
        for keyboard in [false, true] {
            let m = mark(keyboard, dpi);
            assert!(m.width > 0 && m.height > 0);
            assert!(m.cells.iter().any(|c| c.0 >= 128) && m.cells.iter().any(|c| c.1 >= 128));
        }
        #[cfg(windows)]
        {
            let bolt = imp::bolt(dpi);
            assert!(bolt.width > 0 && bolt.height > 0 && bolt.cells.iter().any(|c| c.0 > 0));
        }
    }

    #[test]
    fn percent_is_drawn_from_the_pixel_font() {
        let m = percent_mark(42, 7);
        assert_eq!((m.width, m.height), (17, 7));
        let glyphs = [crate::tray::DIGITS_5X7[4], crate::tray::DIGITS_5X7[2], PERCENT_SIGN];
        for y in 0..7 {
            for x in 0..17 {
                let on = x % 6 < 5 && glyphs[x as usize / 6][y as usize] >> (4 - x % 6) & 1 != 0;
                assert_eq!(at(&m, x, y).0, if on { 255 } else { 0 }, "{x},{y}");
            }
        }
        let doubled = percent_mark(42, 14);
        assert_eq!((doubled.width, doubled.height), (34, 14));
        for (i, &(t, _)) in doubled.cells.iter().enumerate() {
            let (x, y) = (i as i32 % 34, i as i32 / 34);
            assert_eq!(t, at(&m, x / 2, y / 2).0);
        }
        let hundred = percent_mark(100, 7);
        assert_eq!(at(&hundred, 1, 0).0, 255);
        assert_eq!(at(&hundred, 0, 0).0, 0);
        assert!((0..7).all(|y| at(&hundred, 3, y).0 == 0));
        for height in [8, 18] {
            let m = percent_mark(42, height);
            assert_eq!((m.width, m.height), ((17 * height + 3) / 7, height));
            for y in 0..height {
                for x in 0..m.width {
                    let (u, v) = ((2 * x + 1) * 7 / (2 * height), (2 * y + 1) * 7 / (2 * height));
                    assert_eq!(at(&m, x, y).0, at(&percent_mark(42, 7), u, v).0, "{height} {x},{y}");
                }
            }
        }
    }

    #[test]
    fn percent_sign_has_two_dots_and_a_slash() {
        assert!(PERCENT_SIGN.iter().all(|&r| r < 32) && PERCENT_SIGN.iter().all(|&r| r != 0));
        assert_eq!(PERCENT_SIGN[0] & 0b11000, 0b11000);
        assert_eq!(PERCENT_SIGN[6] & 0b00011, 0b00011);
        assert_eq!(PERCENT_SIGN[3], 0b00100);
        assert_eq!(glyphs(7).last().unwrap().1, &PERCENT_SIGN);
    }

    #[test]
    fn paint_centers_digits_on_the_mark_and_tints_low_readings() {
        let marks = [mark(false, 96), mark(true, 96)];
        let bolt = Mark { width: 0, height: 0, cells: Vec::new() };
        let rs = readings(&[status(42, false, false), status(10, false, true)]);
        let (slots, width) = layout(&widths(&rs, &marks, &bolt, 14), 96);
        assert_eq!(slots[0][2] - slots[0][1], 34);
        let (layer, row) = paint(&rs, &slots, &marks, &bolt, 14, width, 48, false);
        let lit: Vec<i32> = (0..48).filter(|y| (slots[0][1]..slots[0][2]).any(|x| layer[(y * width + x) as usize].0 == 255)).collect();
        assert_eq!((lit[0], lit.len()), (16, 14));
        assert_eq!(row[slots[0][1] as usize], text_rgb(false, false));
        assert_eq!(row[slots[1][1] as usize], text_rgb(true, false));
    }

    fn at(m: &Mark, x: i32, y: i32) -> (u8, u8) {
        m.cells[(y * m.width + x) as usize]
    }

    #[test]
    fn mouse_mark_is_a_closed_outline_with_a_line_and_a_green_wheel_in_its_housing() {
        let m = mark(false, 96);
        assert_eq!((m.width, m.height), (11, 15));
        let (cx, cy) = (m.width / 2, m.height / 2);
        for (x, y) in [(0, cy), (m.width - 1, cy), (cx, 0), (cx, m.height - 1)] {
            assert!(at(&m, x, y).0 >= 128, "edge {x},{y}");
        }
        assert_eq!(at(&m, cx, m.height * 3 / 4), (0, 0));
        assert_eq!(at(&m, 2, cy), (0, 0));
        assert!(at(&m, cx, 2).0 >= 200);
        let greens: Vec<_> = (0..m.width * m.height).filter(|&i| m.cells[i as usize].1 >= 128).collect();
        assert!(!greens.is_empty());
        for i in greens {
            let (x, y) = (i % m.width, i / m.width);
            assert!((4..=6).contains(&x) && (2..8).contains(&y), "green at {x},{y}");
            assert!(at(&m, x - 1, y).0 >= 128 || at(&m, x - 1, y).1 >= 128);
        }
    }

    #[test]
    fn keyboard_mark_is_wide_with_key_rows_and_a_green_space_bar() {
        let m = mark(true, 96);
        let ratio = m.width as f32 / m.height as f32;
        assert!((1.45..1.65).contains(&ratio) && m.height <= mark(false, 96).height);
        let cy = m.height / 2;
        for (x, y) in [(0, cy), (m.width - 1, cy), (m.width / 2, 0), (m.width / 2, m.height - 1)] {
            assert!(at(&m, x, y).0 >= 128, "edge {x},{y}");
        }
        for row in [(0.29 * m.height as f32) as i32, (0.49 * m.height as f32) as i32] {
            let line: Vec<bool> = (2..m.width - 2).map(|x| at(&m, x, row).0 >= 128).collect();
            let keys = line.windows(2).filter(|w| w[1] && !w[0]).count() + line[0] as usize;
            assert!(keys >= 4, "row {row} has {keys} keys");
        }
        let greens: Vec<_> = (0..m.width * m.height).filter(|&i| m.cells[i as usize].1 >= 128).map(|i| i / m.width).collect();
        assert!(!greens.is_empty() && greens.iter().all(|&y| y > cy));
    }

    #[test]
    fn keyboard_top_row_is_centered() {
        for dpi in [96, 120, 144, 168, 192] {
            let m = mark(true, dpi);
            let y = (0.29 * m.height as f32) as i32;
            for x in 0..m.width {
                assert_eq!(at(&m, x, y).0, at(&m, m.width - 1 - x, y).0, "dpi {dpi} x {x}");
            }
        }
    }

    #[test]
    fn marks_scale_with_dpi() {
        for keyboard in [false, true] {
            let sizes: Vec<_> = [96, 120, 144, 192].map(|dpi| mark(keyboard, dpi)).iter().map(|m| (m.width, m.height)).collect();
            assert!(sizes.windows(2).all(|w| w[1].0 > w[0].0 && w[1].1 > w[0].1));
            assert_eq!(sizes[3].1, scaled(sizes[0].1, 192));
        }
    }

    #[test]
    fn green_composites_over_the_text_color() {
        assert_eq!(over(GREEN, 255, [255, 255, 255], 255), (GREEN, 255));
        assert_eq!(over(GREEN, 0, [28, 28, 28], 200), ([28, 28, 28], 200));
        assert_eq!(over(GREEN, 0, [1, 2, 3], 0), ([1, 2, 3], 0));
        let (color, alpha) = over(GREEN, 128, [255, 255, 255], 255);
        assert_eq!(alpha, 255);
        assert!(color[0] > GREEN[0] && color[0] < 255);
    }

    #[cfg(windows)]
    #[test]
    #[ignore]
    fn write_marks_preview() {
        let zoom = 8u32;
        let tiles: Vec<(Mark, [u8; 3], [u8; 3])> = [false, true]
            .into_iter()
            .flat_map(|light| [96, 144, 192].into_iter().flat_map(move |dpi| [false, true].map(|k| (mark(k, dpi), light))))
            .map(|(m, light)| (m, text_rgb(false, light), if light { [238, 238, 238] } else { [32, 32, 32] }))
            .collect();
        let mut strips = Vec::new();
        for light in [false, true] {
            for dpi in [96, 144, 192] {
                let marks = [mark(false, dpi), mark(true, dpi)];
                let bolt = imp::bolt(dpi);
                let digits = digit_height(dpi);
                let rs = readings(&[status(34, false, false), status(42, false, true), status(10, false, false), status(100, true, true)]);
                let (slots, width) = layout(&widths(&rs, &marks, &bolt, digits), dpi);
                let height = scaled(48, dpi);
                let (layer, row) = paint(&rs, &slots, &marks, &bolt, digits, width, height, light);
                let back = if light { [238, 238, 238] } else { [32, 32, 32] };
                let px: Vec<[u8; 3]> = layer
                    .iter()
                    .enumerate()
                    .map(|(i, &(t, g))| {
                        let (color, alpha) = over(GREEN, g as u32, row[i % width as usize], t as u32);
                        std::array::from_fn(|c| ((color[c] as u32 * alpha + back[c] as u32 * (255 - alpha)) / 255) as u8)
                    })
                    .collect();
                strips.push((width as u32, height as u32, px));
            }
        }
        let cell = 42 * 9 + 12;
        let strip_zoom = 3u32;
        let strips_height: u32 = strips.iter().map(|s| s.1 * (1 + strip_zoom)).sum();
        let strips_width = strips.iter().map(|s| s.0 * strip_zoom).max().unwrap_or(0);
        let mut image = image::RgbImage::new((cell * 2).max(strips_width), cell * 6 + strips_height);
        let mut oy = cell * 6;
        for (w, h, px) in &strips {
            for (i, p) in px.iter().enumerate() {
                let (x, y) = (i as u32 % w, i as u32 / w);
                image.put_pixel(x, oy + y, image::Rgb(*p));
                for d in 0..strip_zoom * strip_zoom {
                    image.put_pixel(x * strip_zoom + d % strip_zoom, oy + h + y * strip_zoom + d / strip_zoom, image::Rgb(*p));
                }
            }
            oy += h * (1 + strip_zoom);
        }
        for (n, (m, text, back)) in tiles.iter().enumerate() {
            let (ox, oy) = ((n as u32 % 2) * cell, (n as u32 / 2) * cell);
            for y in 0..cell {
                for x in 0..cell {
                    image.put_pixel(ox + x, oy + y, image::Rgb(*back));
                }
            }
            for (i, &(t, g)) in m.cells.iter().enumerate() {
                let (x, y) = (i as u32 % m.width as u32, i as u32 / m.width as u32);
                let (color, alpha) = over(GREEN, g as u32, *text, t as u32);
                let px = image::Rgb(std::array::from_fn(|c| ((color[c] as u32 * alpha + back[c] as u32 * (255 - alpha)) / 255) as u8));
                image.put_pixel(ox + 4 + x, oy + 4 + y, px);
                for dy in 0..zoom {
                    for dx in 0..zoom {
                        image.put_pixel(ox + 48 + x * zoom + dx, oy + 4 + y * zoom + dy, px);
                    }
                }
            }
        }
        let path = std::env::var("MARKS_PREVIEW").unwrap_or_else(|_| std::env::temp_dir().join("marks-preview.png").display().to_string());
        image.save(path).unwrap();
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
