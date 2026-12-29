# Reprise desktop: the compositor and its shell. An & marks the next letter as the access key.

## Ending the session
pow-updates-not-set = The updates could not be set to install. { $why }
# The quoted title is a boot entry's.
pow-boot-entry-gone = "{ $title }" is no longer a boot entry.
pow-could-not =
    Reprise could not { $action ->
        [restart] restart the computer
        [stand-by] put the computer on stand by
        [hibernate] hibernate the computer
       *[turn-off] turn off the computer
    }.
pow-updates-set = Updates will install the next time the computer starts, and Reprise could not change that.
pow-act-title-turn-off = Turn Off Computer
pow-act-title-restart = Restart Computer
pow-act-title-stand-by = Stand By
pow-act-title-hibernate = Hibernate
# $title names the action, as in Turn Off Computer; $reason is a sentence.
pow-lock-refused = { $title }: { $reason }
# The heading of the menu that the lock screen's Restart and Turn Off open before they lose work.
pow-lock-unsaved = Programs with unsaved work are open
pow-lock-failed = An error stopped it.
pow-not-allowed =
    You are not allowed to { $action ->
        [restart] restart the computer
        [stand-by] put the computer on stand by
        [hibernate] hibernate the computer
       *[turn-off] turn off the computer
    }.
pow-unsupported = This computer does not support it.
pow-held-unnamed = A program is preventing it.
pow-held = These programs are preventing it:
pow-critical-waits = { $action ->
    [sleep] The battery is almost empty, so the computer goes to sleep by itself once nothing prevents it. Plug it in to keep it on.
   *[turnoff] The battery is almost empty, so the computer turns off by itself once nothing prevents it, unless it goes to sleep first. Plug it in to keep it on.
}
# The notice when a charger is plugged in while a critical battery's Turn Off closes the programs.
pow-stays-on = The computer stays on
pow-stays-on-plugged-in = The battery was almost empty, but the charger was plugged in, so the computer does not turn off.
pow-late = It had not happened after { $minutes } minutes.
pow-internal = An error in Reprise stopped it.
pow-updates-stay = Updates will install the next time the computer starts.
pow-command-not-started = "{ $cmd }" did not start: { $error }.
pow-command-failed = "{ $cmd }" failed ({ $status }).
pow-app-unnamed = A program
pow-unchecked = May have unsaved work
# Beside a program the session end asked to close, which put up a box of its own.
pow-asking = It is asking you a question
pow-screen-recording = Screen recording
pow-screen-recording-reason = Finishing the screen recording

## Restart Into
pow-firmware-setup = Firmware Setup
# Two boot entries share a title; the id tells them apart.
pow-boot-entry-shared = { $title } ({ $id })

## After a crash
pow-crash-notice = Reprise restarted after a crash. Click here to save a report that you can read and pass on.

# The notice when a login opens none of the last session's programs, and its button.
pow-not-opened = Programs not opened
pow-not-opened-unfinished = Your programs from last time were not opened, because the last start did not finish.
pow-not-opened-late = Your programs from last time were not opened, because the list of programs took too long to load.
pow-open-them = Open Them

## Desktop context menus
desk-menu-new = Ne&w
desk-menu-arrange-icons-by = Arrange &Icons By
desk-menu-widgets = Wi&dgets
desk-menu-refresh = R&efresh
desk-menu-paste = &Paste
desk-menu-paste-shortcut = Paste &Shortcut
desk-menu-undo = &Undo
desk-menu-reprise-settings = Reprise Se&ttings
desk-menu-about-reprise = &About Reprise
desk-menu-next-desktop-background = Next Desktop &Background
desk-menu-folder = &Folder
desk-menu-shortcut = &Shortcut...
desk-menu-text-document = &Text Document
desk-menu-compressed-folder = Compressed (&zipped) Folder
desk-menu-name = &Name
desk-menu-size = Si&ze
desk-menu-type = T&ype
desk-menu-modified = &Modified
desk-menu-auto-arrange = &Auto Arrange
desk-menu-align-to-grid = Align to Gri&d
desk-menu-copy-here = &Copy Here
desk-menu-move-here = &Move Here
desk-menu-create-shortcuts-here = Create &Shortcuts Here
desk-menu-cancel = C&ancel
desk-menu-open = &Open
desk-start-menu-added-title = Add to Start Menu
desk-menu-explore = E&xplore
desk-extract-folders = Folders
desk-menu-copy = &Copy
desk-menu-create-shortcut = Create &Shortcut
desk-menu-delete = &Delete
desk-menu-rename = Rena&me
desk-menu-properties = P&roperties
desk-menu-choose-program = &Choose Program...
desk-menu-empty-recycle-bin = Empt&y Recycle Bin

