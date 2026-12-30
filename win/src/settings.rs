//! Startup preferences and the user-initiated history folder picker.
use windows::{
    core::{h, w, Result, PCWSTR},
    ApplicationModel::{StartupTask, StartupTaskState},
    Win32::{
        Foundation::*,
        Globalization::{CompareStringOrdinal, CSTR_EQUAL},
        System::{
            Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER},
            LibraryLoader::GetModuleFileNameW,
            Registry::*,
            WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
        },
        UI::Shell::{
            FileOpenDialog, IFileOpenDialog, FOS_DONTADDTORECENT, FOS_FORCEFILESYSTEM,
            FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
        },
    },
};

// Both unpackaged editions register one per-user Run value. Explorer owns
// StartupApproved. Its binary format is not a contract: only recognize known
// layouts, never write it, and send unknown states to Windows for inspection.
unsafe fn approval(root: HKEY, key: PCWSTR) -> i32 {
    let mut data = [0u32; 3];
    let mut bytes = std::mem::size_of_val(&data) as u32;
    match RegGetValueW(
        root,
        key,
        w!("LifeOS.Rewind"),
        RRF_RT_REG_BINARY,
        None,
        Some(data.as_mut_ptr().cast()),
        Some(&mut bytes),
    ) {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => 1,
        ERROR_SUCCESS if bytes == 12 => match data[0] {
            2 | 6 => 1,
            3 | 7 => 2,
            _ => 5,
        },
        _ => 5,
    }
}

unsafe fn login_entry(root: HKEY, key: PCWSTR, policy: PCWSTR, file: &[u16], op: i32) -> i32 {
    let name = w!("LifeOS.Rewind");
    let mut command = Vec::with_capacity(file.len() + 3);
    command.push(b'"' as u16);
    command.extend_from_slice(file);
    command.extend([b'"' as u16, 0]);
    if op == 1 {
        if command.len() - 1 > 260 {
            return -2;
        }
        if RegSetKeyValueW(
            root,
            key,
            name,
            REG_SZ.0,
            Some(command.as_ptr().cast()),
            (command.len() * 2) as u32,
        )
        .is_err()
        {
            return -1;
        }
    } else if op == 0 {
        // A portable copy at a different location may have taken ownership
        // since Settings opened. Never remove its registration on a stale click.
        let current = login_entry(root, key, policy, file, -1);
        if current != 1 {
            return current;
        }
        match RegDeleteKeyValueW(root, key, name) {
            ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => (),
            _ => return -1,
        }
    }
    let mut saved = [0u16; 512];
    let mut n = std::mem::size_of_val(&saved) as u32;
    match RegGetValueW(
        root,
        key,
        name,
        RRF_RT_REG_SZ,
        None,
        Some(saved.as_mut_ptr().cast()),
        Some(&mut n),
    ) {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => 0,
        ERROR_SUCCESS => {
            let end = saved.iter().position(|&c| c == 0).unwrap_or(saved.len());
            if CompareStringOrdinal(&saved[..end], &command[..command.len() - 1], true)
                == CSTR_EQUAL
            {
                approval(root, policy)
            } else {
                4
            }
        }
        _ => -1,
    }
}

fn startup_state(state: StartupTaskState) -> i32 {
    match state {
        StartupTaskState::DisabledByPolicy | StartupTaskState::DisabledByUser => 2,
        StartupTaskState::EnabledByPolicy => 3,
        StartupTaskState::Enabled => 1,
        _ => 0,
    }
}

unsafe fn packaged_startup(op: i32) -> Result<i32> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe {
                RoUninitialize();
            }
        }
    }
    RoInitialize(RO_INIT_MULTITHREADED)?;
    let _apartment = Apartment;
    let task = StartupTask::GetAsync(h!("LifeOSRewind"))?.join()?;
    let mut state = task.State()?;
    if op == 1 && state == StartupTaskState::Disabled {
        state = task.RequestEnableAsync()?.join()?;
    } else if op == 0 && state == StartupTaskState::Enabled {
        task.Disable()?;
        state = task.State()?;
    }
    Ok(startup_state(state))
}

// Only queried by the engine worker in response to settings UI requests.
pub unsafe fn startup_setting(op: i32) -> i32 {
    if crate::consent::has_identity() != 0 {
        return packaged_startup(op).unwrap_or(-1);
    }
    let mut file = [0u16; 512];
    let n = GetModuleFileNameW(None, &mut file) as usize;
    if n == 0 || n >= file.len() {
        return -1;
    }
    login_entry(
        HKEY_CURRENT_USER,
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run"),
        &file[..n],
        op,
    )
}

// Return a terminated UTF-16 path, without retaining shell-allocated memory.
pub(crate) unsafe fn selected_path(picker: &IFileOpenDialog) -> Result<Vec<u16>> {
    let raw = picker.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
    if raw.is_null() {
        return Err(E_FAIL.into());
    }
    let mut path = raw.as_wide().to_vec();
    CoTaskMemFree(Some(raw.0.cast()));
    path.push(0);
    Ok(path)
}

