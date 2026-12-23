//! Start PerfNotch when Windows starts: one value in the user's Run key, no administrator rights.

use windows::core::HSTRING;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
};

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE: &str = "PerfNotch";
/// ERROR_FILE_NOT_FOUND: there is nothing to remove.
const ERROR_FILE_NOT_FOUND: u32 = 2;

/// The command Windows runs at sign-in: the running executable, quoted for paths with spaces.
pub fn run_value(exe: &std::path::Path) -> String {
    format!("\"{}\"", exe.display())
}

/// Writes the Run value with the running executable, or removes it.
pub fn apply(enabled: bool) -> Result<(), String> {
    if enabled {
        let exe = std::env::current_exe()
            .map_err(|e| format!("cannot find the PerfNotch executable: {e}"))?;
        set_value(&run_value(&exe))
    } else {
        clear_value()
    }
}

fn set_value(command: &str) -> Result<(), String> {
    let key = HSTRING::from(RUN_KEY);
    let name = HSTRING::from(VALUE);
    let mut hkey = HKEY::default();
    let opened = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &key,
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hkey,
            None,
        )
    };
    if opened.0 != 0 {
        return Err(format!("cannot open the Windows Run key (error {})", opened.0));
    }
    let wide: Vec<u16> = command.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes =
        unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2) };
    let written = unsafe { RegSetValueExW(hkey, &name, 0, REG_SZ, Some(bytes)) };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    if written.0 != 0 {
        Err(format!("cannot write the Windows Run value (error {})", written.0))
    } else {
        Ok(())
    }
}

fn clear_value() -> Result<(), String> {
    let key = HSTRING::from(RUN_KEY);
    let name = HSTRING::from(VALUE);
    let mut hkey = HKEY::default();
    let opened = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &key, 0, KEY_SET_VALUE, &mut hkey) };
    if opened.0 != 0 {
        return Ok(());
    }
    let removed = unsafe { RegDeleteValueW(hkey, &name) };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    if removed.0 != 0 && removed.0 != ERROR_FILE_NOT_FOUND {
        Err(format!("cannot remove the Windows Run value (error {})", removed.0))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::run_value;

    #[test]
    fn the_run_value_quotes_the_executable_path() {
        assert_eq!(
            run_value(std::path::Path::new(r"C:\Users\Someone\AppData\Local\PerfNotch\perfnotch.exe")),
            r#""C:\Users\Someone\AppData\Local\PerfNotch\perfnotch.exe""#
        );
    }
}
