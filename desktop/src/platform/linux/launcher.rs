//! Puts Desktop in the app menu with its icon, and optionally starts it at
//! login. Only freedesktop.org standards are used (a Desktop Entry, the icon
//! theme's `hicolor` directory, XDG autostart), so one set of files serves
//! every distribution and desktop that follows them, from KDE and GNOME to a
//! bare compositor with a launcher. All of it lives under the user's own XDG
//! directories, and `uninstall` removes exactly what `install` wrote.
//!
//! A compositor with no session manager (Hyprland or sway on their own, i3)
//! doesn't read the autostart entry; it needs `Parousia-Desktop` in its own
//! startup commands.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const ICON: &[u8] = include_bytes!("../../../assets/parousia.svg");
/// The name the icon, the entry's file, and notifications go by.
pub const APP_ID: &str = "parousia-desktop";
const ENTRY: &str = "parousia-desktop.desktop";

/// The two XDG base directories the files go under.
#[derive(Debug, Clone)]
struct Dirs {
    data: PathBuf,
    config: PathBuf,
}

impl Dirs {
    /// `$XDG_DATA_HOME` and `$XDG_CONFIG_HOME`, or their defaults under the home directory.
    fn user() -> io::Result<Self> {
        match (dirs::data_dir(), dirs::config_dir()) {
            (Some(data), Some(config)) => Ok(Self { data, config }),
            _ => Err(io::Error::other("there is no home directory")),
        }
    }

    fn icon(&self) -> PathBuf {
        self.data
            .join("icons/hicolor/scalable/apps")
            .join(format!("{APP_ID}.svg"))
    }

    fn menu_entry(&self) -> PathBuf {
        self.data.join("applications").join(ENTRY)
    }

    fn autostart_entry(&self) -> PathBuf {
        self.config.join("autostart").join(ENTRY)
    }
}

/// Adds the menu entry and icon, and the autostart entry when asked. Returns what it wrote.
pub fn install(exe: &Path, autostart: bool) -> io::Result<Vec<PathBuf>> {
    install_in(&Dirs::user()?, exe, autostart)
}

/// Removes everything `install` wrote. Returns what was there.
pub fn uninstall() -> io::Result<Vec<PathBuf>> {
    uninstall_in(&Dirs::user()?)
}

/// Whether `install` has added the menu entry, so its icon and name resolve.
pub fn installed() -> bool {
    Dirs::user().is_ok_and(|dirs| dirs.menu_entry().exists())
}

/// The Flatpak app id when Desktop runs in that sandbox, which sets
/// `FLATPAK_ID`. Its package brings its own menu entry and icon, and its
/// directories belong to the sandbox, so `install` and Start at login have
/// nothing to do there.
pub fn flatpak_id() -> Option<String> {
    flatpak_id_from(|name| std::env::var(name).ok())
}

fn flatpak_id_from(var: impl Fn(&str) -> Option<String>) -> Option<String> {
    var("FLATPAK_ID").filter(|id| {
        // It ends up in commands people copy and in notification hints.
        !id.is_empty()
            && id.len() <= 255
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    })
}

/// What a terminal runs for one of Desktop's commands: from a sandbox, the
/// package's own way in.
pub fn command() -> String {
    command_for(flatpak_id().as_deref())
}

fn command_for(flatpak: Option<&str>) -> String {
    match flatpak {
        Some(id) => format!("flatpak run --command=Parousia-Desktop {id}"),
        None => "Parousia-Desktop".to_string(),
    }
}

/// The name of Desktop's menu entry and icon, when it has them: a Flatpak's
/// own id, or the entry `install` wrote.
pub fn entry_id() -> Option<String> {
    flatpak_id().or_else(|| installed().then(|| APP_ID.to_string()))
}

/// Whether Desktop starts at login: its autostart entry is there and nobody
/// disabled it. A Flatpak can't read the entry its portal wrote, so it goes by
/// what the portal last said.
pub fn autostart_enabled() -> bool {
    if flatpak_id().is_some() {
        return flatpak_marker().is_ok_and(|marker| marker.exists());
    }
    Dirs::user().is_ok_and(|dirs| autostart_enabled_in(&dirs))
}

/// The file whose presence is what a Flatpak's portal last said about Start at login.
fn flatpak_marker() -> io::Result<PathBuf> {
    Ok(crate::app::config::AppPaths::locate()?
        .data_dir
        .join("start-at-login"))
}

/// Keeps the portal's answer: Start at login is on, or off.
pub fn remember_flatpak_autostart(on: bool) -> io::Result<()> {
    remember_at(&flatpak_marker()?, on)
}

fn remember_at(marker: &Path, on: bool) -> io::Result<()> {
    if on {
        if let Some(dir) = marker.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(marker, b"")
    } else {
        remove(marker).map(|_| ())
    }
}

