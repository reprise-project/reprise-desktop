# Explorer. An & marks the next letter as the access key.

## menu
# The Undo row naming what it undoes; $kind is move, rename, delete, copy, extract, new, rotate, rights (who can open a file), shortcut (Create Shortcut or Send To > Desktop), sort (Sort into Folders) or restore.
menu-undo-row-undo-kind = { $kind ->
    [move] &Undo Move
    [rename] &Undo Rename
    [delete] &Undo Delete
    [copy] &Undo Copy
    [extract] &Undo Extract
    [new] &Undo New
    [rotate] &Undo Rotate
    [rights] &Undo Permissions
    [shortcut] &Undo Create Shortcut
    [sort] &Undo Sort
   *[restore] &Undo Restore
}
menu-undo-row-undo = &Undo
# The Redo row naming what it redoes; $kind as for menu-undo-row-undo-kind.
menu-redo-row-redo-kind = { $kind ->
    [move] Red&o Move
    [rename] Red&o Rename
    [delete] Red&o Delete
    [copy] Red&o Copy
    [extract] Red&o Extract
    [new] Red&o New
    [rotate] Red&o Rotate
    [rights] Red&o Permissions
    [shortcut] Red&o Create Shortcut
    [sort] Red&o Sort
   *[restore] Red&o Restore
}
menu-redo-row-redo = Red&o
menu-modes-large-thumbnails = L&arge Thumbnails
menu-modes-thumbnails = T&humbnails
menu-modes-tiles = Tile&s
menu-modes-icons = Ico&ns
menu-modes-list = &List
menu-modes-details = &Details
menu-sort-columns-name = &Name
menu-sort-columns-size = Si&ze
menu-sort-columns-type = T&ype
menu-sort-columns-modified = &Modified
menu-sort-columns-track = Trac&k
menu-sort-columns-title = T&itle
menu-sort-columns-artist = A&rtist
menu-sort-columns-album = Al&bum
menu-sort-columns-length = Lengt&h
menu-sort-columns-taken = Date &Taken
menu-sort-columns-dimensions = &Dimensions
menu-bin-sort-columns-name = &Name
menu-bin-sort-columns-original-location = &Original Location
menu-bin-sort-columns-date-deleted = &Date Deleted
menu-bin-sort-columns-size = &Size
menu-bin-sort-columns-type = &Type
menu-bin-sort-columns-modified = &Modified
menu-new-folder = &Folder
menu-new-shortcut = &Shortcut...
menu-new-text-document = &Text Document
menu-new-compressed-folder = Compressed (&zipped) Folder
menu-toolbars-standard-buttons = &Standard Buttons
menu-toolbars-address-bar = &Address Bar
menu-toolbars-links = &Links
menu-toolbars-lock-the-toolbars = Loc&k the Toolbars
menu-toolbars-customize = &Customize...
menu-explorer-bar-favorites = &Favorites
menu-explorer-bar-history = &History
menu-explorer-bar-folders = F&olders
menu-explorer-bar-tip-of-the-day = Tip of the &Day
menu-arrange-show-in-groups = Show in &Groups
menu-arrange-auto-arrange = Auto &Arrange
menu-arrange-align-to-grid = A&lign to Grid
# Show in Groups' headers. A view sorted by Name heads its items by first letter; $range is digits, a-h, i-p, q-z or other.
group-letters = { $range ->
    [digits] 0 - 9
    [a-h] A - H
    [i-p] I - P
    [q-z] Q - Z
   *[other] Other
}
# A view sorted by Size; $band is folders, tiny (under 16 KB), small (under 1 MB), medium (under 128 MB), large (under 1 GB) or huge.
group-size = { $band ->
    [folders] Folders
    [tiny] Tiny
    [small] Small
    [medium] Medium
    [large] Large
   *[huge] Huge
}
# A view sorted by a date; $age is later (than today), today, yesterday, this-week, last-week, this-month, last-month, this-year or long-ago.
group-age = { $age ->
    [later] Later
    [today] Today
    [yesterday] Yesterday
    [this-week] Earlier this week
    [last-week] Last week
    [this-month] Earlier this month
    [last-month] Last month
    [this-year] Earlier this year
   *[long-ago] A long time ago
}
# A view sorted by a date, the items of one year before this one, such as 1965.
group-year = { $year }
# A view sorted by Artist or Album heads the songs by the tag. $field is artist or album: the header of the files without one.
group-song-none = { $field ->
    [artist] No artist
   *[album] No album
}
group-song-folders = Folders
# A view sorted by a song or picture column heads the files that are still being read.
group-song-unread = Not read yet
# A view sorted by Length; $span is unknown (not a sound or video file, or read without a length), minute (under 1 minute), five (under 5 minutes), ten, half-hour, hour or longer.
group-length = { $span ->
    [minute] Under 1 minute
    [five] 1 to 5 minutes
    [ten] 5 to 10 minutes
    [half-hour] 10 to 30 minutes
    [hour] 30 to 60 minutes
    [longer] Over an hour
   *[unknown] Unknown length
}
# A view sorted by Date Taken or Dimensions heads the files without one; $field is taken or dimensions.
group-picture-none = { $field ->
    [taken] No date taken
   *[dimensions] Unknown dimensions
}
menu-go-to-back = &Back
menu-go-to-forward = &Forward
menu-go-to-up-one-level = &Up One Level
menu-go-to-home-page = &Home Page
menu-go-to-documents = &Documents
menu-go-to-home = Ho&me
menu-go-to-computer = &Computer
menu-go-to-network = &Network
menu-open-with-choose-program = C&hoose Program...
menu-bar-restore = R&estore
menu-bar-empty-recycle-bin = &Empty Recycle Bin
menu-bar-new = Ne&w
menu-bar-extract-all = Extract A&ll...
menu-bar-create-shortcut = Create &Shortcut
menu-bar-delete = &Delete
menu-bar-rename = Rena&me
menu-bar-properties = P&roperties
menu-bar-connect-to-server = Connect to Ser&ver...
menu-bar-new-window = &New Window
menu-bar-close = &Close
menu-bar-cut = Cu&t
menu-bar-copy = &Copy
menu-bar-paste = &Paste
menu-bar-paste-shortcut = Paste &Shortcut
menu-bar-copy-to-folder = Copy To &Folder...
menu-bar-move-to-folder = Mo&ve To Folder...
menu-bar-select-all = Select &All
menu-bar-invert-selection = &Invert Selection
menu-bar-toolbars = &Toolbars
menu-bar-status-bar = Status &Bar
menu-bar-explorer-bar = &Explorer Bar
menu-bar-arrange-icons-by = Arrange &Icons By
menu-bar-hidden-items = Hidden Ite&ms
menu-bar-choose-details = Ch&oose Details...
choose-details-intro = Pick the details folders show.
menu-bar-go-to = &Go To
menu-bar-refresh = &Refresh
menu-bar-add-to-favorites = &Add to Favorites...
menu-bar-organize-favorites = &Organize Favorites...
menu-bar-synchronize = &Synchronize...
menu-bar-folder-options = &Folder Options...
# In Tools, Organize and the menu of a folder's background; an item's own menu words it in reprisefs.
menu-sort-files = Sort into Folders &by Date...
menu-bar-help-and-support = &Help and Support
menu-bar-about-explorer = &About Explorer
menu-bar-file = &File
menu-bar-edit = &Edit
menu-bar-view = &View
menu-bar-favorites = F&avorites
menu-bar-tools = &Tools
menu-bar-help = &Help
menu-item-open = &Open
print-no-default = There is no default printer. Set one in Printers.
print-no-printer = There is no printer. Add one in Printers.
print-why-cups = { $file } did not print: { $why }
print-errors-title = Explorer
menu-item-extract-all = Extract A&ll...
menu-item-extract = E&xtract
# $folder is the name of the folder the items picked in a compressed folder come out into.
menu-item-extract-to = E&xtract to { $folder }
menu-item-copy = &Copy
menu-item-delete = &Delete
menu-item-rename = Rena&me
menu-shell-row-open = &Open
menu-shell-row-open-in-new-tab = Open in New Ta&b
menu-shell-row-open-in-new-window = Open in New &Window
menu-shell-row-explore = E&xplore
menu-shell-row-properties = P&roperties
menu-bin-item-restore = R&estore
menu-bin-item-cut = Cu&t
menu-bin-item-copy-as-path = Cop&y as Path
menu-bin-item-delete = &Delete
menu-bin-item-properties = P&roperties
menu-background-extract-all = Extract A&ll...
menu-background-view = &View
menu-background-arrange-icons-by = Arrange &Icons By
menu-background-refresh = R&efresh
menu-background-customize-this-folder = Customize This &Folder...
menu-background-paste = &Paste
menu-background-paste-shortcut = Paste &Shortcut
menu-background-new = Ne&w
menu-background-properties = P&roperties
menu-tree-collapse = Co&llapse
menu-tree-expand = E&xpand
menu-tree-open = &Open
# Its key is not the file list's: every letter of Collapse is taken but the L.
menu-tree-open-in-terminal = Open &in Terminal
menu-tree-sharing-and-security = Sharing and Security...
menu-tree-send-to = Se&nd To
menu-tree-cut = Cu&t
menu-tree-copy = &Copy
menu-tree-delete = &Delete
menu-tree-rename = Rena&me
menu-tree-properties = P&roperties
menu-drop-copy-here = &Copy Here
menu-drop-move-here = &Move Here
menu-drop-create-shortcuts-here = Create &Shortcuts Here
menu-drop-cancel = C&ancel