thread_local! {static PICKER:std::cell::RefCell<Option<IFileOpenDialog>>=const {std::cell::RefCell::new(None)};}
pub fn cancel_history_picker() {
    if let Some(dialog) = PICKER.with_borrow(Clone::clone) {
        unsafe {
            let _ = dialog.Close(ERROR_CANCELLED.to_hresult());
        }
    }
}
/// # Safety
/// Run on the owner window's STA, with no outstanding mutable UI borrow.
pub unsafe fn choose_history(owner: HWND, backup: bool) -> Result<Option<Vec<u16>>> {
    if backup {
        history_folder(
            Some(owner),
            w!("备份 LifeOS 历史 · 选择空的本地个人目录"),
            w!("选择备份目录"),
        )
    } else {
        history_folder(
            Some(owner),
            w!("迁移 LifeOS 历史 · 选择本地个人目录"),
            w!("选择迁移目录"),
        )
    }
}
pub fn restore_folder() -> Result<Option<Vec<u16>>> {
    use windows::Win32::System::Com::*;
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let choice = history_folder(
            None,
            w!("恢复 LifeOS 历史 · 选择含 LifeOS.snapshot 的目录"),
            w!("选择本机备份"),
        );
        CoUninitialize();
        choice
    }
}
unsafe fn history_folder(
    owner: Option<HWND>,
    title: PCWSTR,
    button: PCWSTR,
) -> Result<Option<Vec<u16>>> {
    let picker: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
    picker.SetOptions(
        picker.GetOptions()?
            | FOS_PICKFOLDERS
            | FOS_FORCEFILESYSTEM
            | FOS_PATHMUSTEXIST
            | FOS_DONTADDTORECENT,
    )?;
    let _ = picker.SetTitle(title);
    let _ = picker.SetOkButtonLabel(button);
    PICKER.with_borrow_mut(|slot| *slot = Some(picker.clone()));
    let result = picker.Show(owner);
    PICKER.with_borrow_mut(|slot| *slot = None);
    if let Err(error) = result {
        if error.code() == ERROR_CANCELLED.to_hresult() {
            return Ok(None);
        }
        return Err(error);
    }
    let mut path = selected_path(&picker)?;
    path.pop();
    Ok(Some(path))
}

// Production login_entry exercised only under a fresh, volatile non-Run key.
#[cfg(any(test, feature = "qa"))]
pub unsafe fn test_startup_entry() -> i32 {
    use windows::Win32::System::Threading::GetCurrentProcessId;
    let path: Vec<u16> = format!("Software\\LifeOS-QA-{}\0", GetCurrentProcessId())
        .encode_utf16()
        .collect();
    let key = PCWSTR(path.as_ptr());
    let mut handle = HKEY::default();
    let mut disposition = REG_CREATE_KEY_DISPOSITION::default();
    if RegCreateKeyExW(
        HKEY_CURRENT_USER,
        key,
        None,
        None,
        REG_OPTION_VOLATILE,
        KEY_ALL_ACCESS,
        None,
        &mut handle,
        Some(&mut disposition),
    )
    .is_err()
    {
        return 1;
    }
    let _ = RegCloseKey(handle);
    if disposition != REG_CREATED_NEW_KEY {
        return 2;
    }
    let exe: Vec<u16> = r"C:\test dir\应用\LifeOS.exe".encode_utf16().collect();
    let other: Vec<u16> = r"D:\LifeOS.exe".encode_utf16().collect();
    // The tests use a second *volatile* sibling for the shell-owned flag.
    // Never set a value under a real StartupApproved or Run subkey.
    let flags: Vec<u16> = format!("Software\\LifeOS-Approval-QA-{}\0", GetCurrentProcessId())
        .encode_utf16()
        .collect();
    let policy = PCWSTR(flags.as_ptr());
    if RegCreateKeyExW(
        HKEY_CURRENT_USER,
        policy,
        None,
        None,
        REG_OPTION_VOLATILE,
        KEY_ALL_ACCESS,
        None,
        &mut handle,
        Some(&mut disposition),
    )
    .is_err()
    {
        let _ = RegDeleteKeyW(HKEY_CURRENT_USER, key);
        return 4;
    }
    let _ = RegCloseKey(handle);
    if disposition != REG_CREATED_NEW_KEY {
        let _ = RegDeleteKeyW(HKEY_CURRENT_USER, key);
        return 5;
    }
    let simulate = |status: u32| {
        let data = [status, 0, 0];
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            policy,
            w!("LifeOS.Rewind"),
            REG_BINARY.0,
            Some(data.as_ptr().cast()),
            12,
        )
        .is_ok()
    };
    let entry = |op, file: &[u16]| login_entry(HKEY_CURRENT_USER, key, policy, file, op);
    let ok = entry(-1, &exe) == 0
        && entry(1, &exe) == 1
        && entry(-1, &exe) == 1
        && entry(-1, &other) == 4
        && entry(0, &other) == 4
        && entry(-1, &exe) == 1
        && simulate(3)
        && entry(-1, &exe) == 2
        && entry(1, &other) == 2
        && entry(-1, &other) == 2
        && simulate(7)
        && entry(-1, &other) == 2
        && simulate(42)
        && entry(-1, &other) == 5
        && simulate(6)
        && entry(-1, &other) == 1
        && simulate(2)
        && entry(1, &exe) == 1
        && entry(1, &[b'x' as u16; 300]) == -2
        && entry(0, &exe) == 0
        && entry(-1, &exe) == 0;
    let _ = RegDeleteKeyW(HKEY_CURRENT_USER, key);
    let _ = RegDeleteKeyW(HKEY_CURRENT_USER, policy);
    if ok {
        0
    } else {
        3
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_login_command_round_trip() {
        assert_eq!(unsafe { test_startup_entry() }, 0);
    }
    #[test]
    fn startup_states_distinguish_policy_and_user_preferences() {
        use StartupTaskState as State;
        assert_eq!(
            [
                State::Disabled,
                State::Enabled,
                State::DisabledByPolicy,
                State::DisabledByUser,
                State::EnabledByPolicy
            ]
            .map(startup_state),
            [0, 1, 2, 2, 3]
        );
    }
}
