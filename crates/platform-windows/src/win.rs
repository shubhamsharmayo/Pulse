#[allow(unsafe_code)]
mod ffi {
    use core::ffi::c_void;
    use core::mem::size_of;
    use platform_api::{
        MemoryReclaimer, PlatformError, PriorityClass, ProcessControlSnapshot, ProcessController,
        ProcessEnumerator, ProcessKey, ProcessSnapshot, SystemMemoryInfo, SystemSnapshot,
    };
    use std::time::{SystemTime, UNIX_EPOCH};
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, FILETIME, HANDLE, HWND, LPARAM,
        RECT, WPARAM,
    };
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
    };
    use windows::Win32::Security::{
        AdjustTokenPrivileges, GetTokenInformation, LookupPrivilegeValueW, TokenElevation,
        LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_ELEVATION,
        TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::ProcessStatus::{
        EmptyWorkingSet, GetPerformanceInfo, GetProcessMemoryInfo, PERFORMANCE_INFORMATION,
        PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows::Win32::System::SystemInformation::{
        GetSystemInfo, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO,
    };
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, GetPriorityClass, GetProcessAffinityMask,
        GetProcessInformation, GetProcessTimes, OpenProcess, OpenProcessToken,
        ProcessPowerThrottling, QueryFullProcessImageNameW, SetPriorityClass,
        SetProcessAffinityMask, SetProcessInformation, TerminateProcess,
        ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, HIGH_PRIORITY_CLASS,
        IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_FORMAT,
        PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SET_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE, REALTIME_PRIORITY_CLASS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
        PostMessageW, WM_CLOSE,
    };

    const SYSTEM_MEMORY_LIST_INFORMATION: u32 = 80;
    const MEMORY_FLUSH_MODIFIED_LIST: i32 = 3;
    const MEMORY_PURGE_STANDBY_LIST: i32 = 4;
    const MEMORY_PURGE_LOW_PRIORITY_STANDBY_LIST: i32 = 5;

    #[link(name = "ntdll")]
    extern "system" {
        fn NtSetSystemInformation(
            system_information_class: u32,
            system_information: *const c_void,
            system_information_length: u32,
        ) -> i32;
    }

    struct OwnedHandle(HANDLE);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                // SAFETY: OwnedHandle exclusively owns the valid Win32 handle.
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    fn filetime_to_u64(ft: FILETIME) -> u64 {
        ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
    }

    fn wide_buf_to_string(buf: &[u16]) -> String {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    fn map_win_err(err: windows::core::Error) -> PlatformError {
        let code = err.code().0 as u32 & 0xFFFF;
        if code == ERROR_ACCESS_DENIED.0 {
            PlatformError::AccessDenied
        } else {
            PlatformError::Os {
                code,
                message: err.message(),
            }
        }
    }

    fn open_process_checked(
        key: ProcessKey,
        access: PROCESS_ACCESS_RIGHTS,
    ) -> Result<OwnedHandle, PlatformError> {
        // Ensure we can read creation time to verify process identity and avoid PID reuse bugs.
        let requested = access | PROCESS_QUERY_LIMITED_INFORMATION;
        // SAFETY: Standard Win32 OpenProcess with minimum required rights.
        let handle = unsafe { OpenProcess(requested, false, key.pid) }.map_err(|err| {
            let code = err.code().0 as u32 & 0xFFFF;
            if code == ERROR_ACCESS_DENIED.0 {
                PlatformError::AccessDenied
            } else if code == ERROR_INVALID_PARAMETER.0 {
                PlatformError::ProcessNotFound(key.pid)
            } else {
                map_win_err(err)
            }
        })?;
        let owned = OwnedHandle(handle);

        let actual_creation = query_process_times(owned.0)
            .map(|(c, _, _)| c)
            .unwrap_or(0);
        if key.creation_time_100ns != 0
            && actual_creation != 0
            && actual_creation != key.creation_time_100ns
        {
            return Err(PlatformError::IdentityMismatch(key.pid));
        }
        Ok(owned)
    }

    fn query_process_times(handle: HANDLE) -> Option<(u64, u64, u64)> {
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: All output pointers are valid stack locals.
        unsafe {
            GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user).ok()?;
        }
        Some((
            filetime_to_u64(creation),
            filetime_to_u64(kernel),
            filetime_to_u64(user),
        ))
    }

    fn query_working_set_and_private(handle: HANDLE) -> Option<(u64, u64)> {
        let mut pmc = PROCESS_MEMORY_COUNTERS_EX::default();
        pmc.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        // SAFETY: Struct size is initialized in `cb` and cast matches Win32 API contract.
        unsafe {
            GetProcessMemoryInfo(
                handle,
                (&mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                pmc.cb,
            )
            .ok()?;
        }
        Some((pmc.WorkingSetSize as u64, pmc.PrivateUsage as u64))
    }

    fn query_exe_path(handle: HANDLE) -> Option<String> {
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: Buffer length matches `len`.
        unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_FORMAT(0),
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .ok()?;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }

    fn priority_from_win32(raw: u32) -> Option<PriorityClass> {
        match raw {
            x if x == IDLE_PRIORITY_CLASS.0 => Some(PriorityClass::Idle),
            x if x == BELOW_NORMAL_PRIORITY_CLASS.0 => Some(PriorityClass::BelowNormal),
            x if x == NORMAL_PRIORITY_CLASS.0 => Some(PriorityClass::Normal),
            x if x == ABOVE_NORMAL_PRIORITY_CLASS.0 => Some(PriorityClass::AboveNormal),
            x if x == HIGH_PRIORITY_CLASS.0 => Some(PriorityClass::High),
            x if x == REALTIME_PRIORITY_CLASS.0 => Some(PriorityClass::Realtime),
            _ => None,
        }
    }

    fn priority_to_win32(p: PriorityClass) -> windows::Win32::System::Threading::PROCESS_CREATION_FLAGS {
        match p {
            PriorityClass::Idle => IDLE_PRIORITY_CLASS,
            PriorityClass::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
            PriorityClass::Normal => NORMAL_PRIORITY_CLASS,
            PriorityClass::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS,
            PriorityClass::High => HIGH_PRIORITY_CLASS,
            PriorityClass::Realtime => REALTIME_PRIORITY_CLASS,
        }
    }

    fn query_eco_qos(handle: HANDLE) -> Option<bool> {
        let mut state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ..Default::default()
        };
        // SAFETY: Struct pointer and byte size match ProcessPowerThrottling class.
        unsafe {
            GetProcessInformation(
                handle,
                ProcessPowerThrottling,
                (&mut state as *mut PROCESS_POWER_THROTTLING_STATE).cast(),
                size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            )
            .ok()?;
        }
        let controlled = (state.ControlMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED) != 0;
        let active = (state.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED) != 0;
        Some(controlled && active)
    }

    fn query_affinity(handle: HANDLE) -> Option<usize> {
        let mut process_mask: usize = 0;
        let mut system_mask: usize = 0;
        // SAFETY: Valid stack output pointers.
        unsafe {
            GetProcessAffinityMask(handle, &mut process_mask, &mut system_mask).ok()?;
        }
        Some(process_mask)
    }

    fn is_current_process_elevated() -> bool {
        let mut token = HANDLE::default();
        // SAFETY: Query current process token for elevation flag.
        let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
        if ok.is_err() {
            return false;
        }
        let owned = OwnedHandle(token);
        let mut elev = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        // SAFETY: Buffer matches TOKEN_ELEVATION size.
        let ok = unsafe {
            GetTokenInformation(
                owned.0,
                TokenElevation,
                Some((&mut elev as *mut TOKEN_ELEVATION).cast()),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret_len,
            )
        };
        ok.is_ok() && elev.TokenIsElevated != 0
    }

    fn enable_profile_single_process_privilege() -> Result<(), PlatformError> {
        let mut token = HANDLE::default();
        // SAFETY: Open current process token to enable SeProfileSingleProcessPrivilege.
        unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
                &mut token,
            )
            .map_err(map_win_err)?;
        }
        let owned = OwnedHandle(token);

        let name: Vec<u16> = "SeProfileSingleProcessPrivilege\0".encode_utf16().collect();
        let mut luid = windows::Win32::Foundation::LUID::default();
        // SAFETY: Null-terminated UTF-16 privilege name.
        unsafe {
            LookupPrivilegeValueW(None, PCWSTR(name.as_ptr()), &mut luid).map_err(map_win_err)?;
        }

        let tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        // SAFETY: Valid token handle and TOKEN_PRIVILEGES struct.
        unsafe {
            AdjustTokenPrivileges(owned.0, false, Some(&tp), 0, None, None)
                .map_err(map_win_err)?;
        }
        Ok(())
    }

    fn query_memory_info() -> Result<SystemMemoryInfo, PlatformError> {
        let mut ms = MEMORYSTATUSEX::default();
        ms.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        // SAFETY: dwLength initialized per Win32 contract.
        unsafe {
            GlobalMemoryStatusEx(&mut ms).map_err(map_win_err)?;
        }

        let mut system_cache_bytes = 0u64;
        let mut commit_total_bytes = ms.ullTotalPageFile.saturating_sub(ms.ullAvailPageFile);
        let mut commit_limit_bytes = ms.ullTotalPageFile;

        let mut perf = PERFORMANCE_INFORMATION::default();
        perf.cb = size_of::<PERFORMANCE_INFORMATION>() as u32;
        // SAFETY: cb initialized per Win32 contract.
        if unsafe { GetPerformanceInfo(&mut perf, perf.cb) }.is_ok() {
            let page_size = perf.PageSize as u64;
            system_cache_bytes = (perf.SystemCache as u64).saturating_mul(page_size);
            commit_total_bytes = (perf.CommitTotal as u64).saturating_mul(page_size);
            commit_limit_bytes = (perf.CommitLimit as u64).saturating_mul(page_size);
        }

        let used_physical_bytes = ms.ullTotalPhys.saturating_sub(ms.ullAvailPhys);

        Ok(SystemMemoryInfo {
            total_physical_bytes: ms.ullTotalPhys,
            available_physical_bytes: ms.ullAvailPhys,
            used_physical_bytes,
            system_cache_bytes,
            commit_total_bytes,
            commit_limit_bytes,
            memory_load_percent: ms.dwMemoryLoad,
        })
    }

    fn detect_foreground_and_fullscreen() -> (Option<u32>, bool) {
        // SAFETY: GetForegroundWindow is safe and returns null HWND if none.
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.0.is_null() {
            return (None, false);
        }
        let mut pid = 0u32;
        // SAFETY: Valid output pointer.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        let pid_opt = if pid == 0 { None } else { Some(pid) };

        let mut is_fullscreen = false;
        let mut win_rect = RECT::default();
        // SAFETY: Query window and monitor rectangles to detect borderless/exclusive fullscreen.
        if unsafe { GetWindowRect(hwnd, &mut win_rect) }.is_ok() {
            let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY) };
            let mut mi = MONITORINFO::default();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            if unsafe { GetMonitorInfoW(monitor, &mut mi) }.as_bool() {
                let mr = mi.rcMonitor;
                let covers_width = win_rect.left <= mr.left && win_rect.right >= mr.right;
                let covers_height = win_rect.top <= mr.top && win_rect.bottom >= mr.bottom;
                is_fullscreen = covers_width && covers_height && mr.right > mr.left;
            }
        }

        (pid_opt, is_fullscreen)
    }

    fn logical_core_count() -> usize {
        let mut info = SYSTEM_INFO::default();
        // SAFETY: Valid stack struct.
        unsafe {
            GetSystemInfo(&mut info);
        }
        (info.dwNumberOfProcessors as usize).max(1)
    }

    #[derive(Debug, Default)]
    pub struct WindowsPlatform;

    impl WindowsPlatform {
        pub fn new() -> Self {
            Self
        }

        fn send_memory_list_command(&self, command: i32) -> Result<(), PlatformError> {
            if !is_current_process_elevated() {
                return Err(PlatformError::ElevationRequired(
                    "run as Administrator to purge standby or modified memory lists",
                ));
            }
            enable_profile_single_process_privilege()?;
            let status = unsafe {
                NtSetSystemInformation(
                    SYSTEM_MEMORY_LIST_INFORMATION,
                    (&command as *const i32).cast(),
                    size_of::<i32>() as u32,
                )
            };
            if status != 0 {
                return Err(PlatformError::Os {
                    code: status as u32,
                    message: format!("NtSetSystemInformation failed with NTSTATUS 0x{status:08X}"),
                });
            }
            Ok(())
        }
    }

    impl ProcessEnumerator for WindowsPlatform {
        fn snapshot(&self) -> Result<SystemSnapshot, PlatformError> {
            let timestamp_unix_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            // Convert monotonic tick ms to 100ns units.
            // SAFETY: GetTickCount64 cannot fail.
            let monotonic_100ns = unsafe { GetTickCount64() }.saturating_mul(10_000);
            let logical_cores = logical_core_count();
            let memory = query_memory_info()?;
            let (foreground_pid, is_fullscreen_app) = detect_foreground_and_fullscreen();
            let is_elevated = is_current_process_elevated();
            // SAFETY: GetCurrentProcessId cannot fail.
            let current_pid = unsafe { GetCurrentProcessId() };

            // SAFETY: Enumerate processes with TH32CS_SNAPPROCESS.
            let snap_handle =
                unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.map_err(map_win_err)?;
            let owned_snap = OwnedHandle(snap_handle);

            let mut entry = PROCESSENTRY32W::default();
            entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut processes = Vec::with_capacity(256);

            // SAFETY: Valid snapshot handle and initialized entry.dwSize.
            let has_first = unsafe { Process32FirstW(owned_snap.0, &mut entry) }.is_ok();
            if has_first {
                loop {
                    let pid = entry.th32ProcessID;
                    let parent_pid = entry.th32ParentProcessID;
                    let name = wide_buf_to_string(&entry.szExeFile);

                    let mut session_id_val = 0u32;
                    let session_id = if unsafe { ProcessIdToSessionId(pid, &mut session_id_val) }
                        .is_ok()
                    {
                        Some(session_id_val)
                    } else {
                        None
                    };

                    let mut creation_time_100ns = 0u64;
                    let mut kernel_time_100ns = 0u64;
                    let mut user_time_100ns = 0u64;
                    let mut working_set_bytes = 0u64;
                    let mut private_bytes = 0u64;
                    let mut exe_path = None;
                    let mut is_protected = pid == 0 || pid == 4;
                    let mut priority_class = None;
                    let mut affinity_mask = None;
                    let mut eco_qos = None;

                    if pid != 0 && pid != 4 {
                        // SAFETY: Read-only minimum-rights handle.
                        match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
                            Ok(h) => {
                                let proc_handle = OwnedHandle(h);
                                if let Some((c, k, u)) = query_process_times(proc_handle.0) {
                                    creation_time_100ns = c;
                                    kernel_time_100ns = k;
                                    user_time_100ns = u;
                                }
                                if let Some((ws, priv_b)) =
                                    query_working_set_and_private(proc_handle.0)
                                {
                                    working_set_bytes = ws;
                                    private_bytes = priv_b;
                                }
                                exe_path = query_exe_path(proc_handle.0);
                                let raw_prio = unsafe { GetPriorityClass(proc_handle.0) };
                                priority_class = priority_from_win32(raw_prio);
                                affinity_mask = query_affinity(proc_handle.0);
                                eco_qos = query_eco_qos(proc_handle.0);
                            }
                            Err(_) => {
                                is_protected = true;
                            }
                        }
                    }

                    processes.push(ProcessSnapshot {
                        key: ProcessKey {
                            pid,
                            creation_time_100ns,
                        },
                        parent_pid,
                        session_id,
                        name,
                        exe_path,
                        working_set_bytes,
                        private_bytes,
                        kernel_time_100ns,
                        user_time_100ns,
                        is_protected,
                        priority_class,
                        affinity_mask,
                        eco_qos,
                    });

                    // SAFETY: Iterate next entry in snapshot.
                    if unsafe { Process32NextW(owned_snap.0, &mut entry) }.is_err() {
                        break;
                    }
                }
            }

            Ok(SystemSnapshot {
                timestamp_unix_ms,
                monotonic_100ns,
                logical_cores,
                memory,
                foreground_pid,
                is_fullscreen_app,
                is_elevated,
                current_pid,
                processes,
            })
        }
    }

    impl MemoryReclaimer for WindowsPlatform {
        fn trim_working_set(&self, key: ProcessKey) -> Result<u64, PlatformError> {
            let owned = open_process_checked(key, PROCESS_SET_QUOTA)?;
            let before = query_working_set_and_private(owned.0)
                .map(|(ws, _)| ws)
                .unwrap_or(0);

            // SAFETY: Valid process handle opened with PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION.
            unsafe {
                EmptyWorkingSet(owned.0).map_err(map_win_err)?;
            }

            let after = query_working_set_and_private(owned.0)
                .map(|(ws, _)| ws)
                .unwrap_or(before);
            Ok(before.saturating_sub(after))
        }

        fn purge_standby_list(&self, low_priority_only: bool) -> Result<(), PlatformError> {
            let cmd = if low_priority_only {
                MEMORY_PURGE_LOW_PRIORITY_STANDBY_LIST
            } else {
                MEMORY_PURGE_STANDBY_LIST
            };
            self.send_memory_list_command(cmd)
        }

        fn flush_modified_list(&self) -> Result<(), PlatformError> {
            self.send_memory_list_command(MEMORY_FLUSH_MODIFIED_LIST)
        }
    }

    impl ProcessController for WindowsPlatform {
        fn capture_state(&self, key: ProcessKey) -> Result<ProcessControlSnapshot, PlatformError> {
            let owned = open_process_checked(key, PROCESS_QUERY_LIMITED_INFORMATION)?;
            let name = query_exe_path(owned.0)
                .and_then(|p| p.rsplit('\\').next().map(|s| s.to_string()))
                .unwrap_or_else(|| format!("pid-{}", key.pid));
            let original_priority = priority_from_win32(unsafe { GetPriorityClass(owned.0) });
            let original_affinity = query_affinity(owned.0);
            let original_eco_qos = query_eco_qos(owned.0);

            Ok(ProcessControlSnapshot {
                key,
                name,
                original_priority,
                original_affinity,
                original_eco_qos,
            })
        }

        fn set_priority(
            &self,
            key: ProcessKey,
            priority: PriorityClass,
        ) -> Result<(), PlatformError> {
            let owned = open_process_checked(key, PROCESS_SET_INFORMATION)?;
            // SAFETY: Valid handle opened with PROCESS_SET_INFORMATION.
            unsafe {
                SetPriorityClass(owned.0, priority_to_win32(priority)).map_err(map_win_err)?;
            }
            Ok(())
        }

        fn set_eco_qos(&self, key: ProcessKey, enabled: bool) -> Result<(), PlatformError> {
            let owned = open_process_checked(key, PROCESS_SET_INFORMATION)?;
            let state = PROCESS_POWER_THROTTLING_STATE {
                Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                StateMask: if enabled {
                    PROCESS_POWER_THROTTLING_EXECUTION_SPEED
                } else {
                    0
                },
            };
            // SAFETY: Valid handle and initialized PROCESS_POWER_THROTTLING_STATE struct.
            unsafe {
                SetProcessInformation(
                    owned.0,
                    ProcessPowerThrottling,
                    (&state as *const PROCESS_POWER_THROTTLING_STATE).cast(),
                    size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
                )
                .map_err(map_win_err)?;
            }
            Ok(())
        }

        fn set_affinity(&self, key: ProcessKey, mask: usize) -> Result<(), PlatformError> {
            if mask == 0 {
                return Err(PlatformError::Os {
                    code: ERROR_INVALID_PARAMETER.0,
                    message: "affinity mask must be non-zero".to_string(),
                });
            }
            let owned = open_process_checked(key, PROCESS_SET_INFORMATION)?;
            // SAFETY: Valid handle and non-zero mask.
            unsafe {
                SetProcessAffinityMask(owned.0, mask).map_err(map_win_err)?;
            }
            Ok(())
        }

        fn request_close(&self, key: ProcessKey) -> Result<bool, PlatformError> {
            // Confirm process identity before signaling its windows.
            let _owned = open_process_checked(key, PROCESS_QUERY_LIMITED_INFORMATION)?;

            struct CloseCtx {
                target_pid: u32,
                sent_count: usize,
            }

            unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> windows::Win32::Foundation::BOOL {
                let ctx = &mut *(lparam.0 as *mut CloseCtx);
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if pid == ctx.target_pid && IsWindowVisible(hwnd).as_bool() {
                    if PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok() {
                        ctx.sent_count += 1;
                    }
                }
                true.into()
            }

            let mut ctx = CloseCtx {
                target_pid: key.pid,
                sent_count: 0,
            };
            // SAFETY: Stack context outlives synchronous EnumWindows call.
            unsafe {
                let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut CloseCtx as isize));
            }
            Ok(ctx.sent_count > 0)
        }

        fn terminate(&self, key: ProcessKey, exit_code: u32) -> Result<(), PlatformError> {
            let owned = open_process_checked(key, PROCESS_TERMINATE)?;
            // SAFETY: Valid handle opened with PROCESS_TERMINATE and identity-checked.
            unsafe {
                TerminateProcess(owned.0, exit_code).map_err(map_win_err)?;
            }
            Ok(())
        }
    }
}

pub use ffi::WindowsPlatform;