## pane
pane-tasks-system-tasks = System Tasks
pane-tasks-view-system-information = View system information
pane-tasks-add-or-remove-programs = Add or remove programs
pane-tasks-change-a-setting = Change a setting
pane-tasks-network-tasks = Network Tasks
pane-tasks-connect-to-a-server = Connect to a server
pane-tasks-recycle-bin-tasks = Recycle Bin Tasks
pane-tasks-empty-the-recycle-bin = Empty the Recycle Bin
pane-tasks-restore-all-items = Restore all items
pane-tasks-restore-the-selected-items = Restore the selected items
pane-tasks-restore-this-item = Restore this item
pane-tasks-file-and-folder-tasks = File and Folder Tasks
pane-tasks-folder-tasks = Folder Tasks
pane-tasks-extract-all-files = Extract all files
pane-folder-tasks-make-a-new-folder = Make a new folder
pane-folder-tasks-publish-this-folder-to-the-web = Publish this folder to the Web
pane-folder-tasks-share-this-folder = Share this folder
pane-folder-tasks-rename-this-file = Rename this file
pane-folder-tasks-move-this-file = Move this file
pane-folder-tasks-copy-this-file = Copy this file
pane-folder-tasks-publish-this-file-to-the-web = Publish this file to the Web
pane-folder-tasks-e-mail-this-file = E-mail this file
pane-folder-tasks-delete-this-file = Delete this file
pane-folder-tasks-rename-this-folder = Rename this folder
pane-folder-tasks-move-this-folder = Move this folder
pane-folder-tasks-copy-this-folder = Copy this folder
pane-folder-tasks-delete-this-folder = Delete this folder
pane-folder-tasks-move-the-selected-items = Move the selected items
pane-folder-tasks-copy-the-selected-items = Copy the selected items
pane-folder-tasks-publish-the-selected-items-to-the = Publish the selected items to the Web
pane-folder-tasks-e-mail-the-selected-items = E-mail the selected items
pane-folder-tasks-delete-the-selected-items = Delete the selected items
pane-picture-tasks = Picture Tasks
pane-picture-tasks-view-as-a-slide-show = View as a slide show
pane-picture-tasks-set-as-desktop-background = Set as desktop background
pane-picture-tasks-edit-this-picture = Edit this picture
pane-music-tasks = Music Tasks
pane-music-tasks-play-all = Play all
pane-music-tasks-play-selection = Play selection
pane-video-tasks = Video Tasks
pane-other-places-other-places = Other Places
pane-pinned-pinned = Pinned
pane-build-taskpane-details = Details

