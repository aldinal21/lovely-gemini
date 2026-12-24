//! Launch Chrome on a separate invisible Windows desktop so automation never shows a window or steals focus.

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use std::sync::Mutex;

    type Handle = *mut c_void;
    type Bool = i32;

    const GENERIC_ALL: u32 = 0x1000_0000;

    #[repr(C)]
    struct StartupInfoW {
        cb: u32,
        lp_reserved: *mut u16,
        lp_desktop: *mut u16,
        lp_title: *mut u16,
        dw_x: u32,
        dw_y: u32,
        dw_x_size: u32,
        dw_y_size: u32,
        dw_x_count_chars: u32,
        dw_y_count_chars: u32,
        dw_fill_attribute: u32,
        dw_flags: u32,
        w_show_window: u16,
        cb_reserved2: u16,
        lp_reserved2: *mut u8,
        h_std_input: Handle,
        h_std_output: Handle,
        h_std_error: Handle,
    }

    #[repr(C)]
    struct ProcessInformation {
        h_process: Handle,
        h_thread: Handle,
        dw_process_id: u32,
        dw_thread_id: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn CreateDesktopW(
            lpsz_desktop: *const u16,
            lpsz_device: *const u16,
            p_dev_mode: *mut c_void,
            dw_flags: u32,
            dw_desired_access: u32,
            lpsa: *mut c_void,
        ) -> Handle;
        fn CloseDesktop(h_desktop: Handle) -> Bool;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateProcessW(
            lp_application_name: *const u16,
            lp_command_line: *mut u16,
            lp_process_attributes: *mut c_void,
            lp_thread_attributes: *mut c_void,
            b_inherit_handles: Bool,
            dw_creation_flags: u32,
            lp_environment: *mut c_void,
            lp_current_directory: *const u16,
            lp_startup_info: *const StartupInfoW,
            lp_process_information: *mut ProcessInformation,
        ) -> Bool;
        fn CloseHandle(h_object: Handle) -> Bool;
    }

    struct Desktop(Handle);
    unsafe impl Send for Desktop {}

    impl Drop for Desktop {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CloseDesktop(self.0) };
            }
        }
    }

    static CURRENT: Mutex<Option<Desktop>> = Mutex::new(None);

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn quote_arg(s: &str) -> String {
        if !s.is_empty() && !s.chars().any(|c| c.is_whitespace() || c == '"') {
            return s.to_string();
        }
        let mut out = String::from("\"");
        let mut bs = 0usize;
        for c in s.chars() {
            if c == '\\' {
                bs += 1;
                continue;
            }
            if c == '"' {
                out.extend(std::iter::repeat_n('\\', bs * 2 + 1));
                out.push('"');
            } else {
                out.extend(std::iter::repeat_n('\\', bs));
                out.push(c);
            }
            bs = 0;
        }
        out.extend(std::iter::repeat_n('\\', bs * 2));
        out.push('"');
        out
    }

    #[repr(C)]
    struct MibTcpRowOwnerPid {
        state: u32,
        local_addr: u32,
        local_port: u32,
        remote_addr: u32,
        remote_port: u32,
        owning_pid: u32,
    }

    #[link(name = "iphlpapi")]
    extern "system" {
        fn GetExtendedTcpTable(
            p_tcp_table: *mut c_void,
            pdw_size: *mut u32,
            b_order: i32,
            ul_af: u32,
            table_class: i32,
            reserved: u32,
        ) -> u32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn EnumWindows(
            lp_enum_func: Option<unsafe extern "system" fn(Handle, isize) -> Bool>,
            l_param: isize,
        ) -> Bool;
        fn GetWindowThreadProcessId(h_wnd: Handle, lpdw_process_id: *mut u32) -> u32;
        fn IsWindowVisible(h_wnd: Handle) -> Bool;
        fn GetWindowTextLengthW(h_wnd: Handle) -> i32;
        fn ShowWindow(h_wnd: Handle, n_cmd_show: i32) -> Bool;
        fn SetForegroundWindow(h_wnd: Handle) -> Bool;
        fn GetForegroundWindow() -> Handle;
        fn AttachThreadInput(id_attach: u32, id_attach_to: u32, f_attach: Bool) -> Bool;
        fn BringWindowToTop(h_wnd: Handle) -> Bool;
        fn SetFocus(h_wnd: Handle) -> Handle;
        fn SetWindowPos(
            h_wnd: Handle,
            h_wnd_insert_after: Handle,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            u_flags: u32,
        ) -> Bool;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    struct EnumState {
        pid: u32,
        found: bool,
    }

    struct FocusState {
        pid: u32,
        hwnd: Handle,
    }

    unsafe extern "system" fn focus_proc(hwnd: Handle, lparam: isize) -> Bool {
        let state = &mut *(lparam as *mut FocusState);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == state.pid && IsWindowVisible(hwnd) != 0 && GetWindowTextLengthW(hwnd) > 0 {
            state.hwnd = hwnd;
            return 0;
        }
        1
    }

    /// Bring the process's main visible window to the foreground (used only for explicit Login).
    pub fn focus_pid_window(pid: u32) {
        if pid == 0 {
            return;
        }
        let mut state = FocusState {
            pid,
            hwnd: null_mut(),
        };
        unsafe {
            EnumWindows(Some(focus_proc), &mut state as *mut FocusState as isize);
            if state.hwnd.is_null() {
                return;
            }
            let fg_thread = GetWindowThreadProcessId(GetForegroundWindow(), null_mut());
            let cur_thread = GetCurrentThreadId();
            let attached = fg_thread != 0 && AttachThreadInput(cur_thread, fg_thread, 1) != 0;
            ShowWindow(state.hwnd, 5);
            // Topmost toggle lifts the window above other apps even if Windows denies foreground focus.
            let topmost = (-1isize) as Handle;
            let not_topmost = (-2isize) as Handle;
            SetWindowPos(state.hwnd, topmost, 0, 0, 0, 0, 3);
            SetWindowPos(state.hwnd, not_topmost, 0, 0, 0, 0, 3);
            BringWindowToTop(state.hwnd);
            SetForegroundWindow(state.hwnd);
            SetFocus(state.hwnd);
            if attached {
                AttachThreadInput(cur_thread, fg_thread, 0);
            }
        }
    }

    unsafe extern "system" fn enum_proc(hwnd: Handle, lparam: isize) -> Bool {
        let state = &mut *(lparam as *mut EnumState);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == state.pid {
            state.found = true;
            return 0;
        }
        1
    }

    /// PID listening on the local TCP port (the lovely-gemini Chrome browser process).
    pub fn pid_for_listening_port(port: u16) -> Option<u32> {
        const AF_INET: u32 = 2;
        const TCP_TABLE_OWNER_PID_LISTENER: i32 = 3;
        let mut size = 0u32;
        unsafe {
            GetExtendedTcpTable(
                null_mut(),
                &mut size,
                0,
                AF_INET,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            );
        }
        if size == 0 {
            return None;
        }
        let mut buf: Vec<u32> = vec![0; (size as usize).div_ceil(4)];
        let ret = unsafe {
            GetExtendedTcpTable(
                buf.as_mut_ptr() as *mut c_void,
                &mut size,
                0,
                AF_INET,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if ret != 0 {
            return None;
        }
        let count = buf[0] as usize;
        let rows = unsafe { (buf.as_ptr().add(1)) as *const MibTcpRowOwnerPid };
        for i in 0..count {
            let row = unsafe { &*rows.add(i) };
            let local_port = u16::from_be((row.local_port & 0xffff) as u16);
            if local_port == port && row.state == 2 {
                return Some(row.owning_pid);
            }
        }
        None
    }

    /// True when the process has a top-level window on the user's current desktop.
    pub fn pid_has_window_on_current_desktop(pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        let mut state = EnumState { pid, found: false };
        unsafe {
            EnumWindows(Some(enum_proc), &mut state as *mut EnumState as isize);
        }
        state.found
    }

    pub fn spawn(exe: &str, args: &[String]) -> Result<u32, String> {
        let name = format!(
            "lovely-gemini-{}-{}",
            std::process::id(),
            crate::config::now_millis()
        );
        let name_w = wide(&name);
        let desktop = unsafe {
            CreateDesktopW(
                name_w.as_ptr(),
                null(),
                null_mut(),
                0,
                GENERIC_ALL,
                null_mut(),
            )
        };
        if desktop.is_null() {
            return Err(format!(
                "CreateDesktopW gagal: {}",
                std::io::Error::last_os_error()
            ));
        }
        let desktop = Desktop(desktop);
        let desktop_path = wide(&format!("WinSta0\\{name}"));
        let exe_w = wide(exe);
        let cmd = format!(
            "\"{}\" {}",
            exe,
            args.iter()
                .map(|a| quote_arg(a))
                .collect::<Vec<_>>()
                .join(" ")
        );
        let mut cmd_w = wide(&cmd);
        let mut si: StartupInfoW = unsafe { std::mem::zeroed() };
        si.cb = std::mem::size_of::<StartupInfoW>() as u32;
        si.lp_desktop = desktop_path.as_ptr() as *mut u16;
        let mut pi: ProcessInformation = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            CreateProcessW(
                exe_w.as_ptr(),
                cmd_w.as_mut_ptr(),
                null_mut(),
                null_mut(),
                0,
                0,
                null_mut(),
                null(),
                &si,
                &mut pi,
            )
        };
        if ok == 0 {
            return Err(format!(
                "CreateProcessW di desktop tersembunyi gagal: {}",
                std::io::Error::last_os_error()
            ));
        }
        let pid = pi.dw_process_id;
        unsafe {
            CloseHandle(pi.h_thread);
            CloseHandle(pi.h_process);
        }
        if let Ok(mut cur) = CURRENT.lock() {
            *cur = Some(desktop);
        }
        Ok(pid)
    }
    /// Image name (lowercase) of a Windows PID, e.g. "chrome.exe".
    pub fn process_name(pid: u32) -> Option<String> {
        let out = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output()
            .ok()?;
        let s = String::from_utf8_lossy(&out.stdout);
        let line = s.lines().next()?.trim();
        if !line.starts_with('"') {
            return None;
        }
        let name = line.trim_start_matches('"').split('"').next()?.to_lowercase();
        (!name.is_empty()).then_some(name)
    }

    /// Force-kill a process and its children (only used for our own stuck Chrome).
    pub fn kill_pid_tree(pid: u32) -> Result<(), String> {
        let out = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "taskkill PID {pid}: {}",
                String::from_utf8_lossy(&out.stdout).trim()
            ))
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn spawn(_exe: &str, _args: &[String]) -> Result<u32, String> {
        Err("desktop tersembunyi hanya didukung di Windows".into())
    }
    pub fn pid_for_listening_port(_port: u16) -> Option<u32> {
        None
    }
    pub fn pid_has_window_on_current_desktop(_pid: u32) -> bool {
        false
    }
    pub fn focus_pid_window(_pid: u32) {}
    pub fn process_name(_pid: u32) -> Option<String> {
        None
    }
    pub fn kill_pid_tree(_pid: u32) -> Result<(), String> {
        Err("force kill hanya didukung di Windows".into())
    }
}

pub use imp::{
    focus_pid_window, kill_pid_tree, pid_for_listening_port, pid_has_window_on_current_desktop,
    process_name, spawn,
};
