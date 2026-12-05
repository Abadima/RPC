//! Start at login: a value under this user's `Run` key, read when the tray menu
//! opens and written on a click. This is the registration only. Whether Windows
//! lets it run is the user's own switch in `Explorer\StartupApproved`, whose
//! format is undocumented, so it is neither read nor written here.

use std::io;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegCreateKeyExW,
    RegDeleteValueW, RegQueryValueExW, RegSetValueExW,
};

use super::sys::wide;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "Parousia Desktop";
/// More than any real path or this entry would be; a value longer is someone else's.
const MAX_CHARS: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registration {
    None,
    ThisCopy,
    /// Another path, or a value this module didn't write.
    Elsewhere,
}

struct Key(HKEY);

impl Key {
    /// The key under this user's hive, created if it isn't there.
    fn open(subkey: &str) -> io::Result<Self> {
        let mut key: HKEY = null_mut();
        // SAFETY: the name is NUL-terminated and `key` is valid for the write.
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                wide(subkey).as_ptr(),
                0,
                null(),
                0,
                KEY_QUERY_VALUE | KEY_SET_VALUE,
                null(),
                &mut key,
                null_mut(),
            )
        };
        check(status)?;
        Ok(Self(key))
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key was opened by `open` and is closed once.
        unsafe { RegCloseKey(self.0) };
    }
}

fn check(status: u32) -> io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

/// How Windows is told to start `exe`: quoted, so a path with spaces stays one.
fn command(exe: &Path) -> io::Result<String> {
    let path = exe
        .to_str()
        .ok_or_else(|| io::Error::other("Desktop's path isn't valid text"))?;
    if path.contains('"') || path.chars().count() > MAX_CHARS - 2 {
        return Err(io::Error::other(
            "Desktop's path can't be used as a login entry",
        ));
    }
    Ok(format!("\"{path}\""))
}

/// A value that is too long or isn't text reads as empty: there, but no command.
fn read(subkey: &str) -> io::Result<Option<String>> {
    let key = Key::open(subkey)?;
    let name = wide(VALUE);
    let mut buffer = [0u16; MAX_CHARS];
    let mut kind = 0;
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: the buffer is `size` bytes; the name is NUL-terminated.
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_ptr(),
            null(),
            &mut kind,
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    match status {
        ERROR_FILE_NOT_FOUND => return Ok(None),
        ERROR_MORE_DATA => return Ok(Some(String::new())),
        _ => check(status)?,
    }
    if kind != REG_SZ {
        return Ok(Some(String::new()));
    }
    let chars = (size as usize / 2).min(MAX_CHARS);
    let text = &buffer[..chars];
    let end = text.iter().position(|&unit| unit == 0).unwrap_or(chars);
    Ok(Some(String::from_utf16_lossy(&text[..end])))
}

fn put(subkey: &str, exe: &Path) -> io::Result<()> {
    let key = Key::open(subkey)?;
    let name = wide(VALUE);
    let data = wide(&command(exe)?);
    // SAFETY: `data` is NUL-terminated UTF-16 and its byte length is passed.
    let status = unsafe {
        RegSetValueExW(
            key.0,
            name.as_ptr(),
            0,
            REG_SZ,
            data.as_ptr().cast(),
            (data.len() * 2) as u32,
        )
    };
    check(status)
}

/// Whether there was an entry, whatever path it held.
fn remove(subkey: &str) -> io::Result<bool> {
    let key = Key::open(subkey)?;
    let name = wide(VALUE);
    // SAFETY: the name is NUL-terminated.
    match unsafe { RegDeleteValueW(key.0, name.as_ptr()) } {
        ERROR_SUCCESS => Ok(true),
        ERROR_FILE_NOT_FOUND => Ok(false),
        status => Err(io::Error::from_raw_os_error(status as i32)),
    }
}

fn registration_at(subkey: &str, exe: &Path) -> Registration {
    match read(subkey) {
        Ok(Some(value)) if command(exe).is_ok_and(|ours| ours == value) => Registration::ThisCopy,
        Ok(Some(_)) => Registration::Elsewhere,
        Ok(None) | Err(_) => Registration::None,
    }
}

pub fn registration() -> Registration {
    std::env::current_exe().map_or(Registration::None, |exe| registration_at(RUN_KEY, &exe))
}

pub fn register() -> io::Result<()> {
    put(RUN_KEY, &std::env::current_exe()?)
}

