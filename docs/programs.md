# Programs

Reprise bundles built-in programs that match your active [interface](interfaces.md). GTK, Qt and X11 apps run alongside them.

## Explorer

Explorer is the default file manager.

### Browse and search

Switch between five views (Thumbnails, Tiles, Icons, List, Details) and sort by name, size, type or date. In Details, drag a column title sideways to move its column, Name staying first; a folder's column order is kept with its widths, while the Recycle Bin, Computer and search results take theirs back when the listing changes. `Esc` drops a dragged title where it was. Right-click a column title to show or hide a folder's columns (Name always shows); `More...` and `View > Choose Details...` list them all to show, order with `Move Up` and `Move Down`, and size by the picked column's width. A hidden column stays hidden in every folder, and a sort by it goes back to Name. Navigate with the folder tree, task pane, Back, Forward, Up (`Backspace` or `Alt+Up`; `Alt+Up` also works in the address bar and search field) and the address bar (`Alt+D` or `Ctrl+L`). In list and tile views, letters typed within a second select the first entry that starts with them; Task Manager's Performance list does the same.

Press `Ctrl+H` to toggle dotfiles and `.hidden` entries across Explorer and the desktop. Open `Tools > Folder Options` to set click mode, window reuse, hidden items, known file extensions (shown by default; the desktop and Settings > Background follow the same `[folders] hide_extensions`), infotips, the thumbnail cache and Default Programs (`File Types` tab).

Use `Ctrl+T` for a new tab, `Ctrl+W` to close, `Ctrl+Tab` to switch, and middle-click to open folders in a background tab. Press `Ctrl+F` or `F3` to search by name using `plocate` or `fd` (`Escape` clears). When nothing in the folder matches, `Search Computer` and `Search Home` search the whole file system or your home folder for the same text.

