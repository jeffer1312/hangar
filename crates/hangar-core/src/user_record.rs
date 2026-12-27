//! O registro do usuário no sistema (`passwd`).
use std::path::PathBuf;

/// O nome e a casa de `name`, ou de quem roda o processo.
pub fn user_record(name: Option<&str>) -> Option<(std::ffi::OsString, PathBuf)> {
    use std::{
        ffi::{CStr, CString, OsStr},
        os::unix::ffi::OsStrExt,
    };
    let name = name.map(CString::new).transpose().ok()?;
    let mut size = 1024usize;
    loop {
        let mut buffer = vec![0u8; size];
        let mut entry = std::mem::MaybeUninit::<libc::passwd>::uninit();
        let mut result = std::ptr::null_mut();
        // Os ponteiros do registro só vivem enquanto o buffer desta chamada está alocado.
        let code = unsafe {
            match &name {
                Some(name) => libc::getpwnam_r(
                    name.as_ptr(),
                    entry.as_mut_ptr(),
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                    &mut result,
                ),
                None => libc::getpwuid_r(
                    libc::getuid(),
                    entry.as_mut_ptr(),
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                    &mut result,
                ),
            }
        };
        if code == libc::ERANGE {
            size = size.checked_mul(2)?;
            continue;
        }
        if code != 0 || result.is_null() {
            return None;
        }
        if unsafe { (*result).pw_name.is_null() || (*result).pw_dir.is_null() } {
            return None;
        }
        let (name, home) = unsafe {
            (
                CStr::from_ptr((*result).pw_name),
                CStr::from_ptr((*result).pw_dir),
            )
        };
        return Some((
            OsStr::from_bytes(name.to_bytes()).to_owned(),
            PathBuf::from(OsStr::from_bytes(home.to_bytes())),
        ));
    }
}
