<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/logo/reprise-lockup-white.svg">
    <img alt="Reprise Desktop" src="docs/logo/reprise-lockup.svg" height="64">
  </picture>
</h1>

A Linux desktop for people who miss grey buttons and would like the computer to stop making suggestions.

https://github.com/user-attachments/assets/cb92ccc0-3add-4e15-b69e-574a3dd2a3e0

Reprise is a Wayland desktop with three interfaces, in the style of Windows 98, XP and 7. Switch between them without logging out.

- Reprise Classic: grey bevels, navy title bars and 32 colour schemes, including dark ones.
- Reprise Blue: glossy caption buttons, a rounded Start button, a gradient taskbar, ten schemes, each with a dark twin.
- Reprise Glass: Aero-style blurred translucent frames, a Start orb, window shadows, a 3D switcher and dark glass.

[![The same four windows in Reprise Classic, Blue and Glass](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/mosaic.webp)](docs/interfaces.md)

It also includes a searchable launcher, snap layouts, clipboard history, screen sharing, a remote desktop server and fractional scaling. I miss the desktop, not the afternoon spent getting a sound card to work.

## Why

Buttons had edges. Dialogs had OK, Cancel and Apply. Right-click opened a menu. You could learn where things lived and expect them to stay there next week.

## What you get

- **Taskbar.** Start menu, Quick Launch, tray and clock calendar. Place it on any edge, auto-hide it, pin apps or group windows.
- **Windows.** Alt+Tab previews, window overview, virtual desktops, window tabs and snap layouts.
- **Bundled apps.** Explorer, Terminal, Notepad, Paint, Image Viewer, Document Viewer for PDFs, Calculator, Task Manager, Screen Recorder, Software Updates and Reprise Settings, with sheets for sound, network, Bluetooth, printers, power and user accounts.
- **Desktop tools.** Launcher with maths, clipboard history, emoji picker, Do Not Disturb, night light, magnifier, colour filters and screen reader support.
- **Modern Linux.** PipeWire, NetworkManager, BlueZ, UPower, systemd-logind and desktop portals. Runs GTK, Qt, Flatpak and X11 apps.
- **About boxes.** Reports memory in kilobytes with thousands separators. You paid for all that RAM. You should get a long number.

Nothing installs, syncs or recommends itself without asking. There is no news feed in the Start menu.

See [features](docs/features.md), [interfaces](docs/interfaces.md) and [programs](docs/programs.md).

## Remote Desktop

Reprise includes an RDP server built on [IronRDP](https://github.com/Devolutions/IronRDP). Connect remotely and the local screen locks while your windows move to the client's monitors. Unlock locally to take them back. Disconnecting leaves your session running.

With Reprise's login manager, users in the remote group can log into existing or new background sessions while someone else uses the local screen.

Video encodes H.264 on VA-API, NVENC or x264, with full-colour sharp text, multi-monitor, clipboard, sound and headless standby support. Nothing listens until you turn it on. Keep it on a home network or VPN such as Tailscale. See [docs/remote-desktop.md](docs/remote-desktop.md).

## Try it

Arch and Ubuntu 26.04 have a ready package, built every night: the [Nightly release](https://github.com/reprise-project/reprise-desktop/releases/tag/nightly). [Install](docs/install.md#install-a-package) has the commands to copy, and says how to start Reprise, update it and remove it again.

On another distribution, or to work on Reprise, build it from source. Install the [requirements](docs/install.md#requirements), then build and run from a TTY (not nested):

    cargo build --release --workspace
    scripts/link-apps target/release
    PATH="$PWD/target/release:$PATH" ./target/release/reprise --startup reprise-terminal

The tray programs (sound, network, power and the rest) start from autostart entries, so they run only once Reprise is [installed](docs/install.md#install-by-hand).

Edit `~/.config/reprise/config.toml` (reloads on save) or use Reprise Settings. See [docs/configuration.md](docs/configuration.md).

## Docs

- [Features](docs/features.md)
- [Interfaces](docs/interfaces.md)
- [Programs](docs/programs.md)
- [Remote Desktop](docs/remote-desktop.md)
- [Configuration](docs/configuration.md)
- [Install](docs/install.md)
- [Protocols and portals](docs/protocols.md)
- [reprisekit](docs/reprisekit.md)
- [Flatpak clipboard access](docs/flatpak-clipboard.md)
- [Translations](docs/i18n.md)
- [Security model](docs/security.md)
- [Assets](docs/assets.md)
- [Contributing](CONTRIBUTING.md)
- [Security policy](SECURITY.md)

## Status

Early. I use it as my daily desktop. Take that as a statement about my tolerance for inconvenience, not a stability guarantee. Expect rough edges and unfinished menus.

## Made with AI

AI coding agents wrote most of the code. I decide what to build, how it behaves and when it is done. If something breaks, open an issue.

## License and assets

Code is licensed under [GNU GPL v3.0 or later](LICENSE). Third-party assets keep their own licenses. See [docs/assets.md](docs/assets.md).

Windows and Aero are trademarks of the Microsoft group of companies. Reprise is an independent project and is not affiliated with, sponsored by or endorsed by Microsoft.