## Desktop file actions
desk-send-to = Send To
desk-mail-recipient = Mail Recipient
desk-mail-no-xdg-email = Reprise sends files by mail through xdg-email, which is not installed. Install xdg-utils, then try again.
desk-mail-no-program = No mail program is set. Choose one in Default Programs, then try again.
desk-mail-web-browser = The default mail program, { $name }, is a web browser, which cannot attach files. Choose a mail program in Default Programs, then try again.
desk-allow-launching = Allow Launching
desk-allow-launching-failed = Cannot allow { $name } to launch: { $error }
desk-paste = Paste
# Ctrl+V on the desktop, when the program that copied files did not let Reprise have them.
desk-paste-brought-nothing =
    Nothing was pasted. The other program did not hand over the files.

    Open the folder they are in and copy them from there.
# A paste on the desktop, when the clipboard got something else before a slow folder answered.
desk-paste-clipboard-changed =
    Nothing was pasted. The clipboard changed before the folder answered.

    Copy what you want to paste again, then paste it.
desk-paste-picture-failed = Cannot save the pasted picture: { $error }
desk-new-folder = New Folder
desk-new-text-document = New Text Document
desk-background-small-title = Desktop Background
desk-background-failed-title = Error Setting Desktop Background
desk-background-failed =
    The picture could not be set as the desktop background.

    { $error }

## Desktop system icons
# What a screen reader calls the desktop and its icons.
desk-icons = Desktop
# What a screen reader says a desktop icon is, after its name.
desk-kind-system-folder = System Folder
desk-place-documents = Documents
desk-place-computer = Computer
desk-recycle-bin = Recycle Bin
desk-tip-documents = Contains letters, reports, and other documents and files.
desk-tip-pictures = Contains digital photos, images, and graphic files.
desk-tip-music = Contains music and other audio files.
desk-tip-videos = Contains movies and other video files.
desk-tip-downloads = Contains files downloaded from the Internet.

## A desktop with more icons than fit
desk-full = Desktop full
desk-full-body =
    { $count ->
        [one] One icon does not fit on the desktop.
       *[other] { $count } icons do not fit on the desktop.
    } Its folder shows them all.
desk-full-open = Open Desktop Folder

## Displays
desk-display-brightness = { $label }: { $percent }%
desk-display-not-adjustable = { $label }: not adjustable
desk-displays-window = Displays
desk-display-switcher-window = Display switcher

## Desktop widgets
desk-widget-analog = A&nalog Clock
desk-widget-digital = &Digital Clock
desk-widget-show-seconds = Show &Seconds
desk-widget-bars = Meter as &Bars
desk-widget-graph = Meter as &Graph
desk-widget-remove = &Remove
desk-widgets-pane = Desktop widgets

##

desk-calendar-window = Calendar
# When an event of the chosen day is: the whole day, or $time, its end, when it began the day before.
desk-calendar-all-day = All day
desk-calendar-until = Until { $time }
# An event that has no name.
desk-calendar-untitled = Untitled event

## Start menu places
start-recent-items = Recent Items
start-control-panel = Control Panel
start-printers = Printers
start-run = Run...
start-help-support = Help and Support
start-tip-recent = Lists the files you opened most recently.
start-tip-run = Opens a program, folder, document or web site by its name.
start-tip-help = Opens the Reprise project page.
start-tip-control-panel = Provides options for you to customize the appearance and functionality of your computer, add or remove programs, and set up network connections and user accounts.
start-tip-printers = Add, remove, and configure local and network printers, and see what is printing.
start-tip-on-desktop = The desktop already holds a copy of this program.
start-tip-no-packagekit = Uninstalling a program from the system's packages needs PackageKit.

## Program context menu
start-open-location = Open f&ile location
start-unpin-taskbar = Unpin from Tas&kbar
start-pin-taskbar = Pin to Tas&kbar
start-unpin-start = Unpin from Start Men&u
start-pin-start = Pin to Start Men&u
start-add-to-desktop = Add to &Desktop
start-remove-from-list = Remove from this &list
start-jump-pin = Pi&n to this list
start-jump-unpin = Unpi&n from this list
start-uninstall = U&ninstall...
# Takes an AppImage's entry out of the Start menu; the file stays.
start-remove-entry = Re&move from Start Menu

## A Start menu row's own menu
start-row-delete = &Delete

## Shut down options
start-install-shut-down = Install &updates and shut down
start-install-restart = Install updates and r&estart
start-switch-user = S&witch user
start-log-off = &Log off
start-lock = L&ock
start-shut-down = Shu&t down
start-restart = &Restart
start-restart-into = Restart &into
start-sleep = &Sleep
start-hibernate = &Hibernate

