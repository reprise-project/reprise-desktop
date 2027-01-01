# reprisekit's own strings. An & marks the next letter as the access key: keep one in a
# translation, on a letter of the translated word.

## Numbers in UI text when the formats locale is C or POSIX, does not load, or has no decimal
## separator: the separator between digit groups and before the fraction.
number-group-separator = ,
number-decimal-separator = .

## Sizes
# A size under a kilobyte.
size-bytes =
    { $bytes ->
        [one] { $bytes } byte
       *[other] { $bytes } bytes
    }
# A size of a kilobyte or more: three significant digits, cut rather than rounded. $places is
# "hundredths", "tenths" or "whole"; $unit is kb, mb, gb or tb.
size-short =
    { $places ->
        [hundredths] { NUMBER($n, minimumFractionDigits: 2, maximumFractionDigits: 2, useGrouping: "false") }
        [tenths] { NUMBER($n, minimumFractionDigits: 1, maximumFractionDigits: 1, useGrouping: "false") }
       *[whole] { NUMBER($n, maximumFractionDigits: 0, useGrouping: "false") }
    } { $unit ->
        [kb] KB
        [mb] MB
        [gb] GB
       *[tb] TB
    }

## Dialog buttons
ok = OK
cancel = Cancel
apply = &Apply
close = Close
# Of a file dialog.
open = &Open
save = &Save
restore-defaults = Restore &Defaults
yes = &Yes
yes-to-all = Yes to &All
no = &No

## Shared by the programs
# Beside the text size, on Settings > Text and Keys and in Welcome.
text-size-restart = Some programs need a restart.
changed-on-disk =
    { $name } has changed on disk since you opened it.
    Save anyway?
# In place of changed-on-disk when nothing has the file's name any more. Yes writes it again.
gone-from-disk =
    { $name } was deleted, moved or renamed since you opened it.
    Save it again under this name?
# Why a document was not saved, ending a sentence that names it ("notes.txt was not saved: ...").
folder-away = its folder is not there. Its drive may be locked or unplugged.
already-exists =
    { $path } already exists.
    Do you want to replace it?
# A file's name in its window's title while it is not saved: the mark comes first, where a narrow
# task button still shows it.
unsaved-name = *{ $name }
save-as = Save As
filter-all-files = All Files (*.*)
filter-pictures = Pictures (*.png;*.jpg;*.jpeg;*.bmp;*.jxl;*.avif)
encode-stopped = The picture stopped encoding before it was done.
# Why a program holds off a log off, beside its window's title in the list of programs that must close.
picture-saving = The picture is still being saved
picture-save-unread = A message about saving the picture has not been read
file-not-found = This file cannot be found. It may have been moved or deleted.
password-to-open = '{ $name }' is password-protected. Type its password to open it.
password-wrong = The password is not correct.
caps-lock-on = Caps Lock is on.
# In the empty password field of a box that came up while the person types in another window.
type-here-cue = Click here to type
# What a screen reader adds to the question of such a box.
asks-elsewhere = This window does not have the keyboard. Switch to it to answer.
# Enter came after keys typed before the box was ready, so nothing was sent.
keys-too-early = Keys came too early, so the field was cleared.
# Enter or the button came in a file dialog (one row) or Open With (two) after text typed as the
# window came up.
keys-before-prompt = This window came up as you typed. Check your choice, then confirm it again.
wpa-key-rule = A WPA key is 8 to 63 characters, or 64 hexadecimal digits.
# A level beside or under its slider, also read as the slider's value, a zoom in a status bar, and
# a list's percent cell as a reader hears it.
percent = { NUMBER($percent, useGrouping: "false") }%
could-not-open = Could not open { $name }
could-not-mount = Could not mount { $name }
cannot-create = Cannot create { $name }: { $why }
error-deleting = Error Deleting File or Folder
new-compressed-folder = New Compressed (zipped) Folder
# After Add to Start Menu on an AppImage; $folder is the Start menu's folder the entry is in.
start-menu-added = '{ $name }' was added to the Start menu, in { $folder }.
# The Undo row naming what it undoes; $kind is move, rename, delete, copy, extract, compress, new, rotate, rights (who can open a file), shortcut (Create Shortcut or Send To > Desktop), sort (Sort into Folders) or restore.
undo-kind = { $kind ->
    [move] &Undo Move
    [rename] &Undo Rename
    [delete] &Undo Delete
    [copy] &Undo Copy
    [extract] &Undo Extract
    [compress] &Undo Compress
    [new] &Undo New
    [rotate] &Undo Rotate
    [rights] &Undo Permissions
    [shortcut] &Undo Create Shortcut
    [sort] &Undo Sort
   *[restore] &Undo Restore
}
# The Redo row naming what it redoes; $kind as for undo-kind.
redo-kind = { $kind ->
    [move] Red&o Move
    [rename] Red&o Rename
    [delete] Red&o Delete
    [copy] Red&o Copy
    [extract] Red&o Extract
    [compress] Red&o Compress
    [new] Red&o New
    [rotate] Red&o Rotate
    [rights] Red&o Permissions
    [shortcut] Red&o Create Shortcut
    [sort] Red&o Sort
   *[restore] Red&o Restore
}

## A message box's list
# The last line of a list that leaves items out.
msgbox-more =
    { $count ->
        [one] and 1 more item
       *[other] and { $count } more items
    }

## Airplane mode when a hardware switch holds the radios off
airplane-mode = &Airplane Mode
airplane-killed = Turned off by a hardware switch

## The edit menu of a text box
edit-undo = &Undo
edit-redo = &Redo
edit-cut = Cu&t
edit-copy = &Copy
edit-paste = &Paste
edit-delete = &Delete
edit-select-all = Select &All

## A sticky note: its strip buttons and its colours
note-new = New Note
note-delete = Delete Note
note-yellow = &Yellow
note-green = &Green
note-pink = P&ink
note-purple = Purp&le
note-blue = &Blue
note-white = &White

## Find and Replace
find-what = Fi&nd what:
find-replace-with = Re&place with:
find-next = &Find Next
find-replace = &Replace
find-replace-all = Replace &All
find-match-case = Match &case
find-direction = Direction
find-up = &Up
find-down = &Down
find-title = Find
# text is what was looked for.
find-not-found = Cannot find "{ $text }"

## Save changes, asked with Yes, No and Cancel before a changed document closes. $kind is text
## or picture; $name is the document's file name, or Untitled.
save-changes =
    { $kind ->
        [picture] The picture in the { $name } file has changed.
       *[text] The text in the { $name } file has changed.
    }
    Do you want to save the changes?
# A document out of a compressed folder: Yes writes the changes into $archive.
save-changes-archive =
    { $kind ->
        [picture] The picture in the { $name } file has changed.
       *[text] The text in the { $name } file has changed.
    }
    Do you want to update the compressed folder { $archive } with the changes?

## The Font dialog
fontdlg-title = Font
fontdlg-font = &Font:
fontdlg-style = Font st&yle:
fontdlg-size = &Size:
# What a screen reader calls the lists under the three fields.
fontdlg-font-list = Font
fontdlg-style-list = Font style
fontdlg-size-list = Size
fontdlg-sample = Sample
fontdlg-regular = Regular
fontdlg-italic = Italic
fontdlg-bold = Bold
fontdlg-bold-italic = Bold Italic

## Page Setup
pagesetup-title = Page Setup
pagesetup-paper = Paper
pagesetup-size = Si&ze:
pagesetup-orientation = Orientation
pagesetup-portrait = P&ortrait
pagesetup-landscape = L&andscape
pagesetup-margins = Margins (millimeters)
pagesetup-left = &Left:
pagesetup-right = &Right:
pagesetup-top = &Top:
pagesetup-bottom = &Bottom:
pagesetup-header = &Header:
pagesetup-footer = &Footer:
pagesetup-scaling = Scaling
pagesetup-actual-size = A&ctual size
pagesetup-fit-to-page = Fit to &page
pagesetup-preview = Preview
pagesetup-not-a-number = Enter each margin as a number of millimeters.
# mm is a whole number of millimeters.
pagesetup-no-room = The margins overlap or run off the paper. Leave at least { $mm } mm for the page between them.
paper-letter = Letter
paper-legal = Legal
paper-executive = Executive
paper-a3 = A3
paper-a4 = A4
paper-a5 = A5
paper-envelope-10 = Envelope #10
paper-envelope-dl = Envelope DL

## Print
printdlg-title = Print
printdlg-printer = Printer
printdlg-name = &Name:
printdlg-status = Status:
printdlg-where = Where:
printdlg-comment = Comment:
printdlg-ready = Ready
printdlg-printing = Printing
printdlg-stopped = Paused
printdlg-stopped-why = Paused: { $why }
printdlg-refusing = Not accepting documents
printdlg-none-installed = No printers are installed
printdlg-not-running = The printing service is not running
printdlg-looking = Looking for printers...
# One short line.
printdlg-encrypted = The server wants encryption, which Reprise lacks
printdlg-unlisted = The printers could not be listed
printdlg-range = Print range
printdlg-all = &All
printdlg-pages = Pa&ges
printdlg-from = &from:
printdlg-to = &to:
printdlg-copies = Copies
printdlg-number-of-copies = Number of &copies:
printdlg-print = Print
printdlg-printers = &Printers...
printdlg-preferences = P&references...
printdlg-bad-range = Enter pages from 1 to { $pages }, the first no later than the last.
# most is a whole number of pages.
printdlg-too-many = Reprise prints at most { $most } pages at a time. Pick Pages and print the document in parts.

## Printing Preferences
printprefs-title = Printing Preferences
printprefs-about = These settings are for this document only.
printprefs-paper-size = &Paper size:
printprefs-two-sided = T&wo-sided:
printprefs-color = C&olor:
printprefs-quality = &Quality:
printprefs-paper = { $name } ({ $w } x { $h } { $unit })
printprefs-sides-off = Off
printprefs-sides-long-edge = Long edge (standard)
printprefs-sides-short-edge = Short edge (flip up)
printprefs-color-mono = Black and white
printprefs-color-color = Color
printprefs-color-auto = Automatic
printprefs-color-auto-mono = Automatic black and white
printprefs-color-process-mono = Black and white (process)
printprefs-quality-draft = Draft
printprefs-quality-normal = Normal
printprefs-quality-high = High