## place
place-title-desktop = Desktop
place-title-documents = Documents
place-title-computer = Computer
place-title-recycle-bin = Recycle Bin
place-title-network = Network
place-row-item-system-folder = System Folder
place-build-computer-files-stored-on-this-computer = Files Stored on This Computer
place-build-computer-file-folder = File Folder
# The folders that other people of this computer let the reader open.
place-build-computer-shared-with-me = Shared with Me
place-build-computer-hard-disk-drives = Hard Disk Drives
place-build-computer-devices-with-removable-storage = Devices with Removable Storage
place-build-computer-portable-devices = Portable Devices
place-build-computer-network-locations = Network Locations

## volumes
volumes-mount-and-open-could-not-open-name = Could not open { $name }
volumes-unlock-event-removable-disk = Removable Disk
volumes-unlocked-could-not-open-name = Could not open { $name }
volumes-mount-image-at-could-not-mount-name = Could not mount { $name }
volumes-mount-image-at-udisks2-is-not-running = UDisks2 is not running.
# The status line while a disk image is being mounted; $name is its file name.
volumes-mounting-image = Mounting { $name }...
volumes-relabel-rename = Rename
volumes-label-limit-title = Name too long
volumes-label-limit = This drive's name can be at most { $n } characters long.
volumes-system-drive-reprise-doesn-t-rename-the-system = Reprise doesn't rename the system's own drives.
volumes-read-only-drive = { $name } is read-only, so it can't be renamed.
volumes-drive-changed-the-drive-changed-nothing-was-renamed = The drive changed; nothing was renamed.
volumes-leading-hyphen-a-drive-s-name-cannot-start = A drive's name cannot start with a hyphen (-).
volumes-too-long-text-the-name-is-too-long-for = The name is too long for this drive (at most { $n } characters).
volumes-too-long-text-the-name-is-too-long-for-2 = The name is too long for this drive.
volumes-bad-char-control = A drive's name cannot contain control characters.
volumes-bad-char-space = This drive's name cannot contain spaces.
volumes-bad-char-listed =
    A drive's name cannot contain any of the following characters:
    { $chars }
volumes-relabel-failed-text-you-do-not-have-permission-to = You do not have permission to rename { $name }.
volumes-relabel-failed-text-name-is-in-use-close-any = { $name } is in use. Close any program or window using it, and then try again.
volumes-relabel-failed-text-cannot-rename-name = Cannot rename { $name }.
volumes-mount-device-and-open-could-not-open-name = Could not open { $name }
volumes-eject-device-problem-ejecting-name = Problem Ejecting { $name }
volumes-eject-device-title = Eject { $name }
volumes-eject-device-in-use = '{ $name }' could not be ejected. It may be in use. Eject it anyway? Anything still being copied to or from it stops.
volumes-eject-device-anyway = Eject
volumes-eject-selected-problem-ejecting-name = Problem Ejecting { $name }

## Why gio could not disconnect a share, or open or eject a phone or camera; $name is the share or device
gio-problem-no-gio = gio is not installed.
gio-problem-unknown-host = Can't find '{ $name }'.
gio-problem-refused = '{ $name }' refused the connection.
gio-problem-denied = '{ $name }' turned down access.
gio-problem-no-answer = '{ $name }' did not answer.
gio-problem-no-folder = '{ $name }' is mounted, but gvfs gives it no folder.
# $detail is the file system's own error text
gio-problem-other = Something went wrong with '{ $name }' ({ $detail }).

