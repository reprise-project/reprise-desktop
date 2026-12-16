# Features

See [programs.md](programs.md) for bundled apps and [interfaces.md](interfaces.md) for Classic, Blue and Glass. Every default shortcut below can be rebound except the Super tap, `Super+Shift+Esc` and VT switches.

## Taskbar

Place the taskbar on any edge with `[taskbar] position` (or drag it while unlocked), and give a top or bottom bar more rows with `[taskbar] rows` (or drag its inner edge). Auto-hide collapses the bar to a 2 px line and reveals it on pointer hover, Start, `Alt+Tab` or an attention request. Four button modes cover icons only, labelled and grouped when full, never grouped, or kept side by side per app.

Pin programs to the task row or Quick Launch (overflowing behind `»` when narrow; task buttons shrink first, and the active window's button stays on the row while one button fits). Every monitor has a taskbar, and `[taskbar] per_monitor_buttons` restricts each bar to windows on that monitor; with `[taskbar] all_displays` off only the primary monitor has one, listing every window, and the others give windows their full height. Drag buttons to reorder them, middle-click to launch another instance, or hold a dragged file on a button for 0.5 s to bring its window forward (a group opens its preview panel, and holding the file on a thumbnail for 0.5 s brings that window forward); the drag goes on.

With `[taskbar] pinned` on (Glass default), right-click a task button for its jump list (pinned and recent files, desktop actions, windows, Pin/Unpin, Move to desktop and Close), or `Shift+right-click` for the window menu. Right-click a file on a jump list, here or in the Start menu, to open it or its folder, pin it above Recent, or remove it from the list. With `pinned` off, right-click opens the window menu directly; its Recent Files submenu lists the program's pinned and recent files. Hovering a task button shows live previews (with MPRIS controls for media players) and dims other windows on hover. Attention requests flash for 30 s (`[taskbar] attention_flash`), and `LauncherEntry` apps display progress bars and unread badges (`[taskbar] badges`).

The taskbar menu cascades or tiles windows and, until one of those windows moves, resizes or closes, offers Undo Cascade or Undo Tile to put them back; it also opens Task Manager (`Ctrl+Shift+Escape`) and locks the bar. Quiet tray icons hide behind an overflow arrow (configured via Customize...). Drag a tray icon along the row to move it (a line marks where it lands; `Escape` or a release off the row cancels), or press `Alt+Left` and `Alt+Right` on a focused icon; the order is kept across restarts. Drop an icon on the overflow arrow (or into the open run of hidden icons) to hide it; while nothing is hidden yet, the arrow appears before the row for the drag. Drag one out of the hidden icons onto the row to show it there, or anywhere in the tray's area when no icon is left on the row; either is kept as the icon's Customize choice. Reprise's own icons start rightmost, and a new program's icon goes in front of them. Customize's System Icons list turns the clock, volume, network, power, keyboard layout and notification bell icons off (`[taskbar] icons_off`); a turned-off icon leaves the bar and its balloons still show. Click the clock for a monthly calendar with `evolution-data-server` events (`[taskbar] calendar_events`), or double-click it to open Date and Time Properties.

Keyboard navigation: `Super+T` focuses Start and each further press the next task button with its preview (`Shift+Super+T` steps back), `Super+B` focuses the tray, `Super+1` to `Super+9` activate task buttons, `Super+D` shows the desktop, `Super+M` minimizes every window and `Shift+Super+M` brings back the ones it minimized, and holding `Super+,` previews the desktop (`[taskbar] peek`). Arrow keys navigate task buttons and live previews (`Enter` activates, `Delete` closes, `Escape` cancels).

## Start menu and launcher

Open Start with `Super`, `Ctrl+Esc` or the Start button. `startmenu_style` selects Classic, Blue or Glass menus in any interface. Settings > Start Menu edits the Classic menu and Quick Launch (`~/.config/reprise/quicklaunch/`), saving only diffs against defaults unless a full `[[startmenu]]` list overrides it. For the Blue and Glass menus it picks the places on the right, the power button's action, how many frequent programs show, and clears the recent items. Right-click the Start button to open `~/.local/share/applications` or Start Menu settings.

Installed programs appear immediately without restarting. Programs that share a name are listed once in the menus: Reprise's own, else the one whose desktop file id sorts first. Start search and the launcher list each of them, the menus' one first, with its `GenericName` or `Comment` line under the name in Start and after it in the launcher, and both also find a program by its `GenericName` and `Keywords` (in your language or as written) and its desktop file id from three letters on (`gnome` finds `org.gnome.Calculator`). Two of a name with no line or the same line show their desktop file ids. Choose Program and Default Programs list every program of a name, each with its desktop file id after the name; a right-click Open With submenu lists the name once, as the type's default, else Reprise's own program. The Control Panel menu lists the programs filed under `Settings`, one per name, and leaves out another program whose job categories (those past the main ones, toolkits and `X-` extensions) are all a Reprise program's there and name more than `HardwareSettings` or `DesktopSettings`: a mixer (`Mixer`) next to Volume Control, a printer manager (`Printing`) next to Printers. A program filed for more (`Printing;Scanning`) stays, and one left out stays in All Programs and search. Beside the programs it lists the everyday Settings pages (Appearance, Background, Display, Fonts and Icons, Keyboard, Mouse, Region and Language, Text and Keys), each opening Settings on its page. A page is hidden from Settings' Start Menu page (Hide on its row under Control Panel) or with Delete on its row in Start, and stays hidden in every Control Panel row, a moved one too; a program named like a page stays out of the menu even then. Recent documents share `recently-used.xbel` with GTK apps (`[privacy] recent_files = false` disables them); Clear Recent Items at the foot of Recent Items (Documents in the Classic menu) empties that file for every program; right-click a file there (or press the Menu key or Shift+F10 on it) for Remove from this list, which takes that one file off. Two files of the same name show their folders after the name. Right-click any program in Start or the launcher for Open file location, Add to desktop or Uninstall... (Flatpak or PackageKit); a search for "uninstall" or "remove programs" offers a row that opens the program list. Browser-installed web apps prompt for confirmation and appear in All Programs. Run... executes commands or opens paths. A name typed from habit starts the Reprise program for it, with any arguments (`notepad notes.txt`), even when another program of that name is installed (Wine's `notepad`): `calc`, `notepad`, `mspaint`, `charmap`, `taskmgr`, `explorer`, `control` (Settings) and `cmd` (the terminal), with or without `.exe`. A line that is the whole name of a program in the Start menu (any case, in your language or as written) starts it when no program of that name is on `PATH`; a name of more than one word (`Task Manager`, `LibreOffice Writer`) starts its program even when its first word is a command. Run's completion lists these names. A path (`/usr/bin/notepad`) runs that program.

Press `Super+Space` (or type in the Glass Start menu, or type a letter that no row of the Classic or Blue Start menu takes, which carries the letters Start took just before it into the search) to search programs, settings pages, open windows and files. Typing maths (`2+3*4`) or unit conversions (`5 km in mi`) lets you press `Enter` to copy the result. File search uses `plocate` or `fd` and leaves out hidden files and folders and the snaps' own data in `~/snap`. Enable `[launcher] contents` in Settings > Search to include `localsearch` content matches, and configure GNOME search providers there.

## Windows

Frames provide minimize, maximize, close, configurable caption double-click (`[windows] title_double_click`) and `Super+drag` move. Press `Alt+Space` or right-click a title bar for the window menu: Roll Up, Always on Top, Always Open Here, Mini View, Move to Desktop, Move to Screen (with two or more screens) and tab actions. Always Open Here creates a window rule for the current screen, position and size. Mini View creates a small always-on-top live picture.

Drop one title bar onto another, held there a moment, to group windows as tabs (`Super+\`` and `Super+Page Up`/`Page Down` cycle tabs). Shake a title bar, or press `Super+Home`, to minimize the other windows on that monitor; do it again to bring them back (`[windows] shake`, on under Glass). Dim unfocused windows up to 40% (`[windows] dim_inactive`), cap hidden vsynced windows (`[windows] hidden_frame_rate`), and remember window positions per monitor set (`[windows] remember`). Configure these on Settings > Window Behavior.

Window rules (Settings > Window Rules) match by app ID and title to set size, position, screen, desktop, state or tab group. Picture-in-picture videos stay on top on every desktop unless a rule overrides them. The built-in rule knows the browsers' English window titles; for a browser in another language, add a rule with its title (`config.example.toml` shows one).

`Super+C` centres a window, `Super+Shift+B` toggles its frame, and `Esc` cancels a drag. Unresponsive windows trigger End Program when closed (Task Manager's `End Task` offers its own `End Now` instead). Modal dialogs keep focus above their parent family, new windows do not steal focus ([security.md](security.md#focus)), and `[effects]` controls window and menu animations.

## Snapping

Drag a window to a side to fill half the screen, to the top to maximize, or into a corner for a quarter (`[window_snapping] distance`). Held against the top edge it maximizes even over a maximized window's title bar. Hover a maximize button, press `Super+Z`, or drag toward the top edge for snap layouts (customizable via `[window_snapping] layouts`) and recent screen arrangements. A custom layout that does not parse is refused in Settings with the layout's name and the reason.

After snapping, snap assist offers live thumbnails of other windows for empty zones. Drag the shared edge between snapped windows to resize both together. Use `Super+Arrow` keys to snap across zones and monitors (`Super+Down` restores a maximized or snapped window, then minimizes it; over quarters a corner drop made, `Super+Left` and `Super+Right` take a window from outside them to a half), and `Super+Shift+Arrow` to move a window to the monitor on that side, at its size where it fits there and in proportion where it does not; a maximized or fullscreen window stays maximized or fullscreen there.

![Snap assist offering Explorer for the free half after Notepad snapped left](screenshots/snap-assist.png)

## Switching

`Alt+Tab` shows icons with a selected preview, or live thumbnails of all windows in four sizes, with media badges and active media keys. `Alt+\`` switches windows of the focused program only. Under Glass, `Super+Tab` opens the 3D switcher ([interfaces.md](interfaces.md#glass-only)).

`Super+W`, a hot corner (`[overview] hot_corner`) or a three-finger swipe up opens the window overview. Virtual desktops default to four (up to 16), switched with `Super+Ctrl+Left`/`Right`, `Super+Ctrl` and the mouse wheel, or the taskbar pager (`[workspaces]`). A dot under a pager number marks a desktop that holds windows; its tip lists them. X11 pagers and `wmctrl` read the desktops, their names and each window's desktop, and can switch desktops and move windows. A window whose X11 program names a desktop other than the first, or every desktop, before showing it opens there, unless a window rule names its desktop.

## Desktop

The desktop shows Documents, Computer, Home, Recycle Bin and `~/Desktop` (known extensions follow `[folders] hide_extensions`, shown by default), sharing a `Ctrl+Z` undo history with Explorer. The New menu lists templates from `XDG_TEMPLATES_DIR` (`~/Templates`), and the context menu includes Open in Terminal (`terminal`). Icons stand on every screen, each screen with its own grid at its own scale. An icon keeps to the screen it was dragged, dropped, pasted or made on. While that screen is unplugged or replaced by another monitor, the icon stands on the primary screen in the same column and row when that place is free, and it returns when the screen does; Arrange Icons By or Auto Arrange then keeps it on the primary. In a remote session the remote primary screen shows the primary screen's icons in their places. Arrange Icons By and Auto Arrange arrange each screen on its own, and the arrow keys cross from one screen to the next as on one desktop. Enable clock, calendar and system meter widgets from the desktop menu or Settings > Background (`desktop_widgets`).

`.desktop` files on the desktop require Allow Launching before running. Opening one that isn't allowed yet, on the desktop or in Explorer, or picking Allow Launching on its menu, asks whether to Allow Launching (and launch it) or open it as text. Executable files prompt each time they are opened (`confirm_scripts`, `script_open`).

File dialogs remember folder, view, sort, size and position per app, update live, support band selection and keys (`F5`, `Ctrl+H`, `Alt+arrows`, `Ctrl+Shift+N`, `F2`, `Delete`), and share GTK bookmarks via Pin to Places. Under Glass they wear Explorer's shell: Back and Forward with the recent places, the crumbs (`Alt+D` or `F4` types a path), a search that narrows the folder shown (`Ctrl+E`), Organize, New folder and Views, and a navigation pane of places, pinned folders and drives, where a dropped folder is pinned.

Wallpapers support fill, fit, stretch, tile, centre, slideshows, per-desktop images, per-monitor images, water ripples and fluid styles (`ink`, `glow`, `sparks`, `neon`). Screen savers include Blank, Starfield, Mystify, Logo and Photos.

## Clipboard, emoji and screenshots

`Super+V` opens an in-memory history of the last 25 text and image copies, excluding password managers. The last copy persists after its app quits, and middle-click paste works. Text picked in Notepad, Sticky Notes, Explorer's rename box, the fields of programs' windows and dialogs, or Reprise's own fields (Run and the other boxes Reprise draws, a desktop icon's name, the search fields of the Start menu, the launcher, clipboard history and the emoji picker, a notification's reply), by dragging, a double click or `Shift` with the arrows, becomes the primary selection when the drag ends or `Shift` is let go, and a middle click in one of them pastes the primary selection where it lands (at the caret in Reprise's own search fields). The address and search fields above a program's list take a pick by `Shift` and the arrows only. The Open and Save As dialogs' File name, rename box and, under Glass, address and search, and the rename boxes of Network Connections, Printers and Browse For Folder, take a pick by `Shift` and the arrows only, and a middle click in them pastes the primary selection at the press; the three programs' rename boxes also take `Ctrl+C`, `Ctrl+X` and `Ctrl+V`. In Paint's text box a pick with `Shift` and the arrows becomes the primary selection when `Shift` is let go, and a middle click in the box pastes it at the caret. A middle click on the Calculator's display pastes it as `Ctrl+V` does.

`Super+.` opens an emoji picker at the caret (requires a colour emoji font). Colour emoji, including skin tones, ZWJ sequences, flags and keycaps, render across titles, menus and text fields. Path inputs complete inline, and Reprise text fields provide an Edit menu (`Shift+F10`, Menu key or right-click).

Screenshots save to the clipboard and optionally `Pictures/Screenshots` as PNG, JPG or JPEG XL (`[screenshot] format`), with an optional 0 to 10 s delay (`[screenshot] delay`) that a tray cell counts down (click it, or press the key again, to cancel):

- `PrtSc`: full screen
- `Alt+PrtSc`: focused window
- `Ctrl+Alt+PrtSc`: focused window content
- `Shift+PrtSc`, `Super+Shift+S` or Accessories > Screenshot in Start: interactive region or window
  (by keyboard, `Tab` or the arrows step through the windows and `Shift`+arrows mark an area from the screen's middle, which the arrows then move; `Enter` takes it)

Click the saved screenshot notification to open it, or use Edit (Paint) and Show in Folder.

Press `Ctrl+Shift+Alt+R` or open Screen Recorder under Accessories in the Start menu's programs (Programs in Classic, All Programs in Blue, Glass and Onyx) to start or stop recording the screen under the pointer, or press `V` in the `Shift+PrtSc` picker to record a region. Recordings save as MP4 (H.264, H.265 or AV1) in `Videos/Screencasts` ([configuration.md](configuration.md#recording)). Settings > Screen Capture configures formats, codecs, audio capture and microphone mixing (`[screenshot] record_microphone`).

Press `Super+Shift+C` for a colour-picker loupe (`Enter` or click copies `#rrggbb`).

## Notifications

Notifications appear as balloons near the tray with action buttons, inline chat replies and preview images. A bell icon (`Super+Shift+N`) opens the session history grouped by app. Bursts of more than three balloons in 10 s collapse into a summary balloon.

Mute balloons or sounds per program in the history menu or Settings > Notifications. Do Not Disturb holds non-critical notifications manually, during `quiet_hours`, or during fullscreen windows and screen shares. The notices that a window took the keyboard shortcuts or that an accessibility aid turned on or off show through `quiet_hours`, fullscreen windows and screen shares; only Do Not Disturb set by hand holds them. A balloon arriving while a modal dialog has the focus waits until the dialog closes or loses the focus.

## Lock, power and session

Lock the computer with `Super+L`, Lock in the Log Off box, or Lock under Glass's Shut down options. The lock screen accepts your password or fingerprint (`[power] locker` sets an external locker with Reprise as fallback). The console's lock screen has a power menu with Stand By when `[power] standby` is set. Under `reprise-login` it adds Restart and Turn Off while the locked session is the computer's only user session and `[login] autologin_user` is unset, since a restart would log that user in by itself. Whenever the menu offers no Restart and Turn Off, the lock says to unlock the computer first. Under `reprise-login` the lock also has Switch User. It goes straight to the login screen, which opens on the users to pick from, or an empty user name, never on the account that switched away. `[lock] media` controls the lock-screen now-playing strip (`"controls"` hides title/artist, `"off"` hides the strip). `[effects] logon_animation` toggles lock transitions on Blue and Glass.

`Ctrl+Alt+Delete` (the `security` bind) opens the security page, drawn like the lock screen: Lock, Switch User, Log Off..., Change a Password... and Task Manager, Cancel, and the power button with the lock's Stand By, Restart and Turn Off. It does not lock the session. Switch User is greyed outside `reprise-login`, Change a Password... without `reprise-accounts` and `passwd`. `Escape` and Cancel close it.

Configure idle timeouts for screen saver, lock, screen off and suspend separately for AC and battery. The screen always locks before suspend. Set a Bluetooth phone in Settings > Screen Saver and Lock to lock when you walk away ([configuration.md](configuration.md#lock-when-away)).

Power features include lid and button actions, clamshell mode, battery alarms, automatic low-battery power saver (`[power] low_battery_saver`) and UPower battery charge limits (Power Options > Power Meter). In the Turn Off dialog, hold `Shift` to change Stand By to Hibernate. Under Classic, Turn Off Computer, Log Off and the login screen's Turn off open a Shut Down Reprise or Log Off Reprise box instead: pick from the list (Hibernate is its own row) and press OK. Blue and Glass keep their panels.

Where `systemd-boot` exposes boot entries through logind, Restart Into... performs a one-shot reboot into another OS or Firmware Setup. If PackageKit has a prepared offline update (such as via `pkcon update --only-download`), the Turn Off dialog and Glass Shut down menu offer to install updates on shutdown or restart.

Log Off, Turn Off and Restart first ask the programs and close nothing. A program that holds them off through the Inhibit portal (on the monitor's query-end too, as Notepad does with unsaved text, Terminal with a program running in a tab and Explorer during a copy) is listed at once with End Now and Cancel. The prompt takes the keyboard when it opens, so it ignores keys and clicks for 500 ms each time it gets the keyboard, End Now waits 500 ms each time it lists another program or process, a letter needs Alt (End Now is Alt+N), Enter answers Cancel wherever the focus is (and does nothing on a critical battery's prompt), and a click on it while another window has the keyboard only gives it the keyboard. A screen reader's press waits the same way. Cancel returns to the session as it was. Double-clicking a listed program switches to its window's desktop and brings the window up, leaving the prompt open. End Now ends only the listed programs, and saving the text or ending the job lets the end go on by itself. If the portal can't be reached (started once if it is gone, the session bus tried again on each check), nothing closes: after 5 s the prompt lists every program as possibly holding unsaved work, and End Now there ends nothing and asks each to close, so a program can still ask to save; a program still holding off the end stays listed. Turn Off and Restart also list a shutdown inhibitor held through logind (a backup, an update), weak ones included. End Now never overrides one: once the programs are gone the prompt keeps listing it, the end goes on by itself when it is let go, and End Now there is refused, naming the holder, whatever logind's version. Once nothing holds it, or after End Now, every window is asked to close, and after 5 s the prompt lists those still open; End Now there ends the programs it lists. With a critical battery, the windows are asked to close and whatever is left 5 s later is ended, over any logind inhibitor; a prompt already up stays, without Cancel, and says so. `[session] restore` reopens running apps with each window on its desktop and in its place (maximized when it was), snap groups and tab groups, restoring open Notepad files, Explorer tabs, Terminal folders and the last Settings page; a program whose windows name nothing to reopen starts once (more for its windows in a tab or snap group) and brings back what it restores itself. Helpers a service runs and hides from the Start menu, such as the keyring's unlock prompt, are left out. A sandboxed program's window is kept only under its own entry ([security.md](security.md)). Manage XDG autostart on Settings > Startup and locale on Settings > Region and Language ([programs.md](programs.md#reprise-settings)). If Reprise panics, it restarts in place, stays locked if locked, and restores your session.

## Login screen

`reprise-login` is installed disabled ([install.md](install.md#use-the-login-manager)). `[login] interface` in `/etc/reprise/login.toml` chooses Classic, Blue or Glass, defaulting to the last session's interface ([configuration.md](configuration.md#login-manager)).

Features include user switching while locked sessions keep running, resuming an existing local or remote session on login ([remote-desktop.md](remote-desktop.md#remote-logins)), `Super+Alt+S` Orca screen reader support, `Super+Alt+H` and an Ease of Access button switching the login screen to High Contrast across boots, Caps Lock and keyboard layout indicators, autologin (`[login] autologin_user`), and custom backgrounds, colour schemes (High Contrast from boot) and display layouts in Settings > Login Manager. Shut Down and Restart require an admin password when another user is logged in. If the login screen fails, it falls back to tty2.

## Displays

Configure multiple monitors (mode, fractional scale from 1 to 4 in 0.25 steps, rotation, position, ICC calibration via `[[outputs]] icc_profile`, and VRR `off`/`on`/`fullscreen`) in Settings > Display. Unconfirmed changes revert automatically.

Reprise saves layouts per connected monitor set and restores them on dock or undock. Press `Super+P` to switch between Extend, Duplicate, Only 1 and Only 2. Windows on a screen that goes move to another one, inside its work area, and come back when the screen does; a maximized window stays maximized and fills whichever screen it is on. Night light follows sunset/sunrise or a schedule and can be paused from the tray displays icon (which also adjusts brightness per display). Convertibles with `iio-sensor-proxy` support `[display] auto_rotate`. Explicit sync is enabled for drivers that need it.

## Input

Switch keyboard layouts with `Left Alt+Shift` or the tray icon, optionally per window (`[keyboard] layout_per_window`). Shortcuts use the first Latin layout when a non-Latin layout is active. Hold `Super` for one second to view the active shortcut sheet (`[shortcut_overlay]`).

Input methods (`fcitx5` and `ibus start --type wayland`), drag-and-drop text/paths into fields, three- or four-finger touchpad gestures (`[gestures]`), touchscreens, drawing tablets and pad mappings, GlobalShortcuts portal bindings, media keys and Caps/Num Lock OSDs (`[osd]`) are supported.

## Accessibility

Reprise's shell, menus, dialogs, lock/login screens and bundled apps expose AT-SPI (tested with Orca). Press `Super+Alt+S` anywhere, including lock and login screens, to toggle Orca. Reprise serves `org.freedesktop.a11y.KeyboardMonitor` on the session bus, so Orca hears every key whatever program has the keyboard, and its commands (the Orca key with another key) reach no program; the Orca key pressed twice quickly goes through as itself. Orca reads no key, and its commands do not work, on the lock and login screens, in password prompts, while a window inhibits shortcuts, or during an input capture ([security.md](security.md#screen-reader-keys)). A reader that activates a taskbar item or Start in the middle of a touchpad swipe drops the swipe, which then switches nothing at the lift, and acts.

Other tools: magnifier from 1x to 8x (`Super+=` and `Super+-`; Magnifier under Accessories turns it on at 2x or off; a zoomed view follows the pointer, the text cursor and the keyboard focus, `[accessibility] magnifier_follow`, the focus in GTK and Qt programs heard over the accessibility bus, in Qt programs only while a screen reader runs or with `QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1`), colour blindness/grayscale/inverted filters (`Super+Ctrl+C`), text scaling from 125% to 200%, `[effects] reduce_motion`, StickyKeys (press `Shift` five times), SlowKeys (hold right `Shift` for 8 s), BounceKeys (`[accessibility] bounce_keys`), pointer locator (tap `Ctrl`, `[accessibility] locate_pointer`), visual bell (`[accessibility] visual_bell`), MouseKeys (`Left Alt+Left Shift+Num Lock`), High Contrast on and off (`Super+Alt+H`; from Blue it switches to Classic and back, `[accessibility] high_contrast_shortcut`) and `Alt`-triggered access-key underlines. While SlowKeys or BounceKeys is on, a tray cell names it and its delay, and a click on it opens Text and Keys.

## Hardware and network

Built on PipeWire, NetworkManager, BlueZ, UPower and systemd-logind:

- **Audio.** Tray volume mixer per app, Volume Control (balance, bass, treble) and XDG event sounds (`[sounds] events`).
- **Network.** Wi-Fi, wired, WireGuard, OpenVPN, hotspots, speed meter, airplane mode and manual/PAC proxy settings.
- **Bluetooth and phone.** Pairing, device batteries, file receive and KDE Connect tray integration (battery, ring, send files).
- **Storage.** Auto-mount (including encrypted drives), MTP/PTP portable devices, Thunderbolt/USB4 authorization, gvfs network shares (`smb://`, `\\server\share`), read-only `.iso`/`.img` mounting and [Disk Usage](programs.md#disk-usage).
- **Printers and software.** Driverless and queued CUPS printing, Software Updates (packages, Flatpaks, firmware) and double-click installation of `.flatpakref`, `.flatpak`, `.pkg.tar.zst` and `.deb` files.

## Privacy and security

The tray shows a red dot for screen sharing, recording or remote input, plus indicators for microphone, camera and location use (see [security.md](security.md#out-of-scope-and-known-gaps)). Settings > Privacy toggles the red capture border, location access (Reprise hosts the GeoClue2 agent), Flatpak clipboard access and remembered app permissions.

Screen sharing, remote control, location, camera and dynamic launcher prompts default to Cancel or Deny. Sandboxed apps cannot access privileged protocols ([security.md](security.md#sandboxed-programs)). A built-in polkit agent handles admin password and fingerprint prompts. Date and Time supports location-based automatic time zones ([programs.md](programs.md#date-and-time-properties)).

## Sharing and remote access

Screen sharing supports full screens or individual windows in browsers and OBS. Remote control tools require consent (showing a balloon when remembered). Deskflow keyboard/mouse sharing, VM shortcut capture and pointer lock/raw motion are supported. Press `Super+Shift+Esc` to reclaim input at any time. Flatpak email requests open your configured mail client.

Reprise also ships an integrated RDP server for single-user sessions and multi-user remote logins under `reprise-login` ([remote-desktop.md](remote-desktop.md)).

## Files

[Explorer](programs.md#explorer) offers five views, thumbnails, live folders, background copies, undo, freedesktop trash, Send To and drag-and-drop. Sandboxed apps use Reprise's Open, Save and Open With dialogs, and browser "Show in folder" selects files in Explorer. Unresponsive mounts time out operations after 15 s without freezing the UI.

## Configuration

First login runs [Welcome](programs.md#welcome) and optional [Import from another desktop](programs.md#import-from-another-desktop) (GNOME or Plasma). `config.toml` reloads live ([configuration.md](configuration.md#if-the-file-has-an-error)), Reprise Settings preserves comments, shortcuts (including modifier-only chords) are rebindable, and third-party tools work via standard protocols ([protocols.md](protocols.md)). Enable `[debug] overlay` for frame times, damage and memory stats. Main-loop stalls log traces to the journal without blocking monitor commits.

## Not yet

- Only one GPU renders and drives displays (`[display] all_gpus = true` tracks other GPUs' monitors without lighting them), and there are no DRM leases for VR headsets.
- No HDR or colour management.
- X11 programs render at scale 1 and scale up on HiDPI displays unless `[display] xwayland_native_scale` is on (Advanced in Reprise Settings sets it); with it on, a program that does not scale itself from `Xft.dpi` or XSETTINGS comes out small.
- No help viewer (`?` buttons are inert).