## Print Preview
printpreview-title = Print Preview
printpreview-print = &Print...
printpreview-next = &Next Page
printpreview-previous = Pre&v Page
printpreview-zoom-in = Zoom &In
printpreview-zoom-out = Zoom &Out
printpreview-close = &Close
# page and pages are numbers: the page shown and the document's pages.
printpreview-page = Page { $page } of { $pages }
printpreview-laying-out = Laying out the pages...
printpreview-drawing = Drawing the page...

## The file dialog
filedlg-look-in = Look &in:
filedlg-save-in = Save &in:
filedlg-file-name = File &name:
filedlg-folder = &Folder:
filedlg-file-type = Files of &type:
filedlg-new-folder = New Folder
# What a screen reader calls the places down the left side, the Glass dialog's folder tree and
# the file list before its folder is known.
placesbar-name = Places
filedlg-navigation = Folders
filedlg-items = Items
filedlg-view-large-thumbnails = Large Thumbnails
filedlg-view-thumbnails = Thumbnails
filedlg-view-tiles = Tiles
filedlg-view-icons = Icons
filedlg-view-list = List
filedlg-view-details = Details
filedlg-menu-select = &Select
filedlg-menu-rename = Rena&me
filedlg-menu-view = &View
filedlg-menu-refresh = R&efresh
filedlg-menu-hidden = Hidden Ite&ms
filedlg-menu-new = Ne&w
filedlg-menu-new-folder = &Folder
filedlg-menu-open = &Open
filedlg-menu-pin = P&in to Places
filedlg-menu-unpin = Unp&in from Places
filedlg-organize = Organize
filedlg-new-folder-command = New folder
filedlg-menu-organize-new-folder = &New folder
filedlg-menu-layout = &Layout
filedlg-menu-navigation-pane = &Navigation pane
filedlg-favorites = Favorites
filedlg-search-results = Search results in { $place }
filedlg-search-cut =
    { $objects ->
        [one] The search stopped early: { $objects } match shown
       *[other] The search stopped early: { $objects } matches shown
    }
filedlg-chevron-empty = (Empty)

## The Color dialog
colordlg-title = Color
colordlg-basic = &Basic colors:
colordlg-custom = &Custom colors:
colordlg-define = &Define Custom Colors >>
colordlg-add = &Add to Custom Colors
colordlg-preview = Color|Solid
colordlg-hue = Hu&e:
colordlg-sat = &Sat:
colordlg-lum = &Lum:
colordlg-red = &Red:
colordlg-green = &Green:
colordlg-blue = Bl&ue:
colordlg-field = Hue and saturation
colordlg-lum-bar = Luminosity
# A colour box in Basic or Custom colors, by its place in the grid and its colour.
colordlg-well = Color { $n }: { $color }

## About boxes
# The About banner's copyright, drawn on two lines: this one, then about-banner-holder.
about-banner-years = Copyright (C) 2026
about-banner-holder = The Reprise authors
about-save-report = Save &Report

## The dialog listing programs that keep a session from ending
endsession-title-log-off = Log Off Reprise
endsession-title-turn-off = Turn Off Computer
endsession-title-restart = Restart Computer
endsession-intro-log-off = These programs must close before Reprise can log off. Save your work and close them.
endsession-intro-turn-off = These programs must close before the computer can turn off. Save your work and close them.
endsession-intro-restart = These programs must close before the computer can restart. Save your work and close them.
endsession-outro = To end the programs now, click End Now. Unsaved work is lost unless the list says it is kept. To go back to your programs, click Cancel.
# The same once programs have closed. $back is "yes" when Cancel starts them again, "no" when it does not.
endsession-outro-closed = To end the programs now, click End Now. Unsaved work is lost unless the list says it is kept. To go back to your programs, click Cancel. { $back ->
        [yes] Programs that have already closed then start again, some of them without their documents, and some stay closed.
       *[no] Programs that have already closed stay closed.
    }
# The session-end box when Reprise could not ask the programs whether they hold unsaved work.
endsession-intro-unchecked = Reprise could not check whether these programs have unsaved work. Save your work and close them before { $goal ->
        [log-off] Reprise logs off.
        [restart] the computer restarts.
       *[turn-off] the computer turns off.
    }
endsession-outro-unchecked = To close the programs now, click End Now: Reprise asks them to close, and each may ask you to save first. To go back to your programs, click Cancel.
# The session-end box once a critical battery takes over: there is no Cancel.
endsession-outro-critical = The battery is critically low, so Reprise ends these programs in a few seconds. Unsaved work is lost unless the list says it is kept.
endsession-end-now = End &Now

## The Log Off and Turn Off Computer panels
powerpanel-switch-user = &Switch User
powerpanel-switch-user-tip = Lets another user log on while your programs and files remain open.
powerpanel-lock = L&ock
powerpanel-lock-tip = Locks the computer. Your programs and files stay open, and you unlock it to carry on.
powerpanel-log-off = &Log Off
powerpanel-log-off-tip = Closes your programs and ends your Reprise session.
powerpanel-stand-by = &Stand By
powerpanel-stand-by-tip = Keeps your session in memory and puts the computer in a low-power state so that you can quickly resume working.
powerpanel-hibernate = &Hibernate
powerpanel-hibernate-tip = Saves your session to disk and turns off the computer. When you turn it on again, your session is restored.
powerpanel-turn-off = T&urn Off
powerpanel-turn-off-tip = Shuts down Reprise so that you can safely turn off the computer.
powerpanel-restart = &Restart
powerpanel-restart-tip = Shuts down Reprise and then starts Reprise again.
powerpanel-disconnect = &Disconnect
powerpanel-disconnect-tip = Ends every remote connection and leaves your session running, so you can connect to it again.
powerpanel-restart-into = Restart &Into...
powerpanel-install-updates = Install u&pdates

## The Turn Off Computer and Log Off panels under Classic, as a box
powerbox-title-turn-off = Shut Down Reprise
powerbox-prompt-turn-off = &What do you want the computer to do?
powerbox-prompt-log-off = &What do you want to do?
powerbox-help = &Help

## An account by its full name $name and its user name $account
person-named = { $name } ({ $account })

## The login screen
logon-title = Log On to Reprise
logon-user-name = &User name:
logon-password = &Password:
logon-shut-down = Shut Down...
logon-turn-off = Turn off computer
logon-begin = To begin, click your user name
logon-other-user = Other user
logon-earlier-users = Previous users
logon-later-users = More users
logon-logged-on = Logged on
logon-password-cue = Password
logon-incorrect = The user name or password is incorrect.
logon-current-incorrect = The current password was incorrect. Log on again to change your password.
logon-expired = This password has expired. Log on with it and change it, then try again.
logon-now-playing = Now playing
logon-power-failed = The computer could not be shut down or restarted.
logon-failed = Reprise could not log you on. The reason is in the system journal.
logon-backoff = Too many tries. Wait a moment and try again.
logon-checking = Your last try is still being checked. Wait a moment and try again.
logon-session-ended-early = The session ended as soon as it started. Its log is in the user journal.
logon-power-off = Shut down
logon-verifying = Verifying...
logon-welcome = Welcome
logon-power-options = Shut down options
logon-ease-of-access = Ease of Access
logon-user-name-cue = User name
logon-admin-shut-down = Other people are logged on to this computer. Type an administrator's user name and password to shut it down.
logon-admin-restart = Other people are logged on to this computer. Type an administrator's user name and password to restart it.
logon-shutting-down = Shutting down...
logon-restarting = Restarting...
logon-remote = Connected remotely
logon-locked = Locked
logon-unlock-title = Unlock Reprise
logon-locked-heading = This computer is locked.
logon-remote-in-use =
    { $today ->
        [yes] In use from Remote Desktop since { $time }. Unlocking here ends the remote connection.
       *[no] In use from Remote Desktop since { $date } { $time }. Unlocking here ends the remote connection.
    }
logon-remote-in-use-from =
    In use from Remote Desktop at { $others ->
        [0] { $address }
        [one] { $address } and one other computer
       *[other] { $address } and { $others } other computers
    } since { $today ->
        [yes] { $time }
       *[no] { $date } { $time }
    }. Unlocking here ends { $others ->
        [0] the remote connection.
       *[other] the remote connections.
    }
logon-unlock-begin = To unlock, type your password
logon-unlock-to-power = Unlock the computer to restart or turn it off.

## The box of the login screen's Ease of Access button. $keys is the shortcut.
easeofaccess-high-contrast = &High Contrast ({ $keys })
easeofaccess-reader = &Screen reader ({ $keys })
easeofaccess-no-reader = No screen reader installed

## The security page Ctrl+Alt+Delete opens
security-title = Reprise Security
security-lock = &Lock
security-log-off = Log &Off...
security-password = Change a &Password...
security-task-manager = &Task Manager

## Calculator
calc-degrees = &Degrees
calc-radians = &Radians
calc-grads = &Grads
calc-history = History
calc-clear-history = Clear &History
calc-divide-by-zero = Cannot divide by zero
calc-invalid = Invalid input
calc-overflow = Result is too large
# What a screen reader says for each Calculator key drawn as a symbol or an abbreviation.
calc-key-memory-clear = Memory clear
calc-key-memory-recall = Memory recall
calc-key-memory-store = Memory store
calc-key-memory-add = Memory add
calc-key-memory-subtract = Memory subtract
calc-key-backspace = Backspace
calc-key-clear-entry = Clear entry
calc-key-clear = Clear
calc-key-add = Add
calc-key-subtract = Subtract
calc-key-multiply = Multiply
calc-key-divide = Divide
calc-key-power = Power
calc-key-equals = Equals
calc-key-negate = Negate
calc-key-square-root = Square root
calc-key-percent = Percent
calc-key-reciprocal = Reciprocal
calc-key-square = Square
calc-key-factorial = Factorial
calc-key-sine = Sine
calc-key-cosine = Cosine
calc-key-tangent = Tangent
calc-key-natural-log = Natural logarithm
calc-key-log = Logarithm
calc-key-pi = Pi
calc-key-e = Euler's number
calc-key-open = Open parenthesis
calc-key-close = Close parenthesis
calc-key-decimal = Decimal separator
# A trig function on the expression line and in the history; { $operand } is in the angle unit.
calc-trig = { $unit ->
    [radians] { $func }({ $operand } rad)
    [grads] { $func }({ $operand } grad)
   *[degrees] { $func }({ $operand }°)
}