## dialogs
dialogs-failed-buttons-skip = &Skip
dialogs-failed-buttons-skip-all = Skip &All
dialogs-failed-buttons-retry = &Retry
dialogs-title-open-with = Open With
dialogs-title-confirm-attribute-changes = Confirm Attribute Changes
dialogs-title-advanced-attributes = Advanced Attributes
dialogs-title-change-icon = Change Icon
dialogs-title-change-icon-for-name-folder = Change Icon for { $name } Folder
dialogs-title-about-explorer = About Explorer
dialogs-title-choose-details = Choose Details
dialogs-title-move-items = Move Items
dialogs-title-copy-items = Copy Items
dialogs-title-extract-all = Extract Compressed (Zipped) Folders
dialogs-title-rename = Rename
sort-photos-title = Sort into Folders by Date
dialogs-not-found-explorer = Explorer
dialogs-about-box-explorer = Explorer
dialogs-children-browse = Browse
launcher-allow-failed-title = Allow Launching
launcher-allow-failed = Cannot allow { $name } to launch: { $error }

## folder-options
folder-options-title-folder-options = Folder Options
folder-options-save-folders-cannot-save-the-folder-options-in = Cannot save the folder options in config.toml: { $e }

## rename
rename-begin-rename-rename = Rename
rename-to-rename = Rename
rename-done-rename = Rename
rename-shortcut-rename = Rename
rename-replan-not-a-valid-name = not a valid name
# Beside a new name in the Rename preview. $char is the character a file name cannot hold: "/", or "nul" for the null character.
rename-replan-bad-character = { $char ->
    [nul] holds a null character
   *[other] cannot contain { $char }
}
# Beside a new name that the drive refuses, as FAT and exFAT do. $char is the character, or "control" (a line break or another control character), "space" or "dot", the last two at the end of the name.
rename-replan-unfit = { $char ->
    [control] drive refuses a line break
    [space] drive refuses a last space
    [dot] drive refuses a last dot
   *[other] drive refuses { $char }
}
rename-replan-name-in-use = name in use
# Beside an item that keeps its name when photos are named by the date they were taken.
rename-replan-no-date = no date
# Beside a folder when files are named by the date they were modified.
rename-replan-folder = folders keep their names
# Beside a photo or film that is named by the date the camera wrote in it, and one whose old name gives the date.
rename-replan-date-in-file = date in the file
rename-replan-date-in-name = date in its name
# Beside a file that gets the new name of the one it belongs to: a photo's raw file, a film's subtitles.
rename-replan-along = goes along
# Beside a photo or film that a picked file belongs to, and that gets a new name with it though it was not picked itself.
rename-replan-not-picked = not picked
# Beside a file that is of use with another one only, like the lyrics of a song, when that one was not picked and keeps its name.
rename-replan-apart = without its file
# Beside a new name that would mix up what belongs together: a photo with another photo's raw file, or a film with another film's subtitles.
rename-replan-other-file = another file's name
# Under the empty preview, while the files beside the picked ones are looked up.
rename-replan-reading-folder = Reading the folder for files that belong together...
# Under the empty preview. $name is the folder, $why the reason, like "Access is denied".
rename-replan-folder-unread = Cannot read the folder { $name }: { $why }
# Under either of the two before. "Keep extensions" is the check box of this dialog.
rename-replan-each-by-itself = With Keep extensions off, each file is renamed by itself.
rename-batch-rename-answered-rename = Rename
rename-batch-renamed-rename = Rename

## Open over many items
open-many-title = Open
# $count is more than ten.
open-many = This opens { NUMBER($count, useGrouping: "false") } items at once, each in a program, tab or window of its own.

    Do you want to open them all?
# Drives among the items, which only mount when opened alone. $name is the one there is.
open-many-unmounted =
    { $count ->
        [one] { $name } is not mounted, so it was not opened. Open it alone to mount it.
       *[other] { NUMBER($count, useGrouping: "false") } drives are not mounted, so they were not opened. Open each alone to mount it.
    }

## browse
browse-rename-error-title-error-renaming-file-or-folder = Error Renaming File or Folder
browse-make-error-title-error-creating-folder = Error Creating Folder
browse-prompt-move = Move
browse-prompt-copy = Copy
browse-prompt-extract = Pick the folder to extract { $what } to, then click Extract. A new folder named after each archive holds its files.
browse-prompt-pick-the-folder-to-verb-what = Pick the folder to { $verb } { $what } to, then click { $button }.
new-folder-name = New Folder
browse-items-move = Move
browse-items-copy = Copy
browse-items-extract = Extract
browse-event-cannot-create-new-folder-e = Cannot create New Folder: { $e }