/// Turns Start at login on (writing the menu entry and icon too, which the
/// autostart entry names) or off (leaving the menu entry).
pub fn set_autostart(on: bool) -> io::Result<()> {
    let dirs = Dirs::user()?;
    if on {
        install_in(&dirs, &std::env::current_exe()?, true).map(|_| ())
    } else {
        remove(&dirs.autostart_entry()).map(|_| ())
    }
}

fn install_in(dirs: &Dirs, exe: &Path, autostart: bool) -> io::Result<Vec<PathBuf>> {
    let entry = entry(exe)?;
    let mut written = vec![dirs.icon(), dirs.menu_entry()];
    write(&dirs.icon(), ICON)?;
    write(&dirs.menu_entry(), entry.as_bytes())?;
    if autostart {
        write(&dirs.autostart_entry(), entry.as_bytes())?;
        written.push(dirs.autostart_entry());
    }
    Ok(written)
}

fn uninstall_in(dirs: &Dirs) -> io::Result<Vec<PathBuf>> {
    let mut removed = Vec::new();
    for path in [dirs.autostart_entry(), dirs.menu_entry(), dirs.icon()] {
        if remove(&path)? {
            removed.push(path);
        }
    }
    Ok(removed)
}

fn autostart_enabled_in(dirs: &Dirs) -> bool {
    // Startup managers (GNOME's, KDE's) disable an entry by editing it, not by deleting it.
    fs::read_to_string(dirs.autostart_entry()).is_ok_and(|text| {
        !text.lines().any(|line| {
            matches!(
                line.trim(),
                "Hidden=true" | "X-GNOME-Autostart-enabled=false"
            )
        })
    })
}

/// The Desktop Entry for the copy of Desktop at `exe`.
fn entry(exe: &Path) -> io::Result<String> {
    let path = exe
        .to_str()
        .filter(|path| path.starts_with('/') && !path.chars().any(char::is_control))
        .ok_or_else(|| {
            io::Error::other("its path isn't absolute, or isn't text without line breaks")
        })?;
    if !exe.exists() {
        return Err(io::Error::other(format!("{path} is gone")));
    }
    Ok(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Parousia Desktop\n\
         Comment=Shows what you're doing in the browser on Discord\n\
         Exec={}\n\
         Icon={APP_ID}\n\
         Terminal=false\n\
         Categories=Network;\n",
        quote(path)
    ))
}