## Window menu
start-win-restore = &Restore
start-win-move = &Move
start-win-size = &Size
start-win-minimize = Mi&nimize
start-win-maximize = Ma&ximize
start-win-roll-down = Roll Do&wn
start-win-roll-up = Roll &Up
start-win-always-on-top = Always on &Top
start-win-open-here = Always &Open Here
start-win-mini-view = M&ini View
start-win-all-desktops = Show on &All Desktops
start-win-move-to-desktop = Move to &Desktop
start-win-move-to-screen = Move to Scr&een
start-win-add-to-tabs = Add to Ta&bs of
start-win-leave-tabs = Remove from Tab &Group
start-win-close = &Close
start-win-recent-files = Recent &Files
# The desktop's number; the keyed form marks it as the access key.
start-win-desktop-keyed = Desktop &{ $number }
start-win-desktop = Desktop { $number }
start-win-screen-keyed = &{ $number }. { $name }
start-win-screen = { $number }. { $name }

## Menus
start-menu-start = Start Menu
start-menu-window = Window Menu
start-menu-context = Context Menu
start-menu-all-programs = All Programs
start-menu-shut-down-options = Shut down options
start-empty = (Empty)
start-clear-recent = &Clear Recent Items
start-recent-not-cleared = The recent items could not be cleared: { $why }.
start-recent-not-removed = The item could not be removed from the list: { $why }.

## Start panel and launcher
start-panel-name = Start menu
start-launcher-name = Launcher
start-search-calculator = Calculator
# The counts are plain digits.
start-search-programs = Programs ({ $count })
start-search-settings = Settings ({ $count })
# Under the entry "Uninstall a Program": what opens.
start-search-uninstall-detail = Lists what is installed
# A found section's heading and its row count.
start-search-found = { $heading } ({ $count })
# After the name of a program to install that comes as one of the system's packages, as in
# "GIMP (package)"; others say Snap or Flatpak there.
start-search-package = package
# Words people type for a kind of program, comma separated: a search finds a program of that kind
# by the start of one. Add the everyday words of your language.
start-search-words-game = games
start-search-words-email = email, e-mail, mail
start-search-words-video = movies, films
start-search-words-audio = music, songs
start-search-words-writing = write, letters
# What people type for the Recycle Bin besides its name, comma separated, found by the start of one.
start-search-words-recycle-bin = trash, rubbish, garbage, wastebasket
# What people type for a row of Shut down options besides its label, comma separated. Only a phrase
# typed whole finds the row.
start-search-words-restart = reboot, restart computer, restart the computer
start-search-words-shut-down = shutdown, turn off, turn off computer, turn off the computer, power off, shut down computer, shut down the computer
start-search-words-log-off = logoff, log out, logout, sign out, sign off
start-search-words-lock = lock screen, lock the screen, lock computer
start-search-words-switch-user = switch users, change user, switch account, switch accounts
start-search-words-sleep = suspend, stand by, standby, go to sleep
start-search-words-hibernate = hibernation, suspend to disk
# What people type for the entry "Uninstall a Program", comma separated, found by the start of one.
start-search-words-uninstall = uninstall, remove program, remove programs, delete program, delete programs, add or remove programs
# What people type for the list of installed programs, comma separated, found by a whole one.
start-search-words-installed = programs, installed
start-search-files = Files
start-search-contents = Contents

## Taskbar menu
bar-menu-rename-desktop = Rena&me Desktop...
bar-menu-toolbars = &Toolbars
bar-menu-cascade = Casca&de Windows
bar-menu-tile-horizontally = Tile Windows &Horizontally
bar-menu-tile-vertically = Tile Windows &Vertically
bar-menu-undo = { $arrange ->
    [cascade] &Undo Cascade
   *[tile] &Undo Tile
}
bar-menu-show-desktop = &Show the Desktop
bar-menu-task-manager = Tas&k Manager
bar-menu-lock-taskbar = &Lock the Taskbar
bar-menu-quick-launch = &Quick Launch

## Quick Launch button menu
bar-quick-delete = &Delete
# { $why } is a whole sentence, such as bar-quick-no-program.
bar-quick-not-added = { $name } was not added to the taskbar: { $why }
bar-quick-not-removed = The button was not removed from the taskbar: { $why }
bar-quick-no-program = The file does not start a program
bar-quick-odd-name = Its name has characters that a shortcut cannot hold

## Jump lists
bar-jump-pinned = Pinned
bar-jump-recent = Recent
bar-jump-tasks = Tasks
bar-jump-pin = Pin this program to taskbar
bar-jump-unpin = Unpin this program from taskbar
bar-jump-close-window = Close window
bar-jump-close-all-windows = Close all windows
bar-move-to-desktop = Move to desktop

## Grouped task buttons
bar-group-minimize = Minimize Group
bar-group-close = Close Group
# The label of a group whose app id is empty.
bar-group-name-fallback = Window
# A group of several windows: the program's name and the window count.
bar-group-title = { $name } ({ $count })

## Tooltips
# The second line of the maximize button's tip; keys is the bound shortcut.
bar-tip-snap-layouts = Snap layouts: { $keys }
bar-tip-hide-inactive-icons = Hide inactive icons
bar-tip-show-hidden-icons = Show hidden icons
bar-tip-start = Click here to begin
bar-tip-show-desktop = Show desktop
# Ends a desktop's tip past the windows it lists.
bar-tip-pager-more = and { $count } more
bar-tip-more-windows = Show more windows
bar-tip-network-speed = Network speed

