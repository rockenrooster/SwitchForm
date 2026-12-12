# SwitchForm: notes for agents

Tiny Rust tray app that switches Windows audio devices (flyout, tray menu, global hotkeys). See README.md for
what it does and why (hotkeys bound by endpoint id **and** name so they survive a device coming back with a new id).

## Map

- `src/app.rs`: windows, message loop, tray events, hotkeys, switching, timers, `--diag` / `--quit`.
- `src/flyout.rs`: the flyout (layout + drawing + hit testing in one `pass`, run once to measure, once to draw),
  input, row menus, and the low-level keyboard hook used only while recording a hotkey.
- `src/osd.rs`: the switch pop-up. `src/tray.rs`: notification icon and the glyph-drawn tray icons.
- `src/audio.rs`: Core Audio, `IPolicyConfig`, name normalisation and resolution. `src/config.rs`: settings.ini.
- `src/gfx.rs`: WARP D3D11 + Direct2D + DirectWrite + DirectComposition (MediaForm's pattern), freed when idle.
- `src/update/`: WaveForm's signed updater (GitHub releases, WinHTTP, CNG). `installer/SwitchForm.iss`: Inno Setup.
- `build.ps1` (exe, installer, signed manifest into `artifacts\`), `release.ps1` (test, build, commit, tag, push),
  `.github/workflows/` (`ci.yml`; `release.yml` publishes on `v*` tags).
- `scripts/make-icon.ps1`: draws `assets/SwitchForm.ico`; `scripts/new-signing-key.ps1`: made the update key, once.

## Rules

- One UI thread. App state is a thread-local `RefCell`; window procedures borrow it with `with_app` (try-borrow).
  Never run a modal loop (menus, message boxes) inside a borrow: return an `After` and let `run_after` do it.
  Messages arriving re-entrantly (from our own ShowWindow/SetWindowPos) are ignored, so handle anything that
  must always work (WM_NCCALCSIZE, WM_NCHITTEST) without the state.
- Background app rules from the DevFolder CLAUDE.md apply: idle priority (`priority.rs`), start anything the user
  sees through `priority::normal_for` (`win::shell_open` does).
- Testing without a mouse: `--diag`, `--preview-icons`, and posting messages to the windows (`SwitchForm.Flyout`,
  `SwitchForm.Popup`, `SwitchForm.Main`; tray callbacks are `WM_APP+1`). Don't switch the owner's default device
  in tests except to the one already default.

## Releases and the public repository

- `github.com/rockenrooster/SwitchForm` is **public**. Commits use the GitHub noreply address and login (release.ps1
  refuses anything else). Never commit the owner's name, email, user-folder paths, settings or logs, or `keys\`.
- Release with `.\release.ps1` after adding the version's section to CHANGELOG.md; check the run with
  `gh run watch -R rockenrooster/SwitchForm`.
- The update signing key: `keys\update-signing-private.pem` (git-ignored, back it up) and the secret
  `SWITCHFORM_UPDATE_SIGNING_PRIVATE_KEY_PEM` of the GitHub environment `release` (v* tags only). **Never replace it**
  and never run `scripts\new-signing-key.ps1` again: installed copies trust only its public half. The installer's
  AppId in `installer\SwitchForm.iss` is permanent too.