/// An `Exec` argument. The spec reserves several characters, so the path is
/// quoted and those are escaped; `%` is doubled, or it would be a field code.
/// A backslash takes four: the quoting rule's, then the string rule's doubling.
fn quote(path: &str) -> String {
    let mut quoted = String::from("\"");
    for c in path.chars() {
        match c {
            '\\' => quoted.push_str(r"\\\\"),
            '"' | '`' | '$' => {
                quoted.push_str(r"\\");
                quoted.push(c);
            }
            '%' => quoted.push_str("%%"),
            _ => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// Temp file, then rename: a crash can't leave half a file, and a symlink
/// someone else made at `path` is replaced, not written through.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o644)
        .open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)
}

fn remove(path: &Path) -> io::Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::config::tests::temp_dir;

    fn dirs(name: &str) -> Dirs {
        let base = temp_dir(name);
        Dirs {
            data: base.join("data"),
            config: base.join("config"),
        }
    }

    fn this_exe() -> PathBuf {
        std::env::current_exe().unwrap()
    }

    #[test]
    fn install_writes_the_icon_and_menu_entry_only() {
        let dirs = dirs("launcher-install");
        let written = install_in(&dirs, &this_exe(), false).unwrap();
        assert_eq!(written, [dirs.icon(), dirs.menu_entry()]);
        assert_eq!(fs::read(dirs.icon()).unwrap(), ICON);
        let entry = fs::read_to_string(dirs.menu_entry()).unwrap();
        assert!(entry.starts_with("[Desktop Entry]\n"));
        assert!(entry.contains(&format!("Exec=\"{}\"\n", this_exe().display())));
        assert!(entry.contains("Icon=parousia-desktop\n"));
        assert!(!dirs.autostart_entry().exists());
        assert!(!autostart_enabled_in(&dirs));
    }

    #[test]
    fn the_icon_is_an_svg_with_nothing_to_fetch() {
        let svg = std::str::from_utf8(ICON).unwrap();
        assert!(svg.contains("<svg"));
        assert!(!svg.contains("href"), "an icon must not point elsewhere");
    }

    #[test]
    fn autostart_is_its_own_entry_and_can_be_turned_off_without_touching_the_menu() {
        let dirs = dirs("launcher-autostart");
        install_in(&dirs, &this_exe(), true).unwrap();
        assert!(autostart_enabled_in(&dirs));
        remove(&dirs.autostart_entry()).unwrap();
        assert!(!autostart_enabled_in(&dirs));
        assert!(dirs.menu_entry().exists());
    }

    #[test]
    fn a_startup_manager_disabling_the_entry_reads_as_off() {
        for disabled in ["Hidden=true", "X-GNOME-Autostart-enabled=false"] {
            let dirs = dirs("launcher-disabled");
            install_in(&dirs, &this_exe(), true).unwrap();
            let path = dirs.autostart_entry();
            let text = fs::read_to_string(&path).unwrap();
            fs::write(&path, format!("{text}{disabled}\n")).unwrap();
            assert!(!autostart_enabled_in(&dirs), "{disabled}");
            // Turning it on again writes a clean entry.
            install_in(&dirs, &this_exe(), true).unwrap();
            assert!(autostart_enabled_in(&dirs), "{disabled}");
        }
    }

    #[test]
    fn uninstall_removes_what_install_wrote_and_nothing_else() {
        let dirs = dirs("launcher-uninstall");
        let other = dirs.data.join("applications/other.desktop");
        write(&other, b"[Desktop Entry]\n").unwrap();
        let written = install_in(&dirs, &this_exe(), true).unwrap();
        let mut removed = uninstall_in(&dirs).unwrap();
        removed.sort();
        let mut written = written;
        written.sort();
        assert_eq!(removed, written);
        assert!(other.exists());
        assert!(uninstall_in(&dirs).unwrap().is_empty(), "twice is fine");
    }

    #[test]
    fn a_second_install_replaces_the_first() {
        let dirs = dirs("launcher-twice");
        write(&dirs.menu_entry(), b"old").unwrap();
        install_in(&dirs, &this_exe(), false).unwrap();
        let entry = fs::read_to_string(dirs.menu_entry()).unwrap();
        assert!(entry.starts_with("[Desktop Entry]"));
        assert!(!dirs.menu_entry().with_extension("tmp").exists());
    }

    #[test]
    fn a_symlink_at_the_destination_is_replaced_not_followed() {
        let dirs = dirs("launcher-symlink");
        let target = dirs.data.join("precious");
        fs::create_dir_all(&dirs.data).unwrap();
        fs::write(&target, "keep").unwrap();
        fs::create_dir_all(dirs.menu_entry().parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&target, dirs.menu_entry()).unwrap();
        install_in(&dirs, &this_exe(), false).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
        assert!(
            !fs::symlink_metadata(dirs.menu_entry())
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn paths_are_quoted_for_the_exec_line() {
        assert_eq!(
            quote("/home/a/Parousia-Desktop"),
            r#""/home/a/Parousia-Desktop""#
        );
        assert_eq!(quote("/home/a b/x"), r#""/home/a b/x""#);
        assert_eq!(quote(r#"/a/$b"c`d"#), r#""/a/\\$b\\"c\\`d""#);
        assert_eq!(quote(r"/a\b"), r#""/a\\\\b""#);
        assert_eq!(quote("/a/100%"), r#""/a/100%%""#);
    }

    #[test]
    fn a_path_that_could_add_lines_or_isnt_real_is_refused() {
        assert!(entry(Path::new("relative/Parousia-Desktop")).is_err());
        assert!(entry(Path::new("/tmp/a\nExec=evil")).is_err());
        assert!(entry(Path::new("/definitely/not/here/Parousia-Desktop")).is_err());
    }

    #[test]
    fn a_flatpak_is_known_by_its_id_and_nothing_else_passes() {
        let env = |value: &'static str| {
            move |name: &str| (name == "FLATPAK_ID").then(|| value.to_string())
        };
        assert_eq!(
            flatpak_id_from(env("dev.abadima.Parousia")).as_deref(),
            Some("dev.abadima.Parousia")
        );
        for bad in ["", "a b", "a;b", "$(x)", "a\nb", &"a".repeat(256)] {
            let bad = bad.to_string();
            assert_eq!(
                flatpak_id_from(|name| (name == "FLATPAK_ID").then(|| bad.clone())),
                None,
                "{bad:?}"
            );
        }
        assert_eq!(flatpak_id_from(|_| None), None);
    }

    #[test]
    fn commands_run_through_flatpak_in_a_sandbox() {
        assert_eq!(command_for(None), "Parousia-Desktop");
        assert_eq!(
            command_for(Some("dev.abadima.Parousia")),
            "flatpak run --command=Parousia-Desktop dev.abadima.Parousia"
        );
    }

    #[test]
    fn a_flatpak_remembers_what_its_portal_said() {
        let marker = temp_dir("marker").join("data/start-at-login");
        remember_at(&marker, true).unwrap();
        assert!(marker.exists());
        remember_at(&marker, true).unwrap();
        remember_at(&marker, false).unwrap();
        assert!(!marker.exists());
        remember_at(&marker, false).unwrap();
    }
}
