# Programs

Reprise comes with its own programs, which match your [interface](interfaces.md). GTK, Qt and X11 programs run beside them. `Shift` with the mouse wheel scrolls sideways.

## Explorer

Explorer is the file manager. Opening a folder that a window already shows brings that window forward; `File > New Window` (`Ctrl+N`) always opens another. `reprise-explorer PLACE` opens a folder from a command line.

![Explorer with Large Thumbnails and the preview pane](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/explorer.webp)

### Browse

- **Views.** Large Thumbnails, Thumbnails, Tiles, Icons, List and Details. Each folder keeps its own view, sort order and columns.
- **Sort and group.** `Arrange Icons By` sorts, and `Show in Groups` there puts headings over the items: by letter, type, size or age, and by artist, album or length in Music.
- **Columns.** In Details, drag a title sideways to move its column and right-click a title to show or hide columns. `View > Choose Details...` lists them all.
- **Move around.** Back (`Alt+Left`), Forward (`Alt+Right`), Up (`Backspace` or `Alt+Up`), the folder tree, and the address bar (`Alt+D` or `Ctrl+L`). Type the first letters of a name to select it.
- **Tabs.** `Ctrl+T` opens one, `Ctrl+W` closes it, `Ctrl+Tab` goes to the next. A middle click opens a folder in a background tab.
- **Preview.** `Space` previews a picture, text or font. The arrow keys step on, and `Enter` opens the file.
- **Hidden items.** `Ctrl+H` shows or hides names with a leading dot and those that `.hidden` lists, on the desktop too.
- **Places.** `Pin to Places` in a folder's menu adds it, for GTK programs and file dialogs too. In Explorer and the Open and Save boxes, also those of sandboxed programs, a click on a pinned folder of a network share connects the share first.

`Tools > Folder Options` sets single or double click, new windows, hidden items, file extensions, tips, the thumbnail cache and Default Programs.

A folder's menu also has `Open in Terminal` and [Disk Usage](#disk-usage).

### Search

`Ctrl+F` or `F3` starts a search by name, and `Esc` clears it. Typing narrows the open folder, and `Enter` searches its subfolders too. If nothing matches, `Search Computer` and `Search Home` go further. This needs `plocate` or `fd`.

A name matches when it holds each word, in any order, whatever the case and accents. With `*` or `?` the text has to match the whole name: `*.txt`, `note?.txt`. These terms narrow the search further, and all of them must hold. They are English in every language:

- `kind:` with `folder`, `document`, `picture`, `music`, `video`, `program` or `archive`.
- `size:` with `>100MB` or `<1KB` (also `>=`, `<=`; `B`, `KB`, `MB`, `GB`, `TB`), or `empty`, `tiny` (up to 16 KB), `small` (1 MB), `medium` (128 MB), `large` (1 GB) or `huge`.
- `modified:` with `today`, `yesterday`, `week`, `month`, `year`, a date as your region writes it, or two dates: `modified:12/1/2026..12/15/2026`.

The search field that file dialogs have in Glass and Onyx takes the same text.

### Drives and network shares

Computer shows drives, network shares, phones and cameras, and under `Shared with Me` the home folders that other people here let you open. Open a drive to mount it, press `F2` to rename it, and choose `Eject` before you unplug it. An `.iso` or `.img` file opens as a read-only drive.

The top folder of a new ext4, btrfs or xfs drive belongs to root. `sudo chown USER /run/media/USER/NAME` makes it yours.