## Character Map
charmap-font = &Font:
charmap-block = &Block:
charmap-search = S&earch:
charmap-all-blocks = All blocks
charmap-to-copy = Characters to c&opy:
charmap-select = &Select
charmap-grid = Characters
# Where the picked character's name goes, when the search finds nothing in the block shown.
charmap-none = No character here matches the search.
# Under the picked character. $count characters answer the search that $font has and the font shown lacks.
charmap-others = { $count ->
        [one] { $font } has { $count } more character that matches.
       *[other] { $font } has { $count } more characters that match.
    }
charmap-nowhere = No other installed font has one.

## A raster editor's sizing handles
size-handle-right = Resize width
size-handle-bottom = Resize height
size-handle-corner = Resize width and height

## The frame a picture is cropped to
# A screen reader's name for the frame: its size and its left and top edge's place, in picture pixels, plain digits.
crop-frame = Crop frame, { $width } x { $height } at { $x }, { $y }

## Key names in a shown chord ("Ctrl+Z", "Super+Shift+Page Up"), and the mark between them. Letters,
## signs and F1-F24 show as they are. A key cap as keycap::key_text spells it.
key-separator = +
key-ctrl = Ctrl
key-shift = Shift
key-alt = Alt
key-super = Super
key-del = Del
key-delete = Delete
key-ins = Ins
key-insert = Insert
key-enter = Enter
key-esc = Esc
key-escape = Escape
key-tab = Tab
key-space = Space
key-backspace = Backspace
key-home = Home
key-end = End
key-pgup = PgUp
key-pgdn = PgDn
key-page-up = Page Up
key-page-down = Page Down
key-left = Left
key-right = Right
key-up = Up
key-down = Down
key-print = Print
key-caps-lock = Caps Lock
key-num-lock = Num Lock
key-scroll-lock = Scroll Lock
key-sysrq = SysRq
key-pause = Pause
key-menu = Menu
key-left-ctrl = Left Ctrl
key-right-ctrl = Right Ctrl
key-left-alt = Left Alt
key-right-alt = Right Alt
key-left-shift = Left Shift
key-right-shift = Right Shift
key-left-super = Left Super
key-right-super = Right Super
key-audio-mute = Audio Mute
key-audio-raise-volume = Audio Raise Volume
key-audio-lower-volume = Audio Lower Volume
key-audio-mic-mute = Audio Mic Mute
key-audio-play = Audio Play
key-audio-pause = Audio Pause
key-audio-stop = Audio Stop
key-audio-prev = Audio Prev
key-audio-next = Audio Next
key-mon-brightness-up = Mon Brightness Up
key-mon-brightness-down = Mon Brightness Down
key-kbd-brightness-up = Kbd Brightness Up
key-kbd-brightness-down = Kbd Brightness Down
key-power-off = Power Off
key-sleep = Sleep
## Mouse triggers a shortcut may end in
key-wheel-up = Wheel Up
key-wheel-down = Wheel Down
key-wheel-left = Wheel Left
key-wheel-right = Wheel Right
key-middle-button = Middle Button
key-back-button = Back Button
key-forward-button = Forward Button
# A mouse button past the named ones, by its number.
key-button = Button { $n }
## The last page of the welcome wizard
welcome-ready-start-hold = Press the { $super_key } key, the one with a logo beside { $alt }, for the Start menu. Hold it a second to see every shortcut.
welcome-ready-start = Press the { $super_key } key, the one with a logo beside { $alt }, for the Start menu.
welcome-ready-launcher = { $keys } opens a search box: type a few letters of a program and press { $enter }.
welcome-ready-clipboard = { $keys } brings back what you copied.
welcome-ready-settings = Everything you picked here, and much more, is in Settings.

## The keyboard shortcut sheet
keysheet-title = Keyboard Shortcuts

## A shortcut box holding no chord
hotkey-none = None

## A mini view: a small live picture of a window, kept above the others
# title is the window's title.
miniview-title = Mini View: { $title }

## The Welcome wizard
welcome-interface-classic = Reprise &Classic
welcome-interface-blue = Reprise Bl&ue
welcome-interface-glass = Reprise &Glass
welcome-interface-title = Welcome to Reprise
welcome-import-subtitle = Bring your settings along, or pick new ones.
# $desktop is the desktop's name, GNOME or Plasma.
welcome-import-found = This account has settings from { $desktop }, such as its background, text size or keyboard layout.
welcome-import-how = Import lists them and takes over the ones you leave checked. The next pages then show them picked.
welcome-interface-subtitle = Pick an interface. Settings > Appearance changes it later.
welcome-light = &Light
welcome-dark = &Dark
welcome-text-size = &Text size:
welcome-look-title = Light or dark
welcome-look-subtitle = And how large Reprise draws its text.
welcome-picture-title = Your picture
welcome-picture-subtitle = Pick a picture. User Accounts changes it later.
welcome-picture-pictures = Pictures
welcome-background-title = Desktop background
welcome-background-subtitle = Pick a picture. Settings > Background changes it later.
# Its access key differs from Back's.
welcome-browse = B&rowse...
welcome-ready-title = Reprise is ready
welcome-ready-subtitle = A few keys worth knowing.
welcome-skip = S&kip

## An account picture picker
userpicture-browse = &Browse...

##

addressbar-address = Address
addressbar-go = Go

breadcrumb-overflow = Earlier Locations
breadcrumb-chevron = Folders in { $name }
breadcrumb-history = Previous Locations
breadcrumb-refresh = Refresh

calendar-settings = Date and Time settings...

# $expander is what the tree draws on a folder with folders inside: box (a plus sign) or arrow
browsefolder-hint = { $expander ->
        [arrow] Click a folder to see the folders inside.
       *[box] Click a plus sign to see the folders inside.
    }
browsefolder-new-folder-label = &Make New Folder

fingerprints-about = Your fingerprints can unlock the screen and answer administrator password prompts in place of your password.
fingerprints-looking = Looking for a fingerprint reader...
fingerprints-no-service = Fingerprints need fprintd, which isn't installed on this computer.
fingerprints-no-reader = No fingerprint reader is connected to this computer.
fingerprints-not-authorized = You aren't allowed to read fingerprints from this session.
fingerprints-silent = The fingerprint service isn't answering. Close Properties and open it again to retry.
fingerprints-none-added = You haven't added a fingerprint yet. Click Add to add one.
fingerprints-all-added = All ten fingers are added. Delete one to add it again.
fingerprints-not-yours = Each user adds their own fingerprints. You can only change yours.

displaypanel-settings = Settings...
displaypanel-night-light = Night light

favorites-add-title = Add Favorite
favorites-organize-title = Organize Favorites

fontsample-pangram = The quick brown fox jumps over the lazy dog. 1234567890

filesheet-calculating = Calculating...
filesheet-name-field = Name

netconnect-connect-title = Connect to Server
netconnect-connect-message = Type the address of a shared folder or a server, for example smb://server/share or sftp://user@server/folder.
netconnect-wrong = The user name or password is not correct.

remotepassword-title = Remote Desktop password
remotepassword-has-one = You have a Remote Desktop password. Clients that use Network Level Authentication log on with it.
remotepassword-has-none = You have no Remote Desktop password. Clients log on with your login password over TLS.
remotepassword-has-one-short = You have a Remote Desktop password.
remotepassword-has-none-short = You have no Remote Desktop password.
remotepassword-remote-off = Remote logins are turned off on this computer. An administrator can turn them on in Settings > Login Manager.
remotepassword-silent = Reprise's login manager isn't answering. Trying again...
remotepassword-root = The root account can't log on remotely, so it has no Remote Desktop password.
remotepassword-not-in-group = You can't set a Remote Desktop password because you aren't in the { $group } group. An administrator can add you.
remotepassword-too-short = Your Remote Desktop password may be too short to be safe. Change it to a longer one.

trayflyout-link = Customize...

searchfield-cue = Search
searchfield-cue-in = Search { $name }
searchfield-clear = Clear

navbuttons-bar = Navigation
navbuttons-recent = Recent Pages
# $place is the folder Back goes to.
navbuttons-back-to = Back to { $place }
# $place is the folder Forward goes to.
navbuttons-forward-to = Forward to { $place }

navrow-splitter = Resize the search box

cliphistory-empty = Nothing has been copied yet.
cliphistory-filter = Filter
cliphistory-list = Clipboard items

emojipicker-no-match = No emoji match.
emojipicker-tabs = Categories
emojipicker-search = Search emoji
emojipicker-list = Emoji
emojipicker-tab-recent = Recently used
emojipicker-tab-smileys = Smileys and emotion
emojipicker-tab-people = People and body
emojipicker-tab-animals = Animals and nature
emojipicker-tab-food = Food and drink
emojipicker-tab-travel = Travel and places
emojipicker-tab-activities = Activities
emojipicker-tab-objects = Objects
emojipicker-tab-symbols = Symbols
emojipicker-tab-flags = Flags

notifyhistory-dnd-label = Do not disturb
notifyhistory-clear-label = Clear All
notifyhistory-group-clear-label = Clear
# What a screen reader says of a program whose notifications are folded away.
notifyhistory-collapsed = collapsed
# The chip past the notifications that show: how many more wait.
notifysheet-more = +{ NUMBER($count, useGrouping: "false") } more
notifyhistory-empty-label = No notifications
notifyhistory-list = Notifications
notifyhistory-replied-label = Replied
notifyhistory-no-app = Other

