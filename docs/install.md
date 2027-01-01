# Install

Reprise targets current desktop Linux: systemd and logind, PipeWire with WirePlumber, and NetworkManager.

## Install a package

Arch and Ubuntu 26.04 have a ready package, the [Nightly](https://github.com/reprise-project/reprise-desktop/releases/tag/nightly), built from `main` every night. Ubuntu 24.04 and Debian 13 have none: their FFmpeg and other libraries, or their kernel, are too old. On another distribution, [build](#build-and-run) Reprise and [install it by hand](#install-by-hand).

Open a terminal and type or paste the commands for your system.

### Download the Nightly

**Arch:** Update the system first, as an older one lacks library versions that the package needs.

    sudo pacman -Syu
    curl -LO https://github.com/reprise-project/reprise-desktop/releases/download/nightly/reprise-nightly-x86_64.pkg.tar.zst

**Ubuntu 26.04:**

    wget -N https://github.com/reprise-project/reprise-desktop/releases/download/nightly/reprise-nightly-ubuntu26.04-amd64.deb

### Check a Nightly download

This step is optional and needs a GitHub account. The packages are unsigned, but GitHub keeps a record of the build that made each one. With the [GitHub CLI](https://cli.github.com) logged in (`gh auth login`), this command checks a file against it before you install it as root. It needs version 2.49 or later, and Ubuntu's own `gh` package is older, so install the one from [cli.github.com](https://cli.github.com) there. For Ubuntu, give the name of the `.deb`:

    gh attestation verify ./reprise-nightly-x86_64.pkg.tar.zst \
        --repo reprise-project/reprise-desktop \
        --signer-workflow reprise-project/reprise-desktop/.github/workflows/nightly.yml \
        --source-ref refs/heads/main

It ends without an error only for a file that Reprise's nightly job built from `main`. When it refuses a file, do not install it: download it again, and [open an issue](https://github.com/reprise-project/reprise-desktop/issues) if it is refused again. The check says who built the file, not that the file has no faults.

### Install the Nightly

**Arch:**

    sudo pacman -U ./reprise-nightly-x86_64.pkg.tar.zst
    sudo updatedb

If `pacman` asks which package provides `jack`, pick `pipewire-jack`: programs made for JACK then play through PipeWire, as all others do. Pick `jack2` only if you run a JACK server. `updatedb` lists your files for the search, which happens every night from then on.

A new Arch has no web browser, and Help and Support opens in one: `sudo pacman -S firefox`.

**Ubuntu 26.04:**

    sudo apt install ./reprise-nightly-ubuntu26.04-amd64.deb

A last line that ends in `Permission denied` is normal.

### Start Reprise

- **Ubuntu, and any other system with GDM:** Log out and click your name. Then click the gear at the lower right, pick Reprise and type your password.
- **SDDM, LightDM and others:** Log out and pick Reprise in the list of sessions.
- **No login screen**, as on a new Arch: Restart the computer, as there is no sound before that. Log in and run `reprise`.

### Update the Nightly

Software Updates does not know the Nightly. To update it, download and install it again, then restart the computer.

### Notes for Ubuntu

On an Ubuntu without a desktop, such as Ubuntu Server, update the system first (`sudo apt update`, then `sudo apt upgrade`), or apt may leave out packages that Reprise recommends. They bring NetworkManager, UDisks2, UPower, polkit and GNOME Keyring, for the network icon, drives, the battery, administrator prompts and saved passwords. `sudo apt install --no-install-recommends ./reprise-nightly-ubuntu26.04-amd64.deb` installs the bare desktop.

A server's wired connection stays with systemd-networkd, so the network icon shows no connection. To hand it to NetworkManager, run these commands at the computer itself, as its address can change:

    printf 'network:\n  version: 2\n  renderer: NetworkManager\n' | sudo install -m 600 /dev/stdin /etc/netplan/90-networkmanager.yaml
    sudo netplan apply

Ubuntu's `Ctrl+Alt+T` opens no terminal in Reprise: press `Super+Enter`.

The `.deb` brings its own login stacks, `reprise-system-login` and `reprise-password-auth`. Reprise's password prompts do not read `common-auth`, so add extra modules (`sss`, `krb5`, a second factor, `pam_faillock` `authfail`) to `reprise-password-auth`.

### Remove the package

Open programs stay until you log off. If Reprise's login screen is on, GDM, SDDM, LightDM or Plasma's login screen takes over after a restart. Until then, a log off ends at a text login. If none of the four is installed, install one before you restart.

- **Ubuntu:** `sudo apt remove reprise` closes the port of remote logins and keeps the settings. `sudo apt purge reprise` also deletes the login manager's settings, the Remote Desktop password hashes and the server's key. `sudo apt autoremove` then removes the packages that only Reprise needed.
- **Arch:** `sudo pacman -R reprise` closes the port too, but deletes none of these. Delete `/etc/reprise`, `/var/lib/reprise-login`, `/var/lib/reprise-login-rdp`, `/var/lib/reprise-greeter` and `/etc/systemd/system.control/reprise-login-rdp.socket.d` yourself.

Each person's settings, notes and unsaved text stay in `~/.config/reprise`, `~/.local/share/reprise`, `~/.local/state/reprise` and `~/.cache/reprise`. The system users `reprise-greeter` and `reprise-login-rdp` and the group `reprise-remote` stay as well.

`/var/lib/reprise-accounts` stays in both cases. It holds the highest user ID given out, so that a new account never gets the files of a deleted one.

Changing between `reprise` and `reprise-git` closes the port as well. Run `sudo systemctl restart reprise-login` to open it again.

## Read the logs

Under a login manager, Reprise logs to the user journal:

    journalctl --user -b -t reprise
    journalctl --user -b -t reprise -p warning

A program logs under its desktop entry id or its name, such as `-t reprise-explorer`. After a crash, `-p err` shows the backtrace, and `-b -1` the previous boot.

From a terminal, Reprise and its programs log to stderr, and with `REPRISE_LOG_STDERR=1` anywhere. `RUST_LOG=warn,reprise=debug` adds Reprise's debug lines (the default is `warn,reprise=info`).

For a session from a login manager, add this line to the file your login shell reads (`~/.profile`, or `~/.bash_profile` if you have one, or `~/.zprofile` for zsh), then log off and on:

    export RUST_LOG=warn,reprise=debug

Take the line out again when you are done.

When clicks or keys stop working, this command prints where input goes: the surface under the pointer, grabs, held buttons, open menus and the keyboard focus.

    busctl --user call org.reprise.Tray /org/reprise/Tray org.reprise.Tray DumpInput

Logs hold no window titles, notification text, clipboard contents or typed text. They can hold file paths, network and device names, and the addresses of remote clients, so read a log before you post it. `Save Report` in About Reprise saves one without them ([programs](programs.md)).

## Build and run

Install the packages under [To build](#to-build), [To run](#to-run) and [For a normal desktop](#for-a-normal-desktop), then get the source and build every component (compositor, programs, portal, and Remote Desktop server):

    git clone https://github.com/reprise-project/reprise-desktop.git
    cd reprise-desktop
    cargo build --release --workspace
    scripts/link-apps target/release

Reprise's programs share one binary, `reprise-apps`. `scripts/link-apps` links each program's name to it.

To try a build, log in on a free TTY (Ctrl+Alt+F3) and run:

    PATH="$PWD/target/release:$PATH" ./target/release/reprise --startup reprise-terminal

Reprise opens display and input through logind, so it does not run inside another session. Keep `target/release` on `PATH`, as Reprise starts its programs by name. They appear in the Start menu, and the tray programs start at login, once their entries are [installed](#install-by-hand).

### Build a package

On Arch, this builds a package from the checkout and installs it:

    packaging/arch/local/build.sh -si

On Ubuntu 26.04:

    xargs -a packaging/deb/build-depends sudo apt-get install -y --no-install-recommends
    rustup default stable
    packaging/deb/build.sh

Use `rustup`, as Ubuntu's `rustc` is too old. The package lands in `~/.cache/reprise-deb/`.

### Install by hand

On other distributions, [build](#build-and-run) the workspace, then collect the files of the Arch package in a staging folder:

    rm -rf target/stage
    cargo fetch --locked
    packaging/third-party-notices >THIRD-PARTY-NOTICES
    bash -ec 'srcdir=$PWD pkgdir=$PWD/target/stage REPRISE_REPO=$PWD; . packaging/arch/PKGBUILD; package'

The PAM files among them include `system-auth`, `system-login` and `system-local-login`. Only Arch has all three, and a service with a missing one refuses every password. Point them to the stacks of your distribution before you copy anything:

- **Debian and its derivatives:** `packaging/deb/pam.sh target/stage`. Never run it on `/`, as it edits every file in `etc/pam.d`.
- **Fedora:** `sed -Ei 's/system-(local-)?login/login/' target/stage/etc/pam.d/reprise*`
- **openSUSE:** `sed -Ei 's/system-(local-)?login/login/; s/(auth|account)( +include +)system-auth/\1\2common-\1/' target/stage/etc/pam.d/reprise*`
- **Others:** `login` in place of `system-login` and `system-local-login`, and in place of `system-auth` the stack that your `/etc/pam.d/login` includes.

If you do not use Reprise's login manager, you can delete `reprise` and `reprise-fingerprint` from `target/stage/etc/pam.d` instead: the lock screen then uses `login`, which every distribution has. Keep the other PAM files: without one, PAM falls back to its `other` service and says nothing.

Copy the files and run the post-install commands:

    sudo cp -r target/stage/. /
    sudo ln -sf /usr/share/fontconfig/conf.avail/*-reprise-*.conf /etc/fonts/conf.d/
    sudo systemd-sysusers reprise-login.conf
    sudo systemd-tmpfiles --create reprise-login.conf
    sudo update-mime-database /usr/share/mime
    sudo update-desktop-database
    sudo gtk-update-icon-cache -f /usr/share/icons/hicolor
    sudo systemctl daemon-reload

On Debian 13 administrators get no password box, because its polkit 126 comes without `polkit-agent-helper.socket`.

Leave `reprise-login-rdp.socket` disabled, as `reprise-login` manages it.

Before you lock the screen for the first time, check the PAM files. Each name that this command prints must be a file in `/etc/pam.d` or `/usr/lib/pam.d`:

    sed -nE 's/^-?[a-z]+ +include +//p' /etc/pam.d/reprise* | sort -u

Then see that your password passes and a wrong one does not (openSUSE has no `pamtester` package):

    pamtester reprise $USER authenticate
    sudo pamtester reprise-login $USER authenticate acct_mgmt

If the lock screen still refuses your password, log in on a text console (Ctrl+Alt+F3) and run `sudo rm /etc/pam.d/reprise`. The lock screen uses `login` from the next try on.

## Use the login manager

Reprise's login screen, `reprise-login`, starts only Reprise. If you use another desktop too, keep the login manager that you have, as you cannot reach that desktop through Reprise's.

The package installs `reprise-login` disabled. On Ubuntu and Debian, first write it into the file that GDM's updates follow, or the next one takes the login screen back:

    echo /usr/bin/reprise-login | sudo tee /etc/X11/default-display-manager

SDDM and LightDM take it back there in spite of the file. Keep the one you have from updating, for example with `sudo apt-mark hold sddm`.

Switch to `reprise-login` and reboot:

    sudo systemctl enable reprise-login --force

To switch back (for example, to SDDM), run this and reboot:

    sudo systemctl enable sddm --force

On Ubuntu and Debian, switch back this way instead, and reboot:

- **GDM:** `echo /usr/sbin/gdm3 | sudo tee /etc/X11/default-display-manager`, then `sudo dpkg-reconfigure gdm3`. Two lines about a failed reload are normal, as GDM starts only with the reboot.
- **SDDM or LightDM:** `echo /usr/bin/sddm | sudo tee /etc/X11/default-display-manager` (LightDM: `/usr/sbin/lightdm`), then `sudo apt-mark unhold sddm` and `sudo apt install --reinstall sddm`.

Before you switch back, turn off remote logins or run `sudo systemctl disable --now reprise-login-rdp.socket` to free the Remote Desktop port.

`reprise-login` shows the login screen on VT 1 and starts sessions from VT 7 upward through the user's login shell. Settings > Login Manager sets it up, or `/etc/reprise/login.toml`. See [features](features.md#login-screen) and [configuration](configuration.md#login-manager).

Press Ctrl+Alt+F1 for the login screen, or Ctrl+Alt+F2 for a text login on tty2. After three failures of the login screen in a row, `reprise-login` switches to tty2 by itself. If systemd has stopped `reprise-login`, log in on tty2 (not tty1) and run:

    sudo systemctl reset-failed reprise-login
    sudo systemctl start reprise-login

Read the daemon and login screen logs with:

    journalctl -b -t reprise-login
    journalctl -b _UID=$(id -u reprise-greeter)

What a session prints before Reprise runs, such as an error in your `~/.profile`, is under `sudo journalctl -b -t reprise-session`.

Update `reprise`, `reprise-portal` and `reprise-apps` together. After an upgrade, reboot, or run `sudo systemctl restart reprise-login`, log off each session once and reconnect remote users.

### Turn on remote logins

`reprise-login` takes RDP logins of several users into running or new sessions (off by default). See [remote desktop](remote-desktop.md#remote-logins).

1. Let each user log on remotely: check `Can log on to this computer from another one` on the General tab of their Properties in User Accounts, or run `sudo usermod -aG reprise-remote USER`.
2. Tick Allow remote logins to this computer in Settings > Login Manager, or set `[remote_desktop] enabled = true` in `/etc/reprise/login.toml` and run `sudo systemctl reload reprise-login`.
3. Open port 3389/tcp (or your configured `port`) in your firewall: `sudo ufw allow 3389/tcp`, or `sudo firewall-cmd --permanent --add-port=3389/tcp` and `sudo firewall-cmd --reload`.

If a user was logged in during installation, log them out and back in or run `systemctl --user start reprise-rdp-handover.socket` as that user.

Users sign in with their login password over TLS, or over NLA once they set a [Remote Desktop password](remote-desktop.md#remote-desktop-password).

To turn remote logins off, clear the check box or set `enabled = false` and reload. Remove one user by clearing their check box in User Accounts, or with `sudo gpasswd -d USER reprise-remote`. A session they have open stays open.

## Requirements

### To build

- Rust 1.101, clang (with a C compiler), pkg-config, git, and nasm 2.14 or later.
- FFmpeg 8 or later headers (libavcodec, libavfilter, libavutil, libswscale, libavformat), libjxl 0.11.1 or later headers (libjxl, libjxl_threads), GLib 2.56 or later headers (gio-2.0), and zlib.
- Python 3, for `scripts/i18n-check` and `packaging/third-party-notices`.
- For tests: cargo-nextest 0.9.149 or later (`cargo test` works without it), `bsdtar` (libarchive), `ffprobe` (ffmpeg), `dbus-daemon`, `Xwayland` (xorg-xwayland), shared-mime-info, DejaVu fonts, and curl for `scripts/test-fonts.sh`. `.github/ci-image/packages` lists them for Arch.

### To run

- **Linux** 6.6 or later, **systemd** 257 or later and **libseat** (from seatd).
- **Login manager:** PAM files `reprise-login`, `reprise-login-greeter`, `reprise-login-autologin`, `reprise-login-check` and `reprise-login-keyring`, plus user `reprise-greeter` (`/var/lib/reprise-greeter`).
- **Remote logins:** PAM files `reprise-login-remote` and `reprise-login-remote-nla`, user `reprise-login-rdp`, group `reprise-remote`, Linux 6.14 or later, and the `tls` module (`CONFIG_TLS`). Landlock (`CONFIG_SECURITY_LANDLOCK`) is optional and blocks outbound TCP from the front.
- **Graphics and input:** libudev, libinput 1.26 or later, libdrm, Mesa (GBM, EGL, OpenGL ES), libglvnd, libdisplay-info, libxkbcommon, and xkeyboard-config.
- **Core libraries:** freetype2, fontconfig, PAM, libxcrypt, dbus, PipeWire 1.4 or later, GLib 2.56 or later, zlib, and FFmpeg 8 or later (with libx264 and libopus). libx265 and libsvtav1 add CPU H.265 and AV1 recording.
- **libjxl** 0.11.1 or later, for JPEG XL screenshots. Without it they save as PNG.
- **D-Bus:** dbus-broker, or dbus-daemon 1.15 or later. Remote Desktop, the Inhibit portal, the screen reader's keys and the box for network passwords need it.
- **Xwayland:** 23.1 or later, needed for X11 programs.
- **Fonts:** A UI font ([assets](assets.md#fonts)). Classic and Blue are sized for Wine's Tahoma: `ttf-tahoma` from the AUR on Arch, `fonts-wine` on Ubuntu, which the `.deb` recommends. Without it Reprise uses the wider DejaVu Sans (`ttf-dejavu`). For GTK programs on Ubuntu, also copy `/usr/share/wine/fonts/tahoma*.ttf` into `~/.local/share/fonts` and log in again.
- **Desktop file system:** One with `user.` extended attributes (ext4, btrfs, xfs or tmpfs), where Reprise marks the launchers you trust.
- **Kernel features:** `user.` extended attributes on the tmpfs of `$XDG_RUNTIME_DIR`, to open and copy files out of a zip on an encrypted drive. DRM syncobj timelines for explicit sync (NVIDIA). Linux 6.16 or later for Deskflow and libei input (`SO_PASSRIGHTS`).

### For a normal desktop

The Arch package installs these, and Ubuntu's `.deb` recommends them. Reprise starts without them, but lacks what each one is for.

- **adwaita-icon-theme** (with `adwaita-cursors` on Arch and `adwaita-icon-theme-legacy` on Ubuntu): The pointer, and the icons that the chosen theme lacks.
- **xdg-user-dirs:** The folders Desktop, Documents, Downloads and so on in a new home folder.
- **xdg-utils:** Web links, Help, Edit File... in Settings and Send To > Mail Recipient.
- **shared-mime-info:** File types and icons on the desktop, in Explorer and in Properties.
- **WirePlumber:** Default sound devices, volume and mute, and Remote Desktop sound.
- **pipewire-pulse:** Desktop and microphone audio in OBS and browsers.
- **xdg-desktop-portal:** 1.19 or later. Screen sharing, screenshots, remote desktop, Deskflow, global shortcuts, file dialogs, permissions, light or dark preference, and Flatpak drag-and-drop.
- **UDisks2:** Mounting drives and disk images, Safely Remove Hardware and Eject.
- **UPower:** Battery icon, power alarms, battery idle timeouts, and charge limit (UPower 1.90 or later).
- **AccountsService:** User Accounts, your picture on the login screen and in Start, and a language shared with other login managers.
- **polkit:** 125 or later, with its `polkit-agent-helper.socket` started. Every task that asks for an administrator's password needs it: accounts, the login manager, printers, language, updates, other users' processes and drives. `50-reprise-timezone.rules` lets local administrators (`wheel`, `sudo` or `admin`) set the time zone without a password.
- **plocate** and **fd** (8.7 or later, `fd-find` on Ubuntu): File search in the launcher and Explorer. plocate finds what its last `updatedb` saw. fd also finds newer files, and files that `updatedb` leaves out, such as those in a `/home` that is a btrfs subvolume.

### Optional

Missing packages disable only their feature.

**Sound, power and hardware**

- **pipewire-audio** (Arch; Ubuntu has it in `pipewire-bin`): `pw-play` and `pw-record`, for the sounds of notifications and desktop events and the level meters in Volume Control under Glass.
- **sound-theme-freedesktop:** Notification balloon and desktop event sounds.
- **power-profiles-daemon:** 0.20 or later. Power profiles in Power Options and battery menu, plus low-battery power saver.
- **BlueZ:** Bluetooth icon (with an adapter), Bluetooth Devices, and `[lock] away_device`.
- **BlueZ OBEX:** `bluez-obex` on Arch or `bluez-obexd` on Ubuntu, for receiving Bluetooth files.
- **KDE Connect (`kdeconnect`):** Phone icon (battery, Ring phone, Send files) and phones in Send To.
- **gvfs MTP and PTP:** `gvfs-mtp` and `gvfs-gphoto2` on Arch (`gvfs-backends` on Ubuntu), for phones and cameras in Computer > Portable Devices.
- **bolt:** Thunderbolt and USB4 authorization prompts and Settings > Thunderbolt.
- **iio-sensor-proxy:** Screen auto-rotation (`[display] auto_rotate`).
- **colord:** The ICC profiles it keeps, in Display > Color profile.
- **ddcutil and i2c-dev:** External monitor brightness over DDC/CI. Load `i2c-dev` at boot with `echo i2c-dev | sudo tee /etc/modules-load.d/i2c-dev.conf`.
- **`/dev/udmabuf` and Linux 6.13 or later:** `[display] shm_gpu_copy` on Intel integrated graphics (Settings > Advanced). Needs the `udmabuf` module. systemd 257 or later gives the active session access.
- **hwdata:** Graphics card names (`pci.ids`) in About Reprise and Task Manager.
- **tzdata:** Night light by sunset, the automatic time zone and the Time Zone tab of Date and Time.
- **Hardware video encoders:** VA-API (`intel-media-driver` on Intel, `mesa` on AMD) or `nvidia-utils` (NVENC), for Remote Desktop and screen recordings. Without one, the CPU encodes (`libx264`, `libx265`, `libsvtav1`).

**Network**

- NetworkManager, for the network icon, Network Connections and the box that asks for network passwords. Reprise doesn't start nm-applet.
- gvfs (with `gvfsd-fuse`), for Connect to Server, Network Locations, the Network place and pinned share folders in Open and Save boxes, plus `gvfs-smb` for SMB shares.
- dnsmasq, for NetworkManager hotspot sharing.
- curl, for the page title in a new Internet shortcut's name, firmware downloads and the runtime of a `.flatpakref`.
- NetworkManager VPN plugins (`networkmanager-openvpn` on Arch, `network-manager-openvpn` on Ubuntu, and others). WireGuard needs none.

**Printing, updates and accounts**

- **CUPS:** Printers, the print queues and printing from Reprise's programs (enable `cups.socket`). Members of `SystemGroup` in `/etc/cups/cups-files.conf` (usually `wheel`) manage printers without a password. A print server on another computer comes from `CUPS_SERVER`, else `ServerName` in `~/.cups/client.conf` or `/etc/cups/client.conf`; one that asks for encryption is refused.
- **cups-filters:** Driverless IPP Everywhere and AirPrint printers, and the test page in Printers.
- **cups-pk-helper:** Printer changes by users outside that group. Without it, each change asks for an administrator's password.
- **SANE** (`sane` on Arch, `sane-utils` on Ubuntu): Scanners, in Printers and in Paint's File > From Scanner or Camera....
- **sane-airscan:** Network scanners (eSCL and WSD) for SANE.
- **avahi-daemon:** Finding printers in Add Printer and in the Print dialog, and SMB and SFTP servers in the Network place.
- **PackageKit, Flatpak, snapd and fwupd:** System, Flatpak, snap and firmware updates in Software Updates. PackageKit also installs updates at Turn Off and Restart, and uninstalls programs from the Start menu (Arch uses `pacman` for that). Flatpak installs `.flatpakref` and `.flatpak` files.
- **pacman-contrib** (Arch): old downloaded packages in Disk Usage's Clean Up, through `paccache`.

**Security**

- **gnome-keyring** (or another Secret Service): Saved passwords for programs, shares and networks. A login with a password unlocks it, and so does the lock screen. A password that you change at Reprise's login screen or in User Accounts changes the keyring's too. After an administrator reset your password, the keyring asks for the former one and then takes the new one. Under autologin, create the keyring once with `gnome-keyring-daemon --unlock` (type a password, press Ctrl+D) or by one login with a password.
- **kwallet-pam:** KWallet unlock at login. Install it and log in once before you start Signal or another program that asks for the wallet: a wallet made earlier has another name, and its password box comes at each login. Name the wallet `kdewallet`, and use the login password and Blowfish encryption. The wallet keeps its password when you change the login password: change it in KWalletManager too.
- **Signal and Element** use a keyring only on desktops that they know by name. Signal then keeps the key to your messages unprotected and says nothing, or shows `Database Error` if a keyring held it before. With GNOME Keyring or KWallet running, put the line `--password-store=gnome-libsecret` into `~/.config/signal-desktop-flags.conf` on Arch. Elsewhere, start `signal-desktop` with that option each time. If you used Signal on Plasma before, write `kwallet6` in place of `gnome-libsecret`. Element says `System unsupported`: choose `Cancel` and start it once with `element-desktop --password-store=gnome-libsecret`, which it remembers. If only the tray icon comes, click it, or start Element with `--ozone-platform=x11`.
- **fprintd:** Fingerprints for the lock screen (User Accounts > Fingerprints). For admin prompts too, make `auth sufficient pam_fprintd.so` the first `auth` line of `/etc/pam.d/polkit-1`. If that file is missing, copy `/usr/lib/pam.d/polkit-1` there first: a file with that line alone accepts no password. After a prompt you cancelled, the reader can wait up to 20 minutes until you type a password.
- **geoclue** (`geoclue-2.0` on Ubuntu): Location for programs, and the automatic time zone. `/etc/geoclue/conf.d/90-reprise.conf` registers Reprise as its agent.
- **dconf** (`dconf-cli` on Ubuntu): GNOME settings in Import from Another Desktop.

**Portals and toolkits**

- xdg-desktop-portal-gtk, for GTK3 printing.
- gnome-themes-extra, for GTK3's dark theme under a dark look.
- Qt's desktop portal platform theme, for Reprise's file dialog and dark scheme in Qt programs. Arch has it in `qt6-base` and `qt5-base`, Ubuntu in `qt6-xdgdesktopportal-platformtheme` (which the `.deb` recommends) and `qt5-xdgdesktopportal-platformtheme`.
- qt6ct or qt5ct, for Qt programs in Reprise's colours (`[toolkits] qt_platform_theme = "reprise"`, or High Contrast).

**Input, text and files**

- **fcitx5 or ibus:** Input methods. Start ibus with `ibus start --type wayland`.
- **squeekboard:** An on-screen keyboard. Run `gsettings set org.gnome.desktop.a11y.applications screen-keyboard-enabled true` once, then add `/usr/bin/squeekboard` in Settings > Startup. It comes up while a text field has the keyboard, but not on the lock screen or beside fcitx5 or ibus. It starts with the US layout; `gsettings set org.gnome.desktop.input-sources sources "[('xkb','us'),('xkb','hu')]"` adds others under its globe key.
- **libx11 Compose files:** Dead keys and the Compose key. `~/.XCompose` is read when the session starts.
- **at-spi2-core and Orca:** The screen reader, which Super+Alt+S starts and stops, on the login screen too.
- **Noto Sans:** Glass's text where Segoe UI and Selawik are missing. DejaVu Sans, the next in line, cuts some labels.
- **CJK fonts:** Noto Sans CJK (or similar). WenQuanYi Bitmap Song (`xfonts-wqy` on Debian and Ubuntu) draws crisp Chinese text with `antialias = false`. The packages install a fontconfig rule, `/etc/fonts/conf.d/64-reprise-cjk.conf`, so that Japanese, Korean and Chinese text gets the Noto CJK face of its language in every program. To turn it off, remove the link on Arch. On Debian and Ubuntu, divert it: `sudo dpkg-divert --local --rename --divert /etc/fonts/conf.d/64-reprise-cjk.conf.off --add /etc/fonts/conf.d/64-reprise-cjk.conf`.
- **Colour emoji font:** Noto Color Emoji (or similar) for colour emoji in text and the emoji picker.
- **libarchive** (`libarchive-tools` on Ubuntu): `bsdtar`, for zip files and Extract. Ubuntu's `.deb` recommends it.
- **gzip, xz, zstd and bzip2** (`xz-utils` for xz on Ubuntu): Extract on a lone `.gz`, `.xz`, `.zst` or `.bz2` file. Ubuntu's `.deb` recommends them.
- **localsearch:** Full-text search in the launcher and Start menu (enable in Settings > Search).
- **evolution-data-server:** Calendar events under the clock from GNOME Calendar, Evolution, or GNOME Online Accounts.
- **ffprobe (in `ffmpeg`):** Length, title, artist and album of songs and videos in Explorer. Needs `bubblewrap`.
- **libde265:** HEIC pictures, such as an iPhone's photos, in Image Viewer, Paint and the Photos screen saver (`libde265-0` on Debian and Ubuntu).
- **Freedesktop thumbnailers:** More thumbnails: `squashfs-tools` (AppImage icons), `papers` or `evince` (PostScript, DjVu, comics), `ffmpegthumbnailer` (videos), `gnome-font-viewer` (fonts), `libgsf` (OpenDocument and Office). Needs `bubblewrap`.
- **A media player** (`mpv` recommended): Plays music and videos, screen recordings included.
- **bubblewrap:** The sandbox for thumbnailers, ffprobe, fonts and JPEG XL. Without it, only pictures get thumbnails.
