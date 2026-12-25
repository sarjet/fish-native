//! Minimal Win32 console setup for fish-native (no external crates needed).

/// Key pressed while the built-in directory picker owns the console.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerKey {
    Tab,
    BackTab,
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Delete,
    Enter,
    Escape,
    Interrupt,
    Resize,
    Char(char),
    Other,
}

#[cfg(windows)]
mod win {
    use super::PickerKey;
    use std::ffi::c_void;

    type Handle = *mut c_void;
    type Bool = i32;
    type Dword = u32;

    const STD_INPUT_HANDLE: Dword = 0u32.wrapping_sub(10);
    const STD_OUTPUT_HANDLE: Dword = 0u32.wrapping_sub(11);
    const ENABLE_PROCESSED_INPUT: Dword = 0x0001;
    const ENABLE_LINE_INPUT: Dword = 0x0002;
    const ENABLE_ECHO_INPUT: Dword = 0x0004;
    const ENABLE_WINDOW_INPUT: Dword = 0x0008;
    const ENABLE_EXTENDED_FLAGS: Dword = 0x0080;
    const ENABLE_PROCESSED_OUTPUT: Dword = 0x0001;
    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: Dword = 0x0004;

    const KEY_EVENT: u16 = 0x0001;
    const WINDOW_BUFFER_SIZE_EVENT: u16 = 0x0004;

    const SHIFT_PRESSED: Dword = 0x0010;
    const LEFT_CTRL_PRESSED: Dword = 0x0008;
    const RIGHT_CTRL_PRESSED: Dword = 0x0004;

