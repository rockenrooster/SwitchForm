<p align="center">
  <img src="docs/images/icon.png" width="96" alt="SwitchForm">
</p>

<h1 align="center">SwitchForm</h1>

<p align="center">
  <b>Switch between speakers and headphones in one click, or with a hotkey.</b><br>
  A tiny Windows tray app with a Windows 11 style flyout, and hotkeys that keep working when you unplug a device and plug it back in.
</p>

<p align="center">
  <a href="https://github.com/rockenrooster/SwitchForm/releases/latest"><img alt="Download the latest release" src="https://img.shields.io/github/v/release/rockenrooster/SwitchForm?label=download&color=7c6cf0"></a>
  <img alt="Windows 10 and 11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-3b9bf5">
  <a href="LICENSE"><img alt="License" src="https://img.shields.io/github/license/rockenrooster/SwitchForm?color=5b8def"></a>
</p>

<p align="center">
  <img src="docs/images/flyout.png" width="360" alt="The SwitchForm flyout: output devices with their hotkeys, the current headset highlighted, and the volume slider">
</p>

SwitchForm does what [AudioSwitcher](https://audioswit.ch/) does, without its big flaw: **a hotkey keeps working when
its device is unplugged and plugged back in**, even if Windows gives the device a new id. It is about 700 KB, needs no
runtime, and uses about 2.5 MB of memory while idle.

## Get started

1. Download **`SwitchForm-Setup.exe`** from the [latest release](https://github.com/rockenrooster/SwitchForm/releases/latest)
   and run it. It installs for your user only (no administrator rights). Prefer no installer? Download
   `SwitchForm.exe` and run it from anywhere.
2. Click SwitchForm's icon in the taskbar's tray, next to the clock (it shows your current output: speakers,
   headphones, a headset or a display). The flyout opens: click a device to make it the default.
3. To add a hotkey, click the keyboard button on a device's row and press the shortcut you want.

> Windows may say "Windows protected your PC" the first time, because the files are not signed with a paid
> certificate. Click **More info**, then **Run anyway**.

Needs Windows 10 (version 1809) or later, 64-bit. If AudioSwitcher holds the shortcuts you want, close it first.

## How to use it

| Where | What |
|---|---|
| Tray icon, left-click | Opens the flyout (or, with *Left-click switches* on, goes to the next output) |
| Tray icon, middle-click | Next output device |
| Tray icon, right-click | Menu: every device (only favourites when some are connected), settings, exit |
| Flyout, click a device | Makes it the default (and the communications default, unless turned off) |
| Flyout, keyboard button on a device | Records a hotkey for it: press the shortcut; Esc cancels, Backspace removes it |
| Flyout, star | Favourite: the tray menu and "next device" use favourites when two or more are connected |
| Flyout, right-click a device | Set as default / communications device, favourite, hotkey, forget a disconnected device |
| Flyout, bottom | Volume and mute of the default device (the mouse wheel works too) |
| Settings (gear) | Start with Windows, options, the hotkey list (also "next output" / "next input" hotkeys) |

- The tray icon shows the current output (speakers, headphones, headset, display) in the taskbar's colours. The flyout
  follows Windows' light or dark theme.
- A hotkey shows a small pop-up at the bottom of the screen; never over an exclusive full-screen game.
- A hotkey another program already holds is shown in red and retried every 10 seconds, so it starts working as soon as
  that program closes. Shortcuts Windows relies on (Alt+Tab, Alt+F4...) can't be taken, and a key on its own is only
  allowed for keys nothing else uses (F13-F24, Pause, Scroll Lock).

## Why AudioSwitcher loses hotkeys (and SwitchForm doesn't)

AudioSwitcher stores a hotkey as the device's endpoint GUID only. When a USB dongle comes back on another port, or
after a driver update, Windows creates a **new endpoint with a new GUID** for the same device, and the hotkey points at
a device that no longer exists. AudioSwitcher then hides it ("unknown device").

SwitchForm stores the endpoint id **and** the device's name. A hotkey first looks for its id; if that device isn't
connected, it takes the connected device with the same name, ignoring the "2- " Windows adds to duplicate names. A
hotkey is never removed because its device is missing: the device stays in the list, dimmed as *Not connected*, and
pressing its hotkey says so instead of doing nothing.

## Updates

SwitchForm looks for a new release a minute after it starts and twice a day (*Check for updates automatically* in
Settings; *Check now* any time). A new version shows as a dot on the gear, a card in Settings, an item in the tray menu
and one notification. *Install* downloads it, checks it and installs it silently; SwitchForm comes back in the tray with
a pop-up saying so. Nothing is sent but the requests to GitHub.

Each release carries a small manifest (version, download address, size, SHA-256 of the installer) signed with the
project's RSA key. SwitchForm checks the signature against the key built into it, checks that the manifest matches the
release, and checks the installer's size and hash while downloading and again just before running it; anything that
doesn't match is reported and never installed.

## Files and uninstalling

- The installer puts SwitchForm in `%LOCALAPPDATA%\Programs\SwitchForm` with a Start menu entry. Uninstall it from
  Windows' *Apps* settings; your settings stay. *Start with Windows* in Settings follows the exe if it moves.
- `%APPDATA%\SwitchForm\settings.ini`: options, favourites and hotkeys, plain text
  (`hotkey = modifiers,key | device | render | id | name`). Written to a temporary file and swapped in, so a crash
  can't corrupt it.
- `%APPDATA%\SwitchForm\switchform.log`: start, exit, switching failures, hotkeys held by other programs, caught panics.

<details>
<summary><b>Command line</b></summary>

| | |
|---|---|
| `--autostart` | Start quietly (the start-up entry uses it) |
| `--quit` | Ask the running SwitchForm to exit |
| `--diag [file]` | Write what SwitchForm sees (devices, defaults, how each hotkey resolves) to a text file |
| `--preview-icons [file.bmp]` | Draw every tray icon at 16-32 px on dark and light taskbars |
| `--updated` | Start quietly and say "updated" (the installer uses it after an update) |
| `--self-check` | Exit 0 if the update signature check works and the trusted key parses (the build runs it) |

`SWITCHFORM_FAKE_UPDATE=9.9.9.9` pretends an update was found, to see how it is shown (it can't be installed).

</details>

<details>
<summary><b>How it stays out of the way</b></summary>

- One thread; every window procedure catches panics, logs them and carries on.
- Explorer restarts: the tray icon comes back (`TaskbarCreated`). Early at sign-in: retried until the taskbar is there.
- Audio service restarts and sleep: Core Audio is reconnected, with `WM_DEVICECHANGE` as a backup for its notifications.
- Device changes refresh the list (debounced); a hotkey always reads a fresh list before switching.
- Single instance; starting it again opens the flyout.
- Runs at idle CPU priority with background I/O and memory priority; graphics (Direct2D on Windows' software device)
  are made when the flyout opens and freed 30 s after it closes.

Switching uses `IPolicyConfig`, the undocumented interface the Sound control panel and every audio switcher use.

</details>

<details>
<summary><b>Build from source</b></summary>

Requirements: Windows 10 or 11 x64, Rust (the version in `rust-toolchain.toml`), Visual Studio Build Tools with the
Windows SDK, PowerShell 7, and Inno Setup 6 for the installer.

```powershell
cargo test; cargo clippy -- -D warnings
.\build.ps1 -NoIncrement        # artifacts\: SwitchForm.exe, SwitchForm-Setup.exe, the signed manifest
.\release.ps1                   # next version: tests, builds, commits, tags v<version>, pushes (notes: CHANGELOG.md)
scripts\make-icon.ps1 -Preview  # redraw assets\SwitchForm.ico (16-256 px) and assets\icon-preview.png
```

A `v*` tag runs `.github\workflows\release.yml`: one job builds and tests on GitHub's Windows runner, a second one (the
only one that can read the signing key, a secret of the `release` environment open to `v*` tags only) signs the
manifest, checks the signature against the key in `src\update\mod.rs`, and publishes the release.

</details>
