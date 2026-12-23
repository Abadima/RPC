# desktop

Parousia Desktop is the native app that receives presence from the browser and publishes it to Discord. It's written in Rust, with no async runtime.

See `project/architecture.md` for the Platform Adapter Architecture, the Communication Protocol, and the Desktop Tray. See `project/threat-model.md` for security details.

## Build and Run

```bash
cargo build
cargo build --release
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check

./target/debug/Parousia-Desktop
./target/debug/Parousia-Desktop --headless
```

On Windows, `cargo test` runs against the real thing: named pipes (the control pipe, and a fake Discord that quits and restarts), the loopback owner check against the TCP table, the registry, and the process tokens of the running machine. `scripts/verify-windows.ps1` then runs the release build and drives the real notification-area icon and its menu. It covers a second launch, the CLI from a terminal, the control pipe's access list, the port, Settings > Start at login against the real `Run` key, Quit, and a port held by something else. It never touches your own config, your Discord, or port 57179, so stop your own Desktop first. The browser-to-Desktop link on Windows is checked by `bun run desktop:verify` in `browser/`.

Release builds come from the `Release` workflow, which runs when a `vX.Y.Z` tag is pushed to `main`. They're standalone, stripped, and size-optimized (`opt-level = "z"`, LTO, and a rebuilt standard library: `cargo small`, or `./build-small.sh` locally, which needs `rustup component add rust-src`), under 1 MB.

- **Linux:** x86_64 and aarch64, built for `*-unknown-linux-musl`. A `.note.package` names the program and version (`readelf -n`, and `coredumpctl` after a crash). Each release also has a Flatpak bundle (see Flatpak below).
- **Windows:** x86_64 and aarch64, built with MSVC, with no console window. The C runtime comes from Windows, and `build.rs` adds version information, a manifest, and the icon. Not code-signed yet.
- **macOS:** not available yet

Only one Desktop runs per user. A second launch says so and exits. Port `57179` must be free. If something else holds it, Desktop says so and exits.

## Browser Connection

Browsers connect to:

```text
ws://127.0.0.1:57179/ws
```

Desktop identifies browser clients by their `Origin`.

- The Chrome Web Store build is recognized automatically.
- Development builds and every Firefox install must be allowed once with `Parousia-Desktop allow <origin>`. Firefox gives each install its own origin, the Add-ons listing included.
- Refused extensions can also be allowed from the tray's Diagnostics menu, or on Linux with the Allow button on the "Unrecognized extension blocked" notification.
- Userscripts are off by default. Turn them on with **Allow userscripts**.
- On Linux and Windows, connections from other OS users are refused before anything is read.

Browser extensions have no pairing step.

## Discord

Desktop publishes the active browser presence through the Discord app on the same computer.

It works with Discord installed normally, through its local IPC socket (a named pipe on Windows), including Flatpak and Snap installs. Only IPC owned by the current user is used. A socket owned by another user, or a pipe whose server runs as another user, is never connected to.

When several browsers are connected, the most recently changed Activity is shown. When it clears, another connected browser can take over.

Desktop connects to Discord only while there's something to show. Changes within one Activity (the next video, a new track) show at once, unless something was shown less than 2 seconds earlier. Then only the newest change waits for those 2 seconds to pass. A burst shows its first and last changes, and a steady stream is never more than 2 seconds behind. Moving to another Activity, or clearing, always shows at once. Discord's own update limit still applies on top of this.

`PAROUSIA_DISCORD_IPC_DIR` overrides the directory of Discord's IPC socket on Linux and macOS. `PAROUSIA_DISCORD_IPC_PIPE` overrides the pipe name on Windows (up to its number, default `\\.\pipe\discord-ipc-`). Discord quitting or restarting is noticed at once on every platform.

## Commands

These commands talk to the running Desktop:

| Command                                    | Description                                                                       |
| ------------------------------------------ | --------------------------------------------------------------------------------- |
| `Parousia-Desktop status`                  | Show connected browsers, Discord, settings, refused extensions, and recent events |
| `Parousia-Desktop allow <origin>`          | Allow an extension origin                                                         |
| `Parousia-Desktop disallow <origin>`       | Remove an allowed origin                                                          |
| `Parousia-Desktop set userscripts on\|off` | Allow or block userscripts                                                        |
| `Parousia-Desktop debug on\|off`           | Enable or disable debug logging for this run                                      |

Add `--json` for machine-readable output.

On Windows, the commands talk to the running Desktop over a named pipe that only this user can open. They print into the terminal they were typed in, since the release exe has no console window of its own. The tray menu has the same controls.

## Logging

Desktop is silent by default and keeps no event history.

Debug logging can be turned on for the current run with `Parousia-Desktop --debug`, or from the tray, the `status` interface, or the console. Startup errors are always reported.

## Files

Configuration is stored in:

- Linux: `~/.local/share/parousia/config.json`
- macOS: `~/Library/Application Support/parousia/config.json`
- Windows: `%APPDATA%\parousia\config.json`

Example:

```json
{
  "allowedOrigins": ["chrome-extension://<id>", "moz-extension://<uuid>"],
  "allowUserscripts": false,
  "discordClientId": "<Discord Application id>"
}
```

All keys are optional. Unknown keys and invalid values stop Desktop at startup, so a bad configuration is never applied silently.

