# Install

Reprise targets current desktop Linux: systemd and logind, PipeWire with WirePlumber, and NetworkManager.

## Build and run

Build every component (compositor, programs, portal, and Remote Desktop server):

    cargo build --release --workspace
    scripts/link-apps target/release

Reprise's programs share one binary, `reprise-apps`. `scripts/link-apps` links each program's name to it.

To try a build, log in on a free TTY (Ctrl+Alt+F3) and run:

    PATH="$PWD/target/release:$PATH" ./target/release/reprise --startup reprise-terminal

Reprise opens display and input through logind, so it does not run nested inside another session. Keep `target/release` on `PATH` because Reprise starts its programs by name. They appear in the Start menu once you [install](#install-by-hand) their desktop entries under `applications` in `XDG_DATA_DIRS`. The tray programs (sound, network, power and the rest) start at login once their entries from `data/autostart` are in `/etc/xdg/autostart`.

### Read the logs

Under a login manager, Reprise logs to the user journal under `reprise` with matching journal priorities:

    journalctl --user -b -t reprise
    journalctl --user -b -t reprise -p warning
    journalctl --user -b -t reprise-explorer -p warning

Launched programs log under their desktop entry id (such as `reprise-sound`) or program name. Reprise's programs use the same priorities and default to `warn,reprise=info`. A line begins with its place in the code (`reprise::power:812`).

From a terminal, Reprise and its programs log to stderr. Set `REPRISE_LOG_STDERR=1` to log to stderr anywhere, and set `RUST_LOG` to change the level. `RUST_LOG=warn,reprise=debug` logs Reprise's debug lines and keeps the warnings and errors of the libraries it uses.

For a session from a login manager, add this line to the file your login shell reads (`~/.profile`, or `~/.bash_profile` if you have one, or `~/.zprofile` for zsh), then log off and on:

    export RUST_LOG=warn,reprise=debug

Take the line out again when you are done.

Panics log backtraces at error priority. Run `journalctl --user -b -t reprise -p err` to inspect a crash, or add `-b -1` for the previous boot. See [features](features.md).

When clicks or keys stop working, this command logs where input goes now and prints the same lines. It shows the surface under the pointer, pointer grabs, held buttons, open menus and popups, and keyboard focus:

    busctl --user call org.reprise.Tray /org/reprise/Tray org.reprise.Tray DumpInput

With `RUST_LOG=warn,reprise=debug`, a press on the taskbar that something else takes also logs what took it.

Logs record app id, window id, pid, and program name. They omit window titles, notification text, clipboard contents, typed text, and what is playing. They can hold file paths, network and device names, and the names and addresses of remote clients, so read a log before you post it. `Save Report` in About Reprise saves one without them ([programs](programs.md)).

## Install a package

Once installed, pick "Reprise" in your login manager or run `reprise` from a TTY.

On Arch, `packaging/arch/PKGBUILD` packages the compositor, programs, session file, PAM files, portal backend, and [login manager](#use-the-login-manager). Every night the [Nightly release](https://github.com/reprise-project/reprise-desktop/releases/tag/nightly) gets an unsigned Arch package built from `main`. Download it first because `pacman` rejects unsigned URLs:

    curl -LO https://github.com/reprise-project/reprise-desktop/releases/download/nightly/reprise-nightly-x86_64.pkg.tar.zst
    sudo pacman -U ./reprise-nightly-x86_64.pkg.tar.zst

See [Check a Nightly download](#check-a-nightly-download) before you install it.

Programs share `/usr/bin/reprise-apps` via symlinks such as `reprise-notepad`. Remote Desktop runs `/usr/bin/reprise-rdp` via `app-org.reprise.RemoteDesktop.service` (disabled by default) and `org.reprise.RemoteDesktop.desktop`.

The package installs three session PAM files: `reprise` (lock password), `reprise-fingerprint` (fingerprint), and `reprise-rdp` (Remote Desktop). `reprise-rdp` uses `pam_unix` alone so failed remote logins never trigger `pam_faillock`. See [security](security.md#remote-desktop).

### Check a Nightly download

The packages are unsigned, but GitHub keeps a record of the build that made each one. With the [GitHub CLI](https://cli.github.com) logged in (`gh auth login`), this command checks a file against it before you install it as root. For Ubuntu, give the name of the `.deb`:

    gh attestation verify ./reprise-nightly-x86_64.pkg.tar.zst \
        --repo reprise-project/reprise-desktop \
        --signer-workflow reprise-project/reprise-desktop/.github/workflows/nightly.yml \
        --source-ref refs/heads/main

It ends without an error only for a file that Reprise's nightly job built from `main`. Do not install a file that it refuses: download it again, and [open an issue](https://github.com/reprise-project/reprise-desktop/issues) when it is refused again. The check says who built the file, not that the file has no faults.

### Install on Ubuntu 26.04

Download and install the unsigned Nightly `.deb`:

    curl -LO https://github.com/reprise-project/reprise-desktop/releases/download/nightly/reprise-nightly-ubuntu26.04-amd64.deb
    sudo apt install ./reprise-nightly-ubuntu26.04-amd64.deb

See [Check a Nightly download](#check-a-nightly-download) before you install it.

To build the `.deb` from a checkout on Ubuntu 26.04:

    xargs -a packaging/deb/build-depends sudo apt-get install -y --no-install-recommends
    rustup default stable
    packaging/deb/build.sh

Use `rustup` because Ubuntu's `rustc` is older than the workspace's `rust-version`. The built package lands in `~/.cache/reprise-deb/`.

Ubuntu lacks `system-auth` and `system-login`, so the `.deb` adds `reprise-system-login` and `reprise-password-auth` (`pam_faillock` `preauth`, `pam_unix` and `pam_cap`). This stops `common-auth` from waiting for a fingerprint before asking for a password. Reprise's local password prompts never read `common-auth`: they refuse an account a `pam_faillock` profile there has locked, but count no failures of their own and skip any other module added there. Add extra auth modules such as `sss`, `krb5`, a second factor or `pam_faillock` `authfail` to `reprise-password-auth`.

| | Reprise needs | Ubuntu 26.04 | Ubuntu 24.04 |
|---|---|---|---|
| libinput | 1.26 (tablet pad dials) | 1.31 | 1.25 |
| PipeWire | 1.4 | 1.6 | 1.0 |
| FFmpeg | 8 (Remote Desktop colour conversion) | 8.0 | 6.1 |
| libjxl | 0.11.1 (JPEG XL screenshots) | 0.11.1 | 0.7 |
| dbus-daemon | 1.15 (peer credentials with process fd) | 1.16 | 1.14 |
| Linux | 6.14 (remote logins), 6.16 (libei input) | 7.0 | 6.8 (7.0 with HWE) |
| Rust | 1.99 | 1.93 (use rustup) | 1.75 (use rustup) |

Ubuntu 24.04 has no package because those five libraries are too old. The 26.04 `.deb` also requires glibc 2.43 and libavcodec 62 (24.04 ships 2.39 and 60).

Debian 13 has no package yet: FFmpeg 7.1 blocks Remote Desktop, and Linux 6.12 blocks remote logins and libei input. An install by hand there gets no password box for administrators, because its polkit 126 comes without `polkit-agent-helper.socket`.

### Install by hand

On other distributions, build the workspace and copy the files from `package()` in `packaging/arch/PKGBUILD` out of `target/release/` and `data/` to the same paths. Keep the `/usr` prefix because the units, polkit action, portal, and `reprise-rdp` expect those paths.

Then run the post-install commands:

    sudo systemd-sysusers reprise-login.conf
    sudo systemd-tmpfiles --create reprise-login.conf
    sudo update-mime-database /usr/share/mime
    sudo systemctl daemon-reload

Install every PAM file, or PAM falls back silently to its `other` service. Leave `reprise-login-rdp.socket` disabled because `reprise-login` manages it.

## Use the login manager

The package installs `reprise-login` disabled. Switch to it and reboot:

    sudo systemctl enable reprise-login --force

To switch back (for example, to SDDM), run this and reboot:

    sudo systemctl enable sddm --force

Before switching away or removing the package, turn off remote logins or run `sudo systemctl disable --now reprise-login-rdp.socket` to free the Remote Desktop port.

`reprise-login` shows the login screen on VT 1 and starts sessions from VT 7 upward through the user's login shell. Configure it in `/etc/reprise/login.toml`. See [features](features.md#login-screen) and [configuration](configuration.md#login-manager). Settings > Login Manager > Use My Display Settings copies your display layout to `login.toml` and any chosen background picture to `/var/lib/reprise-login/background`.

Press Ctrl+Alt+F1 for the login screen, or Ctrl+Alt+F2 for a text login on tty2. After three login screen failures in a row, `reprise-login` switches to tty2. If systemd stops `reprise-login` after repeated restarts, log in on tty2 (not tty1) and run:

    sudo systemctl reset-failed reprise-login
    sudo systemctl start reprise-login

Read the daemon and login screen logs with:

    journalctl -b -u reprise-login
    journalctl -b _UID=$(id -u reprise-greeter)

Early startup output goes under `reprise-session`.

Update `reprise`, `reprise-portal`, and `reprise-apps` together. After upgrading, reboot, or run `sudo systemctl restart reprise-login` and reconnect remote users. The upgrade restarts the Remote Desktop front (`reprise-login-rdp`) by itself, but the `reprise-login` daemon keeps running the old build until that restart. Log out of each session once and reopen Settings.

### Turn on remote logins

`reprise-login` accepts multi-user RDP logins into existing or new sessions (off by default). See [remote desktop](remote-desktop.md#remote-logins).

1. Let each user log on remotely: check `Can log on to this computer from another one` on the General tab of their Properties in User Accounts, or run `sudo usermod -aG reprise-remote USER`.
2. Tick Allow remote logins to this computer in Settings > Login Manager. Or set `[remote_desktop] enabled = true` in `/etc/reprise/login.toml` and run `sudo systemctl reload reprise-login`. See [configuration](configuration.md#remote-logins).
3. Open port 3389/tcp (or your configured `port`) in your firewall: `sudo ufw allow 3389/tcp`, or `sudo firewall-cmd --permanent --add-port=3389/tcp` and `sudo firewall-cmd --reload`.

If a user was logged in during installation, log them out and back in or run `systemctl --user start reprise-rdp-handover.socket` as that user.

Users sign in with their login password over TLS, or NLA after setting a Remote Desktop password in User Accounts. See [security](security.md#remote-desktop-password).

To turn remote logins off, clear the check box or set `enabled = false` and reload. Remove one user by clearing their check box in User Accounts, or with `sudo gpasswd -d USER reprise-remote`. A session they have open stays open.

Read remote login logs with:

    journalctl -b -u reprise-login -u reprise-login-rdp -u reprise-login-rdp.socket
    journalctl --user -b -u reprise-rdp-handover

## Requirements

### To build

- Rust 1.99, clang (with a C compiler), pkg-config, git, and nasm 2.14 or later.
- FFmpeg 8 or later headers (libavcodec, libavfilter, libavutil, libswscale, libavformat), libjxl 0.11.1 or later headers (libjxl, libjxl_threads), GLib 2.56 or later headers (gio-2.0), and zlib.
- Python 3, for `scripts/i18n-check` and `packaging/third-party-notices`.
- For tests: cargo-nextest 0.9.149 or later (`cargo test` works without it), `bsdtar` (libarchive), `dbus-daemon`, `Xwayland` (xorg-xwayland), shared-mime-info, DejaVu fonts, and curl for `scripts/test-fonts.sh`. `.github/ci-image/packages` lists the Arch set.

### To run

- **Linux, systemd and libseat:** Linux 6.6 or later and systemd 257 or later (logind, `pam_systemd`, user manager, timedated, localed, sysusers, tmpfiles), which the session as a whole needs and not only single features, and libseat (from seatd).
- **Login manager:** PAM files `reprise-login`, `reprise-login-greeter`, `reprise-login-autologin`, and `reprise-login-check`, plus user `reprise-greeter` (`/var/lib/reprise-greeter`).
- **Remote logins:** PAM files `reprise-login-remote` and `reprise-login-remote-nla`, user `reprise-login-rdp`, group `reprise-remote`, Linux 6.14 or later, and the `tls` module (`CONFIG_TLS`). Landlock (`CONFIG_SECURITY_LANDLOCK`) is optional and blocks outbound TCP from the front.
- **Graphics and input:** libudev, libinput 1.26 or later, libdrm, Mesa (GBM, EGL, OpenGL ES), libglvnd, libdisplay-info, libxkbcommon, and xkeyboard-config.
- **Core libraries:** freetype2, fontconfig, PAM, libxcrypt, dbus, PipeWire 1.4 or later, GLib 2.56 or later (for Connect to Server), zlib, and FFmpeg 8 or later (with libx264 and libopus). libx265 and libsvtav1 add CPU H.265 and AV1 recording.
- **libjxl:** Needed for JPEG XL screenshots, which `reprise-encode` makes. Without it, they save as PNG.
- **D-Bus:** dbus-broker, or dbus-daemon 1.15 or later, for peer credentials with a process fd (Remote Desktop, the Inhibit portal, the Wi-Fi key box, the screen reader's keys, and a launch raising a D-Bus activatable program's running copy). On an older bus the secret agent can't tell the compositor's view of the session from another program's, so it opens no box in any session and NetworkManager asks the next agent.
- **Xwayland:** 23.1 or later, needed for X11 programs.
- **Fonts and icons:** A UI font and an icon theme. Classic and Blue are sized for Wine's Tahoma. On Arch, install `ttf-tahoma` from the AUR: the `wine` package keeps its copy outside the fontconfig path. On Ubuntu, the `.deb` recommends `fonts-wine`; its Tahoma is a link out of the font folders Flatpak shares with its sandboxes, so GTK programs, Flatpak or not, are handed DejaVu Sans. To have Tahoma there too, copy `/usr/share/wine/fonts/tahoma*.ttf` into `~/.local/share/fonts` and log in again. Without Tahoma, Reprise uses DejaVu Sans, which is wider. The Arch package brings it as `ttf-dejavu`. See [assets](assets.md#fonts) and [assets](assets.md#icons). For icons that the chosen theme lacks, install `adwaita-icon-theme` on Arch; Ubuntu's `.deb` recommends `adwaita-icon-theme-legacy`.
- **Desktop file system:** A file system with `user.` extended attributes (ext4, btrfs, xfs, or tmpfs) for desktop `.desktop` files marked `user.reprise.trusted`.
- **Kernel features:** `user.` extended attributes on the tmpfs of `$XDG_RUNTIME_DIR`, for opening and copying files out of a zip on an encrypted drive, and DRM syncobj timelines for explicit sync (NVIDIA). Linux 6.16 or later for Deskflow and libei input (`SO_PASSRIGHTS`).

### Optional

Missing packages disable only their feature.

**Sound, power and hardware**

- **WirePlumber:** Default sound devices, and volume and mute (through `wpctl`) in the volume applet, Volume Control, volume keys, and Remote Desktop sound.
- **pipewire-pulse:** Desktop and microphone audio in OBS and browsers.
- **pipewire-audio:** `pw-play` and `pw-record` on Arch, for notification balloon and desktop event sounds and the level meters in Volume Control under Glass. Ubuntu's `pipewire` brings them in `pipewire-bin`.
- **sound-theme-freedesktop:** Notification balloon and desktop event sounds.
- **UPower:** Battery icon, power alarms, battery idle timeouts, and charge limit (UPower 1.90 or later).
- **power-profiles-daemon:** 0.20 or later. Power profiles in Power Options and battery menu, plus low-battery power saver.
- **BlueZ:** Bluetooth icon (with an adapter), Bluetooth Devices, and `[lock] away_device`.
- **BlueZ OBEX:** `bluez-obex` on Arch or `bluez-obexd` on Ubuntu, for receiving Bluetooth files.
- **KDE Connect (`kdeconnect`):** Phone icon (battery, Ring phone, Send files) and phones in Send To.
- **UDisks2:** Auto-mounting drives, Safely Remove Hardware, unmounted drives and Eject in Computer, and disk image mounting.
- **gvfs MTP and PTP:** `gvfs-mtp` and `gvfs-gphoto2` on Arch (`gvfs-backends` on Ubuntu) for USB devices in Computer > Portable Devices. Renaming on a phone or camera and the balloon that opens one plugged in go through `gio`.
- **bolt:** Thunderbolt and USB4 authorization prompts and Settings > Thunderbolt.
- **iio-sensor-proxy:** Screen auto-rotation (`[display] auto_rotate`).
- **colord:** The ICC profiles it keeps outside the ICC folders, in Display > Color profile while colord runs.
- **ddcutil and i2c-dev:** External monitor brightness over DDC/CI. Load `i2c-dev` at boot with `echo i2c-dev | sudo tee /etc/modules-load.d/i2c-dev.conf`.
- **`/dev/udmabuf` and Linux 6.13 or later:** On Intel integrated graphics, windows drawn in shared memory can be copied into textures by the GPU instead of the CPU. It is off until `[display] shm_gpu_copy` or the check box on Settings > Advanced turns it on. It needs Linux 6.13 or later and read and write access to `/dev/udmabuf` (the `udmabuf` module, `CONFIG_UDMABUF`). systemd 257 or later grants that access to the active seat session. With an older systemd, add your user to the `kvm` group. Without either, the CPU copies them and Settings greys the check box.
- **hwdata:** Graphics card names (`pci.ids`) in About Reprise and Task Manager.
- **tzdata:** City coordinates (`zone1970.tab`) for night light times, `zone.tab` for automatic time zone, and the zone files for the time line on the Time Zone tab of Date and Time.
- **Hardware video encoders:** VA-API (`intel-media-driver` on Intel, `mesa` on AMD) or `nvidia-utils` (CUDA and NVENC) for H.264, H.265, and AV1 encoding of Remote Desktop and screen recordings. Without one, FFmpeg encodes on CPU (`libx264`, `libx265`, `libsvtav1`), or Remote Desktop uses RemoteFX bitmaps.

**Network**

- NetworkManager, for the network icon, Network Connections and the box asking for network keys and passwords (`reprise-netagent`). Reprise doesn't start nm-applet.
- gvfs (with `gvfsd-fuse`, and `gio` from GLib for unmounting and browsing), for Connect to Server, Network Locations, and the Network place, plus `gvfs-smb` for SMB shares.
- dnsmasq, for NetworkManager hotspot sharing.
- curl, for naming a new Internet shortcut after its page's title (it reads the page's first 8 KB, waiting at most 3 seconds), for firmware downloads with fwupd and for the runtime's source of a `.flatpakref`.
- NetworkManager VPN plugins (such as `networkmanager-openvpn`, `network-manager-openvpn` on Ubuntu), for importing and running VPNs; each plugin's auth dialog supplies the rows of a VPN's password box. WireGuard needs no plugin.

**Printing, updates and accounts**

- **CUPS:** Printers, queues, and tray icon, and printing from Notepad, Image Viewer, Paint and Document Viewer (enable `cups.socket`). Members of `SystemGroup` (`/etc/cups/cups-files.conf`, usually `wheel`) manage printers without a password. A print server on another computer is taken from `CUPS_SERVER`, else from the last `ServerName` in `~/.cups/client.conf` or `/etc/cups/client.conf`; an empty `CUPS_SERVER` means this computer. One that asks for encryption is refused, as Reprise speaks no TLS to CUPS.
- **cups-filters:** Driverless IPP Everywhere and AirPrint printers, and the test page in Printers.
- **cups-pk-helper:** Admin-prompted printer management outside CUPS's admin group. Without it, each change asks for the password through `pkexec reprise-printers-helper`, which runs CUPS's own tools, and Set as Default sets your own default printer.
- **SANE** (`sane` on Arch, `sane-utils` on Ubuntu): scanners in Printers and Paint's File > From Scanner or Camera..., through `scanimage`. Without it Paint's scan dialog says so and no scanners are listed.
- **sane-airscan:** Network scanners (eSCL and WSD) for SANE.
- **avahi-daemon:** Passwordless printer discovery in Add Printer, driverless printers without a queue in the Print dialog, plus SMB and SFTP discovery in the Network place.
- **PackageKit, Flatpak, snapd, and fwupd:** System, Flatpak, snap, and firmware updates in Software Updates. PackageKit handles the updates icon, downloaded packages, offline updates at Turn Off and Restart, and Start menu uninstalls (Arch uses `pkexec` and `pacman`). Flatpak installs `.flatpakref` and `.flatpak` files, and Disk Usage's Clean Up removes unused runtimes through it. snapd removes snaps.
- **pacman-contrib** (Arch): old downloaded packages in Disk Usage's Clean Up, through `paccache`.
- **AccountsService:** User Accounts, login screen pictures, the user picture in Glass's Start menu, Account portal pictures, and language sharing with other login managers. GNOME brings it in; Ubuntu's `.deb` recommends it for installs without GNOME.

**Security**

- **polkit:** 125 or later, with its `polkit-agent-helper.socket` started. Admin prompts (`reprise-polkit`), those of UDisks2 and NetworkManager too, Settings > Login Manager (`pkexec`), Task Manager's File > Show details for all processes and End Process on other users' processes (`pkexec reprise-taskmgr-helper`), Region and Language (`localed`), Printers without cups-pk-helper (`pkexec reprise-printers-helper`), adding an account, switching one off, asking one for a new password, handing a deleted account's files to root or another account and setting who may log on remotely (`pkexec reprise-accounts-helper`), downloaded packages and old system logs in Disk Usage's Clean Up (`pkexec`), and background-session rules. `50-reprise-timezone.rules` lets local admins (`wheel`, `sudo`, or `admin`) set the time zone without a password.
- **gnome-keyring** (or another Secret Service): Saved passwords, Secret portal, share passwords, and remembered network keys and passwords. Password logins and the lock screen unlock it through `pam_gnome_keyring`. Under autologin, create the keyring once with `gnome-keyring-daemon --unlock` (type password, press Ctrl+D) or one password login. A Wi-Fi network whose key is in the keyring connects once the keyring unlocks; one joined while the keyring is locked keeps its key in its root-only profile.
- **kwallet-pam:** KWallet unlock at login via `pam_kwallet5` and `pam_kwallet_init`. Name the wallet `kdewallet`, use the login password, and use Blowfish encryption.
- **fprintd:** Lock screen fingerprints via `reprise-fingerprint` (User Accounts > Fingerprints). For admin prompts, add `auth sufficient pam_fprintd.so` as the first `auth` line of `/etc/pam.d/polkit-1`. If that file is missing, copy `/usr/lib/pam.d/polkit-1` there first: it replaces the whole stack, so with that line alone no password is accepted. Do not put the line lower: behind another `auth` line, the reader waits until a password is given. A prompt cancelled after the reader started still counts as one wrong password in `pam_faillock`, so for the next 20 minutes, or until a password succeeds (a finger does not clear that count) or you log in again, the reader waits until a password is given.
- **geoclue** (`geoclue-2.0` on Ubuntu): Location access with its prompt and tray indicator, and automatic time zone. `/etc/geoclue/conf.d/90-reprise.conf` registers Reprise as its agent.
- **dconf (`dconf-cli` on Ubuntu):** GNOME settings in Import from Another Desktop, which names the package when it is missing. Ubuntu's `.deb` recommends it.

**Portals and toolkits**

- xdg-desktop-portal 1.19 or newer, for screen sharing, screenshots, remote desktop, Deskflow, global shortcuts, file dialogs, permissions, light or dark preference, and Flatpak drag-and-drop.
- xdg-desktop-portal-gtk, for GTK3 printing.
- gnome-themes-extra, for GTK3's dark theme under a dark look.
- Qt's desktop portal platform theme, for Reprise's file dialog and dark scheme in Qt programs (`[toolkits] qt_platform_theme = "auto"`). `qt6-base` and `qt5-base` carry it on Arch. On Ubuntu it is `qt6-xdgdesktopportal-platformtheme`, which the `.deb` recommends, and `qt5-xdgdesktopportal-platformtheme`.
- qt6ct or qt5ct, for Qt colours (`[toolkits] qt_platform_theme = "reprise"`, and under `"auto"` while a High Contrast scheme is on). Their file dialog is still Reprise's, through Qt's desktop portal platform theme above.

**Input, text and files**

- **fcitx5 or ibus:** Input methods (with their Wayland frontend: start ibus with `ibus start --type wayland`).
- **squeekboard:** An on-screen keyboard. Run `gsettings set org.gnome.desktop.a11y.applications screen-keyboard-enabled true` once, then add `/usr/bin/squeekboard` in Settings > Startup (Add..., Browse...). It then comes up while a text field has the keyboard, in programs with Wayland text input. It shows the US layout whatever `[keyboard] layout` says; `gsettings set org.gnome.desktop.input-sources sources "[('xkb','us'),('xkb','hu')]"` puts others under its globe key. It is an input method, so it does not run beside fcitx5 or ibus, and it does not type on the lock screen.
- **libx11 Compose files:** Dead keys and the Compose key in every text field, Reprise's own and the lock screen's password field included. `~/.XCompose` is read when the session starts.
- **at-spi2-core and Orca:** Screen reader support. Super+Alt+S and Settings start and stop Orca (including `/usr/bin/orca` as `reprise-greeter` on the login screen).
- **Noto Sans:** Glass's text without Segoe UI or Selawik installed; without any of the three, Glass falls back to DejaVu Sans, which is wider and cuts some labels.
- **CJK fonts:** Noto Sans CJK (or similar) for CJK text. Add the WenQuanYi Bitmap Song bitmap font for crisp Chinese text in Reprise with `antialias = false`; kana and Hangul draw smoothed. On Debian and Ubuntu it is `xfonts-wqy`. The packages install a system-wide fontconfig rule, `/usr/share/fontconfig/conf.avail/64-reprise-cjk.conf`, linked into `/etc/fonts/conf.d`: in every program, text asked for in Japanese, Korean or Chinese (`lang` `ja`, `ko`, `zh-cn`, `zh-sg`, `zh-tw`, `zh-hk` or `zh-mo`) prefers Noto Sans CJK JP, KR, SC, TC or HK for `sans-serif`, Noto Serif CJK for `serif` and Noto Sans Mono CJK for `monospace`, when that face is installed. Rules in `~/.config/fontconfig` still come first. On Arch, removing the link turns it off and upgrades leave it off. On Debian and Ubuntu the link belongs to the package, so an upgrade puts a removed link back; divert it instead: `sudo dpkg-divert --local --rename --divert /etc/fonts/conf.d/64-reprise-cjk.conf.off --add /etc/fonts/conf.d/64-reprise-cjk.conf`.
- **Colour emoji font:** Noto Color Emoji (or similar) for colour emoji in text and the emoji picker.
- **shared-mime-info:** File types and icons on the desktop, in Explorer and in Properties.
- **xdg-utils:** Web links, Internet and Help in the Start menu, Edit File... in Settings, network sign-in pages, and Send To > Mail Recipient (`xdg-email`). Ubuntu's `.deb` recommends it.
- **libarchive** (`libarchive-tools` on Ubuntu): `bsdtar` for compressed folders, Send To > Compressed (zipped) Folder and Extract. Ubuntu's `.deb` recommends it.
- **gzip, xz, zstd and bzip2** (`xz-utils` for xz on Ubuntu): Extract on a lone `.gz`, `.xz`, `.zst` or `.bz2` file. On Arch, libarchive brings all but gzip. Ubuntu's `.deb` recommends them.
- **plocate or fd (8.7 or later):** File search in the launcher and Explorer. plocate's `updatedb` timer builds its database. With both, `fd` adds what plocate's database does not hold: files made or moved since the last `updatedb`, and the folders and drives `updatedb` leaves out (`/etc/updatedb.conf`).
- **localsearch:** Full-text search in the launcher and Start menu (enable in Settings > Search).
- **evolution-data-server:** Calendar events under the clock from GNOME Calendar, Evolution, or GNOME Online Accounts.
- **ffprobe (in `ffmpeg`):** The length of sound and video files, and a song's title, artist, album and track, in Explorer's details panes and the Details columns of Music and Videos folders. Requires `bubblewrap`.
- **libde265:** HEIC pictures, such as an iPhone's photos, in Image Viewer, Paint and the Photos screen saver (`libde265-0` on Debian and Ubuntu).
- **Freedesktop thumbnailers:** Extra thumbnails (`[thumbnail_cache] external_thumbnailers`): Document Viewer's own (PDF), `squashfs-tools` (the icon inside an AppImage, and its name and icon for `Add to Start Menu`), `papers` or `evince` (PostScript, DjVu, comics), `ffmpegthumbnailer` (videos), `gnome-font-viewer` (fonts), `libgsf` (OpenDocument and Office), in Explorer and the file dialogs. Requires `bubblewrap`.
- **A media player (`mpv` recommended):** Plays music and videos, including screen recordings. Open With recommends an installed player for the audio and video types its desktop entry declares.
- **bubblewrap:** Sandboxes freedesktop thumbnailers, ffprobe, JPEG XL thumbnails, and Explorer Space previews for fonts and JPEG XL. Without it, only pictures get thumbnails.