## fileops
fileops-delete-title-error-deleting-file-or-folder = Error Deleting File or Folder
fileops-write-pasted-paste = Paste
fileops-write-pasted-the-pasted-picture = the pasted picture
fileops-asking-landed-paste = Paste
# A cut Recycle Bin item from a drive's own Recycle Bin, pasted into a folder on another drive.
fileops-bin-paste-off-drive = Cannot paste { $name } here: an item from a drive's Recycle Bin can be pasted only into a folder on that drive.
# A cut Recycle Bin item pasted into a folder inside a Recycle Bin, opened as a folder.
fileops-bin-paste-into-bin = Cannot paste { $name } into a folder of the Recycle Bin.
fileops-empty-bin-now-error-deleting-file-or-folder = Error Deleting File or Folder
fileops-empty-bin-now-cannot-find-the-recycle-bin = Cannot find the Recycle Bin.
fileops-new-item-new-text-document = New Text Document
fileops-new-item-new-compressed-folder = New Compressed (zipped) Folder
fileops-new-from-template-new = New
fileops-item-made-error-creating-file-or-folder = Error Creating File or Folder
fileops-item-made-cannot-create-name-e = Cannot create { $name }: { $e }
fileops-choose-program-for-properties = Properties
fileops-choose-program-for-open-with = Open With
# The file opened, but "Always use the selected program" could not be saved. $why is the system's reason.
fileops-default-not-kept = { $program } could not be kept as the program for this kind of file: { $why }
fileops-undo-last-error = Error
# The caption of a box over Add to Playlist on the desktop's songs or videos.
play-enqueue-title = Add to Playlist
# Play all, Play selection or Play with no installed program for these files. "Open With" is the item menu's row.
play-no-player-title = Play
# Play Songs or Add to Playlist on a folder's menu.
play-folder-no-songs = There are no songs in '{ $folder }'.
# $folder is the folder picked or one in it, and $why the system's reason: "Access is denied"
play-folder-unread = Cannot read '{ $folder }': { $why }
# The folder holds more items than are looked through. $count is how many are.
play-folder-none-among = There are no songs among the first { $count } items in '{ $folder }'. Open a folder in it, and play the songs there.
# Before the songs start or, with $enqueue "yes", go to the playlist. $count is how many.
play-folder-part = { $enqueue ->
    [yes] '{ $folder }' is too large to add whole. Only the first { $count ->
        [one] song is
       *[other] { $count } songs are
    } added to the playlist.
   *[no] '{ $folder }' is too large to play whole. Only the first { $count ->
        [one] song plays.
       *[other] { $count } songs play.
    }
}
# Before the other songs of the folder start or, with $enqueue "yes", go to the playlist. $folder is
# one in it, and $why the system's reason: "Access is denied"
play-folder-shut = { $enqueue ->
    [yes] The songs in '{ $folder }' are not added to the playlist, as the folder cannot be read: { $why }
   *[no] The songs in '{ $folder }' do not play, as the folder cannot be read: { $why }
}
# Add to Playlist, where the player of the first song or video has no way to be handed more files.
play-cannot-enqueue =
    { $program } plays these files, but Explorer cannot add them to its playlist.

    To use another program, choose it with Open With on one of the files, then try again.
play-no-player-music =
    No installed program plays these songs.

    Install a music player, then try again, or choose a program with Open With on a song.
play-no-player-videos =
    No installed program plays these videos.

    Install a video player, then try again, or choose a program with Open With on a video.
# Set as Desktop Background on a picture's menu failed; $error is the reason.
background-failed-title = Error Setting Desktop Background
background-failed =
    The picture could not be set as the desktop background.

    { $error }
# Undo of Create Shortcut or Send To > Desktop; $name is the one shortcut's.
fileops-undo-shortcuts = { $count ->
    [one] Are you sure you want to send the shortcut '{ $name }' to the Recycle Bin? What it opens stays where it is.
   *[other] Are you sure you want to send these { NUMBER($count, useGrouping: "false") } shortcuts to the Recycle Bin? What they open stays where it is.
}
undo-failed-title = Error Undoing File Operation
redo-failed-title = Error Redoing File Operation
# $e is the reason, a sentence without its full stop.
undo-failed = Cannot undo: { $e }.
redo-failed = Cannot redo: { $e }.

## copy
copy-ended-explorer = Explorer
copy-holds-off-copying-files = Copying files
copy-holds-off-moving-files = Moving files
copy-holds-off-deleting-files = Deleting files
copy-holds-off-emptying-the-recycle-bin = Emptying the Recycle Bin
copy-holds-off-restoring-files = Restoring files
copy-holds-off-extracting-files = Extracting files
copy-holds-off-compressing-files = Compressing files
copy-holds-off-creating-shortcuts = Creating shortcuts
copy-holds-off-rotating-pictures = Rotating pictures
copy-holds-off-changing-permissions = Changing permissions
copy-holds-off-password = { $doing ->
    [remove] Removing a password
    [change] Changing a password
   *[add] Adding a password
}

## shares
shares-login-title-connect-to-host = Connect to { $host }
shares-connect-answered-that-is-not-a-server-address = That is not a server address. Start it with smb://, sftp://, ftp:// or dav://.
shares-connect-answered-connecting = Connecting...
shares-unmount-share-disconnect = Disconnect

## chrome
chrome-build-toolbar-back = Back
chrome-build-toolbar-folders = Folders
chrome-address-rows-desktop = Desktop
chrome-crumb-menu-empty = (Empty)
chrome-refresh-chrome-computer = Computer

## removing
removing-poll-removal-error-restoring-file-or-folder = Error Restoring File or Folder
removing-poll-removal-cannot-restore-name-error = Cannot restore { $name }: { $error }
removing-poll-removal-error-changing-permissions = Error Changing Permissions
removing-poll-removal-cannot-change-permissions = Cannot change who can open { $name }: { $error }
# A question before the change of who can open everything inside a folder, when it is too large for
# Undo; Yes and No answer it.
removing-no-undo-title = Change Permissions
removing-no-undo =
    There are too many items inside for Undo to put this back later.

    Do you want to change who can open them anyway?
