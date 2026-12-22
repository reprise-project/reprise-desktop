# Disk Usage. An & marks the next letter as the access key.

name = Disk Usage

# The spoken name of the list of the folder's entries.
list = Contents

## The column headers
column-name = Name
column-size = Size
column-share = Share
column-files = Files

## The buttons
back = < &Back
up = &Up
browse = Br&owse...
refresh = &Refresh
explore = Open in &Explorer
cleanup = &Clean Up...
# Back on the command bar, which draws no arrow before it.
commandbar-back = &Back

## An entry's shortcut menu
menu-open = &Open
menu-explore = Open in &Explorer
menu-trash = Move to &Recycle Bin

## The list and the status line
# The Size cell of a folder that is another drive's mount point.
another-drive = Another drive
# The Size cell of a folder that cannot be read.
cannot-be-read = Cannot be read
# The Size cell of a folder holding one that cannot be read.
size-at-least = At least { $size }
# $size is a file size such as "4.0 KB".
status-sized =
    { $count ->
        [one] { $size } in { $count } file
       *[other] { $size } in { $count } files
    }
status-counting = Counting... { $sized } so far
# $sized is the text of status-sized, for the folders that could be read.
status-at-least =
    At least { $sized }. { $missed ->
        [one] { $missed } folder
       *[other] { $missed } folders
    } cannot be read.
# The line under the status: the disk the folder is on. $free and $total are sizes such as "4.0 KB".
disk-space = { $free } free of { $total } on this disk
not-responding = The location is not responding.
unreadable = The folder cannot be read.

## Browse...'s folder dialog
title-browse = Browse for Folder
ok = OK

## Message boxes
title-delete-failed = Error Deleting File or Folder
no-recycle-bin = there is no Recycle Bin

## Clean Up
cleanup-title = Clean Up
cleanup-intro = Clean Up removes files you can do without. Pick what to remove.
cleanup-files = &Files to remove:
# The parts, each a row in the list.
cleanup-recycle-bin = Recycle Bin
cleanup-thumbnails = Thumbnails
cleanup-caches = Program caches
# A row under Program caches. $name is the name of a program's folder in the cache folder, such as
# "mozilla".
cleanup-cache = Cache: { $name }
# The last row: the caches too small for a row of their own.
cleanup-cache-others = Other caches
cleanup-coredumps = Crash dumps
cleanup-flatpak = Unused Flatpak runtimes
cleanup-packages = Downloaded packages
cleanup-journals = Old system logs
# A part's size while it is still being counted.
cleanup-counting = Counting...
# $size is a file size such as "4.0 KB".
cleanup-total = Total to remove: { $size }
cleanup-description = Description
cleanup-about-recycle-bin = Files you deleted wait in the Recycle Bin. Emptying it removes them for good, on every drive.
cleanup-about-thumbnails = Small pictures of your files that folders show. Folders draw them again when they need them.
cleanup-about-caches = Files programs keep to start or load faster, and make again when they need them. Copies kept for Undo and files opened from archives or received over Bluetooth stay.
cleanup-about-coredumps = Copies of programs' memory saved when they crashed. The system keeps them and removes them itself after a while.
cleanup-about-flatpak = Runtimes no installed Flatpak program uses. Flatpak decides which runtimes are unused and removes them.
cleanup-about-packages-pacman = Packages kept from earlier installs and updates. The two newest versions of each stay, to go back to. Needs an administrator.
cleanup-about-packages-apt = Packages apt downloaded to install, and its index of all packages. It gets them again when it needs them. Needs an administrator.
cleanup-about-packages-held = An update is ready to install when you restart, and needs these packages. They can go once it is installed.
cleanup-about-journals = System log files begun more than { $days } days ago. Newer ones stay. Needs an administrator.
cleanup-confirm = Are you sure you want to permanently remove these files?
# A line of the confirm box. $part is a part's name, $size its size.
cleanup-confirm-row = { $part }: { $size }
# A line of the confirm box for a part that empties a folder. $folder is the folder's path.
cleanup-confirm-folder-row = { $part } ({ $folder }): { $size }
# A line under Program caches' line, one per cache. $name is the name of a program's folder
# in the cache folder, quoted so that none reads as the line of the caches together.
cleanup-confirm-cache = - '{ $name }': { $size }
cleanup-confirm-cache-others = - Other caches: { $size }
# A line under the Flatpak part's line, one per runtime Flatpak would remove. $runtime is its
# id, arch and branch, such as "org.gnome.Platform/x86_64/47".
cleanup-confirm-runtime = - { $runtime } ({ $installation ->
        [system] system installation
       *[user] your installation
    })
# Lines under the Downloaded packages and Old system logs lines, saying which files go.
cleanup-confirm-packages-pacman = - all but the two newest versions of each package
cleanup-confirm-packages-apt = - every package apt downloaded, and its index of all packages
cleanup-confirm-journals = - log files begun more than { $days } days ago
# The box after a removal. $size is a file size such as "4.0 KB".
cleanup-freed = Clean Up freed { $size }.
cleanup-failed = Some files could not be removed.
# $reason is the system's error message.
cleanup-failed-row = { $part }: { $reason }
# A $reason: the packages are those of an update that installs at the next restart.
cleanup-held = an update that waits for a restart needs them
# A $reason: the password prompt was cancelled or refused.
cleanup-not-allowed = no administrator allowed it
