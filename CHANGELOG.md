# Changelog

Each release's notes; the release workflow copies a version's section onto its GitHub release.

## 0.1.0.2

- Settings: "You're up to date" with the version and when it was checked, no longer cut short.
- The pop-up after an update has a check mark and the new version.

## 0.1.0.1

- The installer tells a first install from an update: a silent first install now starts SwitchForm quietly instead
  of saying it was updated.

## 0.1.0.0

- First release: a Windows 11 style flyout to pick the output and input devices, with volume and mute.
- Hotkeys per device, plus "next output" and "next input". A hotkey is bound to the device's id **and** its name,
  so a USB or wireless device that comes back with a new id (another port, a driver update) keeps its hotkey; a
  device that isn't connected stays in the list, dimmed, and its hotkey says so.
- Favourites, a tray menu with every device, middle-click for the next output, an optional left-click quick switch.
- A pop-up when a hotkey switches (never over an exclusive full-screen game).
- Hotkeys another program holds are shown in red and taken over as soon as it lets go.
- Signed updates from GitHub releases: checked a minute after start and twice a day, installed with one click.