## Notification bell tip
bar-bell-unseen =
    { $count ->
        [one] 1 new notification
       *[other] { $count } new notifications
    }
# $time is the end of a timed Do Not Disturb.
bar-bell-dnd =
    Do not disturb is on{ $why ->
        [until] { " " }until { $time }
        [fullscreen] { " " }while a window is full screen
        [sharing] { " " }while the screen is shared
        [scheduled] { " " }during quiet hours
       *[manual] {""}
    }
# The seconds left, drawn in the tray cell.
bar-shot-countdown-cell = { $seconds }
bar-shot-countdown =
    { $seconds ->
        [one] Screenshot in 1 second. Click to cancel.
       *[other] Screenshot in { $seconds } seconds. Click to cancel.
    }

## Accessibility names
bar-taskbar-name = Taskbar
bar-switcher-name = Task Switcher
bar-previews-name = Window previews
bar-flyout-name = Hidden icons
bar-snap-layouts-name = Snap layouts
bar-overview-windows = Windows
bar-overview-snap-assist = Snap assist
bar-switcher-desktop = Desktop
# The Alt+Tab panel's title while its list holds more than it shows at once: $n is the chosen
# entry's place among all $count.
bar-switcher-paged-title = { $n } of { $count }: { $title }
bar-media-playing = Playing
bar-media-paused = Paused

## Run and Rename Desktop
dlg-run-title = Run
dlg-new-task-title = Create New Task
dlg-run-text = Type the name of a program, folder, document, or Internet resource, and Reprise will open it for you.
dlg-run-open = &Open:
dlg-run-browse = &Browse...
# Under each of the four causes below: $pin is button for a Quick Launch button or a pinned task
# button, icon for a desktop icon and entry for a Start menu entry.
dlg-pin-remove-question = { $pin ->
    [button] Do you want to remove this button?
    [entry] Do you want to remove this entry from the Start menu?
   *[icon] Do you want to remove this icon?
}
# A click on a button, icon or entry whose program was uninstalled or moved; $name is its own.
dlg-pin-program-gone = Cannot start "{ $name }": the program is not there. It was uninstalled, moved or renamed, or its drive is not connected.
# The same for one that opens a file, $file, such as an AppImage.
dlg-pin-file-gone = Cannot open "{ $name }": the file { $file } is not there. It was moved, renamed or deleted, or its drive is not connected.
# The same where the folder the program starts in, $folder, is what is missing.
dlg-pin-folder-gone = Cannot start "{ $name }": the folder it starts in, { $folder }, is not there. The program was uninstalled or moved, or its drive is not connected.
# The same for a program Wine ran.
dlg-pin-wine-gone = Cannot start "{ $name }": Wine no longer has this program. It was uninstalled, or its shortcut in Wine was deleted.
# The same with more of its Start menu entries left: $count in all, $names one a line.
dlg-pin-wine-left =
    Cannot start "{ $name }": Wine no longer has this program. It was uninstalled, or its shortcut in Wine was deleted.

    These { $count } entries are left in the Start menu:
    { $names }

    Do you want to remove all of them?
# A shortcut or menu entry opens this file.
dlg-file-gone = Cannot open "{ $file }": the file is not there. It was moved, renamed or deleted, or its drive is not connected.
# The box for a program that ended with an error right after its start, without a window.
# $library is the name of a shared library (libfuse.so.2), $line the last line of its output.
start-failed-library = { $name } did not start: it needs { $library }, which is not installed.
start-failed-said =
    { $name } ended with an error right after it started:

    { $line }
# After a click on Launch Web Browser, or on a menu entry or shortcut that opens a web address.
start-no-browser-title = Web Browser
start-no-browser = No web browser is installed. Install one, such as Firefox, then try again.
start-failed = { $name } ended with an error right after it started.
# The box for a program that was never run.
start-silent = { $name } did not start: its folder, or one that programs are looked for in, is not responding. Try again once the drive or the network is back.
start-no-thread = { $name } did not start: the system has no room for one more program. Close some, and then try again.
start-refused = { $name } did not start: { $why }.
# The notice for a program that crashed with a window open, and its button.
start-crashed = { $name } closed unexpectedly
start-again = Start Again
dlg-run-not-found = Reprise cannot find '{ $word }'. Make sure you typed the name correctly, and then try again.
dlg-run-waits = The place that you typed has not answered yet. Reprise opens it as soon as it does. To open something else, type it now.
# $address is a file:// address such as file://nas/share, $share the same as smb://nas/share.
dlg-run-other-computer = Reprise cannot open '{ $address }': it names a file on another computer. To open a shared folder there, type { $share }.
# $address is one that another program would open, such as mailto:bob@example.com or steam://run/1.
dlg-run-no-opener = Reprise cannot open '{ $address }': no installed program opens such addresses.
# The path is a program whose file name is not valid UTF-8.
dlg-not-utf8 = Cannot use '{ $path }': its name is not valid UTF-8.
dlg-rename-desktop-title = Rename Desktop
# The number is the desktop's position, from 1.
dlg-rename-desktop-text = Type a name for desktop { $number }. With no name it is called Desktop { $number }.
dlg-rename-desktop-name = &Name:

## Confirm Delete on desktop icons
dlg-confirm-delete-title = Confirm Delete
dlg-hide-restore-folder = The contents of the folder will not be deleted. You can restore this icon to the desktop on the Background page of Reprise Settings.
dlg-hide-restore = To restore it later, use the Background page of Reprise Settings.
# The restore variable is one of the two sentences above.
dlg-hide-text =
    Are you sure you want to delete the { $label } icon from your desktop?

    { $restore }
dlg-start-row-delete-text = Are you sure you want to delete { $label } from the Start menu?
dlg-icons-restore = To restore them later, use the Background page of Reprise Settings.
dlg-icons-restore-files =
    One or more of the items you are about to delete cannot be restored from the Recycle Bin.
    To restore them later, use the Background page of Reprise Settings.
dlg-icons-text =
    Are you sure you want to delete these icons from your desktop?

    { $restore }

## Accessibility key shortcut prompts
# Under the question of each shortcut, but not on the login screen.
dlg-shortcut-settings-hint = To turn off this shortcut, click Settings...
dlg-key-aid-sticky-title = StickyKeys
dlg-key-aid-sticky-text =
    Pressing the Shift key five times is the shortcut for StickyKeys. With StickyKeys, Shift, Ctrl, Alt and the Super key work one key at a time.

    Turn on StickyKeys?
    To leave it off, click No.
dlg-key-aid-slow-title = SlowKeys
dlg-key-aid-slow-text =
    Holding down the right Shift key for eight seconds is the shortcut for SlowKeys. With SlowKeys, a key counts only once it has been held down for a moment, so brief keystrokes are ignored.

    Turn on SlowKeys?
    To leave it off, click No.
dlg-key-aid-mouse-title = MouseKeys
dlg-key-aid-mouse-text =
    Pressing left Alt, left Shift and Num Lock together is the shortcut for MouseKeys. With MouseKeys, the keypad moves the pointer and clicks.

    Turn on MouseKeys?
    To leave it off, click No.
dlg-high-contrast-title = High Contrast
dlg-high-contrast-on-text =
    Pressing Super, Alt and H together is the shortcut for High Contrast. With High Contrast, the screen uses strongly contrasting colors that are easier to read.

    Turn on High Contrast?
    To leave it off, click No.
dlg-high-contrast-off-text =
    Pressing Super, Alt and H together is the shortcut for High Contrast. Turning it off brings back the usual look.

    Turn off High Contrast?
    To leave it on, click No.

##

dlg-end-program-title = End Program - { $program }
dlg-end-program-text =
    This program has stopped responding.
    To go back to the desktop and give the program time to recover, click Cancel.
    Ending the program right away loses anything it has not saved. To end the program now, click End Now.
dlg-end-program-end = &End Now
win-not-responding = { $title } (Not Responding)

## Run's Browse dialog
dlg-browse-title = Browse
dlg-browse-programs = Programs
dlg-browse-all-files = All Files

## File jobs
dlg-job-undo = Undo
dlg-job-redo = Redo
dlg-job-rotate-failed = Error Rotating Pictures
dlg-job-new-shortcut = New Shortcut
dlg-job-explorer-failed = Cannot start Explorer: { $error }.

## The keyboard shortcut sheet
dlg-keys-run = Run { $command }
dlg-keys-start = Start { $app }
dlg-keys-separator = {", "}
# A program's global shortcut: its name, then what the shortcut does.
dlg-keys-global = { $program }: { $what }

## Desktop file actions
dlg-edit-rename = Rename
dlg-edit-rename-failed = Cannot rename { $name }: { $error }
dlg-edit-error = Error

## Clipboard history, emoji and colour pickers
dlg-clip-title = Clipboard History
# The size of an image in the clipboard history, in plain digits.
dlg-clip-image = Image, { $width }x{ $height }
# Copied files in the clipboard history. $names is one or more file names, $more how many
# others there are, $twin yes when another row has the same names, else no, and $folder the
# folder they were in.
dlg-clip-files =
    { $twin ->
        [yes] { $more ->
            [0] { $names } in { $folder }
           *[other] { $names } and { $more } more in { $folder }
        }
       *[no] { $more ->
            [0] { $names }
           *[other] { $names } and { $more } more
        }
    }
dlg-emoji-title = Emoji
dlg-colour-title = Color picker
dlg-colour-copied-title = Color copied
dlg-colour-copied-text = { $hex } is on the clipboard.

## Screenshots
screenshot-saved = Screenshot saved
screenshot-not-saved = Screenshot not saved
# The error's reason on the first line.
screenshot-not-saved-body =
    { $error }
    The picture is on the clipboard.