removing-poll-removal-error-deleting-file-or-folder = Error Deleting File or Folder
removing-poll-removal-cannot-empty-the-recycle-bin-error = Cannot empty the Recycle Bin: { $error }
removing-poll-removal-cannot-delete-name-error = Cannot delete { $name }: { $error }

## new-shortcut
new-shortcut-answered-browse = Browse
new-shortcut-answered-open = Open
new-shortcut-answered-all-files = All Files
new-shortcut-write-shortcut-a-shortcut-cannot-hold-that-name = A shortcut cannot hold that name or location.
new-shortcut-write-shortcut-new-shortcut = New Shortcut
new-shortcut-write-shortcut-the-shortcut = the shortcut

## bin-props
bin-props-title-recycle-bin-properties = Recycle Bin Properties
bin-props-save-bin-settings-cannot-save-the-recycle-bin-settings = Cannot save the Recycle Bin settings in config.toml: { $e }

## status
status-layout-folders = Folders
status-panels-objects-selected =
    { $selected ->
        [one] { NUMBER($selected, useGrouping: "false") } object selected
       *[other] { NUMBER($selected, useGrouping: "false") } objects selected
    }
status-details-text-system-folder = System Folder
status-details-text-file-folder = File Folder
status-details-text-compressed-folder = Compressed (zipped) Folder
status-details-text-date-modified-when = Date Modified: { $when }
status-details-text-dimensions-w-x-h = Dimensions: { $w } x { $h }
status-details-title = Title: { $title }
status-details-artist = Artist: { $artist }
status-details-album = Album: { $album }
status-details-track = Track: { NUMBER($track, useGrouping: "false") }
status-details-length = Length: { $length }
status-details-date-taken = Date Taken: { $when }
status-details-camera = Camera: { $camera }
status-infotip-lines-dimensions-w-x-h = Dimensions: { $w } x { $h }
status-folder-tip-text-folder-is-empty = Folder is Empty
status-folder-tip-text-denied = Access is denied
status-folder-tip-text-folders = Folders
status-folder-tip-text-files = Files

## send-to
send-to-send-not-responding-send-to = Send To
send-to-mail-recipient = Mail Recipient
send-to-mail-no-xdg-email = Reprise sends files by mail through xdg-email, which is not installed. Install xdg-utils, then try again.
send-to-mail-no-program = No mail program is set. Choose one in Default Programs, then try again.
send-to-mail-web-browser = The default mail program, { $name }, is a web browser, which cannot attach files. Choose a mail program in Default Programs, then try again.

## drag
# The box after a drop from another program (a browser, say) that brought nothing to put in the folder.
drag-brought-nothing-title = Drop
drag-brought-nothing =
    Nothing was added to the folder. The other program did not hand over a file, a picture or a web address.

    To copy a finished download, open the folder it was saved in and drag it from there.
drag-write-links-cannot-create-name-e = Cannot create { $name }: { $e }
drag-write-links-cannot-create-name-every-name-is = Cannot create { $name }: every name is taken

## checksums
checksums-start-checksums-cannot-calculate-the-checksums-e = Cannot calculate the checksums: { $e }
checksums-take-checksums-cannot-read-the-file-e = Cannot read the file: { $e }

## folder-tree
folder-tree-build-desktop = Desktop
folder-tree-favorites = Favorites

## favorites
favorites-take-favorites-failed-favorites = Favorites
favorites-take-favorites-failed-explorer-cannot-save-your-favorites-e = 
    Explorer cannot save your Favorites.
    
    { $e }

## extracting
extracting-extract-label-folders = Folders
extracting-to-clipboard = Clipboard

## props
props-properties-properties = Properties
props-open-properties-properties = Properties
props-open-path-properties-properties = Properties
props-open-paths-properties-properties = Properties
props-glanced-cannot-show-the-properties-of-name = Cannot show the properties of { $name }: { $e }
props-glanced-properties = Properties
props-open-bin-item-properties-properties = Properties
props-bin-glanced-properties = Properties
props-build-bin-props-general = General
props-drive-general = General
props-volume-locked = Encrypted (locked)
props-open-set-properties-properties = Properties
# The caption of one Properties sheet for several items: the first one's name, maybe cut short.
props-set-caption = { $first }, ...
props-find-target-problem-with-shortcut = Problem with Shortcut
props-apply-props-properties = Properties
props-apply-props-rename = Rename
props-apply-props-cannot-change-name-e = Cannot change { $name }: { $e }
props-apply-props-cannot-change-the-icon-of-name = Cannot change the icon of { $name }: { $e }
props-apply-props-cannot-change-the-picture-of-name = Cannot change the picture of { $name }: { $e }
props-apply-props-no-permission-for-the-picture-of-name = You do not have permission to change the picture of { $name }.
props-apply-props-directory-is-a-link = Cannot change { $name }: its .directory file is a link.
props-apply-set-props-properties = Properties
props-write-set-props-properties = Properties
props-finish-set-props-properties = Properties
props-write-props-properties = Properties
props-write-props-rename = Rename
props-attrs-written-properties = Properties
props-finish-props-properties = Properties

## explorer
explorer-unopened-folders = Folders

