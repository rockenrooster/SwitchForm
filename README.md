# SwitchForm

A tiny Windows tray app for switching audio devices: a Windows 11 style flyout, a tray menu and global
hotkeys. It does what [AudioSwitcher](https://audioswit.ch/) does, without its big flaw: **a hotkey keeps
working when its device is unplugged and plugged back in**, even if Windows gives the device a new id.

Rust and the `windows` crate. About 700 KB, no runtime needed, ~2.5 MB of memory while idle. Updates itself from
this repository's releases, signed.

**Download:** [the latest release](https://github.com/rockenrooster/SwitchForm/releases/latest): `SwitchForm-Setup.exe`
installs it for you (no administrator rights), or `SwitchForm.exe` runs from anywhere. Windows 10 1809 or later,
64-bit. The files aren't code-signed, so Windows SmartScreen may ask "Run anyway?" the first time.

## Why AudioSwitcher loses hotkeys

AudioSwitcher stores a hotkey as the device's endpoint GUID only. When a USB dongle comes back on another
port, or after a driver update, Windows creates a **new endpoint with a new GUID** for the same device, and the
hotkey points at a device that no longer exists. AudioSwitcher then hides it ("unknown device").

SwitchForm stores the endpoint id **and** the device's name. A hotkey first looks for its id; if that device
isn't connected, it takes the connected device with the same name, ignoring the "2- " Windows adds to
duplicate names. A hotkey is never removed because its device is missing: the device stays in the list,
dimmed as *Not connected*, and pressing its hotkey says so instead of doing nothing.

## Use

| Where | What |
|---|---|
| Tray icon, left-click | Opens the flyout (or, with *Left-click switches* on, goes to the next output) |
| Tray icon, middle-click | Next output device |
| Tray icon, right-click | Menu: every device (only favourites when some are connected), settings, exit |
| Flyout, click a device | Makes it the default (and the communications default, unless turned off) |
| Flyout, keyboard button on a device | Records a hotkey for it: press the shortcut; Esc cancels, Backspace removes it |
| Flyout, star | Favourite: the tray menu and "next device" use favourites when two or more are connected |
| Flyout, right-click a device | Set as default / communications device, favourite, hotkey, forget a disconnected device |
| Flyout, bottom | Volume and mute of the default device (mouse wheel works too) |
| Settings (gear) | Start with Windows, options, the hotkey list (also "next output" / "next input" hotkeys) |

The tray icon shows the current output (speakers, headphones, headset, display) in the taskbar's colours.
A hotkey shows a small pop-up at the bottom of the screen; never over an exclusive full-screen game.

A hotkey another program already holds is shown in red and retried every 10 seconds, so it starts working as
soon as that program (say, AudioSwitcher) closes. Shortcuts Windows relies on (Alt+Tab, Alt+F4...) can't be
taken, and a key on its own is only allowed for keys nothing else uses (F13-F24, Pause, Scroll Lock).

## Install and update

`SwitchForm-Setup.exe` installs to `%LOCALAPPDATA%\Programs\SwitchForm` (Start menu entry, uninstall from Windows'
Apps settings; your settings stay). It can start SwitchForm when you sign in; *Start with Windows* in Settings turns
that on or off later, and follows the exe if it moves. Close AudioSwitcher first if it holds the shortcuts you want.

**Updates.** SwitchForm looks for a new release a minute after it starts and twice a day (*Check for updates
automatically* in Settings; *Check now* any time). A new version shows as a dot on the gear, a card in Settings,
an item in the tray menu and one notification. *Install* downloads it, checks it and installs it silently;
SwitchForm comes back in the tray with a pop-up saying so. Nothing is sent but the requests to GitHub.

Each release carries a small manifest (version, download address, size, SHA-256 of the installer) signed with the
project's RSA key. SwitchForm checks the signature against the key built into it, checks that the manifest matches
the release, and checks the installer's size and hash while downloading and again just before running it; anything
that doesn't match is reported and never installed. (The design is WaveForm's updater.)

## Files

- `%APPDATA%\SwitchForm\settings.ini`: options, favourites and hotkeys, plain text (`hotkey = modifiers,key | device | render | id | name`).
  Written to a temporary file and swapped in, so a crash can't corrupt it.
- `%APPDATA%\SwitchForm\switchform.log`: start, exit, switching failures, hotkeys held by other programs, caught panics.

## Command line

| | |
|---|---|
| `--autostart` | Start quietly (the start-up entry uses it) |
| `--quit` | Ask the running SwitchForm to exit |
| `--diag [file]` | Write what SwitchForm sees (devices, defaults, how each hotkey resolves) to a text file |
| `--preview-icons [file.bmp]` | Draw every tray icon at 16-32 px on dark and light taskbars |
| `--updated` | Start quietly and say "updated" (the installer uses it after an update) |
| `--self-check` | Exit 0 if the update signature check works and the trusted key parses (the build runs it) |

`SWITCHFORM_FAKE_UPDATE=9.9.9.9` pretends an update was found, to see how it is shown (it can't be installed).

## Robustness

- One thread; every window procedure catches panics, logs them and carries on.
- Explorer restarts: the tray icon comes back (`TaskbarCreated`). Early at sign-in: retried until the taskbar is there.
- Audio service restarts and sleep: Core Audio is reconnected, with `WM_DEVICECHANGE` as a backup for its notifications.
- Device changes refresh the list (debounced); a hotkey always reads a fresh list before switching.
- Single instance; starting it again opens the flyout.
- Runs at idle CPU priority with background I/O and memory priority, like the other background apps here; graphics
  (Direct2D on Windows' software device) are made when the flyout opens and freed 30 s after it closes.

## Build and release

```powershell
cargo test; cargo clippy -- -D warnings
.\build.ps1 -NoIncrement        # artifacts\: SwitchForm.exe, SwitchForm-Setup.exe (Inno Setup 6), the signed manifest
.\release.ps1                   # next version: tests, builds, commits, tags v<version>, pushes (notes: CHANGELOG.md)
scripts\make-icon.ps1 -Preview  # redraw assets\SwitchForm.ico (16-256 px) and assets\icon-preview.png
```

A `v*` tag runs `.github\workflows\release.yml`: one job builds and tests on GitHub's Windows runner, a second one
(the only one that can read the signing key, a secret of the `release` environment open to `v*` tags only) signs the
manifest, checks the signature against the key in `src\update\mod.rs`, and publishes the release.

Switching uses `IPolicyConfig`, the undocumented interface the Sound control panel and every audio switcher use.
