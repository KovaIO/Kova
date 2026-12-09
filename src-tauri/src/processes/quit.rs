use sysinfo::{Pid, ProcessesToUpdate, System};

#[cfg(target_os = "windows")]
pub fn quit_process(pid: u32) -> Result<(), String> {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
    };

    struct CloseRequest {
        pid: u32,
        found: bool,
    }

    unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        let data = &mut *(lparam.0 as *mut CloseRequest);

        let mut window_pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut window_pid));
        }

        if window_pid == data.pid {
            unsafe {
                if PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok() {
                    data.found = true;
                }
            }
        }

        windows::core::BOOL(1)
    }

    let mut data = CloseRequest {
        pid,
        found: false,
    };
    unsafe {
        let _ = EnumWindows(Some(enum_windows_proc), LPARAM(&mut data as *mut _ as isize));
    }

    if data.found {
        Ok(())
    } else {
        Err("No window to close for this process".into())
    }
}

#[cfg(not(target_os = "windows"))]
pub fn quit_process(pid: u32) -> Result<(), String> {
    use sysinfo::Signal;

    let mut sys = System::new_all();

    sys.refresh_processes(ProcessesToUpdate::All, true);

    let proc = sys.process(Pid::from_u32(pid)).ok_or("Process not found")?;

    match proc.kill_with(Signal::Term) {
        Some(true) => Ok(()),
        _ => Err("Failed to terminate process".into()),
    }
}

pub fn force_quit_process(pid: u32) -> Result<(), String> {
    let mut sys = System::new_all();

    sys.refresh_processes(ProcessesToUpdate::All, true);

    let proc = sys.process(Pid::from_u32(pid)).ok_or("Process not found")?;

    if proc.kill() {
        Ok(())
    } else {
        Err("Failed to kill process".into())
    }
}