## manual
shares-connecting-to-host = Connecting to { $host }...
shares-problem-disconnecting = Problem Disconnecting { $name }
shares-disconnect-title = Disconnect { $name }
shares-disconnect-busy = '{ $name }' could not be disconnected. It may be in use. Disconnect it anyway? Anything still being copied to or from it stops.
## Connect to Server's status line when connecting fails; one short line each
shares-problem-no-gio = Connecting to this kind of server needs gvfs and its backend for it, which are not installed.
shares-problem-unknown-host = Can't find the server '{ $host }'. Check the name and the network.
shares-problem-refused = '{ $host }' refused the connection.
shares-problem-denied = '{ $host }' turned down the user name or password.
shares-problem-no-answer = '{ $host }' did not answer. Check the network.
shares-problem-no-folder = Connected, but the share has no folder. Is gvfsd-fuse running?
# $detail is the file system's own error text
shares-problem-other = Can't connect to '{ $host }' ({ $detail }).
bin-props-local-disk = Local Disk ({ $top })
status-panels-objects =
    { $objects ->
        [one] { NUMBER($objects, useGrouping: "false") } object
       *[other] { NUMBER($objects, useGrouping: "false") } objects
    }
# The count while typing in the Search field narrows the folder; Enter searches the subfolders too.
status-narrowed =
    { $objects ->
        [one] { NUMBER($objects, useGrouping: "false") } object in this folder; press Enter to search its subfolders too
       *[other] { NUMBER($objects, useGrouping: "false") } objects in this folder; press Enter to search its subfolders too
    }
status-objects-free =
    { $objects ->
        [one] { NUMBER($objects, useGrouping: "false") } object (Disk free space: { $free })
       *[other] { NUMBER($objects, useGrouping: "false") } objects (Disk free space: { $free })
    }
# A compressed folder that holds links, which its listing leaves out; Extract All... brings them out.
status-objects-links =
    { $objects ->
        [one] { NUMBER($objects, useGrouping: "false") } object
       *[other] { NUMBER($objects, useGrouping: "false") } objects
    } ({ $links ->
        [one] { NUMBER($links, useGrouping: "false") } link not shown; Extract All brings it out
       *[other] { NUMBER($links, useGrouping: "false") } links not shown; Extract All brings them out
    })
status-bin-original-location = Original Location: { $dir }
status-bin-type = Type: { $kind }
status-bin-date-modified = Date Modified: { $when }
status-shortcut-location = Location: { $dir }
# After Add to Start Menu on an AppImage; $folder is the Start menu's folder the entry is in.
start-menu-added = '{ $name }' was added to the Start menu, in { $folder }.
# The title of the box that says it where there is no status bar.
start-menu-added-title = Add to Start Menu
status-details-size = Size: { $size }
status-details-items-selected = { $count } items selected
status-in-folder = In Folder: { $dir }
status-infotip-type = Type: { $kind }
status-infotip-date-modified = Date Modified: { $when }
status-infotip-size = Size: { $size }
# $partial is "yes" when the folder was too big to count to the end.
status-folder-tip-size =
    { $partial ->
        [yes] Size: at least { $size }
       *[no] Size: { $size }
    }
status-folder-tip-names = { $label }: { $names }
search-caption = Search results in { $place }
# The title of a window opened to search a folder, before a search has run.
search-opened-caption = Search in { $place }
# The buttons under the folder view's no-match note, which search the whole file system or the home folder for the text.
search-again-computer = Search &Computer
search-again-home = Search H&ome
# The folder view's note when typing in the Search field leaves none of the folder's own items; Enter searches the subfolders too.
search-no-match-here = Nothing in this folder matches; press Enter to search its subfolders too.
# The status bar while Enter's search below the folder runs, and the folder view's note in place of the one above.
search-running = Searching...
# The folder view's note when Enter's search below the folder finds nothing; the search matches names and the kind, size and date terms, never what files hold.
search-no-results = No items match your search. Search looks at names, kinds, sizes and dates, never inside files.
# The Search field's terms list: the keys a term starts with. Picking one types its English keyword (kind:, size:, modified:), which a search reads in every language.
search-term-kind = Kind:
search-term-size = Size:
search-term-modified = Date modified:
# The values the terms list offers after Kind:.
search-kind-folder = Folder
search-kind-document = Document
search-kind-picture = Picture
search-kind-music = Music
search-kind-video = Video
search-kind-program = Program
search-kind-archive = Archive
# The values the terms list offers after Size:, each with the sizes it holds.
search-size-empty = Empty (0 bytes)
search-size-tiny = Tiny (up to 16 KB)
search-size-small = Small (16 KB to 1 MB)
search-size-medium = Medium (1 MB to 128 MB)
search-size-large = Large (128 MB to 1 GB)
search-size-huge = Huge (over 1 GB)
# The values the terms list offers after Date modified:.
search-modified-today = Today
search-modified-yesterday = Yesterday
search-modified-week = This week
search-modified-month = This month
search-modified-year = This year
folder-empty = This folder is empty.
folder-only-hidden =
    { $count ->
        [one] This folder holds only 1 hidden item.
       *[other] This folder holds only { $count } hidden items.
    }