Right-click a folder for `Open in Terminal` (`terminal`), `Pin to Places` or [Disk Usage](#disk-usage). Favorites share `$XDG_CONFIG_HOME/gtk-3.0/bookmarks` with GTK apps and portal dialogs.

### Connect drives and network shares

Places lists Desktop, Documents, Home, Computer, Network and Recycle Bin. Computer shows drives, `gvfs` mounts and USB phones or cameras. Open a drive to mount it, press `F2` to relabel via `UDisks2`, or choose `Eject` (blocked for system, swap, LVM and RAID volumes). Opening `.iso` or `.img` files prompts to mount them read-only.

Use `File > Connect to Server` or the address bar for `smb://`, `sftp://`, `ftp://`, `ftps://`, `dav://`, `davs://`, `nfs://`, `afp://` or `\\server\share` via `gvfs`. Network lists SMB and SFTP servers discovered via `gvfs` and Avahi.

### Manage files and archives

Copy, move, delete, `F2` rename (including bulk find-and-replace or numbering), Move To, Copy To, Send To and Copy as Path run in the background with Pause, Cancel and `Ctrl+Z` undo (shared with the desktop; a new session starts with none). `Ctrl+Y` or `Edit > Redo` redoes what Undo took back, until a new action; an Undo that erased an item, removed a folder or rewrote a zip leaves nothing to redo. A Delete that removes anything for good (`Shift+Delete`, or a drive without a Recycle Bin) takes off the history the actions Undo would replay on what it removed, and everything before them. A folder copy asks Skip, Retry or Cancel about each item inside that it cannot copy and goes on with the rest; Cancel removes what it copied. A move to another drive copies, then removes at the source only what it copied, as it read it: an item skipped, changed while it was moved or that cannot be removed stays where it was. When the job ends a box names what a move left where it was or a copy left out (a skipped item, a pipe or socket); a file that changed while it was moved stays whole, and Undo treats its move as a copy. A folder pasted or dropped into itself is refused before anything is copied. While file jobs run, Explorer inhibits log off and shutdown.

`New > Shortcut...` creates a launcher, selected but not opened for a rename, as the wizard named it. A web address is named after its host, then after the page's title when it loads within 3 seconds (with curl), and shows the default browser's icon. A command line shows the icon of its program's desktop entry, when it has one. `Ctrl+V` saves clipboard images in `[screenshot] format` (falling back to PNG). `Send To > Mail Recipient` attaches files via `xdg-email`. Extract `zip`, `7z` and `tar` archives (`Extract Here`, `Extract to` or `Extract All...` into a folder you pick) within safety [limits](security.md#programs-and-files), or compress to `.zip`. `New > Compressed (zipped) Folder`, here and on the desktop, makes an empty zip, and files dropped or pasted onto a zip go into it as copies, the replace prompt asking about each name it already holds. `Ctrl+Z` takes a paste, drop or New back out of the zip, and refuses once anything it put there changed. A paste that replaced one of the zip's files, put more than 64 items or 16 KiB of their names into the folder at once, or brought in a folder holding links, cannot be undone and leaves nothing earlier to undo. In a compressed folder of a zip you may write, `Paste`, a drop and `New` (a folder, text document or compressed folder, named past what it holds) put files into that folder of the zip the same way, and `Delete` (always asked, as it removes for good) and `Rename` (`F2`, refused for a name the folder holds) change its entries. `Ctrl+Z` puts deleted entries back from a copy kept under `~/.cache/reprise/zip-undo`, and renames an entry back; it refuses once anything took their place or changed, or another file took the zip's place. A save from Notepad or Paint into the zip keeps that Undo. The copy lasts as long as its Undo entry: an Undo refused for now (a name taken since, no room) keeps both, its box saying where the copy is, and the copy goes once Undo puts the entries back, the entry falls off the 100 that Undo keeps, an action that cannot be undone clears the history, or a new session starts. An Undo that can never land (the zip gone from a folder still there, or another file in its place, the copy changed), or a Delete the history could not record, moves the copy beside the zip as `<name> deleted items.zip` and says so, and Undo goes on to what came before. A Delete waits up to 30 seconds for an undo history another program holds, its progress dialog saying it waits, and a window closed meanwhile waits for it. The copies take at most 2 GiB together; a Delete past that cannot be undone. A Delete of more than 64 items at once or of more than 256 MiB of files cannot be undone and says so before it runs; one whose copy cannot be made deletes nothing and asks again, saying why. Either, once it runs, leaves nothing earlier to undo. On the desktop files go into a zip by a drop onto its icon, either button, and an archive's icon menu has `Extract All...`, `Extract Here` and `Extract to`, and a lone zip you may write `Add a Password...`, or `Remove Password...` and `Change Password...`, as in a folder window, run by Explorer. A read-only zip takes no drop, in a folder window or on the desktop. An archive opens as a read-only compressed folder unless you chose a default program for its type (`Open With` > `Always use`): browse it (an address below the archive, such as `~/pack.zip/docs`, typed in the address bar or Run opens that folder of it), open a file (a read-only copy under `~/.cache/reprise/archives`, removed on the first open a day later and left out of Recent files), copy entries out (`Copy` then `Paste`, `Copy To Folder...`, or a drag onto a folder or the desktop: the entries come out into a fresh folder under `~/.cache/reprise/archives` first, with a progress dialog, then copy in as any file does, asking before they replace one; a drag takes up to 1 GiB, comes out as it starts, and reaches only programs outside a sandbox; each keeps its date and mode), `Extract` on the selection to copy it into the folder holding the archive the same way, or `Extract all files` from the task pane (`Extract All...` in the File menu and the background menu). A password-protected zip asks for its password when it opens, once per window, and when it is extracted; after Cancel its window says it is password-protected, with `Enter Password...` to ask again. `Add a Password...` on a zip you may write encrypts the contents of every file in it with a password typed twice; names, sizes and dates stay readable, and copies made before are left as they were ([security](security.md#programs-and-files)). A zip that cannot take one (holding no file with anything in it, a link or special file, or with other hard links to it) says why before any password is asked. On a zip with a password, `Remove Password...` asks for it and writes every file again without one, and `Change Password...` asks for it, then for a new one twice; a wrong password keeps the box up to try again. A password added, removed or changed leaves nothing earlier to undo. A program inside one (an executable, a script, a launcher or a Windows program, such as `.sh`, `.py`, `.exe`, `.bat`, `.jar` or an AppImage) does not open from there: extract the folder first.

Press `Space` to preview pictures, text, fonts or thumbnails (arrows step, `Enter` opens). Drag-and-drop works with the desktop and Flatpaks (right-drag picks copy, move or shortcut). Recycle Bin uses freedesktop trash with per-drive size and age limits. `Alt+Enter` (`Properties`) shows permissions, Summary, `SHA-256`/`MD5` Checksums and Shortcut tabs. A folder's Customize tab sets its icon and its picture, which `Space` shows, and which Thumbnails view, the file dialog's Thumbnails view and the desktop show standing in an open folder. Both are kept in the folder's `.directory` (`Icon=`, `X-Reprise-Picture=`, a path relative to the folder when the picture is inside it), so they move with the folder; an icon or picture set through GNOME's metadata (`metadata::custom-icon`, `metadata::reprise-folder-picture`) shows where the `.directory` names none.

Explorer serves `org.freedesktop.FileManager1`, updates folders live, uses the freedesktop thumbnail cache and runs external PDF, video and font thumbnailers inside `bubblewrap`.

## Notepad

Notepad edits plain text with Find (`F3`), Replace, Go To, Time/Date (`F5`), Word Wrap, status bar (`Ln`, `Col`), zoom from 10% to 500% (`Ctrl+Plus`, `Ctrl+Minus`, `Ctrl+0`), `Format > Font` and 1000-step `Ctrl+Z`/`Ctrl+Y` undo.

It opens files up to 32 MB in UTF-8 (with or without BOM), UTF-16 LE/BE (with BOM) and Western (CP1252), preserving encoding and line endings unless changed in `Save As` (which appends `.txt` unless quoted). Open's Encoding box reads a file as the encoding picked; on Auto-Detect a BOM decides, else a file that is valid UTF-8 opens as UTF-8 and any other as CP1252. A larger file opens read-only a page (about 1 MB) at a time: its title says `(Read-only)`, editing, `Save` and printing are greyed, and the status bar names the page. `Down`, `Page Down` or the wheel past a page's end shows the next page, `Up`, `Page Up` or the wheel past its start the one before, and `Ctrl+Home` and `Ctrl+End` the file's first and last. Find and Go To cover the whole file, lines and columns counted from its start; Auto-Detect reads the encoding and the line break (LF, CRLF or CR) from the first page only. A count, search or copy that runs long shows its progress in a box whose Cancel stops it. `Save As` copies the file byte for byte in its own encoding, as it is on disk up to its size when opened, and the window goes on from the copy. A file that grows, changes, shrinks or is replaced on disk while open this way says so once. A CP1252 document holding a character CP1252 lacks is not saved until you agree to save it as UTF-8. Saves are atomic. Saving over a read-only file says so and opens `Save As` on its name; for a file opened from a compressed folder, `Open` and `Save As` start in the folder holding the archive. Saving a file opened from a zip compressed folder asks whether to update the zip: `Yes` writes the text into it on a background job (with a progress dialog and Cancel), `No` opens `Save As`. After one `Yes`, later saves of that document update the zip without asking, and closing it with unsaved changes asks one question whose `Yes` updates the zip. Tar and 7z archives go through `Save As`, and so does a password-protected zip, whose save says it cannot be updated before `Save As` opens. `File > Print...` (`Ctrl+P`) prints the text wrapped between the margins in the document's font; `File > Page Setup...` picks the paper, orientation, margins in millimetres, and a header and footer, printed in the top and bottom margins (none by default). In them `&f` is the file name, `&p` the page number, `&d` the date, `&t` the time and `&&` an ampersand; `&l`, `&c` and `&r` put what follows at the left, centre or right, and text before them is centred. Print lists the printers CUPS has queues for and the driverless (IPP Everywhere and AirPrint) printers avahi-daemon finds on the network; CUPS makes a temporary queue for one of those when it is printed on. It prints up to 500 pages at a time. `File > Print Preview...` shows the pages as they print, one at a time: `Page Down` and `Page Up` turn them, `Ctrl+Home` and `Ctrl+End` go to the first and last, Zoom In shows a page at its printed size, Print... opens Print on the same pages and `Esc` closes it. While the text has unsaved changes, Notepad holds off Log Off, Turn Off and Restart. Settings, the page setup included, save in `$XDG_CONFIG_HOME/reprise/notepad.toml`, and crash recovery files save in `~/.local/state/reprise/notepad/`. On the next start Notepad offers each one; Yes opens its text as an unsaved Untitled document, or in a new window when a file or unsaved text is already open. A damaged one offers a copy with the unreadable characters replaced. One over 256 MB opens read-only a page at a time, as a larger file does: `Save As` copies the text out and then lets the recovery file go, closing asks first, and `No` discards it.

## Sticky Notes

Sticky Notes opens frameless coloured notes. Click `+` (`Ctrl+N`) to add, `x` to delete, drag the top strip to move, drag edges to resize and right-click for edit commands and six colours. A new note opens at the top right of the screen, clear of the desktop icons.

Notes auto-save in `~/.local/share/reprise/notes/` and reopen at login via `reprise-notes --restore` (toggle in Settings > Startup).

## Image Viewer

Image Viewer opens PNG, JPEG, GIF, BMP, WebP, TIFF, ICO, QOI, PNM, HDR, OpenEXR, JPEG XL and AVIF files (including animated GIF, PNG and WebP), refusing images over one-eighth of RAM or 512 MiB. The window opens large enough to show the picture at 100% where the screen has room.

Step through folders with `Left`/`Right`, `Page Up`/`Page Down`, scroll wheel, `Home` or `End`; a picture opened from a compressed folder steps through the pictures beside it in the archive, each copied out as it shows. Zoom with `+`, `-`, `Ctrl`+wheel, `Ctrl+0` (fit) or `Ctrl+1` (100%). `Image > Rotate Clockwise`/`Rotate Counterclockwise` (`Ctrl+R`/`Ctrl+L`), `Flip Horizontal` and `Flip Vertical` turn a JPEG in its file without coding its picture again: the first Exif segment's orientation is rewritten (added to its first IFD if it has none, or in a new Exif segment for a JPEG without one), later Exif segments and an XMP orientation are set to match, and every other byte is kept. The file is replaced atomically, keeping its mode and a symlink's target. Any other picture, an animation, a read-only file, a JPEG whose Exif cannot be read or has no room for an orientation, a JPEG whose last Exif segment (the one decoders read) states another facing than its first or none, and a picture opened from a compressed folder rotate on screen only, the status bar saying so; Flip is greyed for them, since the view turns but does not mirror. Moving to another picture, opening one or closing while such a turn shows asks whether to save it: `Yes` opens `Save As`, and a close goes on once it saves; `No` goes on without the turn. Such a turn holds off a log off, and a slideshow holds on it. A file another program changed since it opened is not turned and shows as it is now. `File > Save As...` (`Ctrl+S`) writes the picture as shown, turned as the view is, as PNG or JPEG XL (transparency kept), JPEG or BMP (drawn on white), with Paint's quality row for JPEG. It writes the picture as decoded for the screen: 8 bits a channel in sRGB, with the color of a partly transparent pixel held premultiplied, so a nearly clear pixel keeps little of its color; a color profile, Exif and other details are not kept. A file another program changed since it opened is saved as it is now. Replacing a file asks first, saying what is lost when it is the picture shown. A slideshow holds while Save As or a question is up. Toggle fullscreen with `F11` and run a 3-second slideshow with `F5`. Use `Ctrl+O`, `Ctrl+C`, `Delete` (not for a picture opened from a compressed folder), `Edit` (Paint), `Show in Folder` and `Set as Desktop Background` (PNG, JPEG, BMP, JPEG XL, AVIF; a picture opened from a compressed folder is first copied to `~/.local/share/reprise/backgrounds`, since its read-only copy is removed a day later). `File > Print...` (`Ctrl+P`) prints the picture as it is turned, at the size the resolution its file states gives it (96 dpi when it states none), or as large as fits between the margins with Page Setup's `Fit to page`; a picture larger than the margins is always shrunk to fit. `File > Page Setup...` sets the paper, margins and scaling for the session. `File > Print Preview...` shows the page as it prints.

## Document Viewer

Document Viewer opens PDF files up to 1 GiB, read-only. Pages scroll in one column; step through them with `Left`/`Right`, `Home`/`End`, the toolbar's page field or `Ctrl+G`, and zoom with `Ctrl++`, `Ctrl+-`, `Ctrl`+wheel, `Ctrl+0` (100%), `Ctrl+1` (fit page) or `Ctrl+2` (fit width). `View > Thumbnails` and `View > Bookmarks` show the pages or the document's outline in a sidebar. Links and form fields are drawn and inert; there is no text selection or search yet, and a document protected by a password is refused. A file that can't be opened says why in a box and leaves the document that was showing. A page that can't be drawn shows a message in its place. The pages are read and drawn by a separate process that can't open files, use the network or run longer than its deadline. `File > Print...` (`Ctrl+P`) prints one page to a sheet at its own size, or as large as fits between the margins with Page Setup's `Fit to page`; a page larger than the margins is always shrunk to fit. `File > Page Setup...` works as in Image Viewer; `File > Print Preview...` opens on the page being read.

## Paint

Paint provides select, eraser, fill, colour picker, magnifier, pencil, brush, airbrush, text, line, curve and shape tools (left-click draws primary colour, right-click draws secondary). `Colors > Edit Colors...` offers 48 basic and 16 custom colours.

Move selections, Cut/Copy/Paste PNG data, flip, rotate, resize (with a choice of Nearest neighbor, Bilinear, Bicubic or Lanczos), skew, crop, zoom 1x to 8x with pixel grid and undo up to 50 steps (`Ctrl+Z`). The Image menu's Invert Colors, Grayscale, Sepia, Brightness/Contrast, Blur, Sharpen and Hue Shift change the selection, or the whole picture with none selected, as one step; their dialogs preview on the picture once the fields hold still, unless the picture is too large to follow, and Paint takes no input until a kept effect is done. Paint reads all Reprise image formats, saves PNG, JPEG and BMP atomically (a read-only file through `Save As`; for a picture opened from a compressed folder, `Open` and `Save As` start in the folder holding the archive, saving one from a zip first asks whether to update the zip (once per picture; closing it with unsaved changes asks one question whose `Yes` updates the zip), and `Set as Desktop Background` first copies it to `~/.local/share/reprise/backgrounds`), and stores crash recovery PNGs in `~/.local/state/reprise/paint/`. On the next start Paint offers each one by its picture's name; Yes opens it as an unsaved Untitled picture, and No sends it to the Recycle Bin as `<name> (recovered).png`, or says it stays to be offered again when the bin refuses it. `File > Print...` (`Ctrl+P`) prints the picture at 96 dpi, or as large as fits between the margins with Page Setup's `Fit to page`; a picture larger than the margins is always shrunk to fit. `File > Page Setup...` sets the paper, margins and scaling for the session. `File > Print Preview...` shows the page as it prints.

## Calculator

Switch between Standard (immediate execution: `2 + 3 * 4 = 20`) and Scientific (operator precedence and parentheses: `14`) in `View`, displaying 12 significant digits.

Keys: digits, `.`, `+ - * /`, `Enter`/`=`, `Escape` (C), `Delete` (CE), `Backspace`, Scientific keys (`^`, `!`, `s`, `n`, `p`), memory (`Ctrl+L` MC, `Ctrl+R` MR, `Ctrl+M` MS, `Ctrl+P` M+, `Ctrl+Q` M-), `Ctrl+C`/`Ctrl+V` and `Ctrl+H` history.

## Character Map

Browse every glyph in any installed font, filter by Unicode block, search by name or code point (`U+20AC`), double-click to collect characters and click `Copy`.

## Terminal

`reprise-terminal` is a tabbed terminal (`TERM=xterm-256color`, `COLORTERM=truecolor`). Pass `-e program args...` to run a command directly.

Click `+` for a shell in the current directory, or its arrow for profiles and `~/.ssh/config` hosts. Drag tabs to reorder, middle-click to close, or set `Options > General > Tabs (new windows)` to `In the title bar` for Reprise window tab groups.

Scroll with the bar, wheel or `Shift+Page Up`/`Page Down`, and search scrollback with `Ctrl+Shift+F`. Selection copies to primary selection (hold `Shift` in mouse-aware apps). Paste strips control characters (prompting on multiline unless bracketed paste is on), and dropped files insert shell-quoted paths. Supports OSC 0/2 titles, write-only OSC 52 clipboard (up to 1 MiB), BEL alerts and OSC 8 links (`Ctrl+click` opens `http`, `https`, `mailto` and local `file://` via `xdg-open`). Right-click for Copy, Paste, Select All, Find and New Tab, with Open Link and Copy Link Address on top over a link.

Configure shell, cursor, scrollback (default 10000 lines), font (its size at 100% text; the cells grow with `[accessibility] text_size`), colours, Glass transparency and profiles in Settings (`$XDG_CONFIG_HOME/reprise/terminal.toml`, with window size in `$XDG_STATE_HOME/reprise/terminal.toml`).

While any tab runs a program other than its shell in the foreground (a build, `ssh`, `tmux attach`, `less`), Terminal holds off Log Off, Turn Off and Restart, as closing that tab asks first; a program started with `exec` replaces the shell and holds nothing.

Shortcuts: `Ctrl+Shift+T` (new tab), `Ctrl+Shift+W` (close tab), `Ctrl+Shift+N` (new window), `Ctrl+Shift+C`/`V` (copy/paste), `Ctrl+Shift+F` (find), `Ctrl+Tab` (next tab), `Ctrl+=`/`-` (zoom).

## Reprise Settings

Press `Super+I` to open Reprise Settings (34 pages across seven groups). Rows ending in `...` open standalone tools. `Login Manager` appears only when `reprise-login` is installed.

- **Personalize.** Appearance, Background, Screen Saver & Lock, Fonts & Icons, Effects.
- **Taskbar & Windows.** Taskbar, Start Menu, Search, Window Switcher, Virtual Desktops, Window Behavior, Window Rules.
- **Display & Sound.** Display, Night Light, Sound, Screen Capture, Notifications.
- **Devices.** Keyboard, Mouse, Touchpad, Cursor, Tablet, Thunderbolt, Bluetooth..., Printers....
- **Accessibility.** Text & Keys, Pointer & Alerts, Magnifier & Filters.
- **Network.** Connections..., Airplane & Proxy, Remote Desktop.
- **System.** Power Options..., Startup, Default Programs, Privacy, Date and Time..., Region & Language, User Accounts..., Login Manager, Software Updates..., Advanced, Backup.

Press `Ctrl+F` to search pages and controls. `Restore Defaults` clears the current page's keys from `config.toml`. Display changes revert after 15 s unless confirmed. `Login Manager` saves `/etc/reprise/login.toml` via `pkexec`. `Backup` exports settings to `reprise-settings-YYYY-MM-DD.toml` and backs up prior state to `~/.config/reprise/reprise-settings-before-import.toml` on import.

CLI options: `reprise-settings --page <slug>` (such as `display` or `fonts-and-icons`), `--focus <control>`, `--export FILE` and `--import FILE`; `--help` prints them with every page name.

## Volume and sound

Click the tray speaker icon for master volume, per-app sliders and mutes, output switching, default devices and media controls. A program playing several things under different media names (two tabs, two tracks) gets a slider for each, named after the program and what it plays ("Firefox: Song title"), here and on the Applications tab; a name cut short shows whole in a tip. Sounds and Audio Devices configures defaults, disables unused devices and sets `[sounds] on_connect` (`playback`, `playback_and_recording` or `keep`). Volume Control adds balance, Recording view and hardware Advanced Controls. `[sounds] allow_boost = true` raises sliders and volume keys up to 150%.

## Network Connections

The tray icon shows link status, captive portal balloons and `Airplane Mode` (toggles Wi-Fi, mobile broadband and Bluetooth). Network Connections manages adapters, Wi-Fi (including hidden networks and hotspots), WireGuard (with key generation), OpenVPN imports and 802.1X Enterprise (`PEAP`, `TTLS`, `TLS`, requiring `Domain` with a CA certificate). WEP profiles can't be made here. A network joined from the list becomes your own profile, its key or password kept in the keyring when it was joined while the keyring was unlocked, else in the profile ([security.md](security.md)); a key retyped later moves into the unlocked keyring, and a hotspot's key is kept the same way. A hotspot, a WireGuard connection or a VPN first made or imported here is your own profile too. It connects only while you are logged in; `nmcli connection modify NAME connection.permissions ""` makes it every user's, but a key kept in your keyring still needs you logged in.

Each session runs `reprise-netagent`, NetworkManager's secret agent, which asks for the secrets a profile leaves to an agent:
- **What it asks.** A box asks for a WPA, SAE or WEP key, a LEAP password, an 802.1X password, private key password or smart card PIN (one PIN per card for the key and certificates a TLS profile keeps on it, in the same box as a key file's password), a WireGuard private or preshared key, a PPPoE, DSL or mobile broadband password, a SIM card's PIN, or a MACsec pre-shared key (CAK, 32 hexadecimal digits, the box showing its key name). VPN secrets come from the VPN plugin's auth dialog, drawn in the same box, or in the plugin's own window when it has no other mode.
- **When.** The box opens for a connect you start, in front when this session's Network Connections started it. An autoconnect that needs a secret shows a balloon instead, whose `Connect...` asks. A connect started elsewhere (`nmcli`) boxes behind the focused window, and only in the session in front of its seat. Nothing is asked while the screen is locked.
- **Where secrets live.** A secret the profile keeps itself stays in NetworkManager, as a network joined from the list while the keyring is locked or missing does. One the profile leaves to the agent is kept in the keyring (gnome-keyring or another Secret Service), and the next connect reads it from there without a box. A locked keyring shows its unlock prompt only for a connect you started; gnome-keyring's unlock prompt opens in front of Network Connections, with the close box alone, so it can't be minimised while the connect waits on it.
- **Remember.** `Remember this key` (`Remember this password` for a password) shows on profiles only you use: checked, the secret is kept in the keyring; unchecked, it is asked at every connect. On a profile shared with every user the row is greyed and the profile's own setting decides. Without a keyring the row is greyed too. A WireGuard key kept in the keyring is retyped in the connection's `Properties`.
- **A refused key.** When NetworkManager rejects a secret or asks for it again before the connection it answered comes up, the agent doesn't answer from the keyring again: the box says the key was not accepted, and what you type replaces the kept copy once the connection comes up; Cancel or a failed connect leaves the kept copy. A WireGuard or WEP connection may come up whatever the key, so a connect within half a minute of the last one asks once: cancel the box and the next connect reads the keyring.
- **Saved Network Keys.** `Manage saved network keys` in the folder's tasks (under Glass, `Saved Network Keys...` in `Organize`) lists each network whose keys the keyring keeps, with its type; a network whose connection was deleted reads `Removed connection`. The list reads the keyring's item attributes, never a key. A locked keyring shows its unlock prompt first; cancelled, the dialog says the keyring is locked, and keys in a second keyring that stays locked are left out. `Remove` asks first, naming what goes. On a connection that is yours alone it sets the network's kept keys to be asked at every connect, as clearing Remember does, then deletes them from the keyring; on a connection shared with other users only your copy is deleted and the connection's settings stay, so the next connect asks you.
- **A wrong MACsec key** still connects, but passes no traffic, so nothing tells it from a right one. Connect again within half a minute and the box asks again. Later, delete the kept key in the keyring's manager, or with `secret-tool clear connection-uuid UUID setting-name macsec`, and connect again: the box asks.

Reprise doesn't run nm-applet's autostart entry (`nm-applet.desktop`, a copy in `~/.config/autostart` included), whose agent would answer in reprise-netagent's place.

## Bluetooth Devices

Pair, connect, rename and monitor devices through BlueZ, with low-battery balloons at `[bluetooth] battery_warning` (default 15%, `0` off). Enable `[bluetooth] receive_files` (off by default, requires `bluez-obex`) on `Options` to accept Object Push transfers into `Downloads` after confirmation.

## Power Options

Configure power profiles, AC/battery timeouts, battery alarms, charge limits, lid/button actions and `Keep Awake` (blocks screen saver, lock, screen off and idle suspend while checked). The battery tray menu switches profiles and toggles `Keep Awake`.

## Printers

View printers and queues, add USB or network printers with the Add Printer Wizard, and configure sharing, ports, paper size, duplex and colour under `Properties`. A tray icon tracks active print jobs.

## Task Manager

Open with `Ctrl+Shift+Escape` or the taskbar menu (override with `task_manager`).

- `Applications` lists the running programs over your other processes, with a line counting both. A program is the app scope Reprise started it in, or the windows of one app id from a program Reprise did not start (from an ssh session, a service or D-Bus activation). Each row expands (its arrow, `Right` and `Left`, or a double-click on a program without windows) to its processes, children under their parents; a program row adds up its processes. Columns: `Name`, `PID`, `CPU`, `Memory`, `Swap`, `Disk` (read and write per second), `GPU` and `GPU Mem`; each title carries the machine's total for it, and a click on one sorts each level by it. `End Task` (`End Now` after 5 s, or at once for a program `Not Responding`; a program that answers with a box of its own, such as a save prompt, is offered `End Now` only once it stops responding, and closing that box with the program still running ends the wait), `Switch To` and `New Task...` (the Run box, also `File > New Task (Run...)`) act on a program, `End Process` on a process, both confirmed. Right-click a program (or press the menu key) for `Switch To`, `Minimize`, `Maximize` (on its first window), `End Task` and `Go To Process`; a process for `Open File Location`, `End Process`, `End Process Tree` (it and every process under it) and `Properties`. `End Now` ends a program Reprise did not start only when it is the user's own process and no service's.
- `Processes` lists PID, CPU, memory and optional `Threads`, `Disk` (reads and writes together, or `Disk Read/s`, `Disk Write/s`, `Disk Read Total` and `Disk Write Total` apart), `GPU`, `GPU Mem` and `Command Line` columns, with confirmed `End Process`. `View > Select Columns...` picks the columns and orders them with `Move Up` and `Move Down`; dragging a column title sideways moves it too (`Esc` drops it where it was). Image Name stays first, and the order is kept. Right-click a process for `Open File Location` and `Properties` of its program file.
- `Performance` graphs CPU (combined or per core), Memory/swap, Disk, Network, GPU (NVIDIA needs NVML) and Sensors. Each device row shows its model and reading; every network interface but loopback is listed, an adapter that is down greyed. Each pane lists its figures (speeds, caches and power policy; memory modules from udev's DMI record; a disk's type, serial and partitions with their mounts and usage; a GPU's clocks, power and PCIe link; an adapter's link speed and addresses) in a column beside the graphs in a wide window and under them in a narrow one, which scrolls when they don't fit. A figure that can't be read shows a dash.
- `Services` lists your systemd user services (and, with `Show system services`, the system's) with their status and startup. Units systemd generates from XDG autostart entries are left out, since Reprise starts those programs itself (Settings > Startup lists them). A `Filter:` field narrows the list by name or description and `Show only failed` keeps the failed ones. `Start`, `Stop` (confirmed) and `Restart` run on the selected one; a system service goes through polkit, which may ask for a password. Right-click for `Start at Login` on a user service and `Open Log` (also `Enter` or a double-click), its last 200 journal lines.

Updates every second (configurable under `View > Update Speed`, paused while minimized) and saves preferences in `~/.local/state/reprise/taskmgr.toml`.

## User Accounts

Change your name, picture, password and `fprintd` fingerprints (`Fingerprints` tab). Admins can add or remove accounts and require a password change at next login ([security.md](security.md#programs-and-files)). Under `reprise-login`, the `Password` tab also sets your Remote Desktop password (`reprise-accounts --remote-password`, [remote-desktop.md](remote-desktop.md#remote-logins)).

## Software Updates

Checks system, Flatpak and firmware updates at login, every six hours and on device or Flatpak changes. Nothing installs automatically. Detects external kernel updates or `/run/reboot-required` to prompt for restart (or log off if `/run/reboot-required.pkgs` lists only Reprise), toggled via `[updates] restart_notice`.

Opening `.flatpakref`, `.flatpak`, `.pkg.tar.zst`, `.pkg.tar.xz` or `.deb` launches `reprise-updates --install FILE`. `Uninstall...` in Start or the launcher runs `reprise-updates --uninstall DESKTOP-FILE`. Essential packages and Reprise itself cannot be removed.

## Disk Usage

Open from Explorer or `reprise-diskusage FOLDER` to scan largest files and folders on the same mount (counting hard links once, skipping symlinks). Right-click for `Open in Explorer` or `Move to Recycle Bin`. `Browse...` scans another drive or folder. A low disk space balloon's `Clean Up...` opens it on that disk with Clean Up over it (`reprise-diskusage --cleanup FOLDER`).

`Clean Up...` lists what can go, each with its size: the Recycle Bin (every drive's), the thumbnail cache (`$XDG_CACHE_HOME/thumbnails`), program caches (the rest of `$XDG_CACHE_HOME`), crash dumps (counted through `coredumpctl`, never removed: the system owns them) and the Flatpak runtimes `flatpak uninstall --unused` would remove. Only the Recycle Bin and thumbnails start checked. OK shows what goes, each folder by its path and each runtime by its ref, and asks again; nothing is removed before that Yes. At Yes, Flatpak is asked again and only the listed runtimes it still calls unused go; the system installation asks for a password. A box then says how much was freed and names each part that could not be removed, with the reason. A cache folder or thumbnail cache is left alone when it is a link, someone else's, a drive's root (other than `~/.cache` itself, which may be a subvolume or tmpfs), the home folder or above it, or holds the config, data or state folder or one of your folders (Documents, Pictures...) or where one of them links to, or when there is no home folder. Nothing under them is followed through a link or into another mounted drive.

## Scheduled Tasks

Open from `Start > All Programs > System Tools` to manage systemd user timers with live status (`Ready`, `Running`, `Failed`, `Stopped`, `Disabled`), `Run Now`, `Stop`, `Enable`, `Disable`, `Properties` and `View Output` (last 200 `journalctl --user-unit` lines).

`New Task...` writes `reprise-task-NAME.timer` and `.service` in `~/.config/systemd/user` (`$XDG_CONFIG_HOME/systemd/user`) for every 5, 10, 15 or 30 minutes, hourly, daily, weekly, monthly, one-time or at-log-on (30 s delay) schedules, passing arguments literally. `Once per startup, at log on` runs 30 s after the first log on of each boot only (a stamp in `~/.local/state/reprise/schedtasks`; later log ons read `Skipped, as it already ran since startup`) and needs `reprise-schedtasks` on PATH. Tasks run while logged in unless `loginctl enable-linger` is set, and skip missed runs. A run that fails raises a notification (the service's `ExecStopPost=` runs `reprise-schedtasks --failed NAME`). `Edit...` (the same box; unit names stay) and `Delete` act only on tasks created via `New Task...`, and Edit refuses one whose files were changed by hand.

## Font Viewer

Default viewer for `.ttf`, `.otf`, `.ttc`, `.woff` and `.woff2` files, showing metadata and 12 to 72 px samples. `Install` copies to `~/.local/share/fonts` and runs `fc-cache`.

## Date and Time Properties

Double-click the clock for calendar, clock, time zone and NTP settings. The calendar starts its week on the LC_TIME locale's first weekday, and the Date & Time tab names that locale with today's short date in it. `Set time zone automatically` (`[time_zone] automatic`, off by default) updates via `geoclue` (at most hourly) when location is enabled and passwordless polkit permission is granted.

## Welcome

Runs on first login (`Start > Programs > Accessories > Welcome`) to pick interface, light/dark mode, text size and review active `[[keybinds]]`.

## Import from Another Desktop

Open from Accessories, Settings > Backup or Welcome to read GNOME (`dconf dump /`) or Plasma (`~/.config`) settings read-only and write checked entries into `config.toml`.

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

Settings without a Reprise equivalent (12/24-hour clock, input methods, GTK/icon themes, fonts, disabled key repeat, title bar buttons) appear greyed out.

## Other system tools

- **Safely Remove Hardware.** Ejects drives, phones and cameras. `[drives] on_insert` sets plug-in action (`"ask"`, `"mount"`, `"open"`, `"nothing"`).
- **Phone.** KDE Connect tray battery, ring and file send.
- **Low disk space.** Warns below `[storage] low_space_percent` (default 5%) or 1 GiB, with Open, Clean Up... (Disk Usage's Clean Up on that disk) and, while the Recycle Bin holds something, Empty Recycle Bin.
- **Thunderbolt devices.** Prompts to Authorize Once, Always Authorize or Ignore (manage in Settings > Thunderbolt).
- **Run As.** Polkit password and fingerprint prompt.
- **Remote Desktop server.** `reprise-rdp` (`app-org.reprise.RemoteDesktop`) serves RDP sessions ([remote-desktop.md](remote-desktop.md), [security.md](security.md#remote-desktop)).
- **Screen recorder.** `reprise-record` writes MP4s to `Videos/Screencasts` via [`[recording]`](configuration.md#recording) and the portal ([security.md](security.md#sandboxed-programs)).
- **Remote logins.** `reprise-login-rdp` handles incoming RDP logins under `reprise-login` ([security.md](security.md#remote-logins)).
- **About Reprise.** Hardware, display and uptime summary with `Copy`.