screenshot-not-taken = Screenshot not taken
screenshot-unread = The screen could not be read.
screenshot-window-closed = The window closed before the picture was taken.
screenshot-window-off-screen = The window is no longer on the screen.
screenshot-saving = Saving screenshots...
screenshot-saving-body = The session ends once they are saved.
screenshot-action-edit = Edit
screenshot-action-folder = Show in Folder
screenshot-note-busy = Earlier screenshots were still being encoded, so this one was saved as PNG.
screenshot-note-memory = Encoding it needed more than { $megabytes } MB, so it was saved as PNG.
screenshot-note-late = Encoding it took longer than { $minutes } minutes, so it was saved as PNG.
screenshot-note-no-library = Cannot encode it: the JPEG XL library did not load, so it was saved as PNG. Log out and back in after an update.
screenshot-note-killed = Cannot encode it: the encoder was killed, so it was saved as PNG.
screenshot-note-codec = Cannot encode it: { $error }, so it was saved as PNG.
screenshot-no-home = There is no home folder to save it in.
screenshot-cannot-make = Cannot make { $path }: { $error }
capture-cannot-write = Cannot write in { $path }: { $error }

## Screen recording
recording-saved = Screen recording saved
recording-saved-silent = Screen recording saved, without sound
recording-not-finished = Screen recording not finished
recording-cut-short = It was stopped while it closed the file and may be incomplete.
recording-failed = Screen recording failed
recording-refused = Recording not started
recording-already-runs = A recording is already running. Stop it first.
recording-still-saving = The last recording is still being saved. Try again when that is done.
recording-stopped-early = Screen recording stopped early
# { $reason } is a whole sentence: the recorder's last stderr line, or a recording- message like
# recording-screen-changed.
recording-stopped-early-body =
    { $reason }
    Saved as { $name }.
recording-screen-changed = The screen changed its scale or was turned.
recording-window-lost = The picture of the window ended.
recording-not-written = Cannot finish the recording: { $error }
recording-not-started = { $program } did not start: { $error }.
recording-wait-failed = Waiting for { $program } failed: { $error }.
recording-window-closed = The window closed before the recording started.
recording-off-screen = What you picked is not on any screen.
recording-library-missing = A library the recorder needs did not load.
recording-status = The recorder stopped with status { $code }.
recording-killed = The recorder was killed.
recording-action-open = Open
recording-tip-finishing = Finishing the recording...
recording-tip-overdue =
    Finishing the recording...
    Click to stop it now. The recording may then be incomplete.
recording-tip-starting =
    Starting the recording...
    Click to cancel.
# { $time } is minutes:seconds or hours:minutes:seconds.
recording-tip-running =
    Recording the screen, { $time }
    Click to stop recording.

## Region picker
region-title-record = Record an area
region-title-screenshot = Screenshot of an area

## On-screen display
osd-muted = Muted
osd-volume = Volume
osd-mic-muted = Microphone muted
osd-mic-on = Microphone on
# The mic panel's device name while a playback device's monitor is the default recording device.
osd-monitor-of = Monitor of { $device }
osd-keyboard-backlight = Keyboard backlight
osd-play-pause = Play / Pause
osd-previous = Previous
osd-next = Next
# The media player's name, then what the key did.
osd-player = { $name }: { $verb }
osd-wireless-on = Wireless on
osd-wireless-held = Wireless held off by a hardware switch
osd-wireless-off = Wireless off
osd-touchpad-on = Touchpad on
osd-touchpad-off = Touchpad off
osd-airplane-on = Airplane mode on
osd-airplane-off = Airplane mode off
osd-rotation-on = Rotation lock on
osd-rotation-off = Rotation lock off
# A screen reader's name for the on-screen panel.
osd-sound-on = Sound on
osd-access-name = On-screen display
# At a permission prompt that ignores a program controlling the desktop from afar; { $name } is
# the program.
prompt-notice-refused = { $name } can't answer this.
prompt-notice-own-input = Use this computer's own mouse or keyboard.
# Spoken when the keyboard layout is switched; $name is the layout, "English (US)".
osd-layout-access = Keyboard layout: { $name }
media-brightness = Brightness

##

screen-reader-on = Screen reader on
screen-reader-off = Screen reader off
screen-reader-missing = Install Orca to use the screen reader
screen-reader-failed = The screen reader did not start
screen-reader-stuck = The screen reader did not stop

## Keyboard layout menu
layout-menu-settings = &Settings...

##

night-light-off = Off
night-light-panel-paused = Paused until { $time }
night-light-panel-until = until { $time }
night-light-panel-from = from { $time }
night-light-menu-resume = &Resume Night Light
night-light-menu-resumes-at = Resumes at { $time }
night-light-menu-disable-hour = Disable for 1 &hour
night-light-menu-disable-tomorrow = Disable until &tomorrow
night-light-tip-paused = Night light is paused until { $time }
night-light-tip-kelvin = Night light: { $kelvin } K
night-light-tip-starts = Night light starts at { $time }
night-light-tip = Night light