openwith-title = Open With
# $target is what the program is for: opening a link (a web address) or a file, or starting at log on.
openwith-prompt = { $target ->
        [link] Choose the program you want to use to open this link:
        [startup] Choose the program you want to start when you log on:
       *[file] Choose the program you want to use to open this file:
    }
# In place of openwith-prompt over a list without recommended programs. Two lines in all.
openwith-prompt-unknown = { $target ->
        [link] No installed program is known to open this kind of link. Install one, or choose one here:
       *[file] No installed program is known to open this kind of file. Install one, or choose one here:
    }
openwith-recommended = Recommended Programs:
openwith-others = Other Programs:
# A program whose name another program shares, told apart by $tell: its maker (GNOME, Reprise),
# how it was installed (openwith-origin-snap) or, failing those, its desktop entry's id.
openwith-same-name = { $name } ({ $tell })
# What tells a program from another of its name when it was installed as a Snap or a Flatpak, or is an
# AppImage in the Start menu.
openwith-origin-snap = Snap
openwith-origin-flatpak = Flatpak
openwith-origin-appimage = AppImage
openwith-group = &Programs
# $target is what is being opened: link (a web address), file, or untyped, a file whose name has no
# known type and no ending a program can be kept for: the box beside this text is greyed.
openwith-always = { $target ->
        [link] &Always use the selected program to open this kind of link
        [untyped] The name has no ending a program can be kept for
       *[file] &Always use the selected program to open this kind of file
    }

newshortcut-title = Create Shortcut

attrs-attr-intro = You have chosen to make the following attribute changes:
attrs-attr-question = Do you want to apply this change to this folder only, or do you want to apply it to all subfolders and files as well?
attrs-set-attr-question = Do you want to apply this change to the selected items only, or do you want to apply it to all subfolders and files as well?

locationprompt-title = Location
locationprompt-detail-text = A remembered choice can be forgotten on the Privacy page of Reprise Settings.

osd-not-adjustable = Not adjustable

access-attention = Wants attention
access-quick-more-name = Show more Quick Launch buttons

tooltip-notify-more-name = More actions

launcher-windows-heading = Windows
launcher-programs-heading = Programs
launcher-settings-heading = Settings
# What a screen reader calls the list of matches under the search field.
launcher-results = Results

# $files is what becomes of the files that both folders have: a question follows for each ("asked"), for each but those found to be the same ("asked-unless-same"), or for none, as an answer was given for all files ("answered"), or only for those that would not go to the Recycle Bin ("answered-unless-gone"). In the two "answered-unless-same" ones the user chose to skip the files that are the same. "replaced" is a folder in a zip, where no question follows and no Recycle Bin keeps the old file, so Undo ends there. A restore has none of those three.
replacebox-merge-text = { $op ->
    [restore] { $files ->
        [asked-unless-same] The files in the existing folder stay, and you are asked about each one that has the same name as a file you are restoring, but not about those that are the same. Do you still want to restore the folder?
        [answered] The files in the existing folder stay. Those with the same name as a file you are restoring get the answer you gave for all. Do you still want to restore the folder?
        [answered-unless-gone] The files in the existing folder stay. Those with the same name as a file you are restoring get the answer you gave for all, but you are asked about each one that would be deleted permanently. Do you still want to restore the folder?
       *[asked] The files in the existing folder stay, and you are asked about each one that has the same name as a file you are restoring. Do you still want to restore the folder?
    }
   *[put] { $files ->
        [asked-unless-same] The files in the existing folder stay, and you are asked about each one that has the same name as a file coming in, but not about those that are the same. Do you want to put the two folders together?
        [answered] The files in the existing folder stay. Those with the same name as a file coming in get the answer you gave for all. Do you want to put the two folders together?
        [answered-unless-gone] The files in the existing folder stay. Those with the same name as a file coming in get the answer you gave for all, but you are asked about each one that would be deleted permanently. Do you want to put the two folders together?
        [answered-unless-same] The files in the existing folder stay. Those with the same name as a file coming in get the answer you gave for all, but files that are the same are skipped. Do you want to put the two folders together?
        [answered-unless-same-or-gone] The files in the existing folder stay. Those with the same name as a file coming in get the answer you gave for all, but files that are the same are skipped, and you are asked about each one that would be deleted permanently. Do you want to put the two folders together?
        [replaced] The files in the existing folder that have the same name as a file coming in are replaced and deleted permanently. You are not asked about each one. If a file is replaced, this and earlier actions cannot be undone. The other files stay. Do you want to put the two folders together?
       *[asked] The files in the existing folder stay, and you are asked about each one that has the same name as a file coming in. Do you want to put the two folders together?
    }
}

traycustomize-all-icons = &Always show all icons and notifications on the taskbar
traycustomize-current = Current Items
traycustomize-past = Past Items

mixer-balance = Balance:
mixer-volume = Volume:
mixer-advanced = Advanced
mixer-default = Default

volumepopup-volume = Volume
volumepopup-output = Output:
volumepopup-input = Input:
volumepopup-now-playing = Now Playing
volumepopup-settings = Sound settings...
volumepopup-no-device = No audio device

startpanel-all-programs = All Programs
startpanel-power-log-off = Log off
startpanel-power-lock = Lock
startpanel-power-restart = Restart
startpanel-log-off = Log Off
startpanel-search-cue = Search programs and files
startpanel-user-accounts = User Accounts
startpanel-see-more = See more results

colorbutton-other-label = &Other...

sample-message = Message Text
sample-message-title = Message Box
sample-inactive-window = Inactive Window
sample-active-window = Active Window
sample-normal = Normal
sample-disabled = Disabled
sample-selected = Selected
sample-window-text = Window Text

## The dialog that sorts photos, or any files, into folders by date
# The two dates to sort by, side by side, each in half the dialog's width: when a photo was taken, or when any file was last changed (the Date Modified column).
sortphotos-date-taken = Use the date ta&ken
sortphotos-date-modified = Use the &date modified
sortphotos-by-year = By &year (2024)
sortphotos-by-month = By year and &month (2024-07)
# The files are a photo's raw file, its edits and the short film of a Live Photo, and a film's subtitles.
sortphotos-along = &Take the files that belong to another one along
# Over the list of folders; $count below is the photos that go into one.
sortphotos-folders = The files move into these &folders:
# The same when the sort is for the whole folder, not some files picked in it. $what is files, or photos when only photos and films move.
sortphotos-folders-whole = { $what ->
        [photos] All photos and films of this folder go into these &folders:
       *[files] All files of this folder go into these &folders:
    }
sortphotos-photos = { $count ->
        [one] { $count } file
       *[other] { $count } files
    }
# Photos and films that carry no date, but whose name does, like IMG_20230501_120010.jpg.
sortphotos-by-name = { $count ->
        [one] { $count } file has its date from its name.
       *[other] { $count } files have their date from their names.
    }
# In the tip of a folder. $names are up to ten of those files' names, $more how many others there are.
sortphotos-by-name-tip = { $more ->
        [0] Date from the name: { $names }
       *[other] Date from the name: { $names } and { $more } more
    }
# In the list's notes while each file's date is read; $count is 0 until the files are listed.
sortphotos-reading = { $count ->
        [0] Reading the dates of the files...
        [one] Reading the date of the file...
       *[other] Reading the dates: { $done } of { $count } files...
    }
sortphotos-go-along = { $count ->
        [one] { $count } file goes along with the one it belongs to.
       *[other] { $count } files go along with the ones they belong to.
    }
sortphotos-undated = { $count ->
        [one] { $count } file has no date Explorer can read. It stays.
       *[other] { $count } files have no date Explorer can read. They stay.
    }
# Photos in a folder that already has the name they would move to.
sortphotos-placed = { $count ->
        [one] { $count } file is in its folder already.
       *[other] { $count } files are in their folder already.
    }
# Files named after another one (a photo's edits, film or raw file, a film's subtitles), which a sort leaves.
sortphotos-companions = { $count ->
        [one] { $count } file named after another one stays.
       *[other] { $count } files named after another one stay.
    }
# In half the list's width, beside the name of a photo or film that stays.
sortphotos-no-date = no date, stays
# In half the list's width, beside a folder's name that a file has already: the photos that stay.
sortphotos-blocked = { $count ->
        [one] { $count } stays, name in use
       *[other] { $count } stay, name in use
    }
# That row's tip. $name is the file's name, like 2024.
sortphotos-blocked-tip = A file named { $name } is in the way of the folder. Rename it to sort these files.
sortphotos-none = This folder holds no photos or films.
# The same when any file could be sorted, by the date it was changed.
sortphotos-no-files = This folder holds no files to sort.
sortphotos-sort = &Sort

## The Rename dialog for several items
batchrename-replace-text = &Replace text
batchrename-find = Fi&nd:
batchrename-replace-with = Replace &with:
batchrename-ignore-case = &Ignore case
# Before the field that takes the text every new name starts with.
batchrename-front = Put this text in &front:
batchrename-number-the-names = N&umber the names
batchrename-base-name = &Base name:
# Every number gets the digits of the last one, so that the names list in order everywhere.
batchrename-zeros = &Leading zeros (01)
batchrename-date-taken = Use the &date taken (2024-07-15 20.05.00)
# The date in the Date Modified column.
batchrename-date-modified = Use the date m&odified (2024-07-15 20.05.00)
batchrename-keep-extensions = Keep &extensions
batchrename-preview = &Preview:

##

binsheet-do-not-move-files-to-the =
    Do not move files to the &Recycle Bin.
    Remove files immediately when deleted
binsheet-configure-drives-independently = &Configure drives independently
binsheet-use-one-setting-for-all-drives = &Use one setting for all drives
binsheet-maximum-size-of-recycle-bin = &Maximum size of Recycle Bin
binsheet-percent-of-each-drive = (percent of each drive)
binsheet-display-delete-confirmation-dialog = &Display delete confirmation dialog
# A number of days follows, then binsheet-days.
binsheet-delete-items-older-than = Delete items &older than
binsheet-days = days
binsheet-size-of-drive = Size of drive:
binsheet-space-reserved = Space reserved:
binsheet-maximum-size-of-recycle-bin-percent = &Maximum size of Recycle Bin (percent of drive)
binsheet-global = Global