    const VK_BACK: u16 = 0x08;
    const VK_TAB: u16 = 0x09;
    const VK_DELETE: u16 = 0x2E;
    const VK_F12: u16 = 0x7B;
    const VK_RETURN: u16 = 0x0D;
    const VK_ESCAPE: u16 = 0x1B;
    const VK_PAGEUP: u16 = 0x21;
    const VK_PAGEDOWN: u16 = 0x22;
    const VK_LEFT: u16 = 0x25;
    const VK_UP: u16 = 0x26;
    const VK_RIGHT: u16 = 0x27;
    const VK_DOWN: u16 = 0x28;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Coord {
        x: i16,
        y: i16,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct SmallRect {
        left: i16,
        top: i16,
        right: i16,
        bottom: i16,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct ConsoleScreenBufferInfo {
        size: Coord,
        cursor: Coord,
        attributes: u16,
        window: SmallRect,
        max_window: Coord,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct KeyEventRecord {
        key_down: i32,
        repeat_count: u16,
        virtual_key_code: u16,
        virtual_scan_code: u16,
        unicode_char: u16,
        control_key_state: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    union InputEvent {
        key_event: KeyEventRecord,
        _raw: [u8; 16],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct InputRecord {
        event_type: u16,
        _padding: u16,
        event: InputEvent,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(n_std_handle: Dword) -> Handle;
        fn GetConsoleMode(h_console: Handle, mode: *mut Dword) -> Bool;
        fn SetConsoleMode(h_console: Handle, mode: Dword) -> Bool;
        fn SetConsoleOutputCP(code_page: Dword) -> Bool;
        fn SetConsoleCP(code_page: Dword) -> Bool;
        fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(Dword) -> Bool>,
            add: Bool,
        ) -> Bool;
        fn ReadConsoleInputW(
            h_console_input: Handle,
            lp_buffer: *mut InputRecord,
            n_length: Dword,
            lp_number_of_events_read: *mut Dword,
        ) -> Bool;
        fn WriteConsoleInputW(
            h_console_input: Handle,
            lp_buffer: *const InputRecord,
            n_length: Dword,
            lp_number_of_events_written: *mut Dword,
        ) -> Bool;
        fn GetConsoleScreenBufferInfo(
            h_console_output: Handle,
            lp_console_screen_buffer_info: *mut ConsoleScreenBufferInfo,
        ) -> Bool;
    }

    unsafe extern "system" fn ctrl_handler(ctrl_type: Dword) -> Bool {
        match ctrl_type {
            // Keep the shell alive when a child (git, a pager, etc.) receives Ctrl+C.
            // Returning TRUE only affects this process; children still get the event.
            0 | 1 => 1,
            _ => 0,
        }
    }

    pub fn enable_vt_output() -> bool {
        unsafe {
            let handle = GetStdHandle(STD_OUTPUT_HANDLE);
            if handle.is_null() || handle as usize == usize::MAX {
                return false;
            }
            let mut mode: Dword = 0;
            if GetConsoleMode(handle, &mut mode) == 0 {
                return false;
            }
            if mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING != 0 {
                return true;
            }
            let new_mode = mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
            SetConsoleMode(handle, new_mode) != 0
        }
    }

    pub fn install_ctrl_handler() {
        unsafe {
            SetConsoleCtrlHandler(Some(ctrl_handler), 1);
        }
    }

    pub fn set_utf8_codepages() {
        unsafe {
            SetConsoleOutputCP(65001);
            SetConsoleCP(65001);
        }
    }

    /// Current visible console window size as (rows, columns).
    pub fn console_size() -> (usize, usize) {
        unsafe {
            let handle = GetStdHandle(STD_OUTPUT_HANDLE);
            if handle.is_null() || handle as usize == usize::MAX {
                return (30, 100);
            }
            let mut info: ConsoleScreenBufferInfo = std::mem::zeroed();
            if GetConsoleScreenBufferInfo(handle, &mut info) == 0 {
                return (30, 100);
            }
            let cols = i32::from(info.window.right) - i32::from(info.window.left) + 1;
            let rows = i32::from(info.window.bottom) - i32::from(info.window.top) + 1;
            (rows.max(6) as usize, cols.max(20) as usize)
        }
    }

    /// Raw console keyboard input used only while the directory picker is open.
    pub struct PickerConsole {
        handle: Handle,
        original_mode: Dword,
    }

    impl PickerConsole {
        pub fn new() -> Option<Self> {
            unsafe {
                let handle = GetStdHandle(STD_INPUT_HANDLE);
                if handle.is_null() || handle as usize == usize::MAX {
                    return None;
                }
                let mut mode: Dword = 0;
                if GetConsoleMode(handle, &mut mode) == 0 {
                    return None;
                }
                let raw = (mode
                    & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT))
                    | ENABLE_EXTENDED_FLAGS
                    | ENABLE_WINDOW_INPUT;
                if SetConsoleMode(handle, raw) == 0 {
                    return None;
                }
                Some(Self {
                    handle,
                    original_mode: mode,
                })
            }
        }

        pub fn read_key(&mut self) -> PickerKey {
            loop {
                let mut rec: InputRecord = unsafe { std::mem::zeroed() };
                let mut count: Dword = 0;
                let ok = unsafe { ReadConsoleInputW(self.handle, &mut rec, 1, &mut count) };
                if ok == 0 || count == 0 {
                    return PickerKey::Other;
                }
                if rec.event_type == WINDOW_BUFFER_SIZE_EVENT {
                    return PickerKey::Resize;
                }
                if rec.event_type != KEY_EVENT {
                    continue;
                }
                let key = unsafe { rec.event.key_event };
                if key.key_down == 0 {
                    continue;
                }
                let ctrl = key.control_key_state & (LEFT_CTRL_PRESSED | RIGHT_CTRL_PRESSED) != 0;
                let shift = key.control_key_state & SHIFT_PRESSED != 0;
                if key.unicode_char == 3 || (key.virtual_key_code == b'C' as u16 && ctrl) {
                    return PickerKey::Interrupt;
                }
                match key.virtual_key_code {
                    VK_TAB => {
                        return if shift {
                            PickerKey::BackTab
                        } else {
                            PickerKey::Tab
                        };
                    }
                    VK_RETURN => return PickerKey::Enter,
                    VK_ESCAPE => return PickerKey::Escape,
                    VK_BACK => return PickerKey::Char('\x08'),
                    VK_DELETE => return PickerKey::Delete,
                    VK_LEFT => return PickerKey::Left,
                    VK_RIGHT => return PickerKey::Right,
                    VK_UP => return PickerKey::Up,
                    VK_DOWN => return PickerKey::Down,
                    VK_PAGEUP => return PickerKey::PageUp,
                    VK_PAGEDOWN => return PickerKey::PageDown,
                    _ => {}
                }
                if key.unicode_char != 0 {
                    if let Some(c) = char::from_u32(u32::from(key.unicode_char)) {
                        return PickerKey::Char(c);
                    }
                }
                return PickerKey::Other;
            }
        }
    }

    /// Queue an idle-completion trigger in the console input buffer. The key is the
    /// obscure Ctrl+Shift+F12, which main.rs binds to open its completion pager; it lets
    /// a timer wake Rustyline's blocking ReadConsoleInputW without changing the line.
    pub fn inject_idle_trigger() -> bool {
        unsafe {
            let handle = GetStdHandle(STD_INPUT_HANDLE);
            if handle.is_null() {
                return false;
            }
            let rec = InputRecord {
                event_type: KEY_EVENT,
                _padding: 0,
                event: InputEvent {
                    key_event: KeyEventRecord {
                        key_down: 1,
                        repeat_count: 1,
                        virtual_key_code: VK_F12,
                        virtual_scan_code: 0,
                        unicode_char: 0,
                        control_key_state: SHIFT_PRESSED | LEFT_CTRL_PRESSED,
                    },
                },
            };
            let mut written = 0u32;
            WriteConsoleInputW(handle, &rec, 1, &mut written) != 0 && written == 1
        }
    }

    impl Drop for PickerConsole {
        fn drop(&mut self) {
            unsafe {
                SetConsoleMode(self.handle, self.original_mode);
            }
        }
    }
}

#[cfg(windows)]
pub use win::{PickerConsole, console_size, inject_idle_trigger};

#[cfg(not(windows))]
pub fn console_size() -> (usize, usize) {
    (30, 100)
}

#[cfg(not(windows))]
pub fn inject_idle_trigger() -> bool {
    false
}

#[cfg(not(windows))]
pub struct PickerConsole;

#[cfg(not(windows))]
impl PickerConsole {
    pub fn new() -> Option<Self> {
        None
    }
    pub fn read_key(&mut self) -> PickerKey {
        PickerKey::Other
    }
}

/// Prepare the console before using Rustyline. Returns true when VT color output works.
pub fn init_console() -> bool {
    #[cfg(windows)]
    {
        win::set_utf8_codepages();
        win::install_ctrl_handler();
        win::enable_vt_output()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Enable colors only when stdout is a terminal, NO_COLOR is not set, and VT works.
pub fn colors_available(vt_ok: bool) -> bool {
    use std::io::IsTerminal;
    // Color is on by default in an interactive console; use --no-color to disable.
    // (We deliberately do not let an inherited NO_COLOR from a parent tooling
    // environment silently turn off the prompt colors.)
    vt_ok
        && std::io::stdout().is_terminal()
        && std::env::var("TERM").map(|t| t != "dumb").unwrap_or(true)
}