## Lock screen
lock-incorrect = The password is incorrect. Please retry.
lock-unavailable = The password could not be checked. Please retry.
lock-expired-summary = Your password has expired
lock-expired-body = Change it now. The next login to a new session will ask for a new password.
lock-finger-too-many = Too many fingerprint attempts. Type your password to unlock.
lock-backoff =
    Too many incorrect passwords. Wait { $seconds ->
        [one] { $seconds } second
       *[other] { $seconds } seconds
    } and retry.

## A drop on the desktop
# The box after a drop from another program (a browser, say) that brought nothing to put there.
drop-brought-nothing-title = Drop
drop-brought-nothing =
    Nothing was added here. The other program did not hand over a file, a picture or a web address.

    To copy a finished download, open the folder it was saved in and drag it from there.

## Notifications
notify-center-name = Notifications
notify-more = { $count } more notifications
notify-age-now = now
notify-age-minutes = { $minutes } min ago
notify-age-hours = { $hours } h ago
# The button that sends an inline reply.
notify-reply-send = Send
# A notification's inline reply action the sending program gave no label.
notify-action-reply = Reply
# { $count } balloons from the app { $app }.
notify-burst-title = { $count } new from { $app }
notify-program-no-balloons = Don't Show &Notifications
notify-program-no-sounds = No &Sounds
notify-program-clear = &Clear
dnd-menu-on = &Do not disturb
dnd-menu-until = &Do not disturb until { $time }
dnd-menu-hour = Do not disturb for 1 &hour
dnd-menu-tomorrow = Do not disturb until &tomorrow

## Privacy indicators
privacy-captured-screen-and-window = Your screen and a window were captured
privacy-captured-window = A window was captured
privacy-captured-screen = Your screen was captured
privacy-app-unnamed = An application
# The next messages list apps: { $count } is how many, { $one } the only one, { $rest } all but
# the last, comma separated, and { $last } the last.
privacy-controlling =
    { $count ->
        [0] An application is controlling this computer
        [1] { $one } is controlling this computer
       *[other] { $rest } and { $last } are controlling this computer
    }
privacy-using-camera =
    { $count ->
        [0] An application is using your camera
        [1] { $one } is using your camera
       *[other] { $rest } and { $last } are using your camera
    }
privacy-using-microphone =
    { $count ->
        [0] An application is using your microphone
        [1] { $one } is using your microphone
       *[other] { $rest } and { $last } are using your microphone
    }
privacy-shared-screen-and-window = Your screen and a window are being shared
privacy-shared-window = A window is being shared
privacy-shared-screen = Your screen is being shared
privacy-sharing =
    { $count ->
        [1] { $one } is sharing { $shared ->
            [both] your screen and a window
            [window] a window
           *[screen] your screen
        }
       *[other] { $rest } and { $last } are sharing { $shared ->
            [both] your screen and a window
            [window] a window
           *[screen] your screen
        }
    }
# The sharing indicator's menu; { $app } is the app.
sharing-menu-stop =
    &Stop sharing { $shared ->
        [both] your screen and a window
        [window] a window
       *[screen] your screen
    } with { $app }
sharing-menu-stop-unnamed =
    &Stop sharing { $shared ->
        [both] your screen and a window
        [window] a window
       *[screen] your screen
    } with an application
sharing-menu-stop-control = &Stop { $app } controlling this computer
sharing-menu-stop-control-unnamed = &Stop an application controlling this computer
sharing-menu-disconnect = &Disconnect Remote Desktop

## Location
# { $count } is how many programs, { $one } the only one, { $rest } all but the last, comma
# separated, and { $last } the last.
location-using =
    { $count ->
        [0] A program is using your location
        [1] { $one } is using your location
       *[other] { $rest } and { $last } are using your location
    }

## Accessibility aids (StickyKeys, SlowKeys, BounceKeys, MouseKeys)

misc-aid-sticky-shortcut = Pressing { $shift } five times
misc-aid-slow-shortcut = Holding the right { $shift } key for eight seconds
misc-aid-mouse-shortcut = Left { $alt }+left { $shift }+{ $num_lock }
misc-aid-sticky-what = { $shift }, { $ctrl }, { $alt } and the { $super_key } key work one key at a time.
misc-aid-slow-what = A key counts only once it has been held down for a moment.
# $state is paused while MouseKeys waits for Num Lock, else active
misc-aid-mouse-what =
    { $state ->
        [paused] Press { $num_lock } to start: the keypad then moves the pointer. Hold { $ctrl } to go faster or { $shift } to creep.
       *[active] The keypad moves the pointer. Hold { $ctrl } to go faster or { $shift } to creep.
    }