filesheet-attrs-choose-the-settings-you-want-for = Choose the settings you want for the selected items
filesheet-attrs-archive-and-index-attributes = Archive and Index attributes
filesheet-attrs-compress-or-encrypt-attributes = Compress or Encrypt attributes
filesheet-attrs-compress-contents-to-save-disk-space = &Compress contents to save disk space
filesheet-attrs-encrypt-contents-to-secure-data = &Encrypt contents to secure data
filesheet-attrs-details = &Details
filesheet-attrs-apply-changes-to-this-folder-only = Apply changes to this folder only
filesheet-attrs-apply-changes-to-this-folder-subfolders = Apply changes to this folder, subfolders and files
filesheet-attrs-apply-changes-to-the-selected-items = Apply changes to the selected items only
filesheet-attrs-apply-changes-to-the-selected-items-2 = Apply changes to the selected items, subfolders and files

filesheet-bin-origin = Origin:
filesheet-bin-deleted = Deleted:
filesheet-bin-attributes = Attributes
filesheet-bin-archive = Archi&ve
filesheet-bin-compressed = Co&mpressed
filesheet-bin-encrypt-contents = &Encrypt contents
filesheet-bin-restore = Restore

filesheet-drive-file-system = File system:
filesheet-drive-used-space = Used space:
filesheet-drive-free-space = Free space:
filesheet-drive-capacity = Capacity:
filesheet-drive-device = Device:
filesheet-drive-eject = &Eject

filesheet-checksums-sha256 = SHA-256:
filesheet-checksums-md5 = MD5:
# The SHA-256 sum's Copy button is edit-copy; this one takes another access key.
filesheet-checksums-copy-md5 = Co&py
filesheet-checksums-calculate = Ca&lculate
filesheet-checksums-compare-with = Co&mpare with:

filesheet-customize-what-kind-of-folder-do-you = What kind of folder do you want?
filesheet-customize-use-this-folder-type-as-a = Use this folder type as a &template:
filesheet-customize-also-apply-this-template-to-all = Also apply this template to all &subfolders
filesheet-customize-folder-pictures = Folder pictures
filesheet-customize-for-thumbnails-view-you-can-put =
    For Thumbnails view, you can put a
    picture on this folder to remind you of
    the contents.
filesheet-customize-preview = Preview:
filesheet-customize-choose-picture = Choose &Picture...
filesheet-customize-restore-default = &Restore Default
filesheet-customize-folder-icons = Folder icons
filesheet-customize-for-all-views-except-thumbnails-you =
    For all views except Thumbnails, you can change the standard
    "folder" icon to another icon.
filesheet-customize-change-icon = Change &Icon...
filesheet-customize-look-for-icons-in-this-file = &Look for icons in this file:
# The screen-reader name of an icon in that list that is a picture file, which has no name of its own.
iconlist-picture-from-a-file = Picture from a file
filesheet-customize-select-an-icon-from-the-list = &Select an icon from the list below:

filesheet-general-type = Type:
filesheet-general-type-of-file = Type of file:
filesheet-general-description = Description:
filesheet-general-location = Location:
filesheet-general-size = Size:
filesheet-general-size-on-disk = Size on disk:
filesheet-general-contains = Contains:
filesheet-general-created = Created:
filesheet-general-modified = Modified:
filesheet-general-accessed = Accessed:
filesheet-general-opens-with = Opens with:
filesheet-general-change = &Change...
filesheet-general-advanced = A&dvanced...
filesheet-general-owner = Owner:
# Over lines such as "Owner: open and change" and "Everyone else: no access".
filesheet-general-permissions = Permissions:
filesheet-general-read-only = &Read-only
filesheet-general-hidden = &Hidden
# Under the choices of who can open a folder: they go to its files and folders too.
filesheet-general-allow-inside = Also &for everything inside
filesheet-general-executable = &Executable
filesheet-general-hidden-items-show-with-view-hidden = Hidden items show with View > Hidden Items.

filesheet-inert-local-sharing-and-security = Local sharing and security
# "General" is the sheet's first tab, "Permissions" a heading on it, and "Shared with Me" a group of
# the Computer window. Five lines at most.
filesheet-inert-share-with-people-here = To share this folder with other people on this computer, use Permissions on the General page. In Computer, Shared with Me lists only home folders and the folders directly in them that they can change.
filesheet-inert-make-this-folder-private = &Make this folder private
filesheet-inert-network-sharing-and-security = Network sharing and security
filesheet-inert-this-computer-shares-no-folders-on =
    This computer shares no folders on the network.
    A file server such as Samba, set up outside
    Reprise, shares folders.
filesheet-inert-if-you-understand-the-security-risks =
    If you understand the security risks, add this folder
    to the file server's shares yourself.
filesheet-inert-learn-more-about-sharing-and-security = Learn more about sharing and security.
filesheet-inert-if-you-have-problems-with-this =
    If you have problems with this program and it worked correctly
    on an earlier system, select the compatibility mode that
    matches that earlier system.
filesheet-inert-compatibility-mode = Compatibility mode
filesheet-inert-run-this-program-in-compatibility-mode = &Run this program in compatibility mode for:
filesheet-inert-display-settings = Display settings
filesheet-inert-run-in-256-colors = Run in 256 colo&rs
filesheet-inert-run-in-640-x-480-screen = Run in 640 x 480 screen resolutio&n
filesheet-inert-disable-visual-themes = Disable &visual themes
filesheet-inert-input-settings = Input settings
filesheet-inert-turn-off-advanced-text-services-for = Turn off advanced text services for this program
filesheet-inert-learn-more-about-program-compatibility = Learn more about program compatibility.

filesheet-links-normal-window = Normal window
filesheet-links-minimized = Minimized
filesheet-links-maximized = Maximized
filesheet-links-target-type = Target type:
filesheet-links-target-location = Target location:
filesheet-links-target = &Target:
filesheet-links-start-in = &Start in:
filesheet-links-shortcut-key = Shortcut &key:
filesheet-links-run = &Run:
filesheet-links-comment = C&omment:
filesheet-links-url = &URL:
filesheet-links-find-target = &Find Target...
filesheet-links-change-icon = &Change Icon...
filesheet-links-advanced = A&dvanced...
filesheet-links-visits = Visits:
filesheet-links-unknown = Unknown

filesheet-summary-title = &Title:
filesheet-summary-subject = &Subject:
filesheet-summary-category = &Category:
filesheet-summary-keywords = &Keywords:
filesheet-summary-comments = Co&mments:
# When a photo was taken and with what, below the fields of the Summary page.
filesheet-summary-taken = Taken:
filesheet-summary-camera = Camera:
filesheet-summary-advanced = Ad&vanced >>
filesheet-summary-there-are-no-summary-properties-in = There are no summary properties in common among the selected
filesheet-summary-simple = << &Simple

filesheet-general = General

folderopts-browse-folders = Browse folders
folderopts-open-each-folder-in-the-same = Open each folder in the sa&me window
folderopts-open-each-folder-in-its-own = Open each folder in its o&wn window
folderopts-click-items-as-follows = Click items as follows
folderopts-single-click-to-open-an-item = &Single-click to open an item (point to select)
folderopts-double-click-to-open-an-item = D&ouble-click to open an item (single-click to select)
folderopts-hidden-files-and-folders = Hidden files and folders
folderopts-do-not-show-hidden-files-and = Do &not show hidden files and folders
folderopts-show-hidden-files-and-folders = &Show hidden files and folders
folderopts-hide-extensions-for-known-file-types = &Hide extensions for known file types
folderopts-show-pop-up-description-for-folder = Show &pop-up description for folder items
folderopts-do-not-cache-thumbnails = Do not cache &thumbnails
folderopts-types-about = The program that opens each type of file is picked in Default Programs.
folderopts-default-programs = Default &Programs...

importsheet-changes = Changes
importsheet-list = Settings found
importsheet-shortcuts = Shortcuts: set them on the Shortcuts page in Settings
importsheet-found-but-reprise-has-no-setting = Found, but Reprise has no setting for it
importsheet-reprise-found-no-gnome-or-plasma = Reprise found no GNOME or Plasma settings in this account.
importsheet-nothing-found = No settings found.
importsheet-found-these = Reprise found these { $source } settings. Check the ones to bring over; nothing changes until you click Import.
importsheet-found-these-all-set = Reprise found these { $source } settings. Each one is already set here or has no Reprise setting.
importsheet-import-from = Import &from:
importsheet-import = &Import
importsheet-imported = Imported

traycustomize-name = Name
traycustomize-behavior = Behavior
traycustomize-icons = Icons
traycustomize-behaviors = Behaviors

## traycustomize (Classic and Glass wording)
traycustomize-classic-auto = Hide when inactive
traycustomize-classic-hide = Always hide
traycustomize-classic-show = Always show
traycustomize-classic-mute = Hide, no notification
traycustomize-glass-show = Show icon and notifications
traycustomize-glass-mute = Hide icon and notifications
traycustomize-glass-hide = Only show notifications
traycustomize-title-classic = Customize Notifications
traycustomize-title-glass = Notification Area Icons
traycustomize-intro-classic =
    Reprise keeps the icons of busy and urgent items on the taskbar and keeps the idle ones behind the arrow. Pick another behavior for any item below.
traycustomize-intro-glass =
    A hidden icon and its notifications won't tell you about changes. To see hidden icons at any time, click the arrow beside the notification area.
traycustomize-heading = Choose which icons and notifications appear on the taskbar
traycustomize-prompt-classic = Select an item, then choose how it behaves:
traycustomize-prompt-glass = Select an item, then choose its behavior:
traycustomize-restore-glass = Restore default icon behaviors
traycustomize-system-button = &System Icons...
traycustomize-title-system = System Icons
traycustomize-heading-system = Turn system icons on or off
traycustomize-intro-system-classic =
    Turn off any icon you do not need. It leaves the taskbar, and its notifications still show.