pub fn unregister() -> io::Result<bool> {
    remove(RUN_KEY)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use windows_sys::Win32::System::Registry::REG_DWORD;

    /// A key of its own in this user's hive, never the real `Run` list.
    struct Scratch(String);

    impl Scratch {
        fn new(what: &str) -> Self {
            Self(format!(
                r"Software\Parousia-test\{what}-{}",
                std::process::id()
            ))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            use windows_sys::Win32::System::Registry::RegDeleteKeyW;
            // SAFETY: the name is NUL-terminated.
            unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, wide(&self.0).as_ptr()) };
        }
    }

    fn set_raw(subkey: &str, name: &str, kind: u32, data: &[u8]) {
        let key = Key::open(subkey).unwrap();
        // SAFETY: the name is NUL-terminated and `data` is passed with its length.
        let status = unsafe {
            RegSetValueExW(
                key.0,
                wide(name).as_ptr(),
                0,
                kind,
                data.as_ptr(),
                data.len() as u32,
            )
        };
        check(status).unwrap();
    }

    fn text_bytes(text: &str) -> Vec<u8> {
        wide(text)
            .iter()
            .flat_map(|unit| unit.to_le_bytes())
            .collect()
    }

    fn exe(dir: &str) -> PathBuf {
        PathBuf::from(format!(r"C:\{dir}\Parousia-Desktop.exe"))
    }

    #[test]
    fn the_entry_is_written_read_and_removed() {
        let scratch = Scratch::new("startup");
        let here = PathBuf::from(r"C:\Program Files\Parousia\Parousia-Desktop.exe");
        assert_eq!(registration_at(&scratch.0, &here), Registration::None);

        put(&scratch.0, &here).unwrap();
        assert_eq!(
            read(&scratch.0).unwrap().as_deref(),
            Some(r#""C:\Program Files\Parousia\Parousia-Desktop.exe""#)
        );
        assert_eq!(registration_at(&scratch.0, &here), Registration::ThisCopy);

        put(&scratch.0, &here).unwrap();
        assert!(remove(&scratch.0).unwrap());
        assert!(!remove(&scratch.0).unwrap());
        assert_eq!(registration_at(&scratch.0, &here), Registration::None);
        assert_eq!(read(&scratch.0).unwrap(), None);
    }

    #[test]
    fn an_entry_for_another_path_is_elsewhere() {
        let scratch = Scratch::new("elsewhere");
        put(&scratch.0, &exe("Old")).unwrap();
        assert_eq!(
            registration_at(&scratch.0, &exe("New")),
            Registration::Elsewhere
        );
        assert_eq!(
            registration_at(&scratch.0, &exe("Old")),
            Registration::ThisCopy
        );
    }

    #[test]
    fn removing_takes_an_entry_for_another_path() {
        let scratch = Scratch::new("remove-old");
        put(&scratch.0, &exe("Old")).unwrap();
        assert!(remove(&scratch.0).unwrap());
        assert_eq!(registration_at(&scratch.0, &exe("New")), Registration::None);
    }

    #[test]
    fn registering_replaces_an_entry_for_another_path() {
        let scratch = Scratch::new("replace");
        put(&scratch.0, &exe("Old")).unwrap();
        put(&scratch.0, &exe("New")).unwrap();
        assert_eq!(
            registration_at(&scratch.0, &exe("New")),
            Registration::ThisCopy
        );
        assert_eq!(
            registration_at(&scratch.0, &exe("Old")),
            Registration::Elsewhere
        );
    }

    #[test]
    fn a_value_that_isnt_ours_is_elsewhere_removable_and_replaceable() {
        let scratch = Scratch::new("foreign");
        let here = exe("New");
        let too_long = "x".repeat(MAX_CHARS + 10);
        let foreign = [
            (REG_DWORD, 1u32.to_le_bytes().to_vec()),
            (REG_SZ, text_bytes(&too_long)),
        ];
        for (kind, data) in foreign {
            set_raw(&scratch.0, VALUE, kind, &data);
            assert_eq!(registration_at(&scratch.0, &here), Registration::Elsewhere);
            assert!(remove(&scratch.0).unwrap());

            set_raw(&scratch.0, VALUE, kind, &data);
            put(&scratch.0, &here).unwrap();
            assert_eq!(registration_at(&scratch.0, &here), Registration::ThisCopy);
            remove(&scratch.0).unwrap();
        }
    }

    #[test]
    fn removing_leaves_other_programs_entries_alone() {
        let scratch = Scratch::new("neighbours");
        let theirs = text_bytes(r#""C:\Other\app.exe""#);
        set_raw(&scratch.0, "Other App", REG_SZ, &theirs);
        put(&scratch.0, &exe("New")).unwrap();
        assert!(remove(&scratch.0).unwrap());
        assert!(remove(&scratch.0).is_ok());
        let key = Key::open(&scratch.0).unwrap();
        let mut size = 0;
        // SAFETY: a size-only query on an open key with a NUL-terminated name.
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                wide("Other App").as_ptr(),
                null(),
                null_mut(),
                null_mut(),
                &mut size,
            )
        };
        assert_eq!(status, ERROR_SUCCESS);
        assert_eq!(size as usize, theirs.len());
    }

    #[test]
    fn a_path_that_cant_be_quoted_is_refused() {
        assert!(command(Path::new(r#"C:\a"b\Desktop.exe"#)).is_err());
        assert!(command(Path::new(&"x".repeat(MAX_CHARS))).is_err());
    }
}