# $what is the aid's description, $keys the shortcut that turns it off
misc-aid-on-body-shortcut = { $what } { $keys } turns it off.
misc-aid-off-body-shortcut = { $keys } turns it on again.
misc-aid-off-body-settings = Click here to turn it on again in Settings.
misc-aid-sticky-on-title = StickyKeys is on
misc-aid-sticky-off-title = StickyKeys is off
misc-aid-slow-on-title = SlowKeys is on
misc-aid-slow-off-title = SlowKeys is off
misc-aid-mouse-on-title = MouseKeys is on
misc-aid-mouse-off-title = MouseKeys is off
misc-sticky-tip = StickyKeys
# $keys is a comma-separated list of modifier names
misc-sticky-tip-held = Held for the next key: { $keys }
misc-sticky-tip-locked = Locked: { $keys }
# The key delay tray cell's lines; $s is the aid's delay in seconds
misc-delay-tip-slow = SlowKeys: keys must be held down for { NUMBER($s, minimumFractionDigits: 1) } seconds
misc-delay-tip-bounce = BounceKeys: a key pressed again within { NUMBER($s, minimumFractionDigits: 1) } seconds is ignored
# $keys is the SlowKeys shortcut as misc-aid-slow-shortcut words it
misc-delay-tip-slow-off = { $keys } turns SlowKeys off.
misc-mousekeys-tip =
    MouseKeys
    The keys click the { $button ->
        [middle] middle
        [right] right
       *[left] left
    } button
misc-mousekeys-tip-held =
    The { $button ->
        [middle] middle
        [right] right
       *[left] left
    } button is held down
misc-mousekeys-tip-paused = Paused while Num Lock is off

## Keyboard shortcuts taken

misc-shortcuts-taken-someone = A program
misc-shortcuts-taken-title = { $name } took the keyboard shortcuts
misc-shortcuts-taken-body = { $keys } gives them back.

## Debug overlay

misc-debug-renders = Renders/s
misc-debug-cpu-render = CPU/render
misc-debug-flip-interval = Flip interval
misc-debug-handoff-commit = Handoff + commit
misc-debug-damage = Damage
misc-debug-clients = Clients
misc-debug-windows = Windows
misc-debug-surfaces = Surfaces
misc-debug-memory = Memory

## Config file notices

misc-config-notice-title = Configuration
misc-config-keeps-settings = Reprise keeps the settings from before.
misc-config-started-defaults = Reprise started with the defaults.
misc-config-late-at-start = The folder of config.toml did not answer, so Reprise started with the defaults. Your settings apply once it answers.
# $layout is what config.toml calls it: hungarian, us (nosuch)
misc-config-layout-refused = There is no keyboard layout { $layout }, so Reprise ignored the layouts in config.toml.
# $line is "none" when the place is not known, $then says what Reprise runs with
misc-config-broken =
    { $name }{ $line ->
        [none] {""}
       *[other] { " " }line { $line }, column { $column }
    }: { $message }.
    { $then } Click here to open the file.
# $reason is the I/O error kind
misc-config-unreadable =
    Reprise could not read { $file }: { $reason }.
    { $then }
# $interface is classic or blue, $scheme the name config.toml gives, $used the scheme worn instead
misc-config-scheme-missing = config.toml picks the color scheme { $scheme }, which Reprise { $interface ->
        [blue] Blue
       *[classic] Classic
    } does not have. Reprise uses { $used } instead.
misc-config-dropped-kept = Reprise ignored { $keys } in config.toml and kept their previous values.
misc-config-dropped-reset = Reprise ignored { $keys } in config.toml and used the defaults there.
# $keys has the keys of $kept and $reset
misc-config-dropped-mixed = Reprise ignored { $keys } in config.toml and kept the previous values of { $kept }; { $reset } used the defaults.
# The line under a misc-config-dropped message that names one key; $why is the config reader's own text
misc-config-mistake = The mistake: { $why }
misc-config-open = Click here to open the file.
misc-quicklaunch-browser = Launch Web Browser
misc-quicklaunch-show-desktop = Show Desktop
misc-quicklaunch-terminal = Terminal

## X11

misc-xwayland-down-title = X11 programs cannot run
misc-xwayland-down-body = Xwayland would not start. Programs that need X11 will not open until you log on again.
misc-xwayland-ended-title = X11 programs were closed
misc-xwayland-ended-body = One of them kept the X server busy and the desktop could not go on. You can start them again.

# The notice when the Remote Desktop server is off because it failed.
remote-desktop = Remote Desktop
remote-desktop-failed = Remote Desktop could not start
remote-desktop-failed-why = { $why ->
    [library] A library it needs did not load. The journal has the details.
    [crashing] It kept crashing. The journal has the details.
   *[status] It stopped with status { $status }. The journal has the details.
}
# The notice when a picture or text copied on the computer that is connected took too long.
remote-desktop-paste-late = Nothing was pasted from the remote computer
remote-desktop-paste-late-why = The copy did not arrive in time. Copy a smaller picture or less text there, or try again.