traycustomize-intro-system-glass = A system icon turned off leaves the notification area. Its notifications still show.
traycustomize-prompt-system = Select an icon, then turn it on or off:
traycustomize-on = On
traycustomize-off = Off

##

systemicon-clock = Clock
systemicon-network = Network
systemicon-power = Power
systemicon-layout = Keyboard Layout

filesheet-summary-author = A&uthor:

## filesheet tabs
filesheet-tab-summary = Summary
filesheet-tab-sharing = Sharing
filesheet-tab-compatibility = Compatibility
filesheet-tab-customize = Customize
filesheet-tab-shortcut = Shortcut
filesheet-tab-web-document = Web Document
filesheet-tab-checksums = Checksums

## filesheet attrs (the kind of item is `folder` or `file`)
filesheet-attrs-options =
    Choose the options you want for this { $kind ->
        [folder] folder
       *[file] file
    }.
filesheet-attrs-ready =
    { $kind ->
        [folder] Folder
       *[file] File
    } is ready for &archiving
filesheet-attrs-index =
    Allow this { $kind ->
        [folder] folder
       *[file] file
    } to be &indexed for fast searching
filesheet-attrs-subfolders-asked = When you apply these changes you will be asked whether they should reach all subfolders and files as well.

##

classic-taskbar-start = Start
# Blue writes the word on its Start button in small letters.
blue-taskbar-start = start

arrange-monitor-arrangement = Display arrangement
# What a screen reader says of a monitor: its corner on the desktop, in pixels.
arrange-monitor-place = At { NUMBER($x, useGrouping: "false") }, { NUMBER($y, useGrouping: "false") }

## A view's column picker: Task Manager's Select Columns, Explorer's Choose Details
columnpick-move-up = Move &Up
columnpick-move-down = Move &Down
columnpick-width = &Width of selected column (in pixels):

##

favorites-favorites-shared-with-gtk-programs-file = &Favorites, shared with GTK programs' file dialogs:
favorites-move-down = Move Do&wn
favorites-name = &Name:
favorites-rename = &Rename
favorites-address = Address:

fontview-face = &Face:
fontview-this-file-is-not-a-font = This file is not a font Reprise can read.

locationprompt-remember-my-choice-for-this-program = &Remember my choice for this program
locationprompt-allow = &Allow
locationprompt-deny = &Deny

mixer-output = Output

namebox-name = &Name:

netconnect-address = &Address:
netconnect-user-name = &User name:
netconnect-domain = &Domain:
netconnect-password = &Password:
netconnect-connect = C&onnect

newshortcut-type-the-location-of-the-item = Type the &location of the item, or a command:
newshortcut-or-pick-a-program = Or pick a &program:
newshortcut-what-do-you-want-the-shortcut = What do you want the shortcut to open?
newshortcut-type-a-name-for-this-shortcut = &Type a name for this shortcut:
newshortcut-click-finish-to-create-the-shortcut = Click Finish to create the shortcut.
newshortcut-name-the-shortcut = Name the Shortcut
newshortcut-what-do-you-want-to-call = What do you want to call it?
newshortcut-name-has-a-slash = A name cannot contain a slash (/).
newshortcut-name-is-dots = A name cannot be . or .. alone.
newshortcut-name-too-long = This name is too long for a file name.

# Before the name of a file, or the address of a link.
openwith-file = { $target ->
        [link] Link:
       *[file] File:
    }

pagelist-pages = Pages

# Under the name of a page list row that starts a program of its own, while the keyboard rests on it.
propsheet-link-hint = Press { $enter } to open this program.
# In place of propsheet-link-hint once a click or Enter on the row started the program.
propsheet-link-opened = This program opened in its own window.

palette-colors = Colors

# The existing file is shown between the two lines, and the new one under the second.
replacebox-would-you-like-to-replace-the = { $op ->
    [restore]
        Would you like to move the existing file to the Recycle Bin and replace it
        with this one?
   *[put]
        Would you like to replace the existing file
        with this one?
}
# Under the question, where the existing file does not go to a Recycle Bin: its drive has none, or one too small for it and the others replaced with it, or too little room to keep it, or it is in a zip.
replacebox-for-good = The existing file is deleted permanently. This and earlier actions cannot be undone.

tabstrip-close-tab = Close Tab
tabstrip-new-tab = New Tab
tabstrip-new-tab-menu = New Tab Menu
tabstrip-scroll-back = Scroll Tabs Left
tabstrip-scroll-forward = Scroll Tabs Right

toolbox-tools = Tools

# A peak meter beside a volume slider, for screen readers.
peakmeter-level = Level

volumepopup-access_tree-input = Input

wizard-back = < &Back
wizard-finish = Finish
wizard-next = &Next >

startpanel-access-start-menu = Start Menu

taskbar-access-start = Start
taskbar-access-quick-launch = Quick Launch
taskbar-access-running-applications = Running Applications
taskbar-access-show-more-windows = Show more windows
taskbar-access-show-hidden-icons = Show hidden icons
taskbar-access-hide-inactive-icons = Hide inactive icons
taskbar-access-notification-area = Notification Area
taskbar-access-network-speed = Network speed
taskbar-access-show-desktop = Show desktop

remotepassword-no-manager = Reprise's login manager isn't running. Remote Desktop passwords need it.
remotepassword-not-yours = Each user sets their own Remote Desktop password. You can only change yours.

## Messages that took a value, and enum labels
installsheet-title-install = { $name } - Install Software
installsheet-title-uninstall = { $name } - Uninstall a Program
installsheet-reading = Looking up { $name }...
installsheet-ask-install = Do you want to install { $name }?
installsheet-ask-uninstall = Do you want to uninstall { $name }?
# One line under the question. The end of a long $program is cut, so it comes last.
installsheet-still-open = Still open, and stays open: { $program }
# In its place where the open program can save nothing once it is uninstalled.
installsheet-save-first = Still open. Save your work first: { $program }
installsheet-ask-reinstall = { $name } { $version } is already installed. Do you want to reinstall it?
installsheet-ask-update = Do you want to update { $name } from { $from } to { $to }?
installsheet-ask-downgrade = Do you want to replace { $name } { $from } with the older version { $to }?
# $who is me for a copy of this user alone, else all.
installsheet-there = { $who ->
    [me] { $name } is already installed, only for you.
   *[other] { $name } is already installed for every user of this computer.
}
installsheet-installing = Installing { $name }...
installsheet-uninstalling = Uninstalling { $name }...
installsheet-installed = { $name } was installed.
installsheet-uninstalled = { $name } was uninstalled.
installsheet-not-installed = { $name } was not installed.
installsheet-not-uninstalled = { $name } was not uninstalled.
installsheet-cannot-install = Reprise cannot install { $name }.
installsheet-cannot-uninstall = Reprise cannot uninstall { $name }.
installsheet-install = &Install
installsheet-uninstall = &Uninstall
installsheet-run = &Run
# Opens the box that removes the shared parts an uninstall left on the disk.
installsheet-clean-up = &Clean Up...
installsheet-only-me = Only for &me
# A check box beside Uninstall: the program's settings go as well.
installsheet-settings = Its &settings too
installsheet-reinstall = &Reinstall
batchrename-undated =
    { $count ->
        [one] { $count } item has no date and keeps its name.
       *[other] { $count } items have no date and keep their names.
    }
# Files with the name of a renamed one and another ending, like a film's subtitles, which the rename leaves out.
batchrename-left =
    { $count ->
        [one] { $count } file named after another one keeps its name.
       *[other] { $count } files named after another one keep their names.
    }
batchrename-bad-names =
    { $count ->
        [one] { $count } new name cannot be used.
       *[other] { $count } new names cannot be used.
    }
locationprompt-question = Allow { $program } to use your location?
# What a screen reader says for the app id under a question for a permission. Keep more than 40
# letters before { $id }: a program's name shows at most 40, so none can say this sentence.
askingapp-id = The system knows this program by the app ID { $id }.
colorpick-for-app = Color for an app: click a point on the screen.
colorpick-for = Color for { $app }: click a point on the screen.
# The tip's second line, under one of the two above.
colorpick-keys = Or press the arrow keys to move to a point, then press { $enter }. { $esc } or a right click cancels.
regionselect-shot-app = Screenshot for an app: drag an area.
regionselect-shot-for = Screenshot for { $app }: drag an area.
regionselect-shot = Screenshot: drag an area or click a window. Press { $v } to record instead.
regionselect-record = Record: drag an area or click a window. Press { $v } for a screenshot instead.
# The mode tip's second line, under the one above.
regionselect-keys = Or press { $tab } or the arrow keys to pick a window, { $s } to pick a screen, or hold { $shift } and press the arrow keys to mark an area, then press { $enter }. { $esc } or a right click cancels.
regionselect-keys-area = Or press { $s } to pick a screen, or hold { $shift } and press the arrow keys to mark an area, then press { $enter }. { $esc } or a right click cancels.
# What a screen reader says of the window or the screen that the keys marked: its name, and its size.
regionselect-marked = { $name }, { $size }
replacebox-title-file = Confirm File Replace
replacebox-title-folder = Confirm Folder Replace
replacebox-keep-both = &Keep both
replacebox-skip = &Skip
## Gives this answer to every later question of the same kind in the put.
replacebox-for-all = Do this for &all
## Whatever the answer, leaves out every later file of the put that is byte for byte the file there.
replacebox-skip-same = { $moves ->
    [yes] Skip the other fi&les that are the same (they are not moved)
   *[no] Skip the other fi&les that are the same
}
## In the place of that check box while the later files are compared.
replacebox-comparing = Comparing files: { $done } of { $count }
## What the Cancel button leaves undone, whatever was answered before.
replacebox-cancels = { $work ->
    [move] If you cancel, none of the items is moved.
    [zip] If you cancel, nothing is added to the compressed folder.
    [restore] If you cancel, none of the items is restored.
    [extract] If you cancel, nothing is extracted from this archive.
   *[copy] If you cancel, none of the items is copied.
}
## The size line of a picture: the file's size, then its width and height in pixels.
replacebox-size-dims = { $size }, { NUMBER($w, useGrouping: "false") } x { NUMBER($h, useGrouping: "false") }
## The size line of the incoming file, once both files were read and hold the same bytes.
replacebox-same = { $size }, the same contents as the existing file
## The date line under a file.
replacebox-modified = modified: { $date }
snappicker-layout-suggestion = Layout { $index } of { $count }, suggestion
snappicker-layout = Layout { $index } of { $count }
snappicker-zone-titled = Zone { $index } of { $count }, { $title }
snappicker-zone = Zone { $index } of { $count }
tooltip-app-said = { $app }: { $text }
tooltip-answer-with = Answer with { $key }
projection-extend = Extend
projection-duplicate = Duplicate
# $display is the number of the display.
projection-only = Only { $display }
projection-row-extend = Extend these displays
projection-row-duplicate = Duplicate these displays
projection-row-only = Show only on { $display }
frame-minimize = Minimize
frame-restore-down = Restore Down
frame-maximize = Maximize
frame-window-menu = Window menu
saver-blank = Blank
saver-starfield = Starfield
saver-mystify = Mystify
saver-logo = Bouncing logo
saver-photos = Photos
# On the Photos screen saver when its folder holds no pictures.
saver-no-pictures-in = No pictures to show in { $folder }
saver-no-pictures = No pictures to show
# Image Viewer, and the Photos screen saver when its folder holds HEIC pictures alone, while libde265,
# their optional decoder, is missing.
no-heic-decoder = To show HEIC pictures, install the libde265 package (libde265-0 on Debian and Ubuntu).
taskbar-unread = { $title }, { $count } unread
taskbar-desktop-n = Desktop { $n }
toolbar-back = Back
toolbar-forward = Forward
toolbar-up = Up
toolbar-views = Views
toolbar-create-new-folder = Create New Folder

