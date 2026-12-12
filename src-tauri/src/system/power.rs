#[cfg(target_os = "windows")]
mod win {
    use std::ffi::c_void;
    use std::mem::{size_of, transmute};

    const PROCESS_POWER_THROTTLING: i32 = 4;
    const PROCESS_POWER_THROTTLING_CURRENT_VERSION: u32 = 1;
    const PROCESS_POWER_THROTTLING_EXECUTION_SPEED: u32 = 0x1;

    #[repr(C)]
    struct ProcessPowerThrottlingState {
        version: u32,
        control_mask: u32,
        state_mask: u32,
    }

    type FnSetProcessInformation = unsafe extern "system" fn(
        h_process: isize,
        process_information_class: i32,
        process_information: *const c_void,
        process_information_size: u32,
    ) -> i32;

    type FnSetProcessWorkingSetSizeEx = unsafe extern "system" fn(
        h_process: isize,
        dw_minimum_working_set_size: usize,
        dw_maximum_working_set_size: usize,
        flags: u32,
    ) -> i32;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn GetModuleHandleA(lp_module_name: *const u8) -> isize;
        fn GetProcAddress(h_module: isize, lp_proc_name: *const u8) -> *const c_void;
    }

    pub fn set_eco_mode(enabled: bool) {
        unsafe {
            let k32 = GetModuleHandleA(b"kernel32.dll\0".as_ptr());
            if k32 == 0 {
                return;
            }
            let proc = GetCurrentProcess();

            let p_set_info = GetProcAddress(k32, b"SetProcessInformation\0".as_ptr());
            if !p_set_info.is_null() {
                let set_process_information: FnSetProcessInformation = transmute(p_set_info);
                let state = ProcessPowerThrottlingState {
                    version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                    control_mask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                    state_mask: if enabled {
                        PROCESS_POWER_THROTTLING_EXECUTION_SPEED
                    } else {
                        0
                    },
                };
                let _ = set_process_information(
                    proc,
                    PROCESS_POWER_THROTTLING,
                    &state as *const _ as *const c_void,
                    size_of::<ProcessPowerThrottlingState>() as u32,
                );
            }

            if enabled {
                let p_trim = GetProcAddress(k32, b"SetProcessWorkingSetSizeEx\0".as_ptr());
                if !p_trim.is_null() {
                    let set_working_set: FnSetProcessWorkingSetSizeEx = transmute(p_trim);
                    let _ = set_working_set(proc, usize::MAX, usize::MAX, 0);
                }
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod win {
    pub fn set_eco_mode(_enabled: bool) {}
}

/// Enables or disables Windows 11 Efficiency Mode (EcoQoS) and trims working set when hidden in tray.
pub fn set_background_efficiency_mode(enabled: bool) {
    win::set_eco_mode(enabled);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_background_efficiency_mode_safely() {
        set_background_efficiency_mode(true);
        set_background_efficiency_mode(false);
    }
}