`File > Connect to Server` and the address bar take `smb://`, `sftp://`, `ftp://`, `ftps://`, `dav://`, `davs://`, `nfs://`, `afp://` and `\\server\share`. Network lists the SMB and SFTP servers it finds. File dialogs open the same addresses. This needs `gvfs` ([install.md](install.md#optional)).

### Copy, move and delete

Copy, Move, Delete, `Move To`, `Copy To` and `Send To` run in the background with Pause and Cancel.

- **A name that is taken** asks, with both files' pictures, sizes and dates, and whether they are the same. `Skip the other files that are the same` leaves those out. The replaced file goes to the Recycle Bin.
- **An item that fails** asks Skip, Skip All, Retry or Cancel. A box at the end names what was left out.
- **Undo** is `Ctrl+Z` and Redo is `Ctrl+Y`, on the desktop too. The list holds 100 actions and starts empty in a new session.
- **For good.** `Shift+Delete`, and Delete or Replace on a drive without a Recycle Bin (a network share, a phone), cannot be undone. The question says so, Enter answers it with No, and it comes also when `Display delete confirmation dialog` is off. Both can take earlier steps off the Undo list too.
- **Size of the Recycle Bin.** It holds up to 10% of each drive. Past that, the next Delete erases the oldest items. `Properties` in its menu changes the size, and can erase items after a number of days.
- **Restore.** `Restore` in the Recycle Bin puts an item back, and `Cut` there with `Paste` in a folder puts it into that folder.
- **New folder** is `Ctrl+Shift+N`.

Log Off, Turn Off and Restart wait for these jobs, unless you pick End Now.

### Rename several items

Select them and press `F2`. `Rename` replaces text, puts a text in front, numbers them, or names photos by the date they were taken. The dialog shows each new name first, and one Undo takes all of it back.

Files that belong together get one name: a photo with its raw file, its edits (`.xmp`, `.aae`, `.pp3`, `.dop`) and its short film, or a film with its subtitles. Turn `Keep extensions` off to name every file by itself.

### Sort photos by date

`Sort into Folders by Date...` in `Tools`, and in the menu of a folder in Pictures, moves photos and films into a folder per year (`2024`) or month (`2024-07`). The dialog lists the folders before anything moves, and one Undo takes it back.

The date is the one the camera wrote, else one in the file name, as phones write it (`IMG_20261223_101112`). A photo without a date stays. Folders inside are not looked into. `Use the date modified` sorts every file by its last change. `Take the files that belong to another one along` keeps raw files, edits, short films and subtitles with their photo or film.

### Pictures, music and videos

- `Rotate Clockwise` and `Rotate Counterclockwise` turn JPEG and PNG files without loss, several at once too.
- `Play all` opens a folder's songs or videos in their default player, and a right click offers `Play` for the picked ones. `Add to Playlist` works with players that can queue files, such as Audacious, Strawberry, VLC and Rhythmbox. A folder in Music has `Play Songs`, for up to 1,000 songs in it.
- Details has columns for artist, album, title, track and length in Music, length in Videos, and date taken and dimensions in Pictures. `F5` reads them again. In Music and Videos this needs `ffprobe`.
- Thumbnails of videos, fonts, AppImages and office files need the packages under [Optional](install.md#optional).

### Zip files and other archives

This needs `libarchive` ([install.md](install.md#optional)).

- **Open one** like a folder. Files inside open as read-only copies; a program has to be extracted first. To open archives in another program, choose it with `Open With` > `Always use`.
- **Extract** with `Extract Here`, `Extract to` or `Extract All...`: `zip`, `7z`, `tar`, or a lone `.gz`, `.xz`, `.zst` or `.bz2` file, within these [limits](security.md#programs-and-files). `Extract Here` asks before it replaces a file, as a paste does. The old file goes to the Recycle Bin, or the question says that it is deleted for good. `Ctrl+Z` sends what came out to the Recycle Bin and brings the old files back, but leaves a file that was changed since.
- **Make a zip** with `Send To` or `New > Compressed (zipped) Folder`.
- **Change a zip** with Paste, a drop, `New`, `Delete` and `Rename`, in the window or with a drop on its icon. `Ctrl+Z` takes this back, but not a file that you replaced in the zip, nor a delete of more than 64 items or 256 MiB.
- **Password.** `Add a Password...` encrypts the contents of every file; names, sizes and dates stay readable. `Remove Password...` and `Change Password...` ask for the old one. While a zip has a password, nothing in it can be changed.

Copies for Undo are under `~/.cache/reprise/zip-undo`. A file from an archive that you changed is not lost: a day later it goes to the Recycle Bin.

### Shortcuts and AppImages

- `New > Shortcut...` makes a launcher for a program, a command line or a web address. Its Properties change the command, the start folder and the icon, and `Edit as Text` opens the file in Notepad. Put the path of a Windows program in double quotes.
- `Add to Start Menu` works for an AppImage, a script or another program file. `Remove from Start Menu` takes it away again.
- When a shortcut's program is gone, opening it offers to remove it.
- `Ctrl+V` saves a picture from the clipboard as a file. `Send To > Mail Recipient` attaches files to a new message.
- Drag with the right button to pick copy, move or shortcut.

### Properties and who can open a file

`Alt+Enter` opens Properties: size, permissions, Summary, `SHA-256` and `MD5` checksums, and a folder's icon and picture on Customize.

The General page also sets what the group and everyone else may do with an item you own: `No access`, `Can open`, or `Can open and change`. For a folder, opening means listing it and changing means adding and deleting items. `Also for everything inside` does the same for all in it. New files in the folder take the choice over, copied and moved ones keep their own.

- Hidden items in your home folder keep their rights. Set them one by one.
- Your home folder itself never offers `Can open and change`.
- A closed folder above keeps others out anyway, and the page says so.
- A network drive, or one without ACLs, cannot pass the choice on to new files.

## Notepad

Notepad edits plain text. Beside Find and Replace it has:

- **Keys.** `F3` finds the next match and `Shift+F3` the one before, `F5` puts in time and date, `Ctrl+Z` and `Ctrl+Y` undo and redo 1000 steps. `Ctrl++`, `Ctrl+-`, `Ctrl`+wheel and `Ctrl+0` zoom. Here and in every text field, `Shift+Insert` pastes, `Ctrl+Insert` copies and `Shift+Delete` cuts.
- **Encodings.** UTF-8, UTF-16, Western (CP1252) and Central European (CP1250, ISO 8859-2). A file keeps its encoding and line endings unless you change them in `Save As`. A name without an extension gets `.txt`; put it in double quotes to keep it as typed. If a file opens with the wrong letters, click the encoding in the status bar or use `Format > Read Again As`.
- **Large files.** Over 32 MB a file opens read-only, a page of about 1 MB at a time. `Page Down` and `Page Up` go on past a page's end, `Ctrl+Home` and `Ctrl+End` to the file's start and end. Find and Go To cover the whole file.
- **Changed elsewhere.** If another program changed the file, saving asks first. `Show Other Text` opens that version beside yours.
- **Zip files.** Saving a file you opened from a zip can write it back into the zip. From other archives, or a zip with a password, it goes to `Save As`.
- **Print.** `Ctrl+P` prints up to 500 pages, on network printers too. `File > Print Preview...` shows them, and `File > Page Setup...` sets paper, margins, header and footer. In those, `&f` is the file name, `&p` the page number, `&d` the date, `&t` the time and `&&` an ampersand; `&l`, `&c` and `&r` put what follows at the left, centre or right.
- **Recovery.** Unsaved text is kept in `~/.local/state/reprise/notepad/` a few seconds after you type. After a crash or a power cut, Notepad offers it at the next start. The windows that come back when you log on offer only the text of their own file. If your home folder is not encrypted, the text of a file on an encrypted drive is kept in a hidden file beside it, so the drive counts as in use until you save or close the text.

Settings are in `$XDG_CONFIG_HOME/reprise/notepad.toml`.

## Sticky Notes

Click `+` (`Ctrl+N`) for a new note and `x` to delete one for good. Drag the top strip to move it and an edge to size it. A right click has the edit commands and six colours.

Notes save themselves in `~/.local/share/reprise/notes/` and come back at login, which you can turn off in Settings > Startup.

## Image Viewer

Image Viewer opens PNG, JPEG, GIF, BMP, WebP, TIFF, ICO, QOI, PNM, HDR, OpenEXR, JPEG XL and AVIF files, and HEIC with `libde265` installed. It refuses pictures that need over one-eighth of the memory or 512 MiB. A TIFF with several pages shows its first, and the status bar says how many there are.

- **Step and zoom.** `Left` and `Right`, `Page Up` and `Page Down` or the wheel step through the folder; `Home` and `End` go to its first and last picture. `Ctrl++`, `Ctrl+-` and `Ctrl`+wheel zoom, `Ctrl+0` is 100% and `Ctrl+1` fits the window. `Ctrl+Left` and `Ctrl+Right` move a wide picture sideways.
- **Turn and flip.** `Ctrl+R`, `Ctrl+L`, `Flip Horizontal` and `Flip Vertical` change a JPEG in its file without coding the picture again. Any other picture turns on screen, and the viewer asks whether to save it when you go on.
- **Save a copy.** `File > Save As...` (`Ctrl+S`), `Image > Resize...` and `Image > Crop` write PNG, JPEG XL, JPEG or BMP. Copies keep the date taken, the camera, the title and keywords and an RGB color profile. A BMP keeps none of these, and a cropped copy holds nothing of what was cut off.
- **Crop.** Drag a frame, or pick `Square`, `3:2`, `4:3`, `4:5` or `16:9`. The arrows move the frame, `Shift`+arrows size it, and `Ctrl` with either goes one pixel. `Enter` saves, `Esc` cancels.
- **Slideshow.** `F5` starts it and `F11` is full screen. `Space` pauses, `T` shows titles, `Esc` ends. A right click sets the pace, Shuffle and Loop.
- **Print.** `Ctrl+P` prints as large as the margins allow, or with Page Setup's `Actual size` at the size the file states.
- **More.** `Alt+Enter` opens Properties, `Ctrl+C` copies, `Delete` moves to the Recycle Bin and `Shift+Delete` erases. `Edit` opens Paint. `Set as Desktop Background` takes PNG, JPEG, BMP, WebP, JPEG XL and AVIF, for all screens or this one.

## Document Viewer

Document Viewer opens PDF files up to 1 GiB, with a password too. It never changes them. Links and form fields do nothing.

- **Pages.** `Left` and `Right` turn the page, `Home` and `End` go to the first and last, and `Ctrl+G` goes to a number. A document opens again at the page you left, unless `[privacy] recent_files` is off.
- **Zoom.** `Ctrl++`, `Ctrl+-` and `Ctrl`+wheel zoom. `Ctrl+0` is 100%, `Ctrl+1` fits the page and `Ctrl+2` its width. `Ctrl+Left` and `Ctrl+Right` move a wide page sideways.
- **View.** `View` has two pages side by side, Thumbnails and Bookmarks. `Ctrl+L` and `Ctrl+R` turn the pages on screen.
- **Full screen.** `F11` or `F5` shows one page on black. The arrows, `Space` and a click go on, `Esc` ends it.
- **Text.** Drag over a page to pick text, or press `Ctrl+A` for all of it, and copy it with `Ctrl+C`. A drag beside the pages moves them. `Ctrl+F` finds, `F3` goes to the next match and `Shift+F3` to the one before.
- **Save and print.** `File > Save a Copy...` (`Ctrl+S`) copies the file as it is. `Ctrl+P` prints each page at its own size, or with Page Setup's `Fit to page` as large as fits. A PDF printed from a protected one has no password.

Under Glass, press `Alt` or `F10` for the menu bar here and in Image Viewer, or keep it with `File > Menu Bar`.

## Paint

A left click paints in the primary colour, a right click in the secondary. `Colors > Edit Colors...` mixes others.

![Paint with an open text box](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/paint.webp)

- **Tools.** Select, eraser, fill, colour picker, magnifier, pencil, brush, airbrush, text, line, curve and shapes. `Enter` finishes a polygon or a curve. By keyboard, `Tab` goes between tools, options and colours, the arrows move, `Space` picks, and `Shift+Space` or `Ctrl+Enter` sets the secondary colour.
- **View.** `Ctrl`+wheel zooms from 10% to 800%, `Ctrl+1` fits the picture into the window, and `View > Show Grid` shows the pixels from 400% on.
- **Edit.** `Edit > Copy To...` saves the selection as a file, `Edit > Paste From...` puts a file onto the picture, a drag out of a web page puts its picture there, and `Ctrl+Z` undoes up to 50 steps. `Image` has flip, rotate, resize, skew, crop, Invert Colors, Grayscale, Sepia, Brightness/Contrast, Blur, Sharpen and Hue Shift, for the selection or the whole picture.
- **Files.** Paint opens what Image Viewer does and saves PNG, JPEG, JPEG XL and BMP. PNG and JPEG XL keep transparency. A saved picture keeps its date taken, camera, keywords and color profile, but not in a BMP, and Paint asks before a save loses something else.
- **Print.** `Ctrl+P` prints at 96 dpi, or with Page Setup's `Fit to page` as large as fits.
- **Scan.** `File > From Scanner or Camera...` scans through SANE. `Preview` shows the page, `Scan` opens it as a new picture.

After a crash, Paint offers the unsaved picture from `~/.local/state/reprise/paint/`, or, when your home folder is not encrypted, for a file on an encrypted drive from a hidden file beside it.

## Calculator

`View` switches between Standard, which works from left to right (`2 + 3 * 4 = 20`), and Scientific, which knows precedence and parentheses (`14`). Results have 12 significant digits.

`Enter` or `=` calculates, `Esc` is C, `Delete` CE, and `Ctrl+H` shows the history. Memory keys are `Ctrl+L` (MC), `Ctrl+R` (MR), `Ctrl+M` (MS), `Ctrl+P` (M+) and `Ctrl+Q` (M-). Scientific also takes `^`, `!` and letters: `s`, `o` and `t` for sin, cos and tan, `n` for ln, `l` for log and `p` for pi.

## Character Map

Pick a font and a Unicode block, or search by name or code point (`U+20AC`). A double click collects characters, `Copy` copies them. When the font lacks what you search for, the window names one that has it.

## Terminal

`reprise-terminal` is a tabbed terminal (`TERM=xterm-256color`). `-e program args...` runs a command and `--working-directory=DIR` opens in a folder.

| Keys | Command |
| --- | --- |
| `Ctrl+Shift+T`, `Ctrl+Shift+W`, `Ctrl+Tab` | New tab, close tab, next tab |
| `Ctrl+Shift+N` | New window |
| `Ctrl+Shift+Space` | New Tab menu |
| `Ctrl+Shift+C`, `Ctrl+Insert` | Copy |
| `Ctrl+Shift+V`, `Shift+Insert` | Paste |
| `Ctrl+Shift+A` | Select all |
| `Ctrl+Shift+F`, `F3`, `Shift+F3` | Find, next match, the one before |
| `Shift+Page Up`, `Shift+Page Down` | Scroll |
| `Shift+Home`, `Shift+End` | To the top, the bottom of the output |
| `Ctrl+=`, `Ctrl+-`, `Ctrl`+wheel, `Ctrl+0` | Zoom, usual size |
| `Ctrl+Shift+,` | Settings |

- **Tabs.** `+` opens a shell in the same folder, and its arrow lists your profiles and the hosts of `~/.ssh/config`. Drag tabs to reorder them, middle-click one to close it. `Options > General > Tabs (new windows)` can put them in the title bar.
- **Select and paste.** A middle click pastes the selected text. Hold `Shift` to select in a program that uses the mouse. A paste of several lines asks first. Dropped files insert their paths.
- **Links.** `Ctrl`+click opens one.
- **Settings.** Shell, cursor, scrollback (10000 lines), font, colours, Glass transparency and profiles, kept in `$XDG_CONFIG_HOME/reprise/terminal.toml`.
- **Still busy.** While a tab runs a program or an `ssh` session, closing it asks first, and Log Off, Turn Off and Restart wait.
- **Failed at once.** A profile that fails within 5 seconds, or a host that drops the connection, leaves its tab open: `R` runs it again, `Enter` closes it.

## Reprise Settings

Press `Super+I` to open Reprise Settings. Names that end in `...` open a program of their own. `Login Manager` shows only when `reprise-login` is installed.

![The Appearance page with the Teal scheme picked](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/settings.webp)

- **Personalize.** Appearance, Background, Screen Saver and Lock, Fonts and Icons, Effects.
- **Taskbar and Windows.** Taskbar, Start Menu, Search, Window Switcher, Virtual Desktops, Window Behavior, Window Rules.
- **Display and Sound.** Display, Night Light, Sound, Screen Capture, Notifications.
- **Devices.** Keyboard, Shortcuts, Mouse, Touchpad, Mouse Pointer, Tablet, Thunderbolt, Bluetooth..., Printers....
- **Accessibility.** Text and Keys, Pointer and Alerts, Magnifier and Filters.
- **Network.** Connections..., Airplane and Proxy, Remote Desktop.
- **System.** Power Options..., Startup, Default Programs, Privacy, Date and Time..., Region and Language, User Accounts..., Login Manager, Software Updates..., Advanced, Backup.

Type as the window opens, or press `Ctrl+F`, to search pages and controls. `Restore Defaults` takes the current page's keys out of `config.toml`. A display change goes back after 15 s unless you confirm it. `Backup` exports your settings to a file and imports one; before an import, it saves the old ones as `~/.config/reprise/reprise-settings-before-import.toml`.

`reprise-settings` takes `--page <slug>` (such as `display`), `--focus <control>`, `--export FILE` and `--import FILE`. `--help` lists the pages.

## Volume and sound

- **The speaker icon** in the tray opens the volume, a slider for each program that plays, the output device and media controls.
- **Sounds and Audio Devices** sets the default devices, disables those you don't use, tests levels, and picks what happens when a device connects (`[sounds] on_connect`).
- **Volume Control** adds balance and a Recording view.

Two monitors with sound, or the speakers and a TV, can share one sound card that plays on one of them at a time. Both are in the device lists while something is plugged in, and the sound moves to the one you pick.

`[sounds] allow_boost = true` raises sliders and volume keys up to 150%.

## Network Connections

The tray icon shows the link, tells you when a network needs a sign-in page, and has `Wi-Fi`, which turns that alone on or off, and `Airplane Mode` for Wi-Fi, mobile broadband and Bluetooth. Network Connections manages adapters, Wi-Fi with hidden networks and hotspots, WireGuard, OpenVPN imports and 802.1X Enterprise (`PEAP`, `TTLS`, `TLS`; it asks for a `Domain` and a CA certificate).

- **Addresses.** `Details...` on an adapter's Status sheet shows them. `Properties...` sets the address, gateway and name servers, from DHCP or typed.
- **Whose connection.** One that you make or join is yours and works only while you are logged in. `nmcli connection modify NAME connection.permissions ""` gives it to every user. A key that is kept in your keyring still needs you logged in.
- **Hotspot.** `Create Hotspot...` opens with the name, security and band of your last one. An empty password keeps the saved one, so your phone joins again.
- **802.1X logins.** `Login...` in the network's `Properties` opens the saved login to correct a field.
- **WireGuard.** Commands in an imported file (`PreUp`, `PostUp`, `PreDown`, `PostDown`) do not run; the import names them. When a tunnel sends IPv6 traffic past it, the list and a balloon say so: right-click the tunnel and pick `Keep IPv6 in the Tunnel...`. Where that is not offered, add `::/0` to the `Allowed IPs` in its `Properties`.
- **WEP** can't be set up here. A saved WEP network connects with the key in its profile: `nmcli connection modify NAME wifi-sec.wep-key-flags 0 wifi-sec.wep-key0 KEY`.

### Network passwords

`reprise-netagent` asks for the keys, passwords and PINs of networks and VPNs that NetworkManager does not keep itself.

- A connect that you start opens the box at once. For one that starts by itself, a balloon has `Connect...`. Nothing is asked while the screen is locked.
- `Remember` keeps the password in the keyring; without it, each connect asks. For a connection shared by all users, its own setting decides.
- A refused key asks again, and the new one takes the old one's place once the connection is up. A WireGuard connection comes up with a wrong key too: connect again within half a minute to be asked, or type the key in its `Properties`.
- A MACsec connection with a wrong key comes up but passes no traffic. Connect again within half a minute, or delete the key with `secret-tool clear connection-uuid UUID setting-name macsec`.
- `Manage saved network keys` in the task list (`Saved Network Keys...` in `Organize` under Glass) lists the kept ones and removes them.

## Bluetooth Devices

Pair, connect, rename and remove devices with the buttons or a right click. A balloon warns when a device's battery is low (`[bluetooth] battery_warning`, 15%). Files that a paired device sends go to `Downloads` after you accept each one, once `receive_files` is on under `Options` (needs `bluez-obex`). One that cannot be saved there waits in `~/.local/share/reprise/received` and moves when Reprise next starts.

The tray icon comes with a Bluetooth adapter. Without one, open Bluetooth Devices from Start or Settings.

## Power Options

Power Options sets power profiles, timeouts on AC and battery, battery alarms, the charge limit, and what the lid and the buttons do. `Keep Awake` holds off the screen saver, lock, screen off and suspend while it is checked. The battery's tray menu has the profiles and `Keep Awake` too.

The low and critical battery warnings show even over a full-screen window and under Do Not Disturb. The tray icon comes with a battery; `Always show icon on the taskbar` brings it without one.

## Printers

Printers shows printers and their queues. The Add Printer Wizard adds USB and network printers, and `Properties` sets sharing, port, paper size, duplex and colour. Scanners that SANE finds are listed below, those on the network with `sane-airscan`; `F5` looks for them again. A tray icon shows while something prints.

## Task Manager

Open it with `Ctrl+Shift+Escape` or from the taskbar menu. `task_manager` names another program for both.

![Task Manager's Performance tab](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/task-manager.webp)

- **Applications** lists running programs, then the `Background` ones, `Reprise processes` and your other processes. Each row opens to its processes.
  - `End Task` closes a program and `End Process` ends a process. `End Now` comes when a program does not respond for 5 s.
  - A right click has `Switch To`, `Go To Process`, `End Process Tree`, `Show in Folder` and more. `New Task...` opens the Run box.
- **Processes** lists your processes, and every user's with `Show processes from all users`. `Connections` counts its TCP and UDP sockets. `TCP In` and `TCP Out` leave out UDP (QUIC, HTTP/3), for which the kernel keeps no numbers. All three are blank for other users' processes.
- **Details...** (`Alt+Enter`) opens a sheet for one process: times, memory, threads, open files and network connections. What the system keeps from you reads `Access denied`.
- **Performance** graphs CPU, memory, disk, network, GPU (NVIDIA needs NVML) and sensors. A disk's pane warns when its slot or cable holds it back.
- **Networking** lists every TCP and UDP socket with its process, addresses and traffic. `Hide listening`, `Hide loopback` and `Group by process` shorten the list, and `Remote Host` looks up names.
- **Services** lists your systemd user services, and the system's with `Show system services`. `Start`, `Stop` and `Restart` act on the picked one, a right click has `Start at Login`, and `Enter` opens its log. `Ctrl+F` filters.
- **Users** lists who is logged on and from where. `Log Off` ends a session, `Disconnect` sends it to the background, locked. Another user's session needs an administrator's password.

`File > Show details for all processes` asks for an administrator's password. It then fills in what is kept from you, such as disk use, open files and the owners of sockets, until you turn it off or close Task Manager. A busy process with very many open files can keep its sockets off the list; those show `Unknown`. `End Process` and `End Process Tree` ask for the password each time for other users' processes, such as what you started with `sudo`, unless they end along with yours. If you are no administrator, those keep running, and the question says how many.

`View > Select Columns...`, or a right click on a column title, picks the columns; drag a title to move one. `View > Update Speed` sets how often the lists change. `Esc` closes Task Manager.

## User Accounts

Change your name, picture, password and fingerprints. Administrators also add and remove accounts, ask for a new password at the next log on, and let an account log on from another computer ([remote-desktop.md](remote-desktop.md#remote-logins)), which is off for a new account.

- An account that is still logged on has to be logged off before `Remove`, which offers it. You choose what happens to its files. Those in shared folders go to root, and its scheduled jobs are removed ([security.md](security.md#programs-and-files)).
- Under `reprise-login`, the `Password` tab also sets your [Remote Desktop password](remote-desktop.md#remote-desktop-password).

## Software Updates

Software Updates looks for system, Flatpak, snap and firmware updates at login and every six hours. Nothing installs by itself, but snapd still refreshes snaps on its own schedule. On a metered connection, only Check Now and Install download.

- Pick the updates and press Install. On Arch, system packages are updated all together.
- If a Flatpak update brings others along, replaces an app by another one or asks for [wide access](security.md), the window shows it first, and a second Install goes on.
- After a kernel or Reprise update, a balloon says that a restart or a log off is due (`[updates] restart_notice`).

### Install and uninstall programs

- **Install.** Open a `.flatpakref`, `.flatpak`, `.pkg.tar.zst`, `.pkg.tar.xz` or `.deb` file. The sheet says when the program is already there, also in another version, and offers `Run` for a Flatpak. `Only for me` installs a Flatpak without an administrator. A `.flatpakref` names the hosts it adds as sources, and is refused without a signing key or `https://`.
- **Uninstall** a program with `Uninstall...` in its menu in Start or the launcher, or pick it from the list that `Uninstall a Program` in Start opens. The list has system packages, Flatpaks, snaps, AppImages and Wine programs, but not what the system or another package needs.
- `Its settings too` moves a Flatpak's folder, `~/.var/app/ID`, to the Recycle Bin, and forgets its permissions and keyboard shortcuts. Other programs' settings stay. snapd removes a snap's folders and keeps a copy for 31 days.
- Afterwards the sheet names packages that nothing needs any more, and `Clean Up...` removes unused Flatpak runtimes.

## Disk Usage

Disk Usage finds the largest files and folders. Open it from a folder's menu in Explorer or with `reprise-diskusage FOLDER`; `Browse...` picks another place. A right click has `Open in Explorer` and `Move to Recycle Bin`. Other drives in the folder show without a size, and folders that you can't open read `Cannot be read`.

`Clean Up...` lists what can go, each with its size:

- the Recycle Bins and thumbnails, which are checked at first
- program caches (`~/.cache`), but for data that exists nowhere else, such as Evolution's mail
- Flatpak runtimes that nothing uses
- downloaded packages: on Arch all but the two newest versions (needs `pacman-contrib`), on Ubuntu all
- system logs older than 45 days

It shows the list and asks again before it removes anything. Packages and logs need an administrator's password.

## Scheduled Tasks

Scheduled Tasks, under `System Tools` in Start, manages your systemd user timers: `Run Now`, `Stop`, `Enable`, `Disable`, `Properties` and `View Output`.

- **New Task...** runs a command every 5, 10, 15 or 30 minutes, hourly, daily, on weekdays, weekly, monthly, once, at log on or once per startup. The program runs without a shell, so `~`, `*` and `|` mean nothing to it: for those, run `sh` with the arguments `-c "COMMAND"`. A log-on task runs 30 s after each log on to a desktop, not at an SSH login; one from an earlier version does so after its next `Edit...`. The task is kept as `reprise-task-NAME` in `~/.config/systemd/user`. `Edit...` and `Delete` work on these tasks alone.
- **Copy a Folder To...** fills in a task that copies a folder to another drive or share. It deletes nothing there, leaves newer files alone, and fails when the drive is not connected.
- **Missed runs.** Tasks run while you are logged in, or always after `loginctl enable-linger`. With `Run it later when it was missed`, a missed task runs once, 30 s after the next log on.
- **Failed runs** raise a notification with `View Output`.

## Font Viewer

Font Viewer shows `.ttf`, `.otf`, `.ttc`, `.woff` and `.woff2` files in samples from 12 to 72 px. `Install` copies a font to `~/.local/share/fonts`, and `Remove` takes one of yours to the Recycle Bin.

## Date and Time Properties

Double-click the clock for the calendar, the clock, the time zone and internet time. `Set time zone automatically` (`[time_zone] automatic`, off by default) follows your location through `geoclue`.

## Welcome

Welcome opens at the first login, and later from Accessories. It picks the interface, light or dark, text size, your picture and the background, and shows the shortcuts. Next leaves a page as it is. If GNOME or Plasma left settings, it offers to [import](#import-from-another-desktop) them first.

## Import from Another Desktop

Open it from Accessories, Settings > Backup or Welcome. It reads GNOME's settings (with the `dconf` program) or Plasma's (`~/.config`), changes nothing there, and writes what you check into `config.toml`.

| Source setting | Reprise target |
| --- | --- |
| Wallpaper (with dark variant) | `[wallpaper] image`, `position` |
| Dark style | `[appearance] mode = "dark"` |
| Keyboard layouts, model, options, repeat | `[keyboard]` |
| Mouse and touchpad speed, gestures, buttons | `[mouse]`, `[touchpad]` |
| Text scaling / forced font DPI | `[accessibility] text_size` |
| Night light state, warmth, schedule | `[night_light]` |
| Pointer theme and size | `[cursor]` |
| Double-click time, workspaces, hot corner | `double_click_ms`, `[workspaces] count`, `hot_corner` |
| Favorites / pinned launchers | Quick Launch, `[taskbar] pinned` |

Greyed settings have no counterpart. Set your own keyboard shortcuts again on Settings > Shortcuts.

## Other system tools

- **Safely Remove Hardware** in the tray ejects drives, disk images, phones and cameras, and says when you can unplug them. `[drives] on_insert` sets what a plugged-in drive does.
- **Phone.** With KDE Connect, a tray icon shows the phone's battery, rings it and sends files.
- **Low disk space.** A balloon warns below 5% (`[storage] low_space_percent`) or 1 GiB on the disk of your home folder or `/`.
- **Thunderbolt devices.** A new one asks Authorize Once, Always Authorize or Ignore. Settings > Thunderbolt lists them.
- **Password Prompt** asks for an administrator's password or fingerprint. It is titled Run As when a program starts as another user.
- **Screen Recorder** under Accessories (`reprise-screenrecorder`) starts or stops a recording of the screen under the pointer into `Videos/Screencasts` ([`[recording]`](configuration.md#recording)). `reprise-record` is the command for scripts.
- **Magnifier** (`reprise-magnifier`) zooms in at 2x or back out, and **Screenshot** (`reprise-screenshot`) opens the screenshot picker.
- **About Reprise** shows hardware, display and uptime, with `Copy`. `Save Report` writes a text file for a bug report to Documents and sends nothing. It holds no names of computer or user and no messages of the log, only the time, program and place in the code of the last 300 warnings and errors.