## A command bar: its name, the » button holding the commands that do not fit, a split command's arrow, the help mark
commandbar-bar = Commands
commandbar-more = More commands
# command is the name of the command or button the arrow belongs to.
commandbar-more-options = { $command } options
commandbar-help = Help
commandbar-preview-pane = Preview pane
mixer-mute-all = Mute all
mixer-mute = Mute
mixer-select = Select
# The Volume Control window's group boxes under Glass: the output device, the programs playing sound, the recording devices.
mixer-group-device = Device
mixer-group-applications = Applications
mixer-group-devices = Devices
fontview-install = &Install
fontview-installing = Installing...
fontview-installed-system = Installed (system)
fontview-installed-linked = Installed (linked)
fontview-failed = Could not install the font: { $why }
fontview-remove = &Remove
fontview-removing = Removing...
fontview-removed = Removed
fontview-remove-failed = Could not remove the font: { $why }
# The line under the font's names, saying where it is installed.
fontview-note-user = Installed in your fonts folder. Remove moves it to the Recycle Bin.
fontview-note-removed = The font is in the Recycle Bin.
fontview-note-system = Installed for every user. To remove it, remove the package it came with.
fontview-note-linked = In a folder your fonts folder links to. To remove it, delete it there.
favorites-missing = This folder is not there. Its drive may be unplugged.
favorites-unsupported = Explorer cannot open this kind of address.
filepreview-type = Type: { $kind }
filepreview-size = Size: { $size }
filepreview-modified = Modified: { $modified }
palette-primary-secondary = Primary { $primary }, secondary { $secondary }
remotepassword-create = C&reate a Remote Desktop password...
remotepassword-change = C&hange my Remote Desktop password...
remotepassword-remove = Re&move my Remote Desktop password...
netconnect-remember = &Remember this password
netconnect-remember-keyring = &Remember this password (needs a keyring)
filesheet-checksums-working = Calculating... { NUMBER($percent, useGrouping: "false") }%
osd-lock-on = { $name } On
osd-lock-off = { $name } Off
# Under a link, before the host it leads to, as in "Opens: example.org".
openwith-host = Opens:
openwith-file-line = { $target ->
        [link] { $prompt } Link: { $file }
       *[file] { $prompt } File: { $file }
    }
notifyhistory-replied-at = { $replied }, { $time }
notifyhistory-note-detail = { $body }, { $time }
notifyhistory-dnd-until = Do not disturb until { $time }

## A ribbon: its name, the quick access toolbar, a split command's arrow
ribbon-name = Ribbon
ribbon-quick-access = Quick Access Toolbar

## filesheet general: the Attributes label
filesheet-general-attributes = Attributes:

## calendar: titles and dates (month and weekday names follow LC_TIME)
calendar-title = { $month } { NUMBER($year, useGrouping: "false") }
## $order is the order the LC_TIME locale's short date puts day, month and year in (dmy, mdy, ymd);
## $sep is what it writes between a leading year and the month.
calendar-date =
    { $order ->
        [dmy] { $day } { $month } { NUMBER($year, useGrouping: "false") }
        [ymd] { NUMBER($year, useGrouping: "false") }{ $sep }{ $month } { $day }
       *[mdy] { $month } { $day }, { NUMBER($year, useGrouping: "false") }
    }
calendar-previous-month = Previous month
calendar-next-month = Next month
calendar-clock = Clock
calendar-today = Today
calendar-agenda-day =
    { $order ->
        [dmy] { $weekday } { $day } { $month }
       *[other] { $weekday }, { $month } { $day }
    }
calendar-agenda-year =
    { $order ->
        [dmy] { $weekday } { $day } { $month } { NUMBER($year, useGrouping: "false") }
        [ymd] { $weekday }, { NUMBER($year, useGrouping: "false") }{ $sep }{ $month } { $day }
       *[mdy] { $weekday }, { $month } { $day }, { NUMBER($year, useGrouping: "false") }
    }
calendar-more-events =
    { $count ->
        [one] 1 more event
       *[other] { $count } more events
    }
calendar-no-events = No events
# The last row of the clock's event list. Keep it short: the list is narrow.
calendar-unread = Not all calendars answered

## Transport names, colour filters, user pictures, column titles
media-previous = Previous
media-next = Next
media-pause = Pause
media-play = Play
userpic-sunset = Sunset
userpic-mountains = Mountains
userpic-sailboat = Sailboat
userpic-flower = Flower
userpic-planet = Planet
userpic-fish = Fish
userpic-balloon = Balloon
userpic-tree = Tree
details-name = Name
details-size = Size
details-type = Type
details-date-modified = Date Modified
details-total-size = Total Size
details-free-space = Free Space
details-original-location = Original Location
details-date-deleted = Date Deleted
details-in-folder = In Folder
details-track = Track
details-title = Title
details-artist = Artist
details-album = Album
details-length = Length
details-date-taken = Date Taken
details-dimensions = Dimensions
shellview-free-of = { $free } free of { $total }
# A file's size in the Size column, in whole kilobytes: "12,057 KB".
shellview-size-kb = { NUMBER($kb) } KB
# A view or list while its search text matches none of its names.
shellview-no-match = No items match your search.

## fingerprints, importsheet, deskwidget
fingerprints-reader = Reader: { $name }
fingerprints-reader-none = Reader: none
fingerprints-list-label = &Fingerprints you've added:
fingerprints-add = A&dd...
fingerprints-delete = D&elete
fingerprints-delete-all = Delete A&ll
importsheet-setting = Setting
importsheet-now = Now
importsheet-new = New
importsheet-found = { $what }: { $new } ({ $now })
importsheet-change = { $what }: { $new }
importsheet-change-now = { $what }: { $new } (now { $now })
deskwidget-clock = &Clock
deskwidget-calendar = C&alendar
deskwidget-meter = System &Meter
deskwidget-cpu = CPU
deskwidget-memory = Memory

## Copy, move and delete progress
# What a finished job dealt with, as $what in the lines below it: $name is its first item and
# $more how many others there were. A balloon says "Copied 3 items", then "'a.txt' and 2 more to Pictures".
copyprogress-done-what =
    { $more ->
        [0] '{ $name }'
       *[other] '{ $name }' and { $more } more
    }
# $doing says what the job did. rename, restore and delete stand for the same in a compressed folder.
copyprogress-done =
    { $doing ->
        [copy] Copied
        [move] Moved
        [restore] Restored
        [extract] Extracted
        [compress] Compressed
        [shortcut] Created
        [rotate] Rotated
        [rename] Renamed
        [rights] Changed the permissions of
        [attrs] Changed the attributes of
        [new] Created
       *[delete] Deleted
    } { $doing ->
        [shortcut] { $count ->
            [one] 1 shortcut
           *[other] { $count } shortcuts
        }
       *[other] { $count ->
            [one] 1 item
           *[other] { $count } items
        }
    }
copyprogress-done-copy-body = { $what } to { $to }
copyprogress-done-delete-body = { $what } from { $from }
copyprogress-done-compress-body = Into { $to }
copyprogress-done-shortcut-body = { $what } in { $to }
copyprogress-done-rotate-body = { $what } in { $from }
copyprogress-done-password = { $doing ->
    [remove] Password removed
    [change] Password changed
   *[add] Password added
}
# $doing is what a job did to items in a compressed folder: delete, rename, new or restore.
copyprogress-done-in-zip-body = { $doing ->
    [delete] From { $zip }
   *[other] In { $zip }
}
copyprogress-done-empty = Emptied the Recycle Bin
copyprogress-title-copy = Copying...
copyprogress-title-move = Moving...
copyprogress-title-delete = Deleting...
copyprogress-title-empty = Emptying the Recycle Bin...
copyprogress-title-restore = Restoring...
copyprogress-title-extract = Extracting...
copyprogress-title-compress = Compressing...
copyprogress-title-shortcut = Creating Shortcuts...
copyprogress-title-rotate = Rotating...
copyprogress-title-rename = Renaming...
copyprogress-title-rights = Changing Permissions...
copyprogress-title-attrs = Changing Attributes...
copyprogress-title-password = { $doing ->
    [remove] Removing the password...
    [change] Changing the password...
   *[add] Adding a password...
}
copyprogress-title-in-zip = { $doing ->
    [rename] Renaming...
    [new] Creating...
    [restore] Restoring...
   *[delete] Deleting...
}
copyprogress-title-properties = Reading Properties...
# $doing is as in copyprogress-done, and add, change and remove are a password job. $size is "none"
# for a job counted in items alone. $dest is "no" for one that has no folder to write to, such as Delete.
copyprogress-header =
    { $doing ->
        [copy] Copying
        [move] Moving
        [empty] Emptying
        [restore] Restoring
        [extract] Extracting
        [compress] Compressing
        [shortcut] Creating shortcuts of
        [rotate] Rotating
        [rename] Renaming
        [rights] Changing the permissions of
        [attrs] Changing the attributes of
        [add] Encrypting
        [change] Re-encrypting
        [remove] Decrypting
        [new] Creating
        [properties] Reading the properties of
       *[delete] Deleting
    } { $count ->
        [one] 1 item
       *[other] { $count } items
    }{ $size ->
        [none] {""}
       *[other] { " " }({ $size })
    } from { $from }{ $dest ->
        [no] {""}
       *[yes] { " " }to { $to }
    }
