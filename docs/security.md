# Security model

Reprise's trust boundaries define what programs in your session can and cannot do. Report boundary breaks privately ([Reporting](#reporting)).

## The Wayland socket

The trust boundary is the Wayland socket in `$XDG_RUNTIME_DIR`. A program outside a sandbox runs as your user and already reaches your files and your keyring. Reprise gives it every Wayland global, without an allow-list ([protocols.md](protocols.md)). With them it can:

- **Input method** (`zwp_input_method_manager_v2`): read and type text in the focused field.
- **Virtual input** (`zwp_virtual_keyboard_manager_v1`, `zwlr_virtual_pointer_manager_v1`): press keys, shortcuts too, and move and click the pointer. Its keys are dropped at the lock screen and during an input capture.
- **Windows and desktops** (`zwlr_foreign_toplevel_manager_v1`, `ext_foreign_toplevel_list_v1`, `ext_workspace_manager_v1`): list and control windows and switch desktops.
- **Layer shell** (`zwlr_layer_shell_v1`): put surfaces above or below windows and take the keyboard.
- **Data control** (`ext_data_control_manager_v1`, `zwlr_data_control_manager_v1`): read and replace the clipboard and the primary selection at any time.
- **Screen capture** (`zwlr_screencopy_manager_v1`, `ext_image_copy_capture_manager_v1`): capture screens or windows without a prompt.
- **Session lock** (`ext_session_lock_manager_v1`): lock the screen ([The lock screen](#the-lock-screen)).
- **Idle notifications** (`ext_idle_notifier_v1`): learn when you stop and resume using the computer, with at most 16 notifications a client.
- **Outputs and gamma** (`zwlr_output_manager_v1`, `zwlr_output_power_manager_v1`, `zwlr_gamma_control_manager_v1`, `reprise_output_trial_manager_v1`): change the screens' layout, power and gamma. A trial reverts after at most 60 s, and nobody can save display changes meanwhile.
- **Own windows** (`reprise_window_v1`): never another program's. It can keep a window above others but below [consent prompts](#consent-prompts), and leave the icon and title off its caption, while the taskbar and Alt+Tab still name it. It can ask that a finger held on its own window right-clicks there, but not in a prompt. It can register up to 32 arguments to be started with when the session is restored. It hears where its tool windows sit relative to the window that owns them, if that is its own too, but never their place on the screen. It also hears that a window got the keyboard back from the clipboard history or the emoji panel, and when a finger presses it.
- **Focus** (`reprise_focus_v1`): say where the focused control sits in its own window while the magnifier follows the focus. It hears only whether to say so. For a program that does not, Reprise may then ask over the accessibility bus. It takes an answer only from the program whose window has the keyboard, and only within half a second.

You see a capture:

- An active one shows the red border (`[privacy] capture_border`), and repeated stills light the screen-sharing dot. What covers a window covers its border too, and the dot stays. A cast through the portal counts as active from the start of its session, before the first frame.
- The Remote Desktop server hides the border, unless `[remote_desktop] capture_border` is set.
- The Stop row of a share or a remote control stays in the dot's menu for 5 s after it ends, and an open menu stays as long. So a program that starts and ends one quickly cannot escape the click.

Limits for every client:

- A request can name only objects of its own connection. Reprise ends a connection that names another.
- A process holds at most 256 connections. A sandboxed app holds at most 256 across all its processes and instances. Reprise closes any more at once.
- Many new connections at once, or running out of file descriptors, do not stop the desktop.

### Sandboxed programs

A client counts as sandboxed when it connects through `wp_security_context_manager_v1`, sees `/.flatpak-info`, runs in an `app-flatpak-*.scope`, or runs in a strict or devmode snap (`snap.*` AppArmor profile or scope). So does one that exits before Reprise has looked at it. A classic snap counts as a host program.

Sandboxed clients see none of the globals above, nor `wp_security_context_manager_v1` (`PRIVILEGED_GLOBALS` in [`src/sandbox.rs`](../src/sandbox.rs)). They use the portal, with consent prompts, for screen sharing, screenshots, remote control and input capture. `[clipboard] trusted_apps` gives the Flatpak app IDs it lists the two data control globals and nothing else ([flatpak-clipboard.md](flatpak-clipboard.md)).

**Their own windows.** They can drag a window out of another (`xdg_toplevel_drag_manager_v1`) and group windows into tabs (`reprise_tabs_v1`), with their own windows only. A window that joins a group showing another program's tab goes behind that tab and gets no keyboard, unless it opens with the keyboard. One that has the keyboard already cannot join such a group.

The app ID that a sandboxed window states gives it an entry's name and icon, a pin or a task button only when its own Flatpak or snap installed that entry. Else the window goes by its Flatpak app ID or snap name. The title and the picture that a program sends itself are its own choice.

**D-Bus.** These refuse sandboxed callers with `AccessDenied`: `org.reprise.Tray`, a Reprise app's `org.freedesktop.Application`, Explorer's `org.freedesktop.FileManager1`, Scheduled Tasks' `org.reprise.FailedTasks`, and the portal's `org.reprise.Grants` and `org.reprise.SavedPdf`. `org.reprise.RemoteDesktop` refuses their calls and hides its clients and the last refused client from them. Anyone can read its address and port, the certificate's fingerprint, the encoders, the viewer's monitor layout and whether the desktop is locked.

Every key of the Settings portal is open to them, Reprise's look too (`org.reprise.appearance`). It holds only the settings a program draws by, nothing else of `config.toml`, and names a font file without its folder.

A sandboxed app that owns the bus name of a Reprise program gets nothing meant for it:

- A Reprise app starts on its own then, and hands its request only to an unsandboxed owner of the name.
- `reprise-polkit` goes on serving polkit, and Reprise programs reach it only through an unsandboxed holder of its name.
- Reprise programs call `org.reprise.Tray` only on the compositor they are connected to, and not when that one runs in a sandbox.
- Reprise's portal clients take replies only from the owner of `org.freedesktop.portal.Desktop`.

**Files they drag or copy.** Their file lists work only through the document portal (`$XDG_RUNTIME_DIR/doc`, or `/run/flatpak/doc` as a Flatpak app sees it):

- Each entry must be a file or folder inside one document that the portal lends to that very program. The portal's root, a document itself and the views in `doc/by-app` are refused. So is a list whose program is not known for sure, as with X11.
- Reprise marks the list as sandboxed (`application/x-reprise-sandboxed`, with the app ID beside it), so its programs copy the files and never move them. It takes off such a mark that a program sets itself.
- A copy follows no link on the way to a file and refuses a link inside a copied folder. Opening such a file, printing it and saving it follow no link either, and a save makes no missing folder.
- Files behind a portal key (`application/vnd.portal.filetransfer`) keep their own paths, which the program can change later. A paste, a drop and the copy open them only while no link lies on the path and none took the file's place. A link inside such a folder is copied as a link and not read.
- Files that go into a zip are first copied by these rules, and `bsdtar` reads only the copy.
- A link above your home folder (`/home` to `/var/home`) is followed.

**Links they drop.** The desktop, the taskbar and the Start menu refuse a link that names a file. A Reprise app's window takes it only when every entry is a file in a document lent to that program, with no link on its path. A Reprise app treats a drag as its own only when it carries the mark of that one drag and no sandbox mark.

**Session restore.** It keeps a sandboxed program's window only under the desktop entry of the program's own Flatpak app ID or snap name (`<snap>_<app>`). It leaves out every other sandboxed window, and an X11 window whose process Reprise cannot place ([X11 programs](#x11-programs)).

**Reprise's own portal.** Only `reprise-portal` in `/usr/bin` or `/usr/local/bin` sees `reprise_input_v1`. It skips the consent prompt for two programs from those folders:

- `reprise-rdp`, run by the enabled `app-org.reprise.RemoteDesktop.service` or by `reprise-rdp-handover.service`.
- `reprise-record`, for one start within 10 s of your key or click, or of the portal's own start if it was not running yet. If you picked a window, Reprise names that window to the portal, and the recorder gets its picture and no other, whatever it asks for. An X11 menu or splash counts as an area: the recorder gets the screens and cuts the area out.

## X11 programs

All X11 programs, Flatpaks with X11 access too, share one Xwayland server, and nothing isolates them from each other. Any of them can read the keys and pixels of other X11 windows, grab the pointer, inject XTEST input and read an X11 copy until it is cleared. Wayland programs are isolated from them.

- **Access.** Xwayland wants the random cookie in `$XDG_RUNTIME_DIR/xauth_reprise-<n>` (`0600`, `XAUTHORITY`). A Flatpak without X11 access does not get it.
- **The display.** Reprise holds the display's lock file and sockets from login to the end of the session, so `DISPLAY` never names another server. When X11 programs cannot run, it stays held and refuses connections.
- **A busy server.** Any X11 program can keep the X server from answering Reprise. Once Reprise has waited 10 seconds, in one wait or in several of at least a second close together, it ends the server and shows a notice. That closes every X11 program. Wayland programs go on, and the next X11 program starts a new server. An X11 program that sends too fast is held back, and the other X11 programs wait with it. Of the messages and property changes that X11 programs send to Reprise, such as a request for a tray icon, at most 64 wait, and the rest are dropped.
- **Cut-out windows.** Reprise shows an X11 window only inside its visible shape, and a click beside it goes to what lies below. A shape of more than 8192 rectangles, or more than 16 million pixels large, does not count: the window shows whole. After eight shapes with too many rectangles Reprise reads no shape until the X server starts again, and every window that opens or changes its shape shows whole.
- **Processes.** Reprise takes a window's process from Xwayland's own connection data, never from `_NET_WM_PID`. Ending an `ssh -X` window disconnects it and leaves the local `ssh` alone.
- **Always on top.** A program may keep its own window on top (`_NET_WM_STATE_ABOVE`), but not a sandboxed one or one whose process Reprise cannot place, unless its window names one that is on top as its owner. A dock is on top by itself. The window gets no keyboard by that and stays under the lock, prompts, a full-screen window and a modal box you type into.

**Tray icons.** An X11 program can put an icon of the old kind (freedesktop System Tray) among those of the taskbar:

- It may show any picture, 16 to 64 pixels large. A program has at most 8 icons, all together 64.
- The icon gets your clicks and the place of the pointer at a click. A program that holds a click back also gets the pointer's way and the wheel until your next press, for a second at most. Reprise sends it no keys, and no click while the desktop is locked.
- A sandboxed program's icon carries its app's name. Accepted: a sandboxed program with X11 access can draw on the icon of another X11 program, or have another one's window shown as an icon.
- Accepted: another X11 program could take a click that you make on an icon. X11 programs can click in each other's windows anyway.

**The clipboard.** X11 programs can read and set the clipboard and the primary selection of Wayland programs only while an X11 window has the focus and the desktop is unlocked. They always hear the types of a copy, since a clipboard manager puts an older copy into a clipboard that it takes for empty. While an X11 window has the focus:

- Every X11 program can read them, not only the focused one, and also what was copied before.
- One that asked too early hears of the copy again, so a clipboard manager may read it then.
- A copy with a [mark of a secret](#the-clipboard-history) is not announced again. A program that asks for it in its own name gets it only as the program of the focused window, while your last press or key went into an X11 window. One that pastes through another process (Wine, `xclip`) gets nothing.
- Accepted: a hostile X11 program can ask in the name of the focused window, also when you paste nothing.
- They are also offered a copied PNG as a BMP, for Wine programs. When a program that may read the copy asks for it, Reprise decodes the PNG in its own process, up to 256 MiB of pixels, as for a paste on the desktop.

A copy refused by this rule stays among the X11 programs. If a Wayland program could still paste an earlier X11 copy, that copy is emptied, because the refused one may be a password manager wiping it. The X11 program whose copy is on the clipboard may replace or wipe it without the focus while the desktop is unlocked, as Wine programs do when they close; all programs of one Wine prefix count as one. The new copy keeps the old one's sandbox mark. Another X11 program can pass for it by naming its window. A paste of an earlier X11 copy also reads nothing once another X11 program has taken the selection.

Another exception: a Flatpak app that runs on Wayland may set the clipboard through X11 while its Wayland window has the focus. It can read nothing that way and not touch the primary selection. The X11 owner must be in the same `app-flatpak-<P>-<n>.scope`. X11 programs can fake owner windows, so another one can still replace the clipboard in that time.

**Files and links.** An X11 drag starts only from a press in an X11 window. A copy or drag that offers files or links is marked as from a sandbox ([Sandboxed programs](#sandboxed-programs)). The mark comes off only when all of these hold, and Reprise checks again before it reads the files:

- Every X11 program connected is a host process that Reprise can place, and one of them made the copy.
- The program of the focused window is not sandboxed, or the copy renews an unmarked one without the focus.

Reprise cannot place a program that has exited, one in a pid namespace of its own, such as in a firejail sandbox, or one without a pid. So a host program's files are held to the sandbox rules while an X11 Flatpak or snap runs, while such a program runs, and while a client that outlived its process (`xclip` without `-quiet`) is connected. A copy marked then stays marked after that program quits: copy it again.

- No answer within 5 s, or more than 64 questions waiting, leaves the mark on and refuses the read.
- A drag or copy that fails the second check is offered again with the mark, and none of its files are read.
- Text alone follows only the focus rule.
- Accepted: a program that connects between the last check and the transfer is not seen, and a pid that a host process has reused counts as that process.

## The clipboard history

`[clipboard] history` stores the last 25 copies in memory only until session exit. Copies marked as secret (password managers, `wl-copy --sensitive`, private browsing) are excluded and cleared when their app exits. Nothing is recorded while locked. The marks are types of the copy:

- `x-kde-passwordManagerHint`, unless its value is `public`.
- `CanIncludeInClipboardHistory`, unless its value is the number 1.
- `ExcludeClipboardContentFromMonitorProcessing` and `Clipboard Viewer Ignore`, whatever the value.

Programs that run in Wine set the last three, which Wine's own Wayland driver does not pass on. An empty or unknown value counts as secret. Only the history reads the value: for X11 programs, Remote Desktop and RemoteDesktop sessions each mark counts by itself.

No program can read the history directly. Compositor memory is not locked against swap or core dumps, nor is that of the other programs that take a password: `reprise-rdp`, `reprise-drives`, `reprise-portal`, Explorer, Document Viewer, Network Connections and any program whose Open or Save box connects to a network share.

A crash leaves no core dump, and so no backtrace in `coredumpctl`, of the password check behind the lock screen and Remote Desktop, `reprise-polkit`, `reprise-netagent`, User Accounts, `reprise-login` and `reprise-login-rdp`. Accepted: a `core` line in `limits.conf` can bring the dump back.

## The lock screen

Any `ext-session-lock-v1` client can lock the session; Reprise's own lock screen uses the same protocol. While the session is locked:

- Windows get no input, and keys from virtual keyboards are dropped.
- Only the keys for power, sleep, media (not Wi-Fi), VT switch, layout switch, the screen reader and the magnifier's zoom work.
- An app's RemoteDesktop session cannot type into the lock screen, press hardware or VT keys, or release a key it does not hold. Reprise's own RDP server can unlock through the remote viewer.
- AT-SPI shows only the lock screen, with passwords as bullets, and a reader's actions are refused.

If a locker that `[power] locker` starts, or any other client that locks, crashes, or gives up before the screen is locked, the session stays locked and Reprise shows its own lock screen.

The built-in lock screen accepts only the session user. It asks the PAM service `reprise` (`/etc/pam.d/reprise`, else `login`), runs `auth` only and gives up after 90 s. With `/etc/pam.d/reprise-fingerprint` it takes fingerprints too. A PAM module's messages show at once and can never pass for its verdict. Password buffers are zeroed.

PAM alone slows down local guesses: `pam_unix` waits 2 s after a failure, and distros like Arch add `pam_faillock`. Ubuntu's `.deb` only refuses an account that `common-auth` locked ([install](install.md#install-on-ubuntu-2604)). Remote viewers have their own throttle ([Lock mode](#lock-mode)).

The lock screen offers Restart and Turn Off only under `reprise-login`, while no other session runs and `autologin_user` is unset. They ask once more when a program reports unsaved work, without naming it. If PAM breaks, switch to another VT and run `loginctl unlock-session`.

## Login manager

`reprise-login` ([install.md](install.md#use-the-login-manager)) splits its work into five parts:

- **Daemon (`reprise-login.service`).** Runs as root and opens no network socket except for [remote logins](#remote-logins). It decodes no picture. Its unit has no systemd sandboxing, because user sessions descend from it. Restarting it leaves running sessions alive.
- **PAM workers.** One root worker per login runs PAM from authentication to the session's end and drops its privileges for the session. The session id it reports counts only when logind lists that session as the worker's user on its VT. When the password had to be changed, the worker hands the new one to the user's keyring daemon once the session is open. The PAM service for that, `reprise-login-keyring`, checks it with `pam_unix` alone, and its answer lets nobody in.
- **Login screen.** Runs on VT 1 as `reprise-greeter`, an account with no password and no login shell, with `no_new_privs` and no Wayland socket. `Super+Alt+S` and the Ease of Access button start `/usr/bin/orca` as a sandboxed Wayland client.
- **Sessions.** Run as each user through their login shell, with PAM's environment.
- **Settings helper (`reprise-login-settings`).** Runs as root through `pkexec` on each save (polkit action `org.reprise.login.configure`). The confined `reprise-decode` ([Programs and files](#programs-and-files)) decodes a new background as `nobody`, within 60 s. Root writes only the pixels it gets back, as a new PNG. A picture that does not decode changes nothing.

Every user can read three of the daemon's files:

- `/var/lib/reprise-login/background`, the login screen's picture.
- `/var/lib/reprise-login/pictures.toml`, which stock picture Blue shows for each account in `/etc/passwd`.
- `/run/reprise-login/displays.toml`, the login screen's modes, scales and places, with the make, model and serial number of the last console session's monitors. `/sys/class/drm` shows the same.

The daemon listens on two sockets in `/run/reprise-login`. A caller it refuses hears only that it is refused.

`greeter.sock` (`0660`, group `reprise-greeter`) takes one connection, from `reprise-greeter`. It can log in, turn off or restart, and switch the login screen's High Contrast, which changes only its look and at most once a second. For logins and administrator checks:

- PAM refuses root before it checks a password.
- A failure takes 2 s. After 3 failures for one account the next try waits 2 s, doubling up to 60 s, until that account's password passes.
- Every name that NSS resolves to an account counts toward that account. A name whose look-up fails or takes over 2 s counts as typed. A name over 256 bytes fails at once like a wrong password.
- A try cancelled after its password went out holds the next one until 3 s after its answer.

`session.sock` (`0666`) accepts only a logind session that the daemon knows, from that session's own UID. A session can:

- Report its interface and whether it starts with Num Lock on, and ask for Switch User.
- Report its monitors, at most once a second and beside that only with Switch User or as it ends. Only the console session's report is kept.
- Read the login screen's High Contrast switch, the only thing the daemon tells it.

A monitor report names at most 16 connectors, each once, in 1 to 32 of `A-Z a-z 0-9 . _ -`. Each has a scale of 1 to 4 and a mode that its monitor lists, from 800x600 either way round to 16384 pixels a side. A scale that leaves the login screen under 800x600 is kept as 1.

Password buffers are zeroed, and passwords never appear in debug output.

### Switching users

Losing the seat, through Switch User or a VT switch, locks the session. Logging in again as the same user checks the password and unlocks the running session. A session off its seat refuses logind's `Unlock` while it has no link to `reprise-login`. `/run/nologin` blocks logins and returns to a session.

Under a display manager such as SDDM or LightDM, Switch User locks the session before it asks for the login screen. SDDM unlocks a session when its user logs in again, except one it logged on automatically.

While another session runs, Shut Down and Restart on the login screen need the password of an administrator (`wheel`, `sudo` or `admin`, never root). A wrong password and an account that is no administrator are refused alike, after 3 s. A right password that has expired is refused as expired, whatever the account, and is not changed there.

Classic's login screen lists no accounts. It takes an account's full name in place of the user name, for a login and for that administrator:

- Case and spaces at the ends do not matter. A user name always wins over a full name.
- Only accounts that the Blue and Glass login screens list have one, so with `show_users = false` none does.
- A full name stands for nobody when two accounts share it, or when it is another account's user name.
- The PAM check, the waits and the messages are the account's own. A wrong password reads the same for a full name, a user name and an unknown name, and what was typed is not logged.
- Where `pam_faillock` locks an account, its message tells that the account exists.

An account in the `audio` group keeps its access to sound devices in every session, so its stream can hold the sound card after Switch User. Some installers, such as CachyOS's, add the first user to it. `sudo gpasswd -d USER audio` ends that from the next logon.

## Remote Desktop

`reprise-rdp` requires TLS and accepts only the session user. It offers no NLA (CredSSP), because PAM does not give out stored passwords. Under `reprise-login` it does not listen on the network ([Remote logins](#remote-logins)).

Without `reprise-login` it listens on all interfaces on its configured port. Another local user who binds that port first could intercept clients, unless they compare the certificate's SHA-256 fingerprint with the one in Settings > Remote Desktop. The key is in `$XDG_DATA_HOME/reprise/rdp/`, readable only by you.

The PAM service `reprise-rdp` checks passwords with `pam_unix` alone, within 30 s. It has no `pam_faillock`, so guesses from the network cannot lock the local login. A refusal comes 3 s after the check starts, so a wrong user name takes as long as a wrong password. Both count as failed logins, and the journal names the client's address.

- **Per IPv4 address or IPv6 `/64`.** After the fourth failure the next try waits 2 s, doubling up to 60 s. A success or 20 minutes clear this.
- **All addresses.** 10 failures in 10 minutes pause all logins for 10 minutes.
- **Time.** A client has 10 s for X.224 and the TLS ClientHello, then 60 s to log in. Running out of time counts as a failed login, unless the password was already checked or logins are paused.
- **Places.** At most `max_viewers` clients connect at once, and at most 2 per IPv4 address or IPv6 `/64` log in at once. With `second_client = "replace"` one more may log in before it replaces the others.

A connection refused because its address must wait or logins are paused closes before TLS. A connection that closes just before its time runs out counts nothing, so a few addresses can keep every place taken that way. This denial of service is accepted.

A client sees the screen only after it logged in and until it disconnects:

- With `laptop_screen = "show"` a client is disconnected when this computer switches to another login, so it never types into a desktop it cannot see.
- When the last client disconnects, the session locks, unless `[remote_desktop] lock_on_leave = false` ([remote-desktop.md](remote-desktop.md#disconnecting)).
- Any unsandboxed program can call `Disconnect` on `org.reprise.RemoteDesktop`, which drops the clients and locks the session.
- The shared clipboard carries text and images, only while the session is unlocked and never an item marked as a password.

### Lock mode

With `[remote_desktop] laptop_screen = "lock"`, the default unless `[power] locker` is set, Reprise locks the local monitors and gives the client virtual monitors in its own layout. Local input reaches only the local lock screen, and remote input reaches only the virtual monitors. logind sees the session as locked. Unlocking it locally ends lock mode, cuts remote input, brings the windows back and disconnects the client.

- **Accessibility.** Of Reprise's own surfaces, AT-SPI shows only the local lock screen. Reprise passes no key typed on either side to a screen reader or its key monitor. Programs on the remote side still publish their own accessibility trees.
- **Capture.** Screenshots, the recorder, the colour picker and the portal take only the virtual monitors. An unsandboxed program can still capture a local monitor's lock screen, as it can any lock screen: account name and picture, clock, media controls, the client's address and the number of password characters typed.
- **The remote lock screen.** The virtual monitors lock on their own, with PAM's `reprise-rdp` service, no PAM delay, no fingerprint and no `pam_faillock`. All clients share one throttle: after the fourth failure the next try waits 2 s, doubling up to 60 s.

## Remote logins

`[remote_desktop] enabled = true` in `/etc/reprise/login.toml` ([configuration.md](configuration.md#remote-logins)) lets people log in from the network. `reprise-login` then adds two processes:

- **Front (`reprise-login-rdp.service`).** Runs as `reprise-login-rdp`, holds the TLS certificate and the NT hashes of the Remote Desktop passwords, talks to the client until the login is decided, and asks the daemon for every decision.
- **Hand-over server (`reprise-rdp --hand-over`).** Runs as each user behind `$XDG_RUNTIME_DIR/reprise-rdp/handover.sock` (`0600` in `0700`). It accepts connections only from root and only in a `reprise-login` session.

systemd binds the port at boot (`reprise-login-rdp.socket`), so no local user can take it while remote logins are on. In `/run/reprise-login`, `front.sock` accepts only `reprise-login-rdp`. `account.sock` (`0666`) lets each user manage only their own Remote Desktop password.

The front counts as untrusted. It sees no home folder and no device, gains no privileges and cannot open a network connection of its own: it has an empty network namespace, a seccomp filter against new IP sockets, `io_uring` and `MSG_FASTOPEN`, and Landlock TCP rules on Linux 6.7 and newer.

A compromised front cannot log in with an NT hash, because the daemon wants the password itself and hands the connection only to the user it checked. The front does hold the hash of every user with a Remote Desktop password. That hash is an unsalted MD4, and a short or guessable password behind it can be cracked offline in hours or less. Only a long random password resists that ([Remote Desktop password](#remote-desktop-password)).

### Checks

The daemon checks each login in this order:

1. The throttle, and at most 4 login checks at once.
2. The user name: `[a-z_][a-z0-9_.-]*`, at most 32 bytes, without its `DOMAIN\` or `@host`.
3. The account exists, is not root and is in `[remote_desktop] group` (default `reprise-remote`).
4. The password. With TLS, the PAM service `reprise-login-remote` checks it (`pam_unix`, no `pam_faillock`). With NLA, the daemon compares its NT hash in constant time and asks `reprise-login-remote-nla` about the account (UID 1000 or higher). PAM hears the client's address as `PAM_RHOST`.
5. A free session within `max_sessions`. An expired password reaches only a session that already runs.

A TLS refusal takes 3 s and does not tell the account's status. NLA refuses a wrong Remote Desktop password at once, always with the same error. A client has 10 s for X.224 and the TLS ClientHello, then 60 s to log in.

### Throttle

TLS failures, NLA failures at the front and wrong passwords after NLA are counted apart, each per IPv4 address or IPv6 `/64`. After the fourth failure the next try waits 2 s, doubling up to 60 s. A success or 20 minutes clear the count. 10 failures in 10 minutes pause all logins of that kind for 10 minutes. A failed account look-up counts for its address, not toward the pause. Restarting `reprise-login` clears the throttles.

Before login the front takes 32 connections in all, 2 per IPv4 address or IPv6 `/64` and 4 per IPv6 `/48`, and reads at most 256 KiB from each.

### Hand-over

After the daemon approves a login, the front hands it the connection with its TLS keys (TLS 1.2 or 1.3, AEAD suites only) and a recording of the handshake without the password. The daemon drops a connection from another address than the one it checked. It opens the user's `handover.sock` through no link and no mount, checks the owner, the permissions and who listens, and passes the connection on. Passwords and NT hashes never leave the front and the daemon.

The certificate is in `/var/lib/reprise-login-rdp/`, and Settings shows its fingerprint under Login Manager and Remote Desktop. For a new one, delete `cert.pem` and `key.pem` and run `sudo systemctl restart reprise-login-rdp`.

### Remote Desktop password

NLA needs a separate Remote Desktop password, which you set in User Accounts. It is stored as an unsalted MD4 NT hash in `/var/lib/reprise-login/remote-passwords` (`0600`, root). The daemon refuses:

- One under 12 characters, or one character repeated.
- One equal to your login password.
- Any of the 300 most common passwords of 12 or more characters, in upper or lower case.

Pick a long random one: the front holds the hashes, and a guessable password of 12 characters does not survive a cracked front. A password from when 8 characters were enough still works, and User Accounts warns about it until you change it.

- Setting or clearing it takes your login password, and only for your own account.
- It does not replace the login password, which still works over TLS.
- `passwd -l` does not disable it. Clear it, or take the user out of `reprise-remote`. An expired account is blocked either way.
- Clear it before you delete an account and make one with the same name and UID.
- A change of `/etc/group` counts at once. One in `systemd-homed`, `sssd`, LDAP or `nscd` needs `systemctl reload reprise-login`.

User Accounts puts an account into `reprise-remote` or takes it out through the `change` step of its root helper ([Accounts](#accounts)). That asks for an administrator's password each time, in a box that names the account. The helper:

- Takes no group name and never makes the group. Where `[remote_desktop] group` names another group, which may grant more than remote logins, the check box greys.
- Refuses an account with a uid outside 1000 to 59999, so root too, and a login not spelled as in `passwd`.
- Ends no session of an account it takes out.

### Background sessions

A remote login of a user without a session starts a locked one on the first free VT from 7 up, in [lock mode](#lock-mode). logind counts it as a local session on `seat0`. The lid and idle time never suspend the computer for it.

- `/usr/share/polkit-1/rules.d/50-reprise-login.rules` lets only the active console session switch VTs (`org.freedesktop.login1.chvt`), so a background session cannot.
- While a remote client is connected, `reprise-login` keeps the computer from sleeping.
- A disconnected background session is ended after `[remote_desktop] end_disconnected_after` minutes, a console session never.

### Accepted risks

- **User names.** NLA packets before a login can show whether a user name has a Remote Desktop password, never the password.
- **VT rule.** `50-reprise-login.rules` applies to the whole system, also under other display managers.
- **Old hashes.** A user's NT hash stays on the disk after they leave the group, until it is cleared. It also stays when the package is removed: only `apt purge` deletes the hashes and the server's key ([install.md](install.md#remove-the-package)).
- **`pam_faillock`.** On Arch, wrong passwords at `account.sock` or in an administrator box count toward it. A login cancelled or timed out at its first question does not, unless the fingerprint reader reported an error first. The `.deb` counts none ([install.md](install.md#install-on-ubuntu-2604)).
- **polkit.** A background session gets what polkit grants inactive sessions (`allow_inactive`), or active ones (`allow_active`) if the user is active elsewhere, such as over SSH.
- **Denial of service.** 10 failed logins pause remote logins for 10 minutes. Several addresses can keep every login place taken by reconnecting before each 70 s limit. Repeated failures grow the journal.
- **A user against the daemon.** A FUSE mount on `$XDG_RUNTIME_DIR` can stall that user's own hand-over, not other logins. A user's hand-over server can keep the computer from sleeping. It loses its link when it sends more than 1024 reports within 250 ms, and a lost link opens again at most 20 times a second.
- **A compromised front.** Its password guesses meet only the pause of all logins. The waits per address and `PAM_RHOST` use the address it claims, until it hands over the client's connection.
- **Refusals after the right password.** They can tell that it was right.
- **System accounts.** One in the remote group with a login shell can log in over TLS. NLA blocks a UID under 1000.
- **Time zone.** Any program of a local administrator can change it without a password ([Programs and files](#programs-and-files)).

## Keyboard shortcuts

A window can take over the desktop's shortcuts (`zwp_keyboard_shortcuts_inhibit_manager_v1`), and so does an X11 program that grabs the keyboard. A balloon tells you the first time a program does it, except for the box of Settings that waits for a new shortcut. Settings is known by its installed program file, outside any sandbox. For an X11 grab it comes after 2 seconds with no menu of the program open, at the latest after 30 seconds.

Reprise always keeps the keys for power, sleep, media and VT switch, its own open menus, and the shortcuts that leave the focus alone: lock, accessibility, keyboard layout, do not disturb, night light, screenshots, recording, colour picker and hardware switches.

`Super+Shift+Escape` gives you the shortcuts back while a program has them, or ends an InputCapture or Deskflow session. Then:

- No program takes the shortcuts again until you click or type into a window of another program that has the keyboard. The program you stopped, with any program it started, must wait after that until you click or type into one of its own windows.
- A new window, a window that only gets the keyboard, and input to Reprise or while the desktop is locked change nothing.
- All X11 programs count as one here, so moving between two of them does not end it.

### Screen reader keys

The keyboard monitor (`org.freedesktop.a11y.KeyboardMonitor` on the session bus) reports keys and serves only the connection that owns `org.gnome.Orca.KeyboardMonitor`, the name Orca takes. When the reader gives up the name or closes its connection, its watch and its grabs end. A sandboxed caller is refused even with that name. Accepted: any other process of yours can take the name while Orca does not hold it.

The monitor neither reports nor holds back a key:

- While the desktop is locked, and on the login screen.
- While a password prompt has the keyboard, except for commands in the administrator's password box (below). Those are Reprise's polkit and network prompts, the keyring's prompter, GnuPG's pinentry, `ksshaskpass`, the KDE wallet and the programs in `[focus] prompts`. A prompter is known by its installed program file.
- While a window has taken over the shortcuts, and during an input capture.

Nor does it report the release of a key pressed in one of those, even when the key comes up later.

In the administrator's password box (`reprise-polkit`) a key goes either to the reader or to the box, never to both. The reader gets only its own key, if you press it while the box has the keyboard, and the keys that you press while you hold it. Its own key is the one it asked for, Insert or Caps Lock, and is a plain key when you press it twice quickly. The reader's other grabs do nothing there, nor does its key when a program presses it through Reprise, such as an on-screen keyboard program or an app's RemoteDesktop session.

Accepted: a letter that you type there while you hold the reader's key is a command, so the reader hears it and the box does not get it. The same happens if a program that may use `/dev/uinput` holds that key down for you, as Reprise cannot tell its device from a keyboard.

In a password field of any other program the monitor does not report what you type, if the program marks the field as one over Wayland's text input protocol. A key that the reader has grabbed as a command goes to the reader there too, and never into the field. The mark comes from the program a moment after the field or its window gets the keyboard, so a letter typed at once is still reported. Accepted: where nothing marks the field, the monitor reports a password like any other text. Among these are X11 programs, terminals, programs that type through `GTK_IM_MODULE`, and GTK and Qt Quick fields that only hide their letters.

Nor does it report a letter typed into a box in which one of Reprise's own programs asks for a password ([Focus](#focus)), from the moment the box has the keyboard. This includes a plain field in it, such as a user name. Where the password field opens only later, as on another page of a sheet, it begins a moment after that.

Shift and AltGr are not reported there either, as they tell which letters are capitals. The accessibility registry, which any unsandboxed program can listen to, hears from Reprise's own password fields a dot for each letter and the other keys, but no letter, Shift or AltGr. Accepted: Caps Lock is told, so capitals typed with it can be known.

A reader can hold back only Insert, keypad Insert or Caps Lock as its own key, never Shift, Control, Alt or Super. It cannot take Shift or AltGr alone, the power and sleep keys, a VT switch, or the shortcuts that lock, log off, turn off, exit, open Task Manager or stop the screen reader. So a reader that hangs cannot hold the keyboard.

Typing never waits for the bus. Reprise drops presses when 256 are waiting, or when the accessibility registry leaves one unanswered for 5 seconds. A reader that hangs behind a working registry gets all the keys once it goes on.

## Focus

A new window opens behind the one you are in and flashes its task button, except in the cases below. Most of them need something you did just before. When the one in front closes, the keyboard goes back to one you used before, if any is left. A window that opened behind it from the same start that Reprise made through Wine, such as the program that an installer opens at its end, counts as used.

While the desktop is locked no window takes the keyboard. After the unlock the window in front has it again, or the newest one opened meanwhile that shares a Wayland connection, process, session or owner with it. If none had it at the lock, as in a remote session that has just started, the one that would have it without the lock gets it.

During Log Off, Restart and Turn Off, once you answered one program's question, the next program's question on this desktop comes in front. One in a window of its own comes first, and gets the keyboard only when the answered program's window closes. With none left, a program still open may be asking inside its window. The one you used last comes in front as the answered program closes, and as the list of open programs opens or gets the keyboard, but not over a program that stays open and keeps the keyboard. What comes in front so ignores clicks for its first half second.

A window that may ask inside gets no keyboard by itself. When it is next, keys go nowhere until you turn to a window, no such window is left, or you cancel, and a new window or late box opens as if it had them. The open list takes them, and also those of a program that closes, unless a question in a window of its own is next. `Enter` in it is Cancel. A program that still asks as you cancel gets the keyboard back, but no key for half a second: a second `Enter` could give up what it asks about.

This page uses two words for that:

- **A turn.** You turn when a press, touch, pen tap or key goes to another program than the last one did, or to Reprise itself: the taskbar, the tray, Start, Alt+Tab, a shortcut, a media, volume or screenshot key, a pen pad button, a window's frame, the on-screen keyboard, or a drop on the desktop or taskbar. Every press on the desktop, a switch of desktops and a pick in the overview are turns too. It is no turn when the keyboard falls back to a window because another one closed, when you use a dialog of `reprise-portal`, or when you move between two X11 programs, which share one connection. Remote Desktop's Caps Lock and Num Lock are no input.
- **A prompt.** This is a window of `reprise-portal` (its file and Open With choosers too), `reprise-polkit` or `reprise-drives`, a pairing request or file offer of `reprise-bluetooth`, a box for a secret of `reprise-netagent`, a box of a program in `[focus] prompts`, or a box in which one of Reprise's own programs asks for a password, until that is sent. A window tag marks these boxes, and Reprise reads it only from its own installed programs.

### When a new window gets the keyboard

- It has a trusted token ([Tokens and starts](#tokens-and-starts)).
- Reprise started its program within the last 30 s, also from Explorer, and you have not turned since. Typing into [a password box that may be for it](#tokens-and-starts) is no turn.
- You started its program within the last 30 s and it [already ran](#tokens-and-starts), and you have not pressed, tapped or typed anything since.
- It comes up for a [command that you typed](#tokens-and-starts) in the window in front.
- It shares a Wayland connection, process, session or owner with the focused window, or comes from a multiplexer pane in the focused terminal.
- It is a prompt from `reprise-portal`, `reprise-polkit`, `reprise-drives` or `reprise-bluetooth`, or `reprise-netagent`'s box for a connection you just started. It may be [for another program](#prompts-for-another-program), and [prompts wait for each other](#prompts-wait-for-each-other).
- It is the keyring's prompt or a listed program's password box ([Password prompts of other programs](#password-prompts-of-other-programs)).
- No window has the keyboard, and you did not press on the desktop last or open a name box there. After that the desktop keeps the keyboard until a window or panel takes it, you press in a window or another program's panel, or you switch desktops. A new window then needs one of the other cases.

Explorer marks what a file job puts up by itself, such as its progress. A window with this mark opens on top without the keyboard while you type into a field, in all of these cases. A question with it takes keys and clicks only once it has had the keyboard for 500 ms, and each key pressed in that time starts the wait again.

In six more cases a window follows one of its own program, as long as the keyboard has not moved on since and you have not turned:

- **Shown again.** Within 0.5 s a window that had the keyboard comes back after hiding, or its program makes the same main window again, but never a prompt: same app ID and title, or for X11 the same class and the same window or title. Typing on is no turn here, but a press anywhere is. Each window that left is replaced once.
- **The next box.** The program's window closed or hid while it had the keyboard, and the next one comes within 5 s, before any key, press or tap of yours. A splash or menu of an X11 program hands nothing on by closing. X11 programs of one start that Reprise made through Wine count as one program here, such as an installer and the program that it opens at its end. Those of two starts do not.
- **After a drop.** The program took your drop, and within 30 s, before any press, tap or key of yours, its next window comes or it asks to raise an open one. This holds for one window, not for a sticky note, nor for a drag from one X11 program onto another. X11 programs of one start that Reprise made through Wine count as one program here too.
- **After a click on an icon of Wine.** Wine draws the tray icons of all its programs in one process and does not say whose one is. So within 30 s of your click, before any press, tap or key of yours, the next window of a program in Wine comes, or it asks to raise an open one. This holds for one window. Both run outside a sandbox or in the same sandboxed app. Accepted: with two Wine folders in use, it can be a window of the other one.
- **After a pick in an X11 menu.** You pressed or tapped in a menu of an X11 program, or hit `Enter` in one that has the keyboard, and within 30 s, before any other press, tap or key of yours, the next window of that process comes, or it asks to raise an open one. This holds for one window. As Wine marks its menus as dialogs, any window past the window manager (override-redirect) that a press gives the keyboard counts as one.
- **After a close.** Reprise or another program asked it to close from outside its windows, such as with Task Manager's `End Task` or the taskbar, and its save box comes within 5 s. When several programs are ended at once, only the first box takes the keyboard. If another program sent the close, your next input counts as a turn wherever it goes.

A box that answers a close brings its minimized window or hidden tab up however late it comes, unless you are in another tab of the same group and have turned or 5 s have passed. Then, and while the desktop is locked, only the task button or tab asks for attention. After the 5 s such a box gets the keyboard only with a token, as the next box after one you answered, or while no window has it.

Any unsandboxed program can focus any window through `ActivateWindow` on `org.reprise.Tray`, except over a prompt, and close any through `CloseWindow` or `EndTaskWindow`.

### Password prompts of other programs

**The keyring.** Each window of `gcr-prompter`, which asks for the keyring's password, opens in front with the keyboard, whichever program asked and whatever you type into, except [another prompt](#prompts-wait-for-each-other). Otherwise a browser that waits for it after an automatic log on would cover it.

- What you type at that moment can land in the box, past its first half second (below).
- The prompt names no caller, so Reprise cannot tell whose it is. Any program that may ask the keyring to unlock can bring it up again and again: unsandboxed code of yours, or a sandboxed app with access to the Secret Service or the Secret portal. What you type goes only to the keyring.
- A program that may call `org.gnome.keyring.SystemPrompter` on the session bus can have the box show its own wording and gets the password typed into it, as GnuPG's `pinentry-gnome3` does. An unsandboxed program always may, a sandboxed one only with that name or the whole session bus in its permissions.
- The prompter is known by its installed program file. A sandboxed app's window or an X11 window never counts as its.
- When `reprise-netagent` withdraws its request, Reprise closes the prompter's first window from the 5 s after that request, which may be another program's unlock prompt. That program sees it cancelled. If the window had the keyboard, your keys then go nowhere until you click or use a shortcut, not even into a window that opens. A prompt that shows only after the request was withdrawn stays until you close it.

**Listed programs.** A modal dialog of a program in `[focus] prompts` gets the keyboard within 10 s of your last input in a program's window, but not from Reprise's own taskbar, menus or boxes. After a log on it gets it from any window but Welcome, until your first turn. It also gets it by [the rules for every window](#when-a-new-window-gets-the-keyboard), such as while no window has it. The default list is `ksecretd` (KDE wallet) and `kiod6` (KDE file transfers), and Settings > Privacy > Password Prompts... edits it. Its other windows follow only those rules.

- A bare name matches only a file of that name that a package installed under `/usr`, not in `/usr/local`. An absolute path matches that file. Windows of sandboxed apps and X11 windows never count.
- The list is not a security boundary. An unsandboxed program can pass as a listed one, by a mount namespace, a preloaded library or an inherited connection.
- Any program that reaches a listed one over D-Bus can have it show a box in those 10 s, before your first turn after a log on, or while no window has the keyboard. `kiod6` shows the wording of the program that asked and gives it the name and password you type. A sandboxed app that may talk to `org.kde.kpasswdserver6` can read them that way.

Both kinds of box ignore keys, clicks, taps, pastes, drops and text from an input method for half a second each time they get the keyboard, so the end of what you typed elsewhere does not land there. A click on the keyring's prompt while another window has the keyboard only gives it the keyboard.

### Prompts wait for each other

One prompt at a time has the keyboard, so a password typed for one never lands in another. A prompt that opens meanwhile waits under the one in front, whatever token or start it comes with. The same holds behind the keyring's prompt, and behind Reprise's own location, launcher and session-end boxes.

- When the prompt in front is answered, closed, withdrawn, minimized or left on another desktop, the oldest waiting one comes up, with the keyboard if it is for [the program you use](#prompts-for-another-program). Its time limit runs from the request, not from then. Only a password box of Explorer, Document Viewer, Network Connections, User Accounts or an Open or Save box stays under a window you turned to.
- You can pick a waiting prompt at any time with a click, a touch, the taskbar or Alt+Tab. A token cannot.
- A prompt that waited ignores input for its first half second.
- When a box for the administrator's password, a drive's passphrase or a network's key goes by itself while you type, the rest of your keys go nowhere until you click or use a shortcut. One with no password in it yet gives the keyboard back, unless the program that draws it ended.
- The same holds for the keyring's prompt, and for a [listed program's](#password-prompts-of-other-programs) password box. You must have typed a letter on a keyboard, and since then not have clicked, tapped, used a shortcut or a volume key, or pressed `Enter`, `Esc` or a key with `Alt`. The space bar counts as a letter. Text from an input method or the on-screen keyboard does not count.
- Waiting grants nothing. A prompt that is withdrawn or runs out of time closes as with `Esc`. For the background prompt that means the program goes on this once.
- The location prompt waits unopened and is refused when it runs out of time. After a withdrawn keyring prompt, or a half typed password box that went by itself, a prompt that waited stays in view until you pick it.

Other windows do not take the keyboard from a prompt either, whatever token, start or `ActivateWindow` call brings them up, not even those of the prompt's own program. They open under it, flash their task button and get the keyboard after the last waiting prompt, unless you turned. Two windows do take it: a box that the prompt owns, and the open window of a program whose notification you clicked while the prompt was up. A taskbar program or a panel gets past a prompt only within 3 s of your press or key into it, or a panel that you or the session just started.

These come up over another prompt:

- A box that the prompt in front owns, such as its share picker.
- The administrator's password box that an unlock you just started in Unlock Drive needs. `reprise-polkit` must say so, and it holds only for UDisks2's own check of an unlock and only over `reprise-drives`' box. Meanwhile `reprise-drives` opens no box for another drive.
- The password box of a request that goes on from what you just typed. It must be UDisks2 checking an unlock or a mount for Explorer or `reprise-drives`, AccountsService checking for User Accounts, a `pkexec` that User Accounts started, or NetworkManager checking for Network Connections. That program's password box must have taken your last key or press within 10 s, or you approved its last such request within 10 s, or it is `reprise-drives` and its Unlock Drive has the keyboard. It opens even over another program's password box, unless you typed there. That one comes back after it, and none of your keys go along.

Any program can have polkit ask in another program's name (`pkcheck -p`, its own `pkexec`), and such a box waits like the rest. Keys from an on-screen keyboard program such as `squeekboard` do not count as typing, since any program can send them. A program that itself started the Reprise program you type into can still ask as that one ([Same-user code](#out-of-scope-and-known-gaps)).

The first line of the administrator's password box names the program that asks. For a program outside `/usr`, `/opt` and the folder of the snaps it shows the path and says that no administrator installed it. A script goes by its interpreter or by the program it was started from, and a Flatpak app by the ID it was published with. The line is a help, not a check: a program of yours can pass there as any installed one.

The box reads a finger only once it has had the keyboard, so a second touch on the reader does not answer a box that opened behind your typing. Within 10 s after a finger approved a box, the box of another program reads one only after a click or key in it. However you unlock the screen, it counts as such a finger for every box, also for one that waited under the lock. Locking ends a reading that had begun, and with it what you typed in the box, unless you had sent the password.

The keyring's prompt waits under a network box you type into and gets the keyboard once that box closes.

### Prompts for another program

Within 10 s of your last key or press, a prompt gets the keyboard only if it is for the program you use: the one in front, one you just started or picked in the tray, or the one that heard that input. Otherwise it opens in front without the keyboard and flashes its task button, or under a full-screen window until that ends. The same holds for one that waited. A click, the taskbar or Alt+Tab gives it the keyboard, or the window in front closing. A program that Reprise cannot tell counts as another one.

For the administrator's password box, having heard that input is not enough, and a program with a window or a Wayland connection must be in front itself, not the terminal it was started from. One that closed or hid its window no longer counts as just started. The mount after Unlock Drive still counts. So does a drive that gvfs mounts, for 3 s after a click or tap, unless a key follows.

For a Flatpak it goes by the app ID of the sandbox whose window is in front. `reprise-polkit` takes the ID only when a service that runs as root asked polkit, and when the systemd scope and the `/.flatpak-info` of the process that polkit names agree. The app can change neither. Without an ID it goes by the process.

The location prompt of another program opens on top without the keyboard in these 10 s, and a click or Alt+Tab gives it.

### Tokens and starts

Reprise trusts an `xdg_activation_v1` token for 30 s, when it comes from:

- Reprise itself, for a launch or a click in the tray or on a notification.
- The focused app, after your input.
- An app that took your drop, once and within 3 s. The token works until you press anywhere, or type or tap in another program or Reprise.
- An app that heard your newest click or touch, within 3 s, such as a panel that takes no keyboard.
- The installed `reprise-explorer`, `reprise-settings` or `reprise-notes`, called from the focused program or its multiplexer.
- The installed `reprise-explorer`, called by the desktop portal for a sandboxed program that wants to show a folder. That program must have the keyboard and have heard your newest input within 3 s. The portal does not say which program asked, so there is no token while another program has a portal request open too. Accepted: a hostile sandboxed program can take its own request off the portal's list before the portal calls Explorer, so its folder can open in front while the focused program has a request open.

What a token or a start gives:

- It ends at your next turn. The press, key or drop that made it is no turn against it, nor is a password typed into `reprise-polkit` or `reprise-drives` while Reprise works on it. One exception keeps the whole 30 s: the first window of a program that got the token from another program, not from Reprise, such as one it launched slowly.
- What you type or press in the administrator's password box is no turn against the start that the box asks for. The start has 30 s again from each such key or press, and from the box opening. It ends when you turn to anything else meanwhile, such as a password manager to copy from. Keys that a program sends give it no new time, and a start by the session itself is not kept. A panel of the program gets no key while you type there.
- The keyring's prompt, and a listed program's password box, do not say who asks. What you type or press there keeps every start that still counts, with 30 s again. The windows of those programs wait under the box and hear nothing while it has the keyboard.
- Accepted: a program that you started can bring the keyring's prompt or a listed program's box up again and again, and open in front later than 30 s, until you touch something else.
- A program whose window comes after you turned opens behind. Typing on in the old window after you started a program by a key is such a turn.
- When a started program's window closes while it has the keyboard, the program's next window may take its place within the same 30 s.
- While a prompt of another program has the keyboard, a token for a shown window only flashes its task button.
- A program that asks for a window before it shows it must show it within the 30 s.
- Another connection of the same process or Flatpak app is the same program. An unsandboxed helper process is another one.
- What the session starts by itself (autostart, a restored session, a restarted helper) counts from login and only until your first turn. While Welcome has the keyboard, those windows open behind it. Until your first turn, and for at most 120 s, a window of a restored session takes the keyboard from one that it lay over, but a sticky note does not. One that lay under another opens there and flashes nothing.

**From Explorer.** Only the installed `reprise-explorer` can have Reprise start a program (`org.reprise.Tray.Launch`), which then follows the rules above, with 30 s of its own. If you have turned from Explorer by then, the program opens behind. Outside Reprise, under a compositor in a sandbox, or when refused, Explorer starts it itself with a token of its own. A start that Reprise did not get to within 20 s is not made, and Explorer says so. One that hangs on a mount for 30 s gets the same box, but may still happen when the mount answers.

**Programs that already run.** For a desktop entry with `DBusActivatable=true`, Reprise, Explorer and the Email portal pass the start and its token to the running copy (`org.freedesktop.Application`), but only when the command is the entry's plain `Exec` with files or addresses. An unsandboxed owner of the name gets the files too. A sandboxed owner must be the Flatpak app that the entry names, and gets no files, because a host path would go around the document portal. When nobody fitting answers, Reprise runs `Exec` with the same token. An owner still on the bus that gives another error, or no answer within 2 s, counts as having taken it.

**Windows of a program that already runs.** A second copy often passes your start on to the running one and ends, so no process ties the window to it. For 30 s after Reprise starts a desktop entry for you, one window of its program comes up with the keyboard: its next new one, or an open one that it asks to raise. Any press, tap or key of yours after the start ends this, also into the window you are in, and what you type on stays there. The start's own window uses it up as well. Autostart and a restored session give nothing.

- Accepted: the window can be there before you expect it. A first letter that you type 300 ms after a double click can already go into it.
- Accepted: if you touch nothing, the window can be another one of that program than the one you asked for.
- The window's app ID names the program. A sandboxed one counts only for an entry that its own sandbox brought. An unsandboxed one can use the app ID of another program, but it may focus any window anyway (`ActivateWindow`).

**Commands typed in a terminal.** You press `Enter` in the window in front. A command that began after it comes up with the keyboard, as long as that window has it and you press, tap or type nothing more:

- its own windows, within 10 s after it began
- one window of a program that already runs the same file, within 10 s after the command connected over Wayland: its next new one, or an open one that it asks to raise

The command runs below that window's process, in a pane of its multiplexer, or detached in its systemd scope or that of its tab. Nothing in a sandbox counts here. A command without a window, such as `sudo`, brings up nothing.

An `ssh -X` that runs in the background (`ControlPersist`) opens the windows of its host itself. They come up, new or raised, within 10 s after the `Enter`, until you press, tap or type more, while it holds the terminal line of an `ssh` below that window's process or in a pane of its multiplexer. Only the installed `/usr/bin/ssh` counts.

- Accepted: `code . ; sudo reboot` opens a window and asks for a password. If the window is there before your first letter, the letter goes into it.
- Accepted: a program that still runs below that window's process or in a pane of its multiplexer opens its windows in front at any time, also while you type a password. A script left running with `&` is one, and so is one in another tab.
- Accepted: while any `ssh`, with or without `-X`, shares its terminal line with such a background `ssh`, any program on the host of the background one can open a window over a password question in that terminal, such as that of `sudo` or of another `ssh`. All tabs and windows of one terminal process count as one terminal.
- Accepted: programs that share a file, such as those of the system's Electron or Python, count as one.
- Accepted: a script that you left running detached counts as a command of its terminal, and of any other in the same scope, such as one started from it.

### Programs you ask to act

A program in the background can raise one window after you pick its search result, notification action, tray icon or menu row, besides the window that Reprise's own token raises.

- The right goes to the process that heard the click, not to its children, except for [an icon of Wine](#when-a-new-window-gets-the-keyboard). A notification action and a search result give it to the program of the desktop entry too, and a search result to the owner of the provider's bus name.
- A sandboxed app gets it only by its own Flatpak app ID, or for a snap its `<snap>_<app>` name. An X11 window whose process Reprise cannot place gets none.
- It lasts 30 s and ends at your next press or key in any program, or when the desktop locks. Input to Reprise's menus and search does not end it. The first window of another process, such as a program that a tray item or your search pick starts, keeps the 30 s.
- When a prompt of another program took the keyboard after your click, the raise only flashes the task button.
- The process that heard the click, a search provider that your pick started, and what they start may also open their next new window in front within 30 s, until you turn. Typing into the password box that they ask for is no turn here either. A lock alone does not end this.

Notification signals go only to the connection that sent the notification.

### Menus

A program's menu (an `xdg_popup` grab) takes the keyboard only when the program has it, or names your press, touch or tap on it of the last 3 s, with no key to another program since. A program that took your drop within 3 s may open one menu too, before any input elsewhere.

While a prompt of another program has the keyboard, no other program's menu takes it, and an open one closes. For this rule the prompts include every window of `reprise-netagent`, the dialogs of Explorer, Network Connections and Bluetooth, and Reprise's own location, launcher and session-end boxes. A menu also closes when the keyboard moves to another window, a panel or the desktop.

### X11 windows

- **Startup IDs.** A program started with a token gets it as `XDG_ACTIVATION_TOKEN` and `DESKTOP_STARTUP_ID`, and an X11 window gives the ID back. Any X11 program can read another's ID, so a window of a sandboxed X11 program, or of one whose process Reprise cannot place, presents none. Accepted: a sandboxed X11 program can still name another program's window with a live ID of its own, which brings that window to the front.
- **Menus, tooltips and splashes** (override-redirect windows). They never take the keyboard from their own program's window. Over another program's window they take it when Reprise started theirs or you clicked its tray icon and you have not turned since, when the focused program started it, or when nothing has the keyboard. Otherwise you must press on them. One typed as a menu, tooltip, notification or splash, or that refuses input, never gets it.
- **Windows that ask for no keyboard** (`_NET_WM_USER_TIME` 0). Such a window opens without it, unless no window is in front: on top where it would have got the keyboard or belongs to the program in front, else behind. Shown again within 0.5 s, after your drop, click on an icon of Wine or pick in its menu, it counts as any other. You give it the keyboard by a click, the taskbar or Alt+Tab, or by closing the window in front. Its program may ask for it once (`_NET_ACTIVE_WINDOW`) and gets it if a window opening at that moment would. The start or token it came with stays for its program's next window.
- **Notifications, tooltips, menus, docks and desktop widgets** (`_NET_WM_WINDOW_TYPE`). They get the keyboard only by a press in them or `Alt+Tab`.
- **Open windows.** A program may bring one of its windows to the front (`_NET_ACTIVE_WINDOW`) only while another of the same process has the keyboard, by the [right to act](#programs-you-ask-to-act), for a [command typed in a terminal](#tokens-and-starts), or in [a case above](#when-a-new-window-gets-the-keyboard). Accepted: any X11 program can ask so for the program in front, and for the window of a typed command, as X11 does not say who asks.
- **Minimized windows.** A program may bring its own window back (`_NET_ACTIVE_WINDOW`) from half a second after you minimized it. The window gets the keyboard if its program or nothing has it, by the [right to act](#programs-you-ask-to-act), or in [a case above](#when-a-new-window-gets-the-keyboard), and else comes back behind.
- **Moving the input focus.** X11 lets any program do that, and Reprise cannot refuse it. While an X11 window has the keyboard, Reprise gives the focus back to it, at once a few times a second and after that every 50 ms. That stops a stray program. One that insists hears most of what you type into X11 windows, and any X11 program can grab the keyboard while an X11 window has it ([X11 programs](#x11-programs)). Keys typed into a Wayland window never reach them. A program may move the focus among its own windows, and into one embedded in the focused window.

## The portal

`reprise-portal` accepts calls only from the unsandboxed owner of `org.freedesktop.portal.Desktop`. `org.reprise.SessionEnd` accepts calls only from the compositor.

**Limits.** A request past one of these fails without a box:

- An app has at most 2 requests with a box open, all apps together 8. A program without an app ID counts only toward the 8. A screen share past them waits for one of these boxes to be answered, first come first served. One that goes on with a share you allowed or remembered shows no box and counts toward neither. An app has at most 32 shares that wait or start without a box.
- A sandboxed app waits 10 s after its requests with a box were closed 3 times within 10 s, and a minute after you said no to it 5 times within a minute (Deny, Cancel, `Esc` or a closed box, in any portal). A wait that starts within a minute of the last one is twice as long, up to 5 minutes. A remembered Allow does not help meanwhile, and a share that waited for a box fails without one. The file dialog and Open With wait only after closed requests, and a Cancel in them does not count.
- Both counts belong to the sandbox's app ID. A new process of the app does not reset them, and no other program with that ID adds to them or waits.
- An app holds at most 32 requests to keep the computer awake or the session open, all apps together 256. A program without an app ID holds that many per connection.

A program's box closes when the program leaves the bus, and a share that waits for one ends. The Open With chooser and the box for a file no program opens stay, because their answer goes elsewhere. Each app keeps one of them, which counts toward the 8 but not the 2, and programs without an app ID share one. A newer one replaces it and counts as a closed request.

The file chooser can ask for the password of a network share. When the program withdraws its request, exits or crashes while you type it, the rest of your keys go nowhere until you click or use a shortcut.

**Screen sharing and remote control** (ScreenCast, RemoteDesktop). Each asks apart. Remember saves a permission that works only for the app ID it was given to. Remote control without Remember asks every time.

- Without Remember, an app that asked to keep its share may go on with the one you just allowed, as a browser does from its preview to the page. It must be the same screen or window and pointer mode, from the same app and connection, while the share runs or within 3 s after, in at most 4 sessions. Stop sharing, a lock, or the screen or window going away ends this at once. A share with Remember outlives a lock and its connection.
- Stop in the dot's menu ends all shares and remote control of an app and cuts its input at once. A start under way is refused.
- After a Stop, the app's next start asks even when you had ticked Remember, and Allow with Remember brings the permission back. After a Cancel, or an Allow without Remember, each later start asks, also after a restart of the portal.
- A permission held back that way is not in Settings and starts nothing. It only picks the screen or window and ticks Remember in the next question, never the clipboard. Allow without Remember, or Stop and forget, drops it.
- A remembered remote control still shows the red dot and a lasting critical notification with Stop and forget.

**The clipboard** goes only to RemoteDesktop sessions. The remote control prompt shows "Share the clipboard", off until you tick it, if the app asked before it started. A remembered permission keeps your choice until Stop and forget. Other sandboxed apps get the clipboard only with the focus or through `[clipboard] trusted_apps`.

- While the desktop is locked the session reads and sets nothing, but it hears the types of a copy made then.
- It hears no types of a copy with a [mark of a secret](#the-clipboard-history), and reads only types it was told.
- Its own copies carry no file lists and no marks of Reprise, and at most 64 types.
- A transfer is at most 8 MiB and must be read and written within 30 s. At most 16 pastes and 16 copies run per session. A paste past that ends empty.
- Reprise's own Remote Desktop server gets no clipboard through the portal.

**Other portals:**

- **Screenshot.** Remember covers screenshots without a box and of the active window. An interactive pick or an area drag counts once. An app's area overlay takes only a drag, and it and an app's colour picker ignore clicks and Enter for 500 ms. An app's RemoteDesktop session can only cancel them, unless you let it answer [permission prompts](#consent-prompts). Area and active window fail while the desktop is locked.
- **Wallpaper.** Only an Allow can be remembered. The prompt previews the very picture it sets: BMP, JPEG, PNG, JPEG XL or AVIF, up to 16384 px and 512 MiB. An app has one request open, all apps together 4.
- **InputCapture.** Remember goes by app ID, but a sandboxed app never inherits the Allow of a host program with the same ID. An app holds at most 2 captures, all apps together 8, and a program without an app ID that many per connection. One more is refused without a prompt.
- **Usb.** Remember covers the devices you allowed, by vendor, product and serial number, and whether they may be written. Another device or a new wish to write asks again. The list keeps the last 64. A device without a serial number stands for every one of its model. One without vendor and product numbers, or with a serial over 256 characters, is never remembered. A sandboxed app and a host program with the same ID share no list, and the later Allow replaces the other. The app gets only devices it asked for, writable only where asked, at most 64 per request.
- **GlobalShortcuts.** The prompt marks keys that most programs use themselves, such as `Ctrl+P`. Plain typing and editing keys cannot be bound. Allowed apps are in `[[global_shortcuts]]`, denied ones in `[portal] shortcuts_denied`. A sandboxed app whose ID a host program used is asked about all its shortcuts again (`[portal] shortcuts_sandboxed`).
- **Access and Location.** Camera and background permissions are in xdg-desktop-portal's store, location ones in the store of Reprise's geoclue agent. An app with one of the portal's boxes open does not count as in the background, so it is neither asked about nor ended.
- **Email.** Opens an unsent message with only the files passed, and refuses one while a link lies on the way to a file. Accepted: the mail program opens the files by path, so it follows a link put there later.
- **Account.** Asks every time, names what it gives (name, login name, picture) and shows the app's reason as the app's words.
- **DynamicLauncher.** Asks before it adds a launcher, which runs with the app's own rights.

### Consent prompts

Permission prompts, share pickers, Access prompts and location prompts keep you from allowing something while you type or click elsewhere:

- **Who asks.** Under the name that a program gives itself, its app ID stands in small print, unless the name is the ID. A name of more than 40 characters is cut, also in xdg-desktop-portal's own questions (camera, screenshots) if Reprise finds it in their text. For a Flatpak app or a snap the ID comes from the sandbox. Any other program can make one up or have none. A host program without one goes by the entry of its window's app ID. That is for the eye only: nothing is remembered under that ID, and only you can answer. The area overlay and the colour picker name such a program only as "an app".
- **Keys.** Access keys need `Alt`. `Enter` means Deny or Cancel wherever the focus is, and `Space` never presses Allow. In a permission, Access or location prompt, `Enter`, `Space` on Deny and the end of the asking program close it like `Esc`: no answer is kept, a new request asks again, and a background program goes on this once. A Deny that is kept takes a click, a touch, `Alt` and its letter, or a screen reader's press.
- **First half second.** A prompt ignores input for 500 ms after it gets the keyboard, and after a screen wakes. A key held down before does nothing in it.
- **Pointer.** Clicks, taps and pen presses are ignored for 500 ms after the prompt came or moved under a resting pointer, unless you moved it yourself, and after a program moved the pointer: an app's RemoteDesktop session, a pointer warp, or the end of a pointer lock or an input capture. The second click of a double click is ignored too. A program cannot warp the pointer to a spot of its window that something else covers.
- **In front.** Prompts lie above always-on-top windows, mini views, X11 menus and the desktop's own open boxes. Only Wayland windows of the installed portal count as such prompts. A password box or chooser with the keyboard lies there too, and so do prompts that wait or opened without it ([Focus](#focus)).
- **Remote input.** An app's RemoteDesktop session cannot press or type in them, unless you let it (below). A balloon beside the prompt then names the program. A client of Reprise's own Remote Desktop server can answer.

**Letting a program answer.** The remote control prompt offers "Let it also answer permission prompts", off each time, and not for a program without an app ID. The program can then press Allow for others, so an app it works with could share your screen, use your camera or run in the background without your consent. A program that types for you can already run commands in a terminal, so what you give up is mainly the hold these prompts have on sandboxed apps. The rules above hold for its input too, except that its clicks do not wait after its own moves of the pointer.

Some prompts only you can answer:

- Remote control prompts with their share picker, and input capture prompts.
- A prompt that the controlling program asked for itself, or whose program Reprise cannot tell. The portal tells Reprise what each prompt asks and for which app ID, and every press is checked against that. Accepted: the app ID is certain only for a sandboxed app, so another program can ask under a false one and answer its own prompt.
- The session-end box, an app's Open With, and the desktop's box that allows a launcher or a file without the execute permission.

The choice changes nothing for password boxes, the login and lock screens and the file chooser. The same rule as for the prompts holds for the location prompt and for an app's area overlay and colour picker. The plain box before a file with the execute permission runs, and Explorer's own boxes, are ordinary windows that any program controlling the desktop can answer.

The choice lasts as long as the session, or as the permission when you tick Remember. Then the balloon of each start and Settings > Privacy > App Permissions show it. An app may ask to be remembered only until it exits, and then only the balloon tells you. Stop ends the session, and the next prompt offers the choice again. Forget takes it from a running session at once, while the session goes on. While the desktop is locked the program answers nothing. Keys that pass through an input method still count as the program's.

**Password boxes and choosers.** These also ignore input for 500 ms after they get the keyboard, with pastes, drops and the edit menu:

- The file chooser and its Replace box, and the Open With chooser.
- The polkit password box, and the passphrase box of a drive just plugged in.
- The boxes for a network's key, password, PIN or login.
- The password box when an Open or Save box connects to a share. The server's question there ignores its first 500 ms too, but does not wait for the picture after a wake.

So what you type for another window in that time cannot pick a file or a program, or land in a password field. Only File name in the file chooser takes text and `Backspace` at once, so that a name you type right away is whole.

If you typed text in that time, the first `Enter`, or click on OK, Connect, Open or Save, sends nothing, clears the masked fields and says why. In the two choosers it also starts the 500 ms again. A double click on a file or a program in the list still opens it. A pick from the clipboard history or the emoji panel still lands, unless the box was still waiting when the panel opened.

A click that gives such a box the keyboard counts at once when the box has been up for 500 ms, while keys still wait, but the second click of a double click only raises it. The same goes for the box for a file no program opens, and for the question before a launcher or a file without the execute permission may run. On the prompts at the top of this section, that click only raises them.

**Waking the screen.** A key, click, wheel step, touch or pen button that wakes the screen from the screen saver, the dimming before the lock or screen-off does nothing else. It reaches no program, shell or shortcut, and neither does a press made while it is held. Pointer motion is delivered, and the lock and login screens hear the key. After a wake, a monitor switched back on or a return to the session, all boxes of this section, Bluetooth pairing and Explorer's Confirm take no input until every monitor has shown a picture, at most 5 s, and then wait their 500 ms again.

**Taking permissions back.** Use Settings > Privacy > App Permissions, Settings > Shortcuts, `flatpak permissions` or `flatpak permission-remove <table> <id>`. A forgotten screen share or remote control does not come back by itself, and a start under way is refused when you forget it in Settings or with Stop and forget. One already running goes on until you stop it in the tray. While the portal cannot read its list of remembered permissions, every start asks. Accepted: if you use `flatpak permission-remove` while `reprise-portal` is stopped, and the share's session ends before it runs again, the permission stays. Forget in Settings starts the portal first.

## Programs and files

- **Terminal output.** Titles lose control, bidi and zero-width characters, except the joiner between two emoji, and oversized escapes are dropped. A program can set the clipboard (OSC 52) only from the active tab of a focused window, and never read it. A link to a local file opens a folder, or a plain file in its type's program. A symlink, or anything that would run, shows in its folder instead. The tip on a web link names the host that a click leads to, whatever the link's text says.
- **Text from other programs.** Reprise caps the size and strips the same characters of text from the tray, notifications, the taskbar's launcher entries, media players, geoclue, search results, PipeWire names, calendars, ICC profiles and holds on a session end (at most 64 from logind and 64 from the portal). On the taskbar a sandboxed program's progress, badge and media player count only for its own app, and those of an unknown sender are dropped.
- **Search.** Searching inside files (`[launcher] contents`) is off by default. A search provider gets queries of 2 or more characters, unless you turn it off in Settings > Search. It can answer only under its own desktop entry, and can run nothing and not touch the clipboard until you pick a result.
- **Notifications and tray icons.** A sandboxed sender is labelled with its verified desktop entry and cannot name a picture or sound file of the host. A picture file that another sender names is shown only if it is a PNG, JPEG, BMP, ICO, WebP or GIF, which the compositor decodes within limits, or an SVG. A sandboxed app's tray icon path is looked up only inside its sandbox, with a size cap and a limit of 2 s. SVG icons go through the confined `reprise-decode` ([Pictures and icons](#pictures-and-icons)).
- **Shared with Me.** Computer lists other people's home folders that you can open, and the folders directly in them that you can change, from at most 4096 items each. It keeps no record of who shares what, and reads nothing inside such a folder until you open it. A full name that two accounts share gives way to the login.

### Launchers and scripts

**Launchers in a folder.** A `.desktop` file runs only when it is executable and carries a marker that Allow Launching sets: the xattr `user.reprise.trusted`, a per-user HMAC of the file, at most 64 KiB. An edit makes the marker invalid. A marker that Reprise sets for a new, renamed, changed or copied launcher covers only the bytes it wrote or checked. Opening any other launcher asks first:

- The box shows fixed text, then the program (and where a root-owned link leads), command line, terminal, folder, actions, name and file. Invisible characters are escaped, so a long value can only forge a line after the program's.
- Allow Launching is missing when these are over 600 characters, or when Reprise refuses the launcher (below).
- The box ignores input for 500 ms after it gets the keyboard. A letter needs `Alt`, and `Enter` presses Cancel. Each launcher gets a box of its own.
- A box taller than the screen scrolls whole, its buttons below its text. `Alt` with a button's letter then scrolls towards it, at most a view at a time, and presses it once it has shown for 500 ms.
- Allow Launching marks and starts exactly what the box showed. If the file has changed since, a new box says so.

**What a launcher runs.** The desktop, Explorer, Quick Launch and a pinned jump list start the program by its absolute path, with the arguments and in the folder that the launcher names. `Exec` never goes through a shell. For a terminal, the program and its arguments are passed as arguments, never as shell text. A launcher or menu entry whose folder is gone fails with a box.

Reprise refuses a launcher that it cannot show exactly, in the box and at every launch:

- A `Path=` that is no absolute path to an existing folder, or a path with `.` or `..`.
- A symlink on the way to the program or folder that someone other than root could change.
- A control character, or whitespace other than a space, in an argument. A quoted field code. A field code other than `%c` in the program.
- An `X-Reprise-Action` key, which only the box checks for, or a terminal whose command form Reprise does not know.
- A `.desktop` symlink, a file name with a control character, or an entry the menus would not show.

At login, an autostart entry for `xterm` or `konsole` is refused too when its program has `=` in its path and no arguments.

One link of yours is accepted, drive C of your own Wine prefix (`PREFIX/dosdevices/c:`). The box shows `PREFIX/drive_c` and the program starts there. The prefix must lie below your home, and every folder from it up to your home must be yours and writable by nobody else.

**Quick Launch.** A file there is a launcher only with a valid marker. One whose marker no longer holds, or that is executable without a marker, is refused with a box. The buttons Reprise put there and copies of menu entries run as in the Programs menu.

**Shortcuts to a file.** An entry whose command is `xdg-open` with one path or `file:` address opens the file as its own icon would, with the same questions. Its command line never runs. Create Shortcut, a drag and Send To make only such shortcuts.

- An address on another computer is refused. A path on a share that is not connected makes Explorer connect to that share, and Connect to Server shows its address. A `#part` reaches only a program that does not run the file.
- At login nobody can answer, so an autostart entry of this kind opens only folders and files that would open in their default program without a question. It never starts a program, script, launcher or runnable type, also with `confirm_scripts = false`. A file that root owns under `/usr` or `/opt` goes to `xdg-open`.
- Session restore, Settings, Welcome and the page of a finished install do not start such an entry.
- An entry that names any other program starts it as written, whatever files it gets, and so does a command typed in Run or bound to a key.

**Programs and scripts.** Opening one of these asks every time, with Cancel the default, unless `confirm_scripts = false` or root owns the file under `/usr` or `/opt`:

- `#!` scripts and ELF binaries.
- `.exe`, `.msi`, `.msp`, `.bat`, `.lnk`, `.reg`, `.url`, `.hta`, `.vbs`, `.vbe`, `.jar`, `.apk`, `.aab` and `.appimage`, and types that descend from one of these, such as `.efi`, `.ocx` and `.sys`.
- Types that Wine registers for extensions it runs as code, such as `.pif`, `.cpl` or `.wsf`, and any type whose default program is a handler Wine wrote.

Run is never remembered. The box names the file a link leads to, and Run refuses with a box when the file or the link has changed since the question. Accepted: a change after that check still reaches the program, and so does one that a network or FUSE file system hides behind the same inode, size and time.

There is no question when you pick the program for the file yourself (Open With, the Run row of a script, a paste or drop onto a program), when no program opens the type and Open With comes up, or when an `.apk` or `.aab` opens in an archive manager, which only lists it. A Wine without a desktop entry, as on Debian and Ubuntu, asks the same question.

**Files without the execute permission.** When a script or program lacks only that, the box asks to allow it, also with `confirm_scripts = false`. Allow and Run sets the owner's execute bit alone, on the file the box showed, and starts it. A file written to at that moment loses the bit again and does not run. This box ignores input for 500 ms, a letter needs `Alt`, and `Enter` presses Cancel. On a mount that runs no programs or cannot take the bit, a box says so and offers nothing.

**From a sandboxed program.** A file that it opens through the portal and that no installed program takes, such as an AppImage, is never started from there. A box offers to show it in its folder, where Explorer asks. For an AppImage of your own outside the document portal it also offers Run, with Explorer's questions, and Add to Start Menu.

### Permissions in Properties

The page's choices change only the read, write and execute bits of the group and of everyone else, as the item's owner. They never set the set-user, set-group or sticky bit, never give a right to write or run that the owner lacks, and give a set-user or set-group program no new people who may run it. They reach only the very item the page read, not another that took its name. An item with an ACL keeps its group choice.

`Also for everything inside`:

- Follows no link, enters no other mount and no folder of another person, and leaves sockets, pipes and devices alone.
- Skips a file with a second name (a hard link) in a folder that others can write to. When you chose the home folder, one above it or several items in it, it skips every such file.
- Closes a folder before its contents and opens it after them.

A choice that lets somebody do more leaves these alone, unless it is the only item you chose:

- A hidden item directly in the home folder, such as `.ssh`, and the `snap` folder there.
- What a link among them, or directly in a folder among them, leads to. A link whose target does not answer within 2 s is not seen.

Hidden items in other folders do change. Opening the home folder itself lets others reach the hidden items in it whose own modes are open, and the page says so. It never offers others the right to change the home folder or one above it, since they could swap what runs at the next log on.

A choice that gives more than the umask also goes into the folder's default ACL, for the items made there later, but never into the home folder's and never over a default ACL of another shape. Accepted: it takes the umask's place, so a program that relies on `umask 077` makes open files in such a folder. One that asks for mode `0600` does not. A copy of the folder keeps only what closes new items. Undo gives rights back only to the same file, if nothing changed them since. A drive that keeps no creation times, such as NFS version 3, tells files apart by their number alone.

### Printing

Print looks for driverless printers on the network for 2 s. It never merges one whose announcement does not match its queue, or that shares a name with another, but numbers them. A printer's reply is capped at 64 MiB and a job at 500 pages, and each network step has a time limit.

**A print server on another computer** (`CUPS_SERVER`, or `ServerName` in `client.conf`) is spoken to in plain HTTP. The document, its title and your login name can be read on the way. When `CUPS_ENCRYPTION` or `Encryption` in `client.conf` is `Required` or `Always`, or the port is 443, nothing is sent and Print says why. Only cupsd's own socket and `localhost:631` count as this computer. Any other server gets no printer address with a user name or password, no driverless printer found here, and no change that needs an administrator.

**Changing printers.** For an account outside CUPS's `SystemGroup`, Printers uses `cups-pk-helper`, else the root helper `reprise-printers-helper` through `pkexec` (polkit action `org.reprise.printers.manage`, `auth_admin_keep`, so an administrator's password may hold for a few minutes for the same program). The helper can:

- Add, rename and delete a queue, put it into a printer class, pause and resume it, and have it accept or reject jobs.
- Set a queue's description, location, address, sharing, option defaults, policies, allowed users, banners and quotas, and the default printer.
- Move, cancel, purge, hold, release and restart jobs, and search for devices.

It checks every value before it runs anything, and refuses:

- A printer name outside CUPS's rules, with `@` or a leading `-`.
- An address with the scheme `file`, or with a user name or password, which a command line would show.
- A driver name with a leading `/`, `..` or `%`, and any text with a control character.
- An option value with a space, quote, backslash or brace, and an option that names one of cupsd's own queue settings.

It runs only CUPS's own tools from `/usr/sbin` or `/usr/bin` against cupsd's socket, without a shell and with an empty environment but for `LC_ALL=C`. A PPD file reaches it as bytes that your account read, never as a path.

### Extracting archives

Every archive comes out into a fresh folder first. The job stops and deletes that folder when the archive holds:

- An absolute path, `..`, a path longer than the system takes, a symlink that leads out, or a hard link to a file outside.
- More than 1,000,000 entries or the free inodes, or more than 90% of the free space.
- More than its listing says. Extract stops when `bsdtar` has written 1 MiB more than the listed total, and refuses and removes a result that holds more.

Extract Here replaces a file only after your Yes, and only while it is still the file that the question showed. Close the box, and nothing of the archive lands. A file never replaces a folder, nor a folder a file, and no folder merges through a link.

An archive with a hidden top-level entry, a link that leads nowhere or, in your home folder, a top-level `bin` stays in a folder of its own.

**The reader.** `bsdtar` reads every archive with at most 2 GiB of memory, no core file, no terminal, and 60 s of CPU time plus 1 s for each 2 MB of archive and output. A box says when the time is over. An archive packed with a larger dictionary than that memory lists but does not extract. `gzip`, `xz`, `zstd` and `bzip2` unpack a lone compressed file under the same limits. Only you can read the result until it is whole, and it never gets the execute permission.

**What the reader can reach.** To list, open, copy out of or extract an archive and to check a password, these programs and what they start run with `no_new_privs`, Landlock and a seccomp filter. They can read the archive, `/usr` and `/etc`, open no socket and signal no other program of yours. Extract can also read and write in the fresh folder, and nothing else can write a file. A `bsdtar` outside `/usr` is not used for this. On a kernel without Landlock they run with your rights, and the log says so.

- Accepted: Extract sets the permissions, dates and extended attributes of what it writes, and Landlock has no rule for these. So a harmful archive can change them on any file of yours whose path it guesses, its access list too.

**Looking inside.** A compressed folder's listing leaves out links, devices and names from the root or with `..`, and stops past 1,000,000 entries or 128 MiB of names.

- Opening a file copies the first entry of that exact name into a private folder, read-only. It overwrites nothing, follows no link, and refuses a copy that is not of the listed size or does not fit in 90% of the free space.
- A copy that would run as a program, by its first bytes, its type or its suffix, is deleted unopened, and a box says to extract the folder first.
- Copy, Copy To Folder... and a drag out work the same way, with the limits of Extract. A drag copies out at most 1 GiB, and its target can only copy.

**Passwords.** An encrypted zip asks for its password in a box, only once the window has had the keyboard, so a password typed before cannot land in another window. Any other encrypted archive is refused with a box.

- A window keeps the password that opened a zip until it closes or the zip changes, and Extract keeps up to eight only for its job. They are in memory only and wiped after use.
- `bsdtar` gets them through a pipe, so none is on a command line, in the environment or in a log. Accepted: another process of yours may read that pipe before `bsdtar` does, as it could read the window's memory.

**The private copies.** Those of a copy, paste or drag are erased when the last window, clipboard or paste lets go of them. Those that a drop took, that were on the clipboard as its window closed, or that a program opened go a day later.

- Reprise erases only a copy that it wrote, that nobody changed and that no program has open. A changed one, or one still open, goes to the Recycle Bin a day after its last change and stays if the bin refuses it.
- Accepted: on a file system without leases, such as NFS, Reprise cannot tell whether a program has a copy open. On overlayfs it does not see one that a program only keeps mapped. With a home folder on NFS and two computers logged in at once, one can erase copies that the other still uses, once they are a minute old.

**Archives on an encrypted drive or folder.** If the cache folder is not encrypted too, the private copies, those of a write into a zip too, go to memory (`$XDG_RUNTIME_DIR/reprise-archives`), where half of the space always stays free. One that does not fit is refused. Copy To Folder... and Extract use a hidden folder in the destination instead. No thumbnail or song tag of such a copy is kept.

- These copies cannot be written, because they end with the session. A program that lifts the permission itself loses its change when you log off.
- They are erased when the drive or folder is unmounted, or once a program that has one open closes it. A changed one stays until you log off.
- Accepted: locking an fscrypt folder unmounts nothing, so its copies stay for a day or until you log off.

### Writing into zips

Reprise writes only into a zip, never into a tar or 7z. It must be a regular file that you may write, and it is opened once without following a link. A zip with a password takes no save, no added file, no Delete and no Rename.

**Every write** makes a new zip beside the old one, with the same mode, xattrs and ACLs. If you are not in its group, the new one has no group permissions and no access ACL. `bsdtar` reads the open file under the limits of [Extracting archives](#extracting-archives).

- The new zip takes the old one's place only when it holds exactly the entries it should, and only while the old one is still the file that was read. A failure, Cancel or the time limit leaves the zip as it was.
- No name from the zip or from a drop reaches `bsdtar` as an option, a pattern or an archive to read. A zip in which two names would become one is refused.
- Two writes into one zip take turns, but a save is refused once another write has replaced the zip its file came from. On a share without locks, a zip that changed meanwhile is still refused. On a network share a job that was paused on another computer can fail, but it leaves the zip as it was.
- After a crash the next write removes a new zip that was cut short. One that is whole may hold the only copy of its changes, so it gets a free name beside the zip instead.
- A zip made from files that a crash cut short stays as a hidden file. The next zip made in that folder deletes it for good once nothing has written to it for a day.
- Hard links to the zip, extra fields and the comments of its entries do not carry over.

**Adding and saving.** Added files are walked without following links, at most 1,000,000 entries and 90% of the free space. Pipes, sockets and devices stay out. A file never replaces a folder, nor a folder a file, and nothing goes in below a file or link the zip holds. If a file from a sandboxed program cannot be copied first, nothing goes in. A save is at most 256 MiB, and replaces a file only while the zip holds what was opened or saved last; for anything else the program asks first.

**Delete and Rename.** Delete is refused for a zip with other hard links, which would keep the contents, and for one with a name that leads out of its folder. Both are refused for an item that holds a link, and Delete also for one that holds a special file. A new name must hold no slash, not be `.` or `..`, and be free.

**Undo of a Delete.** The deleted entries are kept in `~/.cache/reprise/zip-undo` (`0600`, at most 2 GiB for one Undo list) as long as Undo lists them. Undo puts them back only into the zip that the Delete, or a later write of yours, left, and only where nothing took their place. A copy that Undo can no longer use is moved beside the zip as `<name> deleted items.zip`, and a box names it.

Of a zip on an encrypted drive or folder nothing is kept, unless the cache folder is encrypted too: the Delete says that it cannot be undone. When the entries cannot be kept for another reason, it removes nothing and asks again, saying the same. Yes then removes only files that are still as the box found them.

A new session removes what an earlier one kept, except what an Undo still uses. It removes nothing while another session of yours runs or after a crash of the desktop. In a home folder on a share without locks it removes only what is more than a day older than the computer's last start.

**Passwords.** Add a Password... encrypts the contents of a zip that has no password yet with AES-256, never with the broken older zip encryption. Remove Password... and Change Password... check the old password against every file first, and write nothing if it does not open them all. The new zip must pass the same check before it takes the old one's place. `bsdtar` gets passwords through a pipe, never on a command line, in the environment or in a log, and they are wiped from memory when the job ends. All three are refused for a zip that:

- Has other hard links, which would keep the old contents.
- Holds a link or a special file, which zip encryption leaves out.
- Holds no file with contents. Change is also refused when only some files are encrypted.

**Accepted:**

- Names, sizes and dates stay readable without the password.
- Copies made before stay as they were: other copies of the zip, and files opened or copied out of it that are still in `~/.cache/reprise/archives`. After a change they open with the old password.
- The old file's blocks on the disk are freed, not wiped.
- The zip format derives its key with only 1,000 rounds of PBKDF2, so a short password can be guessed offline. Use a long one.
- Another process of yours can read the pipe before `bsdtar` does.

### Copies, links and network shares

**Recycle Bins on drives.** Reprise uses only a real `.Trash-$uid` or sticky `.Trash/$uid` folder on the drive, never a symlink. Restore and Undo refuse `..`, a link on the way back and a path to another drive. A replaced file goes there, and an item is deleted for good, only while it is still the one the question was about.

**The folder a job puts into.** A paste and a drop on the desktop or in an Explorer window, also of a web link or a picture and out of the Recycle Bin, a move, Sort into Folders by Date and an extraction, also of single entries, read where their folder is once, at the click, before any question or wait. Each item then opens that folder through no link. When somebody who may write above it puts a link in its place, nothing lands where that link leads: the item is refused, or lands in the folder that it had opened. A date folder that was a link at the click is followed to where it led then.

- Single entries of an archive on an encrypted drive first come out into a hidden folder in that folder. A link put among them there is not followed either.
- Accepted: a program that notices a drop or a paste before a slow drive has answered can put a link there in that moment, and it is followed.
- Undo and Redo of a paste, drop, move, Sort, extraction, compression, Delete or Restore know where its folders were when it ran. When a link has taken the place of one since, nothing is taken from there or put there, and a box names the item. Redo of a New item, and of a pasted or dropped picture or web link, goes by the path and follows such a link.
- Restore from the home Recycle Bin follows a link without a question only to where the item's folder really was. For any other link on the way it first names the folder that the item would go to. Enter answers No, and the item goes into exactly the folder named or stays in the bin.
- The record of another program does not say where the folder really was, so each link on the way brings that question, except one at the home folder or above it. Whoever can change that one can replace the whole home folder.
- Accepted: a program that may write in the home Recycle Bin can put a false folder into a record.

**Copies.** A copy off a drive under `/run/media` or `/media` loses extended attributes, ACLs and the marker of a trusted launcher. Other copies keep them, except for a file's capabilities. A copied file, and a file moved to another drive, loses its set-user-ID and set-group-ID bits. A copied folder keeps set-group-ID.

**Saving through links.** In a folder that others may write or that is sticky, a save of Notepad, Paint, Image Viewer, Document Viewer, Save as PDF or Settings Export follows a symlink only when the link belongs to you, to the folder's owner or to root. This is the kernel's `fs.protected_symlinks` rule for more folders. It holds for every folder on the path, at most 40 links are followed, and a link put there during the save is not. Below the document portal's root a save follows no link and makes no folder.

- Accepted: the rule looks at a link's owner, not at who put it there. In a folder that others may write and that is not sticky, another user can rename a trusted link over the document's name, and the save follows it. The kernel's rule has the same gap.
- Accepted: on a share mounted with a fixed `uid=` every link looks like yours, so all are followed.

**Network shares.** Passwords go to gvfs over the session bus, never on a command line or in a log.

- A remembered one answers only for its protocol, server and port, and for the user in the address. Other file managers do not find one for a port that is not the protocol's own.
- gvfs asks for an SSH key's passphrase as it asks for a password. So one remembered for `sftp://` answers only a request with the same words, and no remembered passphrase goes to the server.
- A one-time code or a proxy's password is not remembered, and no remembered password answers such a request.
- Accepted: for an address without a port, gvfs itself can take a password that the keyring already holds, or another file manager saves, with another port of the same server.

An `.iso` or `.img` file asks before it opens and is mounted read-only.

### AppImages

An AppImage's icon, name and categories are read by `unsquashfs` in the jail described under [Pictures and icons](#pictures-and-icons), with 512 MiB of memory and 10 s, never by running the file. It reads at most 8 MiB of an icon and 64 KiB of text, and follows no link out of the image.

`Add to Start Menu` takes from the image only the icon as a new PNG, the categories, and the name on one line of at most 80 characters, without control or bidi characters. The entry's command is `xdg-open` with the file's path, so opening it, or opening a file in it, asks the same question as the AppImage itself. Where nothing can ask, as at log on or from a notification, the start is refused. A script or program file gets the same kind of entry. A launcher is copied only while it is allowed to launch, and a file whose path holds a control character gets no entry.

### Pictures and icons

- **Pictures on icons.** A folder's `.directory` can name a picture anywhere, but no relative name with `..`. Only a regular file is read, within 3 s and a size limit, and shown only to you. Nothing is written where the folder's author could read it. The compositor never opens it, nor a picture or video on the desktop: Explorer's thumbnail helper does, and is killed after 40 s on one. After four reads that hung on one mount, or sixteen in all, Reprise skips such pictures. Accepted: the helper decodes PNG, JPEG, BMP, GIF, WebP, TIFF, ICO, QOI, PNM, HDR, EXR and DDS without a jail, on the desktop unasked once it lands, with `desktop_thumbnails` off only for folders.
- **Pictures in a zip.** One gets a thumbnail up to 32 MB, within 3 s, and only at the size the zip lists.
- **Files dragged out of a browser.** In Firefox a web page can name a file of this computer in its drag, so what a page hands out is only ever copied: programs, program icons and Printers do not open it, and the Recycle Bin refuses it. A finished download out of the browser's own list goes where any other file does. It is copied too, unless you hold `Shift`.
- **Pictures dragged out of a web page.** The first bytes, never the type or name offered, say what kind one is: PNG, JPEG, GIF, WebP, AVIF or BMP, at most 128 MB. Anything else lands as the link it came with, an SVG too, since it can hold a script. Nothing is fetched. The file gets a clean name and replaces none, in a zip only if you say so. Paint gets the pixels from the confined `reprise-decode` and decodes nothing of it itself.
- **Encrypted places.** Nothing of a file on an encrypted drive (LUKS, VeraCrypt) or in an encrypted folder (fscrypt, gocryptfs, CryFS, EncFS, SecureFS, eCryptfs, Cryptomator) goes into the thumbnail or song cache or the copies of your background, unless they are encrypted too or go with the drive. A disk image counts as encrypted when its file is in such a place or gone. Accepted: Reprise does not recognise the encryption of ZFS and bcachefs, nor a bcachefs over several encrypted drives. Also accepted: a background that an app sets is copied to your data folder wherever it came from. Thumbnails and song details that are there already stay until you clear the cache.
- **Unsaved work from encrypted places.** Unless the state folder is encrypted too, Notepad and Paint keep the unsaved text or picture of such a file in a hidden file in its folder, or beside the archive it came out of, readable only by you. While that folder is locked, read-only or full, the work goes to memory (`$XDG_RUNTIME_DIR`), which ends when you log off. The next change after that takes it back to the folder. The state folder gets a link that names the file. Accepted: what you paste into another file is kept with that file's work, and a file you let Notepad make while only the empty mount point is there counts as plain.
- **The jail.** Other programs' thumbnailers, JPEG XL and AVIF thumbnails and `ffprobe` run in `bubblewrap`, with their own namespaces and limits on memory and time. They have no network, home folder, bus, display or environment of yours. They can make no further namespaces, and system calls such as `bpf`, `io_uring`, `ptrace`, `userfaultfd`, `perf_event_open`, mounts and kernel keys are refused. They can read the one file, `/usr`, `/opt` and the font and library caches. A file's run sees no other file and cannot answer for one.
- **Song and video details.** They are kept in `$XDG_CACHE_HOME/reprise/media`, readable only by you, at most 4 MB for a folder and 32 MB in all. Tags are cut to 200 characters without control characters.
- **Confined helpers.** JPEG XL, AVIF and HEIC pictures, WebP backgrounds, and TIFF, WebP and GIF files of the full-screen saver, are decoded in `reprise-decode`. JPEG XL screenshots are encoded in `reprise-encode`. Both run with `no_new_privs`, Landlock, seccomp and limits on memory and time. Settings decodes the files of its small saver preview itself, and Settings and Welcome their small pictures of a background, all but JPEG XL and AVIF.
- **SVG icons.** Wherever they come from, a confined `reprise-decode` draws them, within 2 s each, or 4 s for a new helper's first. If it crashes or runs late, it is replaced and the icon stays blank. Accepted: one helper draws all icons of a program, so one it got wrong can show there until the helper is replaced.
- **PDF documents.** Document Viewer never parses a PDF itself. A renderer process gets the file and the password through a pipe, and can then open no file and no socket. Its environment, memory, CPU time and answers are limited, and it is killed when it breaks a limit. The password is never written to disk. Accepted: a print job passes PDF objects on, so the printing system parses a stranger's.

### Processes, services and sessions

**App scopes.** Programs run in `app-reprise-<app id>-<n>.scope` for tracking and cleanup, not for confinement. `[session] end_processes = true` ends those scopes at Log Off and then what is left in the login session. User services, SSH and text logins go on. Under another display manager than `reprise-login`, each process is asked to end and killed 5 seconds later.

**Services.** Task Manager starts, stops and restarts a system service only through systemd's own polkit check (`org.freedesktop.systemd1.manage-units`), never through `pkexec` or `sudo`, and never enables one. A rule that allows only some units greys the buttons for all.

**Sessions.** Logging off or locking another user's session goes through logind and its polkit check (`org.freedesktop.login1.manage`, `lock-sessions`), never `pkexec`, `sudo` or a signal. logind lets you end and lock your own sessions without a check. Your own desktop session ends through the compositor, which refuses sandboxed callers and a session that is not its own. That is no barrier between your own sessions, whose programs share one bus.

**Task Manager's helper.** `Show details for all processes`, and `End Process` or `End Process Tree` on another user's processes, start `reprise-taskmgr-helper` as root through `pkexec`, with an administrator's password each time. It runs with `no_new_privs`, a seccomp filter and one capability.

- `--inspect` (`org.reprise.taskmgr.inspect`, `CAP_SYS_PTRACE`) tells how much a process read and wrote, its memory totals, the paths of its program, folder and open files, and who holds which socket. It never tells memory, an environment or what a file holds. It ends with Task Manager, at the first wrong request, or after 3 s on one.
- `--end-process` (`org.reprise.taskmgr.end-process`, `CAP_KILL`) takes at most 16 processes, each with its start time, and signals only those that still match, never process 1 or a kernel thread. Reprise's password box names each of them. Another polkit agent shows only the command line.
- Accepted: a program that takes over an inspecting helper through what it parses can read whatever root may open, raw disks and input devices too. With Yama's `ptrace_scope` at 0, a program of yours can attach to Task Manager and use its connection to the helper.

**Clean Up.** Disk Usage runs only fixed commands through `pkexec`: `paccache -r -k2`, `apt-get clean` or `journalctl --vacuum-time=45days`. Every command that Reprise gives to `pkexec` is named by its full path.

### Accounts

User Accounts always requires a password, and enrolls fingerprints only for yourself. For these steps it runs the root helper `reprise-accounts-helper`, with an administrator's password each time. Each step has a polkit action of its own, `org.reprise.accounts.` and its name:

- **`add`** makes an account, after a box that names it and its type, and gets the password as a hash on standard input. It gets a user and group ID above every earlier one, so files of a deleted account never become its own. None is made when that number (`/var/lib/reprise-accounts/last-id`) cannot be trusted, when something is at the path of the new home, or when old fingerprints under the name cannot be removed.
- **`change`** makes what one OK changes about one account: a new password, which it gets as a hash on standard input, the question for a new one at the next log on, and whether the account can log on from another computer ([Remote Desktop password](#remote-desktop-password)). Reprise's password box names the account and each of these. It refuses a new password while the old one is locked.
- **`switch`** turns an account off, on, or on with a new password. Off locks the password and expires the account, which also stops keys, fingerprints, automatic log on, `sshd`, `cron` and `su`. What already runs goes on, and the login screen no longer lists the account. It never turns off the account that asks or the last administrator who can log on, and User Accounts refuses one that is logged on.
- **`delete`** deletes an account and sees to its files, after a box that names it, its home and what becomes of the files.

For `delete` the helper gets only the login and the choice. It refuses, before any change:

- An ID outside 1000 to 59999, and an account that AccountsService counts as the system's.
- The account that asks, the last administrator who can log on, and an account with a session open.
- A home in which another account has its own, unless that one gets it.
- To delete or give away a home that is a link, not the account's, or below a folder others can write. Keep Files goes on: it locks the folder a link leads to, leaves somebody else's alone, and names one that others could swap.

AccountsService then deletes the account without its files, and the helper goes on:

- **Kept or deleted home:** it becomes root's with mode `0700`. Delete Files then deletes everything in it, other people's files too. What stays is root's and is named.
- **Home given to a person:** other people's files in it stay as they are. Its files lose group and other write and set-id bits. If it is stopped halfway, root gets the folder.
- **In `/tmp`, `/var/tmp`, `/dev/shm` and the mail, cron and at spools:** its files go to root without group and other write or set-id bits, but a sticky folder keeps its bits. A mail file gets `0600`, or goes with Delete Files. Its links, FIFOs, sockets, crontabs and at jobs are removed, and so is any crontab named after its login.
- Its fingerprints and lingering are removed, and what still runs in its sessions and its user manager is stopped.

It stops handing files over once the ID is given out again. It follows no link and enters no mount or btrfs subvolume below the home, so a swapped name costs nobody else a file. A folder that takes over 120 s, or is more than 256 deep, is named as left.

Accepted:

- A new account can get the same subordinate user IDs, under which rootless containers write files. An account added and removed with other tools between two runs may be missed.
- A name swapped for a link, FIFO, socket or crontab may be removed in its place, which only somebody who could remove it anyway can cause.
- The account's group goes to root only when no group has its ID any more. That does not prove it was the account's alone.

`/usr/share/polkit-1/rules.d/50-reprise-timezone.rules` lets a local, active administrator (`wheel`, `sudo`, `admin`) change the time zone without a password.

### Devices and installs

Bluetooth pairing requests, received files and package installs need your consent, in boxes guarded like [consent prompts](#consent-prompts). Receiving files is off by default, and works only for paired devices, with safe names in Downloads.

**Thunderbolt devices.** A new device asks in a balloon. Its buttons, also in the notification history, ignore clicks and keys for 500 ms after they came or moved, unless you moved them yourself, and after a program moved the pointer. After a wake they wait until every monitor has shown a picture, at most 5 s, and 500 ms more. An app's RemoteDesktop session can never press them, even one that you let answer prompts, but it can use Settings > Thunderbolt, an ordinary window.

**Bluetooth files.** While `[bluetooth] receive_files` is on, Reprise runs an `obexd` that only takes pushed files. It ends with the option, once a file on its way has arrived, and with the session. Accepted: the `obexd` that other desktops start also lets every trusted device read, change and delete `~/.cache/obexd`, and on Ubuntu read Evolution's address book, without a question. If another program started that one first, Reprise uses it and leaves its other services on.

**Flatpak sources.** The install sheet accepts a new source only after it showed the source's whole host. It names the source after that host, and `flathub` only for Flathub's stable repository. It takes a file that names Flathub only from Flathub's own site, and stops at any question it does not know.

**Flatpak access.** Before an install, or an update that adds access, Reprise names what amounts to running outside the sandbox and waits for a second Install. It reads the app's metadata, never the text Flatpak prints, parts of which the app writes. It tells:

- All your files: `home`, `host`, or a folder that holds your home folder.
- Every device, the whole session or system bus, and X11, unless the app only falls back to it. Also whatever a condition can turn on.
- Talking to or owning `org.freedesktop.Flatpak` or `org.freedesktop.systemd1` on the session bus.
- The sockets of Docker, Podman, containerd, libvirt, GNU Screen, tmux (with all of `/tmp`) and your systemd.
- Write access to Flatpak's folders (`~/.var`, `~/.local/share/flatpak`, `/var/lib/flatpak`), autostart and menu entries, user units, session services, `environment.d`, the settings of Reprise and fish, `~/bin`, `~/.local/bin`, `~/.ssh`, the files a shell or an X session reads at its start, or a folder that holds one of these, such as `~/.config`.
- Metadata that is missing (as for a `.flatpak` bundle), unreadable or unknown to Reprise, as access that may be anything.

It does not tell:

- Any other single folder, also another program's settings, and reading a folder that is not your whole home folder.
- `host-os` and `host-etc`, single devices, the network, sound and printers.
- Other names on either bus, also the keyring's and dconf's.
- The agents for SSH and GPG keys and smart cards.
- `devel`, which allows debugging inside the sandbox, and portals, which ask on their own.

Flatpak gets a yes only when its own list and the access match what you were told. An update that differs changes nothing. The source can still answer otherwise during the install, so Reprise reads the installed app's metadata afterwards. If that shows more access, the sheet offers Uninstall in place of Run, and the update list names the program. After a job that failed it reads only the apps whose version changed, and none when Flatpak cannot list those.

## Network secrets

Each session runs `reprise-netagent`, a secret agent for NetworkManager. When a connection needs a secret, it asks in a box: a Wi-Fi key, an 802.1X or private key password, a smart card or SIM PIN, a WireGuard, MACsec or VPN secret, or the password of a PPPoE, DSL or mobile broadband line. It never logs a secret and never passes one on a command line or in the environment.

**Where a secret is kept:**

- A network, hotspot, WireGuard connection or VPN first set up in Network Connections becomes your own profile, limited to your account.
- While your keyring is unlocked, a Wi-Fi key or an 802.1X password goes into the keyring, also when you retype it for a profile limited to you. NetworkManager holds it in memory only, and it never reaches `/etc/NetworkManager`. If the keyring locks or the agent stops in that moment, the key is kept nowhere, and the next connect asks for it or uses an older one still in the keyring.
- With no keyring or a locked one, the key goes into the profile's file under `/etc/NetworkManager`, which only root can read. So does the key of a new or imported WireGuard connection.
- With Remember cleared, it is never saved, and the agent asks at each connect.
- A saved network's Properties replaces a key where it is kept. When that is the keyring, and it is locked or the agent does not run, a profile limited to you keeps the key in its root-only file, and Properties says so. A profile that others use is not changed.
- Remember, and Remove in Saved Network Keys, change only a profile limited to you. On another, Remove deletes only your keyring's copy.
- Editing a connection in Network Connections never moves a secret that NetworkManager holds from an agent into the profile's file, unless you typed that secret in the same edit. When NetworkManager does not give out the other secrets of an OpenVPN connection, nothing is saved, since a save would drop them.

**Profiles that someone else may change.** NetworkManager hands back the key of a profile's last connect, whoever gave it. So the agent takes care with every profile that is or was shared:

- A kept key is bound to what it is for: the network's name and security type, the 802.1X identities, certificates and server names, the MACsec, PPPoE or DSL line with its user name and how PPP may send the password, the device it is limited to, or the VPN's plugin, user name and settings. Once any of that changes, the keyring answers nothing and the box asks again, also when the profile is yours alone by then. A key kept while the profile was yours alone is bound to nothing, and answers only while the profile is yours alone.
- Only a key typed in Network Connections is kept. Network Connections gives the agents of your sessions a digest of it, which counts for one save within 150 s. A key set elsewhere, as with `nmcli`, is not kept, and one that Saved Network Keys removed stays removed.
- The agent notes such a profile in `~/.local/state/reprise/netagent-shared-<machine id>`, so the rule holds after the profile becomes yours alone. While it cannot read the note, every profile counts as shared.

**When a kept secret is wrong.** A secret that NetworkManager refuses, or asks for again before the connection is up, is not answered from the keyring again. The box asks, and what you type replaces the kept one once the connection is up. A cancelled box or a failed connection leaves the kept one alone.

- A wrong WireGuard or MACsec key connects like a right one. So a retyped WireGuard key always replaces the kept one, and a kept MACsec key is answered again unless you connect again within half a minute.
- A SIM PIN is kept only for a profile tied to one card, and a smart card's PIN for each profile. A PIN is kept only after the card took it, and is deleted when a connection with it fails, so a wrong one is normally tried once.
- NetworkManager saves the PIN of a profile that keeps it itself before the card took it. On a profile limited to you, the agent then moves the PIN to the keyring or makes it never saved. If NetworkManager refuses, the agent tries again over ten minutes and at its next start. It notes which profiles wait in `~/.local/state/reprise/netagent-pins-<machine id>`, without the PIN.

**When a box shows.** A box opens only while someone sees the session unlocked: on this computer's screen, or as a Remote Desktop client of [lock mode](#lock-mode) or a [background session](#background-sessions). It closes when that screen locks or the last client leaves.

- It takes the keyboard only when you are joining that network in a network program of this session and have not turned to another program since. Otherwise it opens in front without the keyboard and flashes on the taskbar.
- A box for a join started elsewhere, by `nmcli` or a reconnect, opens behind the focused window, and only in the session in front of its seat.
- The agent has the keyring's unlock prompt shown only for a connect started in this session or for Saved Network Keys. A connection that starts by itself reads an unlocked keyring or gets nothing.

**VPN plugins.** The plugin's own login dialog gets the profile, the secrets found for it and a cleared environment without the session bus, so it cannot read or write the keyring. A dialog with its own window gets the accessibility bus too, and [the token](#tokens-and-starts) of your click on Connect in Network Connections or its tray menu, so it opens in front. For a connect started elsewhere it opens behind. A secret the dialog brings from elsewhere is dropped when the agent keeps that secret, and the box asks for it. When the VPN asks again while it connects, the stored secret goes to nobody and the box asks.

**Accepted:**

- A user who may change a profile shared with you can get the key NetworkManager holds from your last connect, with a secret agent of their own or by changing the profile so that NetworkManager saves the key.
- A profile made yours alone while no agent of yours ran was never seen as shared. An edit of it without a key can still keep another user's key, until NetworkManager restarts or a connect asks you for your own.
- Any unsandboxed program of your session can call `Typed` on `reprise.netagent.Expectations`. It can only make a save keep a value that it already knows.
- Such a program can also have the agent show the keyring's unlock prompt (`UnlockKeyring`), one at a time, not within 5 s after one left the keyring locked, and only while a box could open. It hears only whether the keyring is unlocked.
- A wrong kept PIN can be tried again when the agent stopped or the keyring locked before the PIN was deleted, or before NetworkManager let go of one it had saved. After a PIN change, each profile on a card spends one try.
- On a profile that someone else may change, NetworkManager keeps a PIN as typed. A PIN that the keyring could not store stays where NetworkManager saved it, and so does one that the agent could not note before it stopped.
- Computers cloned with the same `/etc/machine-id` that share a home folder share the agent's two notes.

## Out of scope and known gaps

- **Same-user code.** Unsandboxed code that runs as your user can ptrace, preload or claim D-Bus names. Defending against it is out of scope.
- **No allow-list for privileged globals.** Unsandboxed programs are fully trusted ([The Wayland socket](#the-wayland-socket)).
- **Shared Xwayland.** All X11 programs, and Flatpaks with X11 access, share one server ([X11 programs](#x11-programs)).
- **X11 clipboard.** X11 programs can read X11 copies, hear the types of Wayland copies, read them while any X11 window has the focus, and replace the clipboard ([flatpak-clipboard.md](flatpak-clipboard.md#copy-buttons)).
- **Microphone indicator.** A level meter lights it, because its stream looks like a recorder's.
- **Names in the tray.** The tips of the microphone, camera and sharing icons name a program outside a sandbox as it names itself, so it can go by another program's name.
- **Camera indicator.** The tray shows no camera for a program that opens `/dev/video*` itself and whose open files Reprise cannot read: another user's program, or one that made itself non-dumpable.
- **Fonts.** The Fonts viewer reads a font file with FreeType and your full rights when you open or install it.
- **Archives.** Every job that makes or changes a zip runs `bsdtar` with your full rights, under limits on memory and time alone ([Extracting archives](#extracting-archives)). `pacman` or `dpkg-deb` reads a package file with your full rights before the box that asks to install it.
- **Idle lock.** Any app, sandboxed too, can hold off `[idle] lock_after` while the session is unlocked. Through `org.freedesktop.ScreenSaver` a program holds at most 8 inhibitors and all programs together 64. All connections of a sandboxed app share its 8, and so do all connections whose program Reprise cannot identify. A screen recording holds the lock off for at most two hours after the last input.
- **Background sessions.** They get polkit's `allow_inactive` grants ([Accepted risks](#accepted-risks)).
- **Network secrets.** What another user or a program of yours can still reach is listed under [Network secrets](#network-secrets).
- **Saved window titles.** `$XDG_STATE_HOME/reprise/state.toml` keeps a salted hash of each title for session restore. The salt is in the same file, so whoever reads it can test a guessed title. A file that Reprise cannot read in part is copied to `state.toml.bad`, which stays until the next such copy or until you delete it. One from a version that still saved titles holds them.

## Reporting

Report vulnerabilities privately as described in [SECURITY.md](../SECURITY.md).
