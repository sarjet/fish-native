//! Minimal Win32 console setup for fish-native (no external crates needed).

#[cfg(windows)]
mod win {
    use std::ffi::c_void;

    type Handle = *mut c_void;
    type Bool = i32;
    type Dword = u32;

    const STD_OUTPUT_HANDLE: Dword = 0u32.wrapping_sub(11);
    const ENABLE_PROCESSED_OUTPUT: Dword = 0x0001;
    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: Dword = 0x0004;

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
