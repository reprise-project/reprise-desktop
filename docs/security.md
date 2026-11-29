# Security model

Reprise's trust boundaries define what programs in your session can and cannot do. Report boundary breaks privately ([Reporting](#reporting)).

## The Wayland socket

The trust boundary is the Wayland socket in `$XDG_RUNTIME_DIR`. Unsandboxed clients run as your user and already have access to your files and keyring. Reprise grants them all Wayland globals without an allow-list ([protocols.md](protocols.md)):

- **Input method** (`zwp_input_method_manager_v2`): reads and injects text in focused fields.
- **Virtual input** (`zwp_virtual_keyboard_manager_v1`, `zwlr_virtual_pointer_manager_v1`): injects keys (including binds) and pointer events. Keys are dropped at the lock screen and during input capture.
- **Foreign toplevel and workspaces** (`zwlr_foreign_toplevel_manager_v1`, `ext_foreign_toplevel_list_v1`, `ext_workspace_manager_v1`): lists and controls windows and switches desktops.
- **Layer shell** (`zwlr_layer_shell_v1`): places surfaces above or below windows and can grab keyboard focus.
- **Data control** (`ext_data_control_manager_v1`, `zwlr_data_control_manager_v1`): reads and replaces the clipboard and primary selection at any time.
- **Screen capture** (`zwlr_screencopy_manager_v1`, `ext_image_copy_capture_manager_v1`): captures screens or windows without prompting. Active captures show the red border (`[privacy] capture_border`), and repeated stills light the screen-sharing dot. The Remote Desktop server hides the border unless `[remote_desktop] capture_border` is set.
- **Session lock** (`ext_session_lock_manager_v1`): locks the screen ([The lock screen](#the-lock-screen)).
- **Outputs and gamma** (`zwlr_output_manager_v1`, `zwlr_output_power_manager_v1`, `zwlr_gamma_control_manager_v1`, `reprise_output_trial_manager_v1`): changes display layout, power and gamma. Trials revert after at most 60 s and block saving display changes while active.
- **On top** (`reprise_on_top_v1`): keeps a window above others, below [consent prompts](#consent-prompts).
- **Reopen** (`reprise_reopen_v1`): registers up to 32 session-restore launch arguments per program in `$XDG_STATE_HOME/reprise/state.toml`.
- **Caption** (`reprise_caption_v1`): leaves the window icon and title off a window's caption; the taskbar and Alt+Tab still name it.

### Sandboxed programs

Reprise classifies a client as sandboxed via pidfd if it connects through `wp_security_context_manager_v1`, sees `/.flatpak-info`, runs in an `app-flatpak-*.scope`, or runs in a strict or devmode snap (`snap.*` AppArmor profile or scope). Classic snaps count as host programs. Clients that exit before inspection count as sandboxed.

Sandboxed clients cannot see the privileged globals above or `wp_security_context_manager_v1` (see `PRIVILEGED_GLOBALS` in [`src/sandbox.rs`](../src/sandbox.rs)). They can use `xdg_toplevel_drag_manager_v1` for their own windows. Screen sharing, screenshots, remote control and input capture go through the portal with consent prompts.

`org.reprise.Tray`, Reprise apps' `org.freedesktop.Application`, Explorer's `org.freedesktop.FileManager1` and `org.reprise.RemoteDesktop` reject sandboxed callers with `AccessDenied`. Launching a Reprise app while a sandboxed app owns its D-Bus name ignores the name holder and starts standalone; a start hands its request only to the unsandboxed owner it checked, by its unique name. `reprise-polkit` keeps serving polkit while a sandboxed app holds its session name, and Reprise programs ask it about dismissed prompts and withdraw prompts only through the first unsandboxed holder of the name, its owner or one queued for it, by its unique name.

`[clipboard] trusted_apps` grants only the two data control globals to listed Flatpak app IDs ([flatpak-clipboard.md](flatpak-clipboard.md)).

Sandboxed file drags and clipboard file lists work only through the document portal (`$XDG_RUNTIME_DIR/doc`), never as cuts. Reprise marks them `application/x-reprise-sandboxed` so Reprise apps copy instead of move. A link a sandboxed program drags onto the desktop or a folder is refused when it names a file. A Reprise app takes a drag as its own only when it carries the mime naming that one drag and no such mark.

`reprise_input_v1` is exposed only to `reprise-portal` running from `/usr/bin` or `/usr/local/bin`. The portal skips consent prompts only for the enabled `app-org.reprise.RemoteDesktop.service` (or `reprise-rdp-handover.service`) running `reprise-rdp` from `/usr/bin` or `/usr/local/bin`, and for one user-initiated `reprise-record` start within 10 s. Reprise's portal clients accept replies only from the owner of `org.freedesktop.portal.Desktop`.

## X11 programs

All X11 programs, including Flatpaks with X11 access, share one Xwayland server with no isolation between them. Any X11 program can read keys and pixels of other X11 windows, grab the pointer, inject XTEST input and read X11 clipboard copies until cleared.

Xwayland requires the random `MIT-MAGIC-COOKIE-1` in `$XDG_RUNTIME_DIR/reprise/xauth-<n>` (`0600`, `XAUTHORITY`). Flatpaks without X11 access do not receive the cookie. Wayland programs are isolated from X11 apps.

The X11-Wayland clipboard bridge allows reads and writes only while an X11 window has focus. One exception allows a Wayland-mode Flatpak app to copy (never read or touch primary selection) through X11 while its Wayland window has focus, provided the claimed X11 owner belongs to the same `app-flatpak-<P>-<n>.scope`. Because X11 clients can spoof owner windows, another X11 app can still replace the clipboard during that window or while the clipboard holds an X11 copy.

Reprise identifies X11 window processes via Xwayland's `X-Resource` connection data, never `_NET_WM_PID`. Ending an `ssh -X` window disconnects it without signalling local `ssh`.

## The clipboard history

`[clipboard] history` stores the last 25 copies in memory only until session exit. Copies marked `x-kde-passwordManagerHint=secret` (password managers, `wl-copy --sensitive`, private browsing) are excluded and cleared when their app exits. Nothing is recorded while locked.

No program can read the history directly. Compositor memory is not locked against swap or core dumps.

## The lock screen

Locking uses `ext-session-lock-v1`. While locked, regular windows receive no input and virtual keyboards are dropped. Only power, sleep, media (not Wi-Fi), VT switch, layout switch and screen reader keys work. App RemoteDesktop sessions cannot type into the lock screen or press hardware/VT keys, though Reprise's own RDP server can unlock via the remote viewer.

The built-in lock screen locks to the session user and verifies passwords via `reprise --password-conversation=USER` using PAM's `reprise` service (`/etc/pam.d/reprise`, fallback `login`), running `auth` only (90 s timeout). With `/etc/pam.d/reprise-fingerprint`, a second helper handles fingerprints. Password buffers are zeroed.

Local password throttling relies on PAM (`pam_unix` 2 s delay, plus `pam_faillock` on distros like Arch, absent on Ubuntu). Remote viewers throttle separately ([Lock mode](#lock-mode)). The lock power menu offers Restart and Turn Off only under `reprise-login` when no other user session is active and `autologin_user` is unset.

With `[power] locker` set, Reprise keeps the session locked if the external locker crashes. While locked, AT-SPI exposes only the lock screen with bulleted passwords and rejects reader actions. If PAM breaks, switch VT and run `loginctl unlock-session`.

## Login manager

`reprise-login` ([install.md](install.md#use-the-login-manager)) separates privileges across five roles:

- **Daemon (`reprise-login.service`).** Runs as root, opens no network sockets (aside from [Remote logins](#remote-logins)) and keeps state in `/var/lib/reprise-login` (`0711`).
- **PAM workers.** One root worker per login manages `pam_authenticate` through `pam_close_session` and drops privileges for the session.
- **Login screen.** Runs as `reprise-greeter` (no password, no login shell) with `no_new_privs` on VT 1 and no Wayland socket. `Super+Alt+S` launches `/usr/bin/orca` over a sandboxed `WAYLAND_SOCKET`.
- **Sessions.** Run as each user through their login shell with PAM environment variables.
- **Settings helper (`reprise-login-settings`).** Runs as root via `pkexec` on each save, reading config and background image bytes on stdin and stripping image metadata.

Unix sockets in `/run/reprise-login` (`0755`, root):

- `greeter.sock` (`0660`, group `reprise-greeter`): accepts one connection from `reprise-greeter` (`SO_PEERCRED`) to run logins and power actions. Root logins are rejected before PAM, and failures wait 2 s.
- `session.sock` (`0666`): accepts only known logind sessions matching their UID to report interface changes and request Switch User.

Passwords use zeroed buffers and redact in debug output. The daemon unit cannot use systemd sandboxing because user sessions descend from it. Restarting `reprise-login` leaves running sessions alive.

### Switching users

Losing the seat (Switch User or VT switch) locks the session. Logging in again as the same user verifies the password and unlocks the existing session via logind. Sessions refuse logind `Unlock` while off-seat if disconnected from `reprise-login`. `/run/nologin` blocks both logins and resumes.

When another session is running, Shut Down and Restart on the login screen require an admin password (`reprise-login-check` for `wheel`, `sudo` or `admin`, never root), delaying refusals by 3 s.

## Remote Desktop

`reprise-rdp` requires TLS and accepts only the session user. NLA (CredSSP) is not offered for standalone sessions because PAM does not expose stored passwords. Under `reprise-login`, `reprise-rdp` does not listen on the network ([Remote logins](#remote-logins)). Without `reprise-login`, it listens on all interfaces on its configured port, so another local user binding that port first could intercept clients unless they verify the SHA-256 certificate fingerprint from Settings > Remote Desktop (keys live in `$XDG_DATA_HOME/reprise/rdp/`, `key.pem` user-only).

Passwords check against the `reprise-rdp` PAM service (`pam_unix` `auth` with `nodelay` and `account` only, no `pam_faillock`, 30 s timeout) so network guesses cannot lock local login. A refused login answers 3 s after its check starts, so a wrong user name takes as long as a wrong password, and both count as failed logins.

`reprise-rdp` logs failed logins with client addresses and throttles them:

- **Per address:** 3 free failures, then 2 s exponential backoff up to 60 s (connections close before TLS). Clears on success or after 20 minutes.
- **All addresses:** 10 failures in 10 minutes pause all logins for 10 minutes.

Clients have 10 s for X.224 and TLS ClientHello, then 60 s to authenticate; a connection whose time runs out counts as a failed login, unless its password was checked or logins are paused. One that closes just before its deadline counts nothing, so a few addresses reconnecting that way can keep every place taken (an accepted denial of service). While logins are paused, new connections close before TLS. Up to `max_viewers` connections run concurrently (max 2 authenticating per IPv4 or IPv6 `/64`). With `second_client = "replace"`, one extra connection may authenticate before replacing existing viewers.

Screen capture starts only after authentication and stops on disconnect. Disconnecting the last viewer locks the session unless `[remote_desktop] lock_on_leave = false` ([remote-desktop.md](remote-desktop.md#disconnecting)). Calling `Disconnect` on `org.reprise.RemoteDesktop` drops clients and locks the session (sandboxed callers are refused). Clipboard sync shares text and images only while unlocked and excludes password-marked items.

### Lock mode

With `[remote_desktop] laptop_screen = "lock"` (default, disabled if `[power] locker` is set), the compositor locks local monitors (`LockedHint=true`) and creates virtual monitors matching the client layout. Local input reaches only the local lock screen, while remote input reaches only the virtual monitors.

Virtual monitors lock independently under `reprise-rdp` (with per-address backoff, no PAM fail delay and no fingerprint or `pam_faillock`). Unlocking locally ends lock mode, cuts remote input, returns windows and disconnects the viewer.

## Remote logins

With `[remote_desktop] enabled = true` in `/etc/reprise/login.toml` ([configuration.md](configuration.md#remote-logins)), `reprise-login` adds two processes:

- **Front (`reprise-login-rdp.service`).** Runs as `reprise-login-rdp`, owns the TLS certificate and Remote Desktop NT hashes, handles X.224/TLS/CredSSP and asks the daemon for every decision.
- **Hand-over server (`reprise-rdp --hand-over`).** Socket-activated per user at `$XDG_RUNTIME_DIR/reprise-rdp/handover.sock` (`0600` in `0700`), accepting connections from root for `reprise-login` sessions only.

`reprise-login-rdp.socket` binds the port at boot in `sockets.target` so local users cannot squat on it while enabled. `/run/reprise-login/front.sock` accepts only `reprise-login-rdp`, and `account.sock` (`0666`) lets each user manage their own Remote Desktop password by `SO_PEERCRED` UID.

The front is treated as untrusted and runs heavily sandboxed (`ProtectSystem=strict`, `ProtectHome`, `PrivateTmp`, `PrivateDevices`, `ProtectProc=invisible`, `NoNewPrivileges`, `@system-service`, empty network namespace, `AF_UNIX` only, seccomp blocking new IP sockets/`io_uring`/`MSG_FASTOPEN`, and Landlock TCP rules on Linux 6.7+). Even if compromised, it cannot log in using NT hashes alone because the daemon requires the plaintext password and hands sockets only to the verified UID.

### Checks

For each login, the daemon verifies in order:

1. Throttle state and max 4 concurrent login checks.
2. Username format (`[a-z_][a-z0-9_.-]*`, max 32 bytes, stripping `DOMAIN\` or `@host`).
3. Account exists, is not root and belongs to `[remote_desktop] group` (default `reprise-remote`).
4. Secret: TLS checks PAM `reprise-login-remote` (`pam_unix`, no `pam_faillock`). NLA checks the delegated password's NT hash in constant time and PAM `reprise-login-remote-nla` (UID >= 1000). Both set `PAM_RHOST`.
5. Session availability within `max_sessions`. Expired passwords reach only an already-running session.

TLS refusals delay 3 s to mask account status. NLA rejects invalid Remote Desktop passwords immediately with a uniform error. Handshake timeouts are 10 s for X.224/ClientHello and 60 s for login.

### Throttle

Separate throttles track daemon TLS failures (per client IP), front NLA failures (per IPv4 or IPv6 `/64`) and delegated NLA password failures. Each allows 3 free failures, then 2 s to 60 s backoff (clearing on success or after 20 minutes), and pauses all logins of that kind for 10 minutes after 10 failures in 10 minutes. Restarting `reprise-login` clears throttles.

Pre-auth connection caps on the front: 32 total, 2 per IPv4 or IPv6 `/64`, 4 per IPv6 `/48`, and 256 KiB read per connection.

### Hand-over

After approval, the front enables kernel TLS (TLS 1.2/1.3 with AEAD suites only) and passes the socket, keys and password-redacted handshake recording to the daemon. The daemon opens `handover.sock` via `openat2` (no symlinks or mount crossings), verifies ownership, permissions and `SO_PEERCRED`, and passes the socket to the user's hand-over server. Passwords and NT hashes never leave the front and daemon.

The front certificate lives in `/var/lib/reprise-login-rdp/` (fingerprint shown in Settings > Login Manager and Remote Desktop). Delete `cert.pem` and `key.pem` and run `sudo systemctl restart reprise-login-rdp` to regenerate it.

### Remote Desktop password

NLA requires a separate Remote Desktop password (at least 8 characters, distinct from your login password), set in User Accounts and stored as an unsalted MD4 NT hash in `/var/lib/reprise-login/remote-passwords` (`0600`, root).

- Setting or clearing via `account.sock` requires the caller's own UID and login password.
- Locking a login password (`passwd -l`) does not disable the Remote Desktop password. Clear it or remove the user from `reprise-remote`. Expired accounts are blocked either way.
- Setting a Remote Desktop password keeps TLS login-password auth enabled.
- Clear a user's Remote Desktop password before deleting and recreating an account with the same name and UID.
- `/etc/group` changes apply immediately. Group changes from `systemd-homed`, `sssd`, LDAP or `nscd` need `systemctl reload reprise-login`.

### Background sessions

A remote login without an existing session starts a locked session on the first free VT from 7 upward (`seat0`, `Remote=no`) running in [lock mode](#lock-mode) with no lid or idle-suspend actions.

`/usr/share/polkit-1/rules.d/50-reprise-login.rules` denies `org.freedesktop.login1.chvt` to any caller outside the active console session, preventing background sessions from switching VTs. While any remote client is connected, `reprise-login` holds a root `sleep` inhibitor. Disconnected background sessions are terminated by logind after `[remote_desktop] end_disconnected_after` minutes (console sessions are never terminated).

### Accepted risks

- **Username disclosure.** Unauthenticated NLA packets can reveal whether a username has a Remote Desktop password, never passwords.
- **Global chvt rule.** `50-reprise-login.rules` applies system-wide even under other display managers.
- **Residual hashes.** NT hashes remain on disk after group removal until cleared.
- **Faillock coupling.** Failed `account.sock` or admin-dialog passwords count toward `pam_faillock`.
- **Polkit grants.** Background sessions receive `allow_inactive` polkit permissions (or `allow_active` if the user is active elsewhere, such as over SSH).
- **Denial of service.** 10 failed logins pause remote logins for 10 minutes, multiple IPs can keep every login place taken by reconnecting before each 70 s deadline, repeated failures grow the journal, a user's FUSE mount on `$XDG_RUNTIME_DIR` can stall a daemon thread, and a user's hand-over server can hold the sleep inhibitor.
- **Other gaps.** Late refusals can distinguish valid passwords, system accounts in the remote group with a login shell can use TLS (NLA blocks UID < 1000), and any program of a local admin can change the time zone without a password ([Programs and files](#programs-and-files)).

## Keyboard shortcuts

Windows can inhibit desktop shortcuts via `zwp_keyboard_shortcuts_inhibit_manager_v1` (a balloon notifies on first use). Reprise always keeps power, sleep, media, VT switch, open menus and non-focus-changing binds (lock, accessibility, layout, DND, night light, screenshots, recording, colour picker, hardware toggles).

Press `Super+Shift+Escape` at any time to release shortcut inhibition or end an InputCapture/Deskflow session.

## Focus

A new window receives focus on map only if:

- It presents a trusted `xdg_activation_v1` token (minted by Reprise on launch, tray/notification click, by a focused app after input, by the app a drag was just dropped on, by the app that heard the newest click or touch on that press's serial within 3 s (a panel that takes no keyboard), or for installed `reprise-explorer`, `reprise-settings` and `reprise-notes` called from the focused process tree/multiplexer).
- Reprise launched its program within the last 30 s.
- It shares a Wayland connection, process, session or owner with the focused window, or launched from a multiplexer pane inside the focused terminal.
- It is a prompt from `reprise-portal`, `reprise-polkit` or `reprise-drives`, or a `reprise-bluetooth` window tagged `device-prompt` (its pairing request and file offer). The tag from any other program is ignored.
- No window currently has focus.

Other windows open behind the focused window and flash their task button. No window takes focus while locked.

Background apps cannot steal focus via `xdg_activation_v1`, except for 30 s after you explicitly trigger a search result or notification action (matched strictly by Flatpak app ID for sandboxed apps). Notification signals go only to the originating bus connection.

## The portal

`reprise-portal` accepts calls only from the unsandboxed owner of `org.freedesktop.portal.Desktop` (checked via pidfd). `org.reprise.SessionEnd` accepts calls only from the compositor.

Remembered permissions by portal:

- **ScreenCast and RemoteDesktop.** Checking Remember saves a per-app restore token in xdg-desktop-portal (`screencast`, `remote-desktop`). Restored RemoteDesktop sessions still show the red dot and a persistent critical notification with Stop and forget.
- **Screenshot.** Non-interactive and Active Window requests store permission in table `screenshot`. Interactive picks and area drags are one-shot. Area and Active Window fail while locked.
- **Wallpaper.** Table `wallpaper` stores `yes` (Remember on Allow) or `no` (never remembered from Deny). Prompts preview sealed in-memory bytes and accept only BMP, JPEG, PNG, JPEG XL and AVIF within 16384 px and 512 MiB (max 1 open request per app, 4 total).
- **InputCapture.** Remember saves Allow in table `input-capture` by app ID.
- **GlobalShortcuts.** Allowed apps live in `[[global_shortcuts]]` and denied ones in `[portal] shortcuts_denied`. Reprise blocks unmodified typing/editing keys from being bound.
- **Access and Location.** Access (camera, background) uses xdg-desktop-portal's permission store. Location uses Reprise's geoclue agent store.

Email opens unsent messages with only passed files, Account prompts every time, and DynamicLauncher prompts before adding launchers that run with the app's own privileges.

### Consent prompts

Permission prompts, share pickers, Access prompts and location prompts prevent accidental approval while typing:

- Access keys require `Alt` (bare letters do nothing).
- Input is ignored for 500 ms after gaining focus or display wake.
- `Enter` triggers Deny/Cancel regardless of focus, and `Space` cannot trigger Allow.
- Prompts stack above always-on-top windows, mini views and X11 override-redirect windows, and accept only Wayland windows from the installed portal.
- App RemoteDesktop sessions cannot send input to consent prompts (Reprise's own RDP viewer can).

The file chooser and the Open With chooser also take focus when they open and ignore input for 500 ms after gaining focus, so typing meant for another window cannot name or save a file or pick a program. Their keys otherwise work as in any dialog.

Revoke stored grants with `flatpak permissions`, `flatpak permission-remove <table> <id>`, Settings > Keyboard, or Settings > Privacy > App Permissions. Stop an active share before forgetting it so it does not re-save on close.

## Programs and files

- **Terminal output.** Control, bidi and zero-width characters are stripped from titles, oversized escapes are dropped, OSC 52 copies work only from the active tab of a focused window, and OSC 52 reads are refused.
- **Bus data and ICC profiles.** Inputs from tray, notifications, LauncherEntry, media players, calendars and ICC profiles are size-capped and stripped of control, bidi and zero-width characters.
- **Search and providers.** Content search (`[launcher] contents`) is off by default so `localsearch` is not started. Search providers receive queries of 2+ characters unless disabled in Settings > Search, match only their own desktop entry, and cannot run commands or touch the clipboard until selected.
- **Notifications and tray icons.** Sandboxed senders are labelled with their verified sandbox desktop entry and cannot pass `image-path` or `sound-file` host paths. Tray icon paths resolve only inside a Flatpak/snap sandbox, are capped (with an SVG time/memory budget) and time out after 2 s on hung mounts.
- **Launchers and scripts.** Folder `.desktop` files run only when executable and carrying a valid per-user HMAC `user.reprise.trusted` xattr (set by Allow Launching, max 128 MiB, invalidated on edit). A launcher is read once and the marker checked on the bytes Reprise then parses, so the desktop, Explorer, Quick Launch and Rename never take text the marker does not cover. A marker Reprise writes (New Shortcut, Rename, Properties, a copy) covers the bytes it wrote, or a copy's bytes checked against the original's marker, never a second read. Executable `#!` scripts, ELF binaries and runnable types (`.exe`, `.msi`, `.bat`, `.lnk`, `.jar`, `.appimage`) prompt on first open unless `confirm_scripts = false` or root-owned under `/usr` or `/opt`. Desktop `Exec` lines never invoke a shell and reject quoted field codes.
- **Drive Recycle Bins and copies.** Drive trash uses real `.Trash-$uid` or sticky `.Trash/$uid` directories without symlinks, and Restore rejects `..` or cross-drive paths. Cross-device copies drop extended attributes, ACLs and trust markers.
- **Printing.** Print lists CUPS queues and looks for driverless (IPP Everywhere, AirPrint) printers through avahi for 2 s; a printer whose announcement does not match its queue, or that shares a name with another, is numbered and never merged with it. Printer replies are capped at 64 MiB, each network step has its own timeout, and a job is capped at 500 pages.
- **Extracting archives.** Archives extract into a fresh folder first. Absolute paths, `..`, >90% free space, >1,000,000 entries (or free inodes), escaping symlinks and external hard links abort extraction and delete the folder. Extract Here refuses to overwrite files or hoist hidden top-level entries, dangling links or a top-level `bin` in `$HOME`. A compressed folder is listed from the archive's headers (`bsdtar -tv`: a zip, 7z or plain tar is read without its member data, while a compressed tar is decompressed whole to reach them, as Extract's listing always was). A zip's entries take their dates to the second from its central directory, which Reprise reads itself. A gzip, xz, zstd, bzip2 or lzip tar lists with `-tv`'s dates (to the minute, or to the day for an entry over half a year old), and once the folder shows, bsdtar's mtree listing of it (`bsdtar -cf - --format=mtree @archive`, which decompresses it whole again) fills them in to the second; leaving the archive stops that pass, and it starts only on a file whose start, as `bsdcat` decompresses it, is a ustar header, so a compressed mtree text never makes it open the files the text names. A 7z, a plain tar and any other archive keep `-tv`'s dates. A window keeps the last four archives' listings, failures included, until each changes. Links, devices and names from the root or with `..` are left out, and the listing stops past 1,000,000 entries or 128 MiB of names. Every bsdtar child runs with no core file, a 2 GiB memory limit and a CPU limit of 60 s plus 1 s per 2 MB of archive and of what it writes. It dies with the thread that started it, and leaving the archive stops its listing; one over its CPU limit gives a box saying the archive took too long to read and to extract it instead. It runs with no terminal and a stdin it cannot read, so an encrypted entry fails at once instead of asking for a passphrase. A zip whose central directory flags an encrypted entry asks for its password in a box when it opens as a folder (once the window has first held the keyboard, so a password typed before cannot land in another window) and when Extract reaches it; Cancel leaves the window saying the folder is password-protected, with a button that asks again, and another archive bsdtar says is encrypted gives a box saying so. A password is tried by having bsdtar read, one at a time, the zip's three smallest encrypted files among those whose names it reads back as the central directory holds them (ASCII, or flagged and valid UTF-8), or, when none has such a name, the start of the whole zip; it opens the zip once one of them decrypts cleanly or 64 MiB of it has come out. Cancel, leaving the zip and closing the window stop the check, and an answer that comes back after Cancel is let go. A wrong password asks again; one that opens some files and not the rest makes Extract ask for another (up to eight), and a file that comes out garbled with a password given (a bad CRC or a failed decompression) counts as a wrong password. As a wrong password can pass a file's check and garble it again on every try, a garbled file then comes out in a bsdtar run of its own with only the next password typed (and again with the one after, should that one not open it), the rest of the zip in a run that leaves it out; the runs share the extraction's CPU limit and write bound. A password is held only in memory, wiped when dropped: a window keeps the one that opened a zip until the window closes or the zip changes, and Extract's go no further than its job. bsdtar reads the passwords as lines written, before it starts, into a pipe that is its stdin, so none is on its command line, in its environment or in a log. Until bsdtar reads them they wait in the pipe, where another process of the same user may read them through `/proc/PID/fd/0`, as it could read the window's memory. The pipe reads without blocking and bsdtar holds its write end, so an ask past the last password makes bsdtar fail at once instead of reading an empty one forever. Opening a file copies only the first entry of that exact name (`bsdtar -xqO`, every byte of the name escaped) into a fresh private folder: no overwrites or links followed, refused unless it is the listed size and within 90% of free space. The copy is read-only. A copy that would run as a program (an executable or script by its first bytes, or a launcher, script or Windows program by its type or suffix, such as `.desktop`, `.sh`, `.py`, `.exe`, `.msi`, `.bat`, `.cmd`, `.vbs`, `.lnk`, `.jar` and AppImage) is deleted unopened, and a box says to extract the folder first. Copy, Copy To Folder... and a drag out of a compressed folder copy the picked files and folders the same way, one `bsdtar -xqO` per 128 files in archive order (a name listed twice in a run of its own), its output split by their listed sizes and refused unless they add up exactly, that Cancel and Pause reach mid-file, into a fresh private folder in the same cache (each file and folder with its listed date and its listed mode under the umask, a file always readable and a folder always open to the user; named only by the listing as the folder shows it: each name keeps its first listing), one Copy or Copy To Folder... at a time per window. One is refused past 90% of free space (twice its size when Copy To Folder... goes to the same file system), 1,000,000 entries or a path longer than the system takes; only then do the copies go into the folder picked, through the ordinary copy and its replace prompts. A private folder is held, by a lock on it, by each thing using its copies (the copy filling it, the clipboard or drag offering them, and each paste reading them, in any Explorer window or for the desktop), and is removed when the last of them lets go: Copy's when the window puts something else on the clipboard and no paste still reads it. One whose holders all died goes at the next copy or open a minute later. The locks hold within one machine: with a home shared over NFS by two machines logged in at once, a copy-out on one can sweep the other's held folders once they are a minute old. A drag offers only Copy and no portal key, and copies out at most 1 GiB (more gives a box naming Copy To Folder... and Extract All...). Its entries start coming out as it starts, without a progress dialog; each read of the drag, before or at the drop, waits until they are out (a Reprise target for up to 5 minutes), and a drag that ends without a drop stops the copy and lets go of it. The copies a drop took are handed over to its target, which may read them at any later time (a mail attachment when it is sent): nothing removes them before the sweep a day after the hand-over. A window that closes hands its clipboard's copies over the same way, as the clipboard history may paste them. Extract writes no file past the listing's total size, and stops when bsdtar has written 1 MiB more than that (its write count in `/proc`, which also counts what an outside decompressor writes into it, so a libarchive that hands a format to one reads as writing twice its listing). Where that count cannot be read, it measures each entry bsdtar reports as it lands (no link followed, each file once, in any folder bsdtar may write into) and stops past the listing. When the count goes mid-run, it starts from what has landed in the folders it may list and look into (bsdtar sets a folder's mode only as it closes the archive) and keeps reading the count in case it comes back. Any extraction whose files hold more than the listing once bsdtar ends is refused and removed. Extract runs under the same 2 GiB memory limit, so an archive packed with a larger dictionary lists but does not extract.
- **Writing into zips.** Saving a file opened from a zip compressed folder (Notepad, Paint), dropping or pasting files onto a zip or into a compressed folder of one, and New's folder, text document or compressed folder made there, rewrite the zip whole on a background job with a progress dialog, Pause and Cancel; tar and 7z archives are never written. The zip is opened once without following a link and must be a regular file of the user's that the user may write (a read-only zip gets a box), start as a zip does and flag no encrypted entry. A save is refused past 256 MiB, checked on the zip before it is read and again on the files it holds. A chain of bsdtar children, under the limits above, reads it through that open file less the entries replaced (each pattern anchored, every byte of the name escaped), adds the new files by NUL-ended names from a list (so no name reads as an option or an archive to read; files going into a folder of the zip are read through a link to their folder that the job makes at that path in its private folder, and are refused below a file, link or device the zip holds; New's item is named past what that folder holds when the job runs, and is refused rather than replacing an entry the zip holds by then), and writes the zip into a temp file beside it, created without following a link and given the zip's xattrs and ACLs, its group where the user belongs to it (else no group permissions and no access ACL), and its mode; the last child writes no more than the files' bytes plus room for headers. Delete and Rename on a compressed folder's entries rewrite the zip the same way: Delete leaves out every entry at or below each item picked, and is refused for a zip with other hard links (they would keep what was deleted) or an item holding a link or special file; Rename changes the names by bsdtar `-s` rules with every special character of the name escaped, is refused for a name with a slash, `.` or `..` or one that folder holds (links and special files included) and for an item holding a link, and the temp file must hold each renamed entry with its CRC-32, size and mode. A Delete that Undo can take back first copies what it takes out into a zip of its own under `~/.cache/reprise/zip-undo` (a private folder, the file 0600), through one bsdtar child reading the zip's open file whose rules keep those entries alone, and the copy must hold exactly them by its central directory and listing (names with a leading `./` included), else the Delete deletes nothing and its box asks again, saying it cannot be undone; Undo adds the copy's entries back only while the zip is the file the Delete left (by device, inode, size and modification time, so a zip made later on a freed inode is another file), or the file a later write of that one (recorded in the history, or a save) left in its turn, the copy holds what was recorded, and nothing in the zip took their place or lies on the way to it as a file or link, then removes the copy. Copies live in a folder of their undo history's own, named after the machine (its machine id, else its host name) and the history's path, so two machines sharing a home never touch each other's; the history names a copy only by its file name there. A copy holds the deleted contents as long as its history entry: an Undo refused for now keeps both, and the copy is removed once Undo puts its entries back, the history drops the entry (a clear or the 100-entry cap), or a new session starts while no other Reprise session of the user runs; a copy an Undo or Delete holds locked is left then, and one a crash orphaned goes at the next session start. A copy no entry can own (the history took no push within 30 seconds, or its Undo can never land because the zip is gone from a folder still there on the same device, another file took its place or the copy changed; a zip on a drive unplugged or a share unmounted keeps its Undo) is moved beside the zip as `<name> deleted items.zip`, mode 0600, and the box names it. The copies of one history take at most 2 GiB together, past which a Delete cannot be undone. A saved file keeps the mode of the entry it replaces, plus owner read and write. A file over a folder the zip holds, or a folder over a file, is refused as a copy refuses it, and of items sharing a name only the first goes in. The added files are walked without following links, up to 1,000,000 entries all told, and the whole must fit within 90% of the free space beside the zip. The temp file is listed and must hold exactly the old entries kept plus the files added, by path, kind and size, and replaces the zip only while the zip is the same file it was when read: the two are swapped in one step (`RENAME_EXCHANGE`) and swapped back when what came out is not that file, or, on a file system that cannot swap, renamed over it right after a last check. Each write holds the zip it opened by an exclusive `flock` from its open to its end, taken on a second descriptor open to write (NFS and CIFS grant an exclusive lock only to one), so two writes into one zip (a paste in one window and a password in another) run one after the other: the second says it waits, then reads what the first left, except a save, which is refused once the zip it came out of was replaced. On a file system that refuses the lock the writes go on unheld, and the swap's check still refuses one over a zip changed meanwhile. Should the swap back fail, the zip keeps the write and the file put in its place is kept beside it under a free name, which the box gives. Hard links to the zip, and the zip's and its entries' comments and extra fields, do not carry over. A failure, Cancel or the deadline (twice the CPU limit of the children of each pass over the zip, given afresh to each: the listing, the check of a password job's old password, and the rewrite; counting only time the job is not paused; a passed deadline shows its own box) removes the temp file and leaves the zip untouched; a program quitting mid-save waits up to 3 seconds for that, and while a save runs no window of its program takes input. A crash leaves the temp file hidden beside the zip as `.<name>.<tag>.zipwrite`, locked while a job writes it; the next write into a zip in that folder removes the user's temp files of zips there that no job holds and nothing wrote to for that write's deadline. The hold is a `flock`: on a share mounted without locking (NFS `nolock`) it holds only on one machine, so a job paused that long on another machine loses its temp file and fails, the zip untouched. The saved file, New's item and the lists bsdtar reads are written into a private folder in the cache, removed when the write ends; the read-only copy the file was opened from is then written again, so it holds what the zip holds. Add a Password... on a zip rewrites it the same way, with the same checks, temp file and rename, through one bsdtar child that reads the zip through that open file and writes every file again encrypted with AES-256 (the zip AES format, which bsdtar writes wherever libarchive is built with a crypto library; it never falls back to the broken traditional zip encryption). The box asks for the password twice and refuses two that differ before anything is written; Cancel and closing the box wipe both fields. The password reaches bsdtar as a line in a pipe on its stdin, as Extract's do, and is held only in wiped memory until the job ends. A zip already flagging an encrypted entry is refused, as is one holding no file with anything in it (libarchive leaves folders and empty files unencrypted), one holding a link or special file (whose target bsdtar would write unencrypted), and one with other hard links to it (they would keep the old file); these are read off the zip, opened as the job opens it, and its central directory before the box asks for a password, and again by the job. A folder window reads up to the first 64 KiB of each writable zip's central directory to offer Add a Password... or Remove Password... and Change Password.... Besides holding exactly the old entries, the temp file must flag every entry with bytes as encrypted with AES and open with the password before it replaces the zip. Remove Password... and Change Password... on a zip flagging an encrypted entry rewrite it the same way through one bsdtar child that reads it with the old password and writes every file again plain, or encrypted with AES-256 with the new password; both passwords reach it in that pipe, the old one first, as it asks for them. The old password is checked on a job while its box stays up (a wrong one is refused there and asked again), and once more by the job, which then has bsdtar extract every file to nowhere with it, each one's CRC or authentication code checked, before the temp file is made, so a wrong one, or one that opens only some of the files, writes nothing; only an encrypted file with something in it can vouch for a password (a link's target comes out as held whatever the password, and an empty file has nothing to check), so a zip with no such file is refused before any box. Cancel or closing the box stops the check under way, and an answer the box no longer waits for is let go. Change asks for the new password twice, as Add a Password... does, holding the old one in wiped memory meanwhile, and is refused for a zip with no file with anything in it or whose files with bytes are not all encrypted. Both are refused for a zip holding a link or special file (libarchive writes a link's target as the zip holds it, never decrypted, so another tool's encrypted target would come out as its ciphertext) and for a zip with other hard links to it, checked again just before the rename. The rewriting child must also decrypt every encrypted entry with the old password, or the job fails. Removing leaves a temp file that must flag no encrypted entry, changing one that must flag every entry with bytes as encrypted with AES and open with the new password, before it replaces the zip. Cancel, a failure or the deadline (which allows for the key derivation of every entry read and written) removes the temp file, the zip left byte for byte as it was. Removing a password leaves what it covered readable in every copy of the zip from then on; changing one leaves copies made before readable with the old password, and the old file's blocks are freed, not wiped. The entries' names, sizes and dates stay readable without the password, since zip encryption covers only their contents. Copies made before the password was added stay as they were: read-only copies of files opened from it under `~/.cache/reprise/archives`, the folders Copy and drags copied out into, and any other copy of the zip. The old file's blocks on the disk are freed, not wiped. The zip AES format derives its key with only 1000 rounds of PBKDF2, so a short password can be guessed offline; use a long one.
- **Network shares and disk images.** `gio mount` receives addresses after `--` and passwords on stdin (Secret Service stores remembered passwords over the `plain` session bus). Opening `.iso` or `.img` prompts and mounts read-only.
- **Folder icons and pictures.** A folder's `.directory` (`Icon=`, `X-Reprise-Picture=`) comes with the folder, so it can name a file anywhere, absolute or relative; a relative picture with `..` is ignored. The picture is read only when it is a regular file (never opened as a FIFO or device), within a 3 s deadline and a size cap (a program leaves at most four reads it gave up on blocked per mount, found by the path's name in the mount table, and sixteen in all, then skips that mount's pictures, or all, until one returns), decoded as a thumbnail is, and shown only to whoever views the folder: nothing is written where the folder's author can read it. The compositor never opens a picture for the desktop: the thumbnail helper (`reprise-explorer --thumbnailer`) reads and decodes it, and a helper that takes over 10 s on one picture is killed and the folder keeps its icon. A `.directory` is rewritten through a temp file with its read and write bits alone, never through a link.
- **Thumbnailers and image codecs.** External `.thumbnailer` processes and JPEG XL/AVIF thumbnails run inside `bubblewrap` (isolated namespaces, read-only `/usr` and input, no home/bus/display, memory and time caps). All JPEG XL (`jxl-rs`) and AVIF (`rav1d`) decoding runs in `reprise-decode` and JPEG XL screenshot encoding in `reprise-encode`, both confined with `no_new_privs`, memory/CPU/timeout limits, Landlock and seccomp (encoding falls back to PNG on failure).
- **App scopes and session exit.** Launched apps run in `app-reprise-<app id>-<n>.scope` for tracking and cleanup, not confinement. `[session] end_processes = true` stops those scopes on Log Off (leaving user services and SSH logins running).
- **Services.** Task Manager starts, stops and restarts a system service only through the system manager's own polkit check (`org.freedesktop.systemd1.manage-units`), never `pkexec` or `sudo`, and never enables a system unit file. Its buttons grey when polkit refuses the action without a unit named, so a rule that allows only some units greys them for every system service. User services go to the user manager. A service's log is `journalctl --unit=NAME` (`--user-unit=` for a user service), the name checked against systemd's unit name characters so it is no option or pattern.
- **Accounts, network and time zone.** User Accounts always requires a password (expiring via `chage -d 0` when requested) and enrolls fingerprints only for the current user. Network secrets save in `/etc/NetworkManager/system-connections`. `/usr/share/polkit-1/rules.d/50-reprise-timezone.rules` allows passwordless `org.freedesktop.timedate1.set-timezone` for local active `wheel`/`sudo`/`admin` users.
- **Bluetooth and Thunderbolt.** Unsolicited pairing prompts, OBEX file receive prompts (off by default, paired devices only, safe filenames in Downloads), Thunderbolt authorizations (`boltd` + polkit) and package install sheets (`PackageKit`, Flatpak or `pkexec pacman -U` on a private file copy) all require explicit consent gated like consent prompts.

## Out of scope and known gaps

- **Shared Xwayland.** All X11 apps and X11-enabled Flatpaks share one server ([X11 programs](#x11-programs)).
- **Level meters light the microphone indicator.** Meter streams are indistinguishable from recorders.
- **No allow-list for privileged globals.** Unsandboxed apps are fully trusted ([The Wayland socket](#the-wayland-socket)).
- **No clipboard portal.** Sandboxed apps get the clipboard only on focus or via `[clipboard] trusted_apps`.
- **X11 clipboard exposure.** X11 apps can read X11 copies and replace the clipboard ([flatpak-clipboard.md](flatpak-clipboard.md#copy-buttons)).
- **Background session polkit grants.** Background sessions receive `allow_inactive` grants ([Accepted risks](#accepted-risks)).
- **Idle inhibitors block idle lock.** Any app (including sandboxed ones) can defer `[idle] lock_after` while unlocked.
- **The secret agent asks for Wi-Fi keys, 802.1X passwords and WireGuard keys.** Each session runs `reprise-netagent`, a NetworkManager secret agent that asks for a WPA, SAE or WEP key, a LEAP password, an 802.1X password or private key password, or a WireGuard private or preshared key in a box. It keeps a key in the keyring only when the profile's flags leave it to the agent, never logs one, and never passes one on a command line or in the environment. A box takes the keyboard as it opens only when the network program of the same session is joining that network; a box for a join started elsewhere (`nmcli`, a reconnect) opens behind the focused window, and only in the session in front of its seat. A box opens only while someone sees the session unlocked, as its compositor reports on the session bus (`reprise.View`, owned by the compositor's own process): this computer's screen, or the Remote Desktop clients of [lock mode](#lock-mode) or a [background session](#background-sessions), where the box shows on the clients' screens. A disconnected session or a locked screen gets none, and the box closes when the screen it is on locks or its last client leaves. VPN secrets go to the next agent, such as nm-applet, or use `nmcli --ask connection up`.
- **Same-user code.** Unsandboxed code running as your user can ptrace, preload or claim D-Bus names. Defending against same-user code is out of scope.

## Reporting

Report vulnerabilities privately as described in [SECURITY.md](../SECURITY.md).
