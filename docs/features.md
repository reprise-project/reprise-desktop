# Features

Start > Help and Support opens this page. See [programs.md](programs.md) for the programs, [interfaces.md](interfaces.md) for Classic, Blue and Glass, [install.md](install.md) for optional packages and [Reprise's login screen](install.md#use-the-login-manager), and [configuration.md](configuration.md) for the settings file.

Settings > Shortcuts changes the shortcuts below. Fixed are a tap on `Super`, `Super+Shift+Esc`, `Super+Alt+H`, the keys that switch to a text login, and the key gestures under [Accessibility](#accessibility), which can be turned off. Hold `Super` for one second to see all shortcuts.

## Taskbar

- **Place.** Settings > Taskbar, or drag the unlocked bar, puts it on any edge (`[taskbar] position`). Drag its inner edge for more rows (`rows`), or turn on auto-hide.
- **Buttons.** Icons alone, or labels that are grouped when the bar is full, never, or side by side per program (`buttons`). Drag a button to reorder it, and middle-click it for another window. Hold a dragged file on one for 0.5 s to bring its window forward. Hover one for live previews.
- **Menus.** With pinned programs on (Glass), a right click opens the jump list with recent files, windows and Pin, and `Shift`+right-click the window menu. A right click on a file there pins or removes it.
- **Several monitors.** Each has a bar with every button. `per_monitor_buttons` limits it to the windows there, and `all_displays` off keeps the bar on the primary monitor.
- **The bar's menu** cascades or tiles windows and takes it back, opens Task Manager and locks the bar.
- **Tray.** Quiet icons wait behind an arrow. Drag an icon along the row, or onto the arrow to hide it; by keyboard, `Alt+Left` and `Alt+Right` move it. Customize... sets each one, and System Icons there turns off the clock, volume, network and others (`icons_off`). Programs in Wine and other X11 ones put their icons there too.
- **Clock.** A click shows the calendar with your events (needs `evolution-data-server`), a double click Date and Time Properties.

| Keys | What they do |
| --- | --- |
| `Super+1` to `Super+9` | Go to that task button's window, or start the program |
| `Super+T`, `Super+B` | Keyboard to the taskbar (again: the next button, with `Shift` the one before), to the tray |
| `Super+D` | Show the desktop, and back |
| `Super+M`, `Shift+Super+M` | Minimize every window, bring them back |
| `Super+,` (held) | Look at the desktop (`[taskbar] peek`) |

On the taskbar the arrows move, `Enter` opens and `Delete` closes a preview's window.

## Start menu and launcher

Open Start with `Super`, `Ctrl+Esc` or its button. Settings > Start Menu picks the Classic, Blue or Glass menu (`startmenu_style`), edits the Classic menu and Quick Launch (`~/.config/reprise/quicklaunch/`), and sets the places, the power button and the number of frequent programs of the other two.

- **Programs.** New ones appear at once. Two with one name show their maker: "Calculator (Reprise)", "Calculator (GNOME)". A right click has Open file location, Add to Desktop and Uninstall....
- **Control Panel** lists settings programs and the everyday Settings pages. `Delete` hides a page, and Settings > Start Menu shows it again.
- **Recent Items** are shared with GTK programs. A right click takes one file off, and Clear Recent Items at the foot empties the list for every program, and the lines typed in Run. `[privacy] recent_files = false` turns it off.

**Run...** (`Super+R`) starts a program by its command or its name in Start, and opens a path, a folder of your home folder (`documents`), a web address (`www.wikipedia.org`, `localhost:8000`) or one of another program (`mailto:bob@example.com`, `steam://run/1`). `notepad`, `calc`, `mspaint`, `charmap`, `taskmgr`, `explorer`, `control` and `cmd` start Reprise's programs. The arrow lists the last lines typed; `Delete` on one takes it off. When a program fails at once, a box shows the last lines it wrote.

**Search** with `Super+Space`, or by typing in Start:

- Programs by name, by everyday words (`movie`, `email`, `game`) or by maker, settings pages, open windows and files.
- The places in Start's right column, such as `documents`, `computer` or `run`. A name typed whole comes first.
- Sums (`2+3*4`) and units (`5 km in mi`): `Enter` copies the result.
- `restart`, `shut down`, `log off`, `lock`, `switch user`, `sleep` or `hibernate`, typed whole. The first three ask first.
- `uninstall` for the list of installed programs. Start has it among the settings programs, as `Uninstall a Program`.

Files need `plocate` or `fd`; hidden ones are left out. Settings > Search adds text inside files (`[launcher] contents`, needs `localsearch`) and the search providers of GNOME programs.

![Start's search with the answer to 5 km in mi](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/search.webp)

## Windows

`Super`+drag moves a window from anywhere in it, and `Esc` cancels a drag. A double click on the title bar maximizes, or does what `[windows] title_double_click` says. Settings > Window Behavior has the rest of this section.

- **Window menu.** `Alt+Space` or a right click on the title bar: Roll Up, Always on Top, Always Open Here (makes a window rule), Mini View (a small live picture on top), Move to Desktop, Move to Screen and tabs.
- **Tabs.** Drop one title bar onto another, after holding it there a moment. `` Super+` `` and `Super+Page Up`/`Page Down` go through the tabs.
- **Shake** a title bar, or press `Super+Home`, to minimize the others on that monitor; again brings them back (`[windows] shake`, on under Glass).
- **Keys.** `Super+C` centres a window, `Super+Shift+B` hides or shows its frame.
- **Places.** A program opens where you closed it, for each set of monitors (`remember`). A further window that a running program opens, such as a browser's sign-in popup, keeps the size the program gives it.
- **Focus.** New windows don't take the keyboard from you ([security.md](security.md#focus)). Windows without it can be dimmed up to 40% (`dim_inactive`).
- **Hidden windows** of games with vsync run at 30 frames a second (`hidden_frame_rate`, 0 for no limit).
- **Not responding.** Closing such a window offers End Program.

**Window rules** (Settings > Window Rules) match by app ID and title. They set size, position, screen, desktop, state or tab group, or keep the screen on for a full-screen game. Browsers' picture-in-picture windows stay on top on every desktop. For a browser that is not in English, add a rule with its title (`config.example.toml` has one).

## Snapping

Drag a window to a side for half the screen, to the top to maximize, or into a corner for a quarter. Rest on a maximize button, press `Super+Z` or drag toward the top edge for more layouts (`[window_snapping] layouts` for your own). Hold `Shift` while dragging to see the zones of the layout you picked.

![The six layouts that Super+Z shows](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/layouts.webp)

Snap assist then offers your other windows for the free zones. Drag the edge between two snapped windows to resize both.

- `Super`+arrows snap across zones and monitors. `Super+Up` maximizes; `Super+Down` restores, then minimizes.
- `Super+Shift`+arrows move a window to the next monitor.

![Snap assist offering three windows for the free half beside Explorer](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/snap-assist.webp)

## Switching

`Alt+Tab` shows icons with a preview, or live pictures of all windows in four sizes. `` Alt+` `` stays within the focused program. Under Glass, `Super+Tab` opens the 3D switcher ([interfaces.md](interfaces.md#glass-only)).

`Super+W`, a hot corner (`[overview] hot_corner`) or a three-finger swipe up opens the window overview, with the desktops across its top. Click a desktop to see it, or drag a window onto one.

![The window overview with four desktops across its top](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/overview.webp)

**Virtual desktops** are four by default, up to 16 (`[workspaces]`).

- `Super+Ctrl+Left`/`Right`, `Super+Ctrl`+wheel, a three-finger swipe left or right, or the taskbar's pager switches. The arrow keys with `Shift` take the focused window along.
- Drop a task button on a pager number to move its windows there.
- X11 pagers and `wmctrl` work.

## Desktop

The desktop shows Documents, Computer, Home, Recycle Bin and the files of `~/Desktop`, pictures and videos as thumbnails unless `Settings > Background` turns those off. Its `Ctrl+Z` and `Ctrl+Y` are shared with Explorer.

- **New** in its menu lists your templates from `~/Templates` (`XDG_TEMPLATES_DIR`).
- **Icons** stand on every screen and stay on the one you put them on. When it is unplugged they move to the primary screen until it returns.
- **Widgets:** a clock, a calendar and a system meter, from the desktop menu or Settings > Background.
- **Wallpapers** and water are on Settings > Background ([configuration.md](configuration.md#wallpaper)), screen savers on Screen Saver and Lock.

**Launchers and scripts.** A `.desktop` file on the desktop asks for Allow Launching before its first start. After that, files that you drop on it open in its program. A program file or a script asks each time (`confirm_scripts`), and `script_open` says whether a script runs with or without a terminal. A script without the execute permission or a `#!` line opens in an editor, and so does one that a browser or another program opens: it never runs. [security.md](security.md#programs-and-files) has the rules.

**File dialogs** remember folder, view, sort order, size and position for each program. `F5`, `Ctrl+H`, `Ctrl+Shift+N`, `F2`, `Delete` and `Alt`+arrows work as in Explorer. Extensions that Folder Options hides are left off in the list, and File name always shows them. Open also takes a name as the list shows it when only one file has it. Pin to Places adds a folder for GTK programs too. Under Glass, `Alt+D` or `F4` types a path and `Ctrl+E` narrows the folder.

## Clipboard, emoji and screenshots

- `Super+V` opens the last 25 texts and pictures that you copied. They are kept in memory only, without what a password manager marks as secret.
- Text picked in any text field can be pasted with a middle click.
- `Super+.` opens the emoji picker (needs a colour emoji font).
- `Super+Shift+C` picks a colour on screen: a click or `Enter` copies `#rrggbb`.

![The clipboard history with texts and a picture](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/clipboard.webp)

Screenshots go to the clipboard and to `Pictures/Screenshots`. Click the balloon to open one, or use its Edit (Paint) and Show in Folder.

| Keys | Picture |
| --- | --- |
| `PrtSc` | All screens, or the one under the pointer (`[screenshot] screen = "pointer"`) |
| `Alt+PrtSc` | The focused window |
| `Ctrl+Alt+PrtSc` | Its content without the frame |
| `Shift+PrtSc`, `Super+Shift+S` | An area or window that you pick |

To pick by keyboard, `Tab` or the arrows go through the windows, `Shift`+arrows mark an area, `S` marks a screen and `Enter` takes it.

`Ctrl+Shift+Alt+R` starts and stops a recording of the screen under the pointer, and `V` in the `Shift+PrtSc` picker records an area or a window. A window is recorded alone wherever it goes, at the size it had first, until you close it; while it is minimized its last picture stays. Recordings are MP4 files in `Videos/Screencasts`. Settings > Screen Capture sets formats, the delay (0 to 10 s; the key again cancels it), codecs and sound.

## Notifications

Balloons near the tray have action buttons, replies and pictures. The bell (`Super+Shift+N`) opens the history of the session. More than three balloons in 10 s become one.

Mute a program's balloons or sounds in the history's menu or on Settings > Notifications. Do Not Disturb holds balloons back when you turn it on, during `quiet_hours`, and while a window is full screen or the screen is shared. Critical ones always show.

![The notification history](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/notifications.webp)

## Lock, power and session

**Lock** with `Super+L`, from Log Off or from Glass's Shut down menu. Your password or fingerprint unlocks. The lock screen also has Stand By, which the computer's power button opens too, and Switch User under `reprise-login` or SDDM. Restart and Turn Off show there only under `reprise-login`, while nobody else is logged on and there is no autologin, and ask once more when a program has unsaved work. After an automatic login, SDDM opens a second session instead of returning to yours. `[lock] media` shows or hides what is playing.

**`Ctrl+Alt+Delete`** opens the security page: Lock, Switch User, Log Off, Change a Password and Task Manager. From a Remote Desktop client, press `Ctrl+Alt+End`.

**Idle and power.** Settings > Screen Saver and Lock sets the times for the screen saver and the lock, Power Options those for screen off and sleep, on AC and battery. On battery the screen goes off after 5 minutes and the computer sleeps after 20, unless you change it. A program that holds off sleep delays it until the program is done.

- The screen locks before the computer sleeps (`[power] lock_on_sleep`). It can also lock when your phone goes away ([configuration.md](configuration.md#lock-when-away)).
- With another monitor connected, a laptop runs on with its lid closed. Else closing the lid puts it to sleep (Power Options can change this), even when one of your programs holds off sleep. A hold by the system or another user counts: the computer then locks and sleeps later.
- A critical battery hibernates the computer (Power Options can change this), even when one of your programs holds off sleep. If the system or another user holds it off, the computer hibernates once that ends, unless it was plugged in.
- Hold `Shift` in the Turn Off dialog to change Stand By to Hibernate. Classic has it in the list. It shows only where the computer can hibernate.
- Restart Into... starts another system or Firmware Setup once (needs `systemd-boot`).
- Turn Off and Restart offer to install updates that are ready.
- Power Options > Power Meter has the battery's charge limit.

### Log off, turn off and restart

They first ask the programs, and close nothing while one holds them off: Notepad with unsaved text, Terminal with a program running, Explorer during a copy. The prompt names each program and what is unsaved.

- **Cancel** returns to the session as it was.
- **End Now** (`Alt+N`) ends the listed programs, unsaved work included. `Enter` answers Cancel.
- A double click on a listed program brings up its window or its question. Once the text is saved, the job is done or the box it had open is closed, the end goes on by itself. A program that asked inside its window, as Firefox does, or a GTK 3 program that had a box open, as LibreOffice may, is asked only once: close it yourself.
- A backup or an update that holds off the shutdown through logind is listed too, and End Now cannot end it.
- With a critical battery, whatever is left after 5 s is ended. If you plug in the charger before that, the computer stays on and the programs that are still open stay open. If a backup or an update still holds off Turn Off and nobody answers the password prompt, the computer turns off once that ends, unless it was plugged in or went to sleep first.

`[session] restore` (on by default) reopens the apps at the next login, each window in its place, with the files of Notepad and Document Viewer, Explorer's tabs and Terminal's folders. When the last start did not finish, a notice offers `Open Them` instead.

Settings > Startup has the programs that start by themselves. If Reprise crashes, it restarts in place, stays locked if it was locked, and restores your session. If a program crashes with a window open, a notice names it and offers `Start Again`.

## Login screen

`reprise-login` is installed but off ([install.md](install.md#use-the-login-manager)). Settings > Login Manager sets its interface, background, colours, displays and an automatic login ([configuration.md](configuration.md#login-manager)).

Several users can stay logged in, and logging in again returns to your session, also one from [Remote Desktop](remote-desktop.md#remote-logins). `Super+Alt+S` starts the screen reader and `Super+Alt+H` High Contrast. Shut Down and Restart ask for an administrator's password while another user is logged in. If the login screen fails, a text login opens on tty2.

## Displays

Settings > Display sets resolution, scale (1 to 4 in steps of 0.25), rotation, position, color profile and variable refresh rate. A change goes back unless you confirm it. A screen of about 190 dots per inch or more starts at 200%.

- Reprise keeps a layout for each set of monitors, and brings it back when you dock or undock.
- `Super+P` switches between Extend, Duplicate, Only 1 and Only 2.
- Windows of a monitor that goes move to another one, and return with it.
- Night light follows the sun or fixed times. The tray's display icon pauses it and sets each monitor's brightness.
- The screen turns with a convertible (`[display] auto_rotate`, needs `iio-sensor-proxy`). On a handheld or tablet whose panel is mounted turned, the picture starts upright.

## Input

`Shift+F10` or the Menu key opens the menu of whatever has the keyboard. `Alt` or `F10` goes to a program's menu bar and underlines the access keys.

**Keyboard layouts.** `Left Alt+Shift` or the tray icon switches (`[keyboard] layout_per_window` keeps one for each window). Without a layout of your own you get the system's. Num Lock can be on from log on (`num_lock`). Shortcuts work under every layout: a non-Latin one takes the letters of your first Latin layout, and the number row counts as digits with `Super`, `Ctrl` or `Alt`. When a shortcut uses a sign that the key types itself, that one wins: on a French keyboard, `Super+6` is `Super+-` and zooms out.

**Languages.** Reprise's own texts come in English and Hungarian. Add a language that Settings > Region and Language does not list in a terminal. On Ubuntu, run `sudo locale-gen hu_HU.UTF-8` with its own name. On Arch, remove the `#` before its line in `/etc/locale.gen` and run `sudo locale-gen`.

Input methods (`fcitx5`, `ibus`) and an on-screen keyboard (`squeekboard`) need the packages in [install.md](install.md#optional). Touchpad swipes with three or four fingers (`[gestures]`), touchscreens and drawing tablets with their pads work too.

**Touchscreens.** On the desktop, the taskbar, the Start menu and Reprise's own boxes, hold a finger still for half a second to open the right-click menu. A ring closes around the finger while you hold it. On a liquid wallpaper, a held finger pours color instead. Explorer and Notepad open their menus this way too. In other programs' windows, the program decides what a held finger does.

## Accessibility

`Super+Alt+S` starts and stops the Orca screen reader, on the lock and login screens too. There, in password prompts and in a window that takes all shortcuts, Orca's own commands do not work ([security.md](security.md#screen-reader-keys)).

| Tool | How to turn it on |
| --- | --- |
| Magnifier, 1x to 8x | `Super+=` and `Super+-`, `Super+0` for 1x |
| Color filters | `Super+Ctrl+C`: the last one you had, at first grayscale |
| High Contrast | `Super+Alt+H` |
| StickyKeys | `Shift` five times |
| SlowKeys | Hold right `Shift` for 8 s |
| MouseKeys | `Left Alt+Left Shift+Num Lock` |
| Pointer locator | Tap `Ctrl` (`[accessibility] locate_pointer`) |

Settings > Accessibility also has larger text (125% to 200%), BounceKeys and a visual bell, and Settings > Effects has Reduce motion. The magnifier zooms in at the text field you type in, or at the pointer when that moved last. In a Qt program, the magnifier follows the focus only with a screen reader or `QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1`.

## Hardware and network

- **Sound.** Volume for each program in the tray, [Volume Control](programs.md#volume-and-sound) and event sounds.
- **Network.** Wi-Fi, wired, WireGuard, OpenVPN, hotspots, airplane mode, a speed meter on the taskbar, and a manual or PAC proxy.
- **Bluetooth and phone.** Pairing, battery warnings, received files and KDE Connect.
- **Storage.** Encrypted drives, phones and cameras, Thunderbolt, network shares, `.iso` and `.img` files, and [Disk Usage](programs.md#disk-usage).
- **Printers.** Most work without a driver, and every Print dialog has Save as PDF.
- **Software.** Updates, and installation by a double click on a `.flatpakref`, `.flatpak`, `.pkg.tar.zst` or `.deb` file.

## Privacy and security

A red dot in the tray shows screen sharing, recording and remote control. Click it to see which programs, each with Stop. Other icons show the microphone, camera and location in use ([security.md](security.md#out-of-scope-and-known-gaps)).

Prompts for these name the program, and `Enter` alone never allows. Settings > Privacy takes back what you allowed, and sets the red border, location and clipboard access.

![A prompt of a program that asks for the keyboard and the mouse](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/permission.webp)

## Sharing and remote access

- Browsers and OBS can share a screen or a window.
- Remote control tools ask first. You can let one answer [permission prompts](security.md#consent-prompts) too.
- Deskflow shares keyboard and mouse. `Super+Shift+Esc` takes them back at any time, from a virtual machine too.
- [Remote Desktop](remote-desktop.md) opens your session to another computer, and `reprise-login` lets several users log in remotely.

## Not yet

- Only one GPU draws, and monitors on the others stay dark. VR headsets don't work and stay out of the desktop.
- No HDR or colour management.
- X11 programs look soft on HiDPI displays unless `[display] xwayland_native_scale` is on (Settings > Advanced). A program that does not scale itself then comes out small.
- No help viewer: the `?` buttons do nothing.