The command socket is `$XDG_RUNTIME_DIR/parousia/desktop.sock` on Linux, or in the data directory when no runtime directory exists. `desktop.lock` sits beside it, and whichever Desktop holds the lock is the one that runs. On Windows, the socket is the named pipe `\\.\pipe\parousia-desktop-<your SID>`, whose access list names only you. Browsers never use it.

`PAROUSIA_DATA_DIR` replaces the data directory. The end-to-end checks use it, so a test run never touches a real config.

## Tray

The tray is optional.

- **Linux:** StatusNotifierItem. Settings > **Start at login** adds an autostart entry (see below).
- **Windows:** notification-area icon. Settings > **Start at login** adds an entry under your own `Run` key, the one Task Manager's Startup tab lists. Windows then starts Desktop with the tray, and nothing else is installed. Unticking removes the entry even if it points to an older location, and `Parousia-Desktop --uninstall-autostart` does the same from a terminal (run it before deleting Desktop). Whether Windows lets the entry run is its own switch in Settings > Apps > Startup, which Desktop neither reads nor changes.
- **macOS:** not available yet

On Linux, `Parousia-Desktop --install` adds Desktop to the app menu with its icon, and `--install --autostart` also starts it at login (the tray's Start at login does the same). `--uninstall` removes exactly what those wrote. Once installed, notifications carry the icon too. They are plain freedesktop.org files (a Desktop Entry, the `hicolor` icon, XDG autostart) in your own `$XDG_DATA_HOME` and `$XDG_CONFIG_HOME`, so they work the same on any distribution and desktop that follows them. They point at the copy of Desktop you ran, so run `--install` again after moving it. A compositor with no session manager (Hyprland or sway started on their own, i3) doesn't read autostart entries: add `Parousia-Desktop` to its own startup commands. A file manager keeps showing the generic executable icon on the downloaded file itself; only menus and launchers use the icon.

### Flatpak

Each release has `parousia-desktop-linux-x86_64.flatpak` and `parousia-desktop-linux-aarch64.flatpak`: a static binary (built with `--features flatpak`) in a sandbox, `dev.abadima.Parousia` (its name in the app menu is Parousia Desktop). It isn't on Flathub, and it updates from its own repository, which the website serves:

```
flatpak install --user https://parousia.abadima.dev/flatpak/dev.abadima.Parousia.flatpakref
```

installs it (fetching the Freedesktop runtime from Flathub if it isn't there), and `flatpak update` brings each new release. `flatpak install --user <file>` with a release's bundle gives the same install and the same updates. A nightly's bundle has no repository, so it never updates. The extension's "Desktop update" notice still points at the release.

The repository's commits and summary are signed, and Flatpak trusts only the key in `desktop/flatpak/parousia.gpg`, so the website's host can't hand out a different build. The repository holds only the newest release: an older install fetches the files of the latest. If the domain ever changes, an installed copy keeps the old address until `flatpak remote-modify --url=<new address> parousia-origin`.

`desktop/flatpak/build.sh` makes the bundles (and with `--sign`, the repository) with `flatpak` alone, since the binary is already static. `check.sh` installs a bundle into a scratch directory and looks at what is in it, and `check-update.sh` publishes two versions with a throwaway key to a loopback web server and checks that an install follows them, and only them. The sandbox's permissions are in `desktop/flatpak/metadata`:

- **The network is shared**, since the extensions connect to `127.0.0.1:57179`. Another Desktop on the same port, Flatpak or not, makes this one say so as usual.
- **Discord's socket:** a Flatpak Discord's folder under `$XDG_RUNTIME_DIR/app/` (stable and Canary), and `discord-ipc-0` for a native one. A Snap Discord, or a native one on another socket number, needs `flatpak override --user --filesystem=xdg-run/snap.discord dev.abadima.Parousia` (or the matching path).
- **A native Discord that starts late or restarts** is reached through a second Desktop in a fresh sandbox (`flatpak-spawn`, no extra permission).
- **The session bus:** talk to the tray host and the notification service, and own the tray's name (`org.kde.StatusNotifierItem-2-1`: the process id of the first process in any sandbox is 2).

Things work differently inside it:

- **Commands** run through Flatpak: `flatpak run --command=Parousia-Desktop dev.abadima.Parousia status`. Desktop's own messages show that form.
- **`--install` doesn't apply:** the package brings its menu entry and icon, so the command says so and stops.
- **Start at login** asks your desktop's Background portal to write the autostart entry (`flatpak run dev.abadima.Parousia`), since the sandbox's own autostart folder isn't the session's. Some desktops ask you first (KDE did not), and one with no such portal says so in a notification. The portal's answer comes a moment later, and the tick follows it. Desktop can't read the entry the portal wrote, so the tick is its own record of the answer: if you remove the entry in your desktop's settings, the tick stays until you click it.
- **Config and data** live in `~/.var/app/dev.abadima.Parousia/`, not `~/.local/share/parousia`, so allowed extensions don't carry over from a non-Flatpak Desktop.

The tray shows status, Discord presence, connected browsers, diagnostics, settings, and notifications, and it has a quit control.

Desktop works without a tray host. The command interface and the browser dashboard offer the same functions. `--headless` turns the tray off.

Tray icons are generated from `assets/brand/parousia-rounded.webp` into `assets/tray-{32,48}.rgba`.