network-needs-gvfs = Finding servers needs gvfs, which is not installed.
network-needs-smb = Finding SMB servers needs gvfs's SMB backend, which is not installed.
folder-unreadable = This folder can't be read.
folder-denied = You can't open this folder. Access is denied.
# $why is a sentence with no full stop: "The server nas no longer answers".
folder-silent = { $why }.
props-bin-glanced-cannot-show = Cannot show the properties of { $name }: { $e }
# A choice's own row, for several items whose permissions are not the same.
props-choice-differs = Differs between the items
# The size of a folder the user may not open.
props-size-not-known = Not known
# What such a folder holds.
props-contains-denied = Access is denied
props-change-failed = Cannot change { $name }: { $e }
props-dialog-title = { $caption } Properties
browse-prompt-selected-items = the { $count } selected items

## Compressed folders
archive-open-failed-title = Compressed (zipped) Folders
archive-open-failed = Cannot open { $name }: { $why }
zipkey-title = Password Needed
zipkey-open = '{ $name }' is password-protected. Type its password to open it.
zipkey-extract = '{ $name }' is password-protected. Type its password to extract it.
zipkey-label = &Password:
zipkey-add-title = Add Password
zipkey-add = Type a password for '{ $name }'. Opening or extracting its files will ask for it.
zipkey-confirm-label = &Confirm password:
zipkey-mismatch = The passwords do not match. Type them again.
zipkey-remove-title = Remove Password
zipkey-remove = Type the password of '{ $name }' to remove it. Its files will be written again without one.
zipkey-change-title = Change Password
zipkey-change-old = Type the current password of '{ $name }'.
zipkey-change-new = Type a new password for '{ $name }'. Opening or extracting its files will ask for it instead of the old one.
zipkey-new-label = &New password:
zipkey-wrong = The password is not correct.
# The view of a password-protected compressed folder, its button asking for the password again.
zipkey-note = This folder is password-protected.
zipkey-note-button = Enter &Password...
zipkey-another = Some files in it need another password.
zipkey-breaks = A password cannot hold a line break.
# most is the longest password bsdtar reads, in bytes.
zipkey-too-long = A password can be at most { NUMBER($most, useGrouping: "false") } bytes long.
archive-copy-failed-title = Compressed (zipped) Folders
archive-copy-failed = Cannot open { $name } from the compressed folder: { $why }
archive-runs = { $name } is a program, and programs do not run from inside a compressed folder. Extract the folder first, then run it from there.
archive-copy-out-failed = Cannot copy from { $name }: { $why }

## props_picture.rs
props-picture-browse = Browse
props-picture-open = Open
props-picture-all-pictures = All Pictures ({ $globs })
props-picture-all-files = All Files (*.*)
# The file picked in Change Icon's Browse... for a shortcut is not a picture.
props-picture-no-icon = { $name } cannot be used as an icon because it is not a picture that can be shown here.

## The command bar under Glass, and its Organize menu
commandbar-organize = Organize
commandbar-open = Open
commandbar-print = Print
commandbar-mount = Mount
commandbar-extract-all = Extract all files
commandbar-slide-show = Slide show
commandbar-play-selection = Play selection
commandbar-play-all = Play all
commandbar-new-folder = New folder
commandbar-properties = Properties
commandbar-eject = Eject
commandbar-disconnect = Disconnect
commandbar-system-properties = System properties
commandbar-connect-to-server = Connect to server
commandbar-open-settings = Open Settings
commandbar-empty-recycle-bin = Empty the Recycle Bin
commandbar-restore-all-items = Restore all items
commandbar-restore-this-item = Restore this item
commandbar-restore-the-selected-items = Restore the selected items
organize-layout = La&yout
organize-menu-bar = &Menu bar
organize-details-pane = &Details pane
organize-preview-pane = Pre&view pane
organize-navigation-pane = &Navigation pane
# What a screen reader calls the folder tree in the navigation pane.
navigation-tree = Folders
organize-folder-and-search-options = Folder and &search options
organize-close = Clos&e

## The details pane along the window's foot
details-pane-items =
    { $count ->
        [one] { NUMBER($count, useGrouping: "false") } item
       *[other] { NUMBER($count, useGrouping: "false") } items
    }
details-pane-selected = { NUMBER($count, useGrouping: "false") } items selected
details-pane-date-modified = Date modified:
details-pane-date-span = { $first } - { $last }
details-pane-size = Size:
details-pane-space-free = Space free:
details-pane-total-size = Total size:
details-pane-original-location = Original location:
details-pane-date-deleted = Date deleted:
details-pane-dimensions = Dimensions:
details-pane-title = Title:
details-pane-artist = Artist:
details-pane-album = Album:
details-pane-track = Track:
details-pane-length = Length:
details-pane-date-taken = Date taken:
details-pane-camera = Camera:
song-column-track = Track
song-column-title = Title
song-column-artist = Artist
song-column-album = Album
song-column-length = Length
picture-column-taken = Date Taken
picture-column-dimensions = Dimensions
details-pane-dimensions-value = { NUMBER($w, useGrouping: "false") } x { NUMBER($h, useGrouping: "false") }
details-pane-track-value = { NUMBER($track, useGrouping: "false") }

## The preview pane right of the view
preview-pane-name = Preview pane
preview-pane-select = Select a file to preview.
preview-pane-none = No preview available.