copyprogress-finishing-to = Finishing: writing to { $to }...
copyprogress-finishing = Finishing...
copyprogress-cancelling = Cancelling...
copyprogress-paused = Paused
copyprogress-paused-percent = Paused - { NUMBER($percent, useGrouping: "false") }% complete
copyprogress-percent = { NUMBER($percent, useGrouping: "false") }% complete
copyprogress-preparing-copy = Preparing to copy...
copyprogress-preparing-move = Preparing to move...
copyprogress-preparing-restore = Preparing to restore...
copyprogress-preparing-extract = Preparing to extract...
copyprogress-preparing-compress = Preparing to compress...
copyprogress-preparing-shortcut = Preparing to create shortcuts...
copyprogress-preparing-rotate = Preparing to rotate...
copyprogress-preparing-rename = Preparing to rename...
copyprogress-preparing-rights = Preparing to change permissions...
copyprogress-preparing-attrs = Preparing to change attributes...
copyprogress-preparing-zip = Preparing to write the zip again...
copyprogress-preparing-properties = Reading the properties...
copyprogress-preparing-delete = Preparing to delete...
copyprogress-waiting-other = Waiting for another change to '{ $to }' to end...
copyprogress-waiting-heading = Waiting...
copyprogress-from-to = From '{ $from }' to '{ $to }'
copyprogress-from = From '{ $from }'
copyprogress-waiting = { $count } more waiting
copyprogress-speed-items =
    Speed: { $count ->
        [one] 1 item
       *[other] { $count } items
    }/s
copyprogress-speed-bytes = Speed: { $size }/s
copyprogress-name = Name:
copyprogress-time-remaining = Time remaining:
copyprogress-items-remaining = Items remaining:
copyprogress-items-left = { $count } ({ $size })
copyprogress-fewer-details = Fewer &details
copyprogress-more-details = More &details
copyprogress-resume = &Resume
copyprogress-pause = &Pause
# How long a job still takes. $span says which of $hours, $minutes and $seconds are told; $place is
# "row" behind copyprogress-time-remaining, else "line" for a line of its own.
copyprogress-left =
    { $span ->
        [few] A few seconds
        [seconds] About { $seconds } seconds
        [minutes] About { $minutes ->
            [one] 1 minute
           *[other] { $minutes } minutes
        }
        [hours] About { $hours ->
            [one] 1 hour
           *[other] { $hours } hours
        }
       *[hours-minutes] About { $hours ->
            [one] 1 hour
           *[other] { $hours } hours
        } and { $minutes ->
            [one] 1 minute
           *[other] { $minutes } minutes
        }
    }{ $place ->
        [row] {""}
       *[line] { " " }remaining
    }

## folderopts tabs
folderopts-tab-view = View
folderopts-tab-file-types = File Types

## Messages naming a kind of item or a count
replacebox-contains =
    This folder already contains a { $kind ->
        [folder] folder
       *[file] file
    } named '{ $name }'.
replacebox-folder-contains =
    The folder '{ $dir }' already contains a { $kind ->
        [folder] folder
       *[file] file
    } named '{ $name }'.
overview-close = Close { $title }
overview-desktops = Desktops
notifyhistory-group = { $name } ({ $count })

## Restore Defaults with an access key
filesheet-customize-restore-defaults = &Restore Defaults

## A call that may open a password prompt, as reprisebus reports it
polkit-gave-up = The password prompt was open too long, so the change may not have been made. Check it and try again.
polkit-timed-out = The password prompt was open too long, so nothing was changed. Try again.
polkit-not-allowed = You are not allowed to make this change.
polkit-no-service = The system service that does this is not running. Start the service or restart the computer, then try again.
thunderbolt-device = Thunderbolt device

## What a reader adds to a push button with the administrator shield
shield-button-description = Needs an administrator's password

##

addfinger-title = Add a Fingerprint
addfinger-pick = Pick the finger to add. The fingers you've already added are grayed.
addfinger-waiting = Waiting for the fingerprint reader...
addfinger-start = &Start
addfinger-retry = &Try Again
addfinger-scans = Scans
addfinger-count = { $done } of { $of } scans
addfinger-how-press =
    Put your { $finger ->
        [left-thumb] left thumb
        [left-index-finger] left index finger
        [left-middle-finger] left middle finger
        [left-ring-finger] left ring finger
        [left-little-finger] left little finger
        [right-thumb] right thumb
        [right-index-finger] right index finger
        [right-middle-finger] right middle finger
        [right-ring-finger] right ring finger
       *[right-little-finger] right little finger
    } on the reader, then lift it. Do it again each time the bar moves on, until it is full.
addfinger-how-swipe =
    Swipe your { $finger ->
        [left-thumb] left thumb
        [left-index-finger] left index finger
        [left-middle-finger] left middle finger
        [left-ring-finger] left ring finger
        [left-little-finger] left little finger
        [right-thumb] right thumb
        [right-index-finger] right index finger
        [right-middle-finger] right middle finger
        [right-ring-finger] right ring finger
       *[right-little-finger] right little finger
    } across the reader. Swipe it again each time the bar moves on, until it is full.
addfinger-added =
    Your { $finger ->
        [left-thumb] left thumb
        [left-index-finger] left index finger
        [left-middle-finger] left middle finger
        [left-ring-finger] left ring finger
        [left-little-finger] left little finger
        [right-thumb] right thumb
        [right-index-finger] right index finger
        [right-middle-finger] right middle finger
        [right-ring-finger] right ring finger
       *[right-little-finger] right little finger
    } is added. It can unlock the screen from now on.
addfinger-again-press = Lift your finger, then put it on the reader again.
addfinger-again-swipe = Swipe it again.
addfinger-hint-retry = That scan couldn't be read. Try again.
addfinger-hint-too-short = The swipe was too short. Swipe again.
addfinger-hint-not-centred = Put your finger in the middle of the reader.
addfinger-hint-lift = Lift your finger and try again.
addfinger-error-failed = The fingerprint couldn't be added.
addfinger-error-full = The reader has no room for another fingerprint. Delete one first.
addfinger-error-duplicate = That fingerprint is already added, as another finger or for another user.
addfinger-error-disconnected = The fingerprint reader was disconnected.
addfinger-error-reader = The fingerprint reader reported an error.
finger-hand-left = Left hand
finger-hand-right = Right hand
finger-digit =
    { $finger ->
        [left-thumb] Thumb
        [left-index-finger] Index finger
        [left-middle-finger] Middle finger
        [left-ring-finger] Ring finger
        [left-little-finger] Little finger
        [right-thumb] Thumb
        [right-index-finger] Index finger
        [right-middle-finger] Middle finger
        [right-ring-finger] Ring finger
       *[right-little-finger] Little finger
    }
finger-name =
    { $finger ->
        [left-thumb] Left thumb
        [left-index-finger] Left index finger
        [left-middle-finger] Left middle finger
        [left-ring-finger] Left ring finger
        [left-little-finger] Left little finger
        [right-thumb] Right thumb
        [right-index-finger] Right index finger
        [right-middle-finger] Right middle finger
        [right-ring-finger] Right ring finger
       *[right-little-finger] Right little finger
    }

detailspane-name = Details pane
# name ends with its own colon ("Size:"); value is its value ("4.2 KB").
detailspane-fact = { $name } { $value }

## A list's column header
# figure is a live reading the column shows after its name, such as the machine's total "34%".
listview-header-figure = { $title } { $figure }

## The box that opens or closes a list or tree row
# What a screen reader calls the box; name is its row's name, action what a click does.
expander-name = { $action ->
        [collapse] Collapse { $name }
       *[expand] Expand { $name }
    }

# Why a file could not be saved, ending a sentence that names it ("Cannot save photo.png: ...").
# $folder is the folder it was saved in, $name the file's name.
write-why =
    { $kind ->
        [file-read-only] { $name } is read-only.
        [denied] you do not have permission to save in { $folder }.
        [read-only] { $folder } is on a read-only drive.
        [full] the drive is full.
        [quota] you have used all the space you are allowed on this drive.
        [changed] the file changed while it was being saved. Try again.
        [device] the drive cannot be read or written.
        [too-large] the file is too large for the drive.
        [long-name] the name is too long.
        [busy] the file is in use.
        [silent] { $folder } is not responding.
        [not-a-folder] { $folder } is not a folder.
       *[missing] { $folder } no longer exists.
    }

# Why copying, moving or deleting an item failed, after a colon ("Cannot copy photo.png: ...") or
# inside brackets, so with no full stop.
io-why =
    { $kind ->
        [denied] Access is denied
        [read-only] The drive is read-only
        [full] The drive is full
        [quota] You have used all the space you are allowed on this drive
        [too-large] The file is too large for the drive
        [long-name] The name is too long
        [busy] The file or folder is in use
        [silent] The location is not responding
        [device] The drive cannot be read or written
        [not-a-folder] A file is where a folder should be
       *[missing] The file or folder no longer exists
    }
io-why-no-program = The program is not installed
# io-why or a failure's own words, less their full stop, where a message ends on them.
io-why-ended = { $why }.
