## Dates. long-date is a strftime pattern written in the LC_TIME locale's day and month names;
## $order is the order its short date puts day, month and year in (dmy, mdy, ymd). A ymd locale
## with a long date of its own in reprisefs::locale is not asked for here.
long-date =
    { $order ->
        [dmy] %A %-d %B %Y
        [ymd] %A, %x
       *[mdy] %A, %B %-d, %Y
    }
## A file's date in Properties, in place of the weekday when the Formats locale speaks this
## language.
date-today = Today
date-yesterday = Yesterday

## A picture pasted as a file: each ends "Cannot save the pasted picture: ...".
paste-picture-unreadable = the picture on the clipboard cannot be read
paste-picture-too-large = the picture on the clipboard is too large

## Why a picture could not be saved as a JPEG XL, after "Paint cannot save photo.jxl: ".
still-memory = Encoding it needed more than { $megabytes } MB.
still-late = Encoding it took longer than { $minutes } minutes.
still-no-library = The JPEG XL library did not load. Log out and back in after an update.
still-killed = The encoder was killed.

# A folder of Start's Programs menu.
program-folder =
    { $folder ->
        [accessories] Accessories
        [education] Education
        [games] Games
        [graphics] Graphics
        [internet] Internet
        [office] Office
        [programming] Programming
        [science] Science
        [settings] Settings
        [sound-video] Sound and Video
        [system] System Tools
       *[other] Other
    }

## Running a program or script from a file view
script-run = R&un
script-run-in-terminal = Run in Termina&l
# In a terminal once what it ran has ended.
terminal-script-ended = The script ended with status { $status }.
terminal-program-ended = The program ended with status { $status }.
# R is the key itself: keep the letter R.
terminal-ask = Press Enter to close. Press R to run it again.
open-file-title = Open File
run-failed = Cannot run { $name }: { $why }
run-failed-not-found = The program that runs it was not found.
# The file's first line ends in CR LF, which no script runs with.
run-failed-line-ends = Its lines end in CR LF, as text files from other systems do. Save it with LF line ends in a text editor, then run it again.
run-failed-denied = Access is denied.
run-failed-not-a-program = It is not a program this computer can run.
run-failed-changed = The file changed after Reprise asked about it. Open it again.
run-failed-timed-out = It did not start in time.

## Why a program that Reprise ran for a job gave nothing
subprocess-late = It did not end in time
subprocess-too-much = It wrote too much

## Opening many items at once
open-many-title = Open
# $count is more than ten.
open-many = This opens { $count } items at once, each in a program, tab or window of its own.

    Do you want to open them all?

## Mounting a disk image
mount-image-title = Mount Disk Image
mount-image-mount = &Mount
mount-image-text =
    "{ $name }" is a disk image. Mounting it has this computer read the file system inside, which an image from someone you do not trust can use to harm it. It mounts read-only.

    Do you want to mount it?

## Compressing and extracting
compress-failed-title = Error Compressing File
# $name is an item that cannot be read.
compress-failed = Cannot compress '{ $name }': { $why }.
# $name is the compressed folder.
compress-not-made = Cannot create '{ $name }': { $why }.
# The reason when bsdtar, the program that packs, fails and says nothing.
compress-stopped = bsdtar stopped.
# The same of the folder $name, when $item, an item in it, cannot be read.
compress-failed-inside = Cannot compress '{ $name }'. The whole folder has to be left out, as '{ $item }' in it cannot be read: { $why }.
# $entry is the item's path in the zip.
zip-backslash = { $entry } has a \ in its name, which a zip reads as a folder.
# $why is appimage-odd-path, appimage-no-time or the system's reason.
start-menu-failed-title = Start Menu
start-menu-failed = Cannot change the Start menu for { $name }: { $why }
appimage-odd-path = its path holds characters a menu entry cannot name.
appimage-no-time = reading it took too long. Try again later.
# Opening the Start menu entry of an AppImage whose file is gone.
appimage-gone-text =
    Cannot run "{ $name }": the file is not there. It was moved, renamed or deleted, or its drive is not connected.

    Do you want to remove it from the Start menu?
appimage-gone-remove = &Remove
extract-failed-title = Error Extracting File
extract-failed = Cannot extract { $name }: { $why }
# The line over the names of the $count archives that failed for one reason. $count is two or more in
# every -many line over names, so one form is enough in English; other languages select on it.
extract-failed-many = Cannot extract { $count } items: { $why }
extract-cancelled = the operation was canceled.
extract-too-many = it holds { $entries } entries, more than the { $most } one extraction here takes.
extract-no-room = it takes { $size } once extracted, and there is room for { $room } here.
extract-lone-no-room = it takes more than { $room } once extracted, and there is no room for that here.
extract-climbs = it holds { $entry }, which would land outside the folder.
extract-link-out = it holds { $entry }, a link to outside the folder.
extract-path-too-long = it holds a path too long to extract here.
extract-not-a-folder = it holds the folder { $folder }, which is not a folder here.
# $why is why the merge stopped, a sentence of its own.
extract-kept = { $why } Some of its entries stay in place, and the rest in { $folder }.
extract-no-output = bsdtar gave no output
# $package is the system package with bsdtar ("libarchive").
extract-no-bsdtar = bsdtar, from the { $package } package, cannot start: { $why }
# $tool is the command that unpacks the file ("gzip").
extract-no-tool = { $tool } is not installed.
extract-tool-failed = { $tool } could not read it.
# $why is the first entry's reason; $others counts the entries that failed after it.
extract-and-others =
    { $others ->
        [one] { $why }, and 1 other item could not be extracted
       *[other] { $why }, and { $others } other items could not be extracted
    }
archive-unread = bsdtar could not read it.
archive-unknown = it is not an archive that can be opened here, or it is damaged.
archive-cut-off = it is cut off, so a part of it is missing. Copy or download it again.
archive-too-many = it holds more than { $most } items.
archive-no-room = it takes { $size }, and there is not that much room here.
# Files pasted or dropped into a compressed folder; $folder is Reprise's private one.
archive-no-room-first = what a sandboxed program hands over is copied to { $folder } first. It takes { $size }, and there is not that much room there.
# What came off an encrypted drive goes into memory; $most is how much still goes there.
archive-no-room-in-memory = it takes { $size }, and what comes out of a compressed folder on an encrypted drive is held in memory, which has room for { $most }. Use Copy To Folder... or Extract All... instead.
archive-more-than-listed = it holds more than its listing says.
archive-other-size = it holds less than its listing says.
archive-drag-too-large = the items picked take { $size }, more than a drag copies out of a compressed folder ({ $most }). Use Copy To Folder... or Extract All... instead.
archive-too-long = it took too long to read. Extract it to get at its files.
archive-missing = the file cannot be found or read.
# A file put into a compressed folder; $name is its path there, $why a sentence of its own.
archive-item-unread = '{ $name }' cannot be read: { $why }
archive-no-cache = there is no cache folder to copy it to.
archive-no-runtime = it is on an encrypted drive, and there is no runtime folder to copy it to.
background-no-data-dir = there is no data folder to keep the picture in.
background-no-name = the picture has no file name.
background-encrypted = Copy the picture out of its compressed folder first, as that folder is on an encrypted drive.
archive-locked = it is password-protected.
archive-wrong-key = the password given does not open it.
archive-not-held = it no longer holds { $name }.
archive-path-too-long = it holds a path too long to copy out.
archive-line-too-long = bsdtar listed a name too long to read.
# After items copied out of the compressed folder $name.
archive-links-left =
    { $links ->
        [one] 1 link among the items was not copied. Extract All brings out everything that { $name } holds.
       *[other] { $links } links among the items were not copied. Extract All brings out everything that { $name } holds.
    }
archive-names-too-long = its names add up to more than { $most }.
archive-update-failed = Cannot update { $name }: { $why }
archive-update-read-only = it is read-only.
job-no-thread = Cannot start the job: { $why }
archive-update-not-zip = only a zip compressed folder can be written into.
archive-update-not-own = it is a link, or not a file of yours.
archive-update-too-large = it holds { $size }, more than the { $most } a save writes into.
archive-update-too-long = it took too long to rewrite.
archive-update-mismatch = the rewritten copy did not hold what it should, so it was left as it was.
archive-update-changed = it changed while it was being rewritten, so it was left as it was.
# $name is a path in the zip.
archive-update-unasked = { $doing ->
    [delete] '{ $name }' came into it or changed there after you started this, so nothing was deleted. Try again to be asked about it.
   *[add] '{ $name }' came into it or changed there after you started this, so nothing was added. Try again to be asked about it.
}
archive-update-kept = it changed while it was being rewritten. It now holds the change, and the file put in its place meanwhile was kept as { $kept }.
archive-key-failed = { $doing ->
    [remove] Cannot remove the password from { $name }: { $why }
    [change] Cannot change the password of { $name }: { $why }
   *[add] Cannot add a password to { $name }: { $why }
}
archive-key-has-one = it already has a password.
archive-key-has-none = it has no password.
archive-key-no-files = it holds no files with anything in them for a password to protect.
archive-key-linked = { $doing ->
    [add] it has other links to it, which would keep it without a password.
   *[other] it has other links to it, which would keep the old password.
}
archive-key-links = { $doing ->
    [remove] it holds links or special files, whose password cannot be taken off.
   *[other] it holds links or special files, which a password cannot protect.
}
archive-key-unchecked = none of its files with anything in them has a password to check.
archive-key-unread = the list of what it holds could not be read.
archive-key-outside = it holds entries whose names lead outside its folder, so it was left as it was.
archive-key-mixed = only some of its files have a password. Remove it, then add one.
archive-key-undecrypted = not every file in it decrypts whole with that password, so it was left as it was.
archive-undo-changed =
    { $roots ->
        [one] '{ $name }' in { $zip } has changed since it went in.
       *[other] what went into { $zip } with it has changed since.
    }
archive-undo-renamed = '{ $name }' has changed since it was renamed.
archive-undo-taken = '{ $name }' cannot go back: an item of that name is there now.
archive-undo-copy-changed = the copy of '{ $name }' kept for Undo is gone or has changed.
archive-undo-other-zip = it is not the compressed folder '{ $name }' was deleted from: another file took its place since.
# An Undo of a Delete inside a compressed folder that failed but may land later: why, then where its copy stays.
archive-undo-kept = { $why } You can try Undo again; what was deleted stays in { $copy } while Undo can reach it, until you log off at the latest.
# An Undo of a Delete inside a compressed folder that can never land: why, then where its copy was moved.
archive-undo-set-out = { $why } What was deleted is now in { $copy }.
# A Delete inside a compressed folder that the Undo history could not record.
archive-delete-unrecorded = { $kept ->
    [out] Undo could not record this Delete, so what was deleted is in { $copy }.
   *[cache] Undo could not record this Delete, so what was deleted is kept in { $copy } until you log off.
}
archive-copy-no-folder = there is no folder to keep it in.
archive-copy-mismatch = the copy did not hold what it should.
archive-copy-full = the copies kept for earlier Deletes already take { $size }.
archive-delete-linked = it has other links to it, which would keep what is deleted.
archive-gone = it no longer holds '{ $name }'.
archive-entry-links = '{ $name }' holds links or special files, which a compressed folder leaves as they are.
# Two names in a zip that differ only in how they write an accent. Extract All gives both.
archive-names-join = two items in it would both be named '{ $name }'. Extract them and rename one of them first.
# The same, in a zip that shows and extracts them under one name.
archive-names-twice = two items in it are both named '{ $name }'. Copy that item to another folder to get the first of them, and use Extract All to get the last.
archive-rename-taken = it already holds an item named '{ $name }' there.
archive-rename-bad = a name cannot hold a slash or be . or ..
archive-rename-backslash = a name cannot hold a \, which a zip reads as a folder.
extract-list-too-long = it took too long to read.
extract-too-long = it took too long to extract.
# Why an item of an archive was left out, or several were, in left-out-failed: no full stop.
extract-same-name = only the last of several items with the same name was extracted

## Copy, move and shortcut errors
move-failed-title = Error Moving File or Folder
copy-failed-title = Error Copying File or Folder
shortcut-failed-title = Error Creating Shortcut
# $name is the item, or the path of one inside it; $why one of the reasons below, without its full stop.
move-failed = Cannot move '{ $name }': { $why }.
copy-failed = Cannot copy '{ $name }': { $why }.
shortcut-failed = Cannot create a shortcut to '{ $name }': { $why }.
# The same of the folder $name, no part of which is moved or copied because of $item, the path of one item in it.
move-failed-whole = Cannot move '{ $name }'. The whole folder stays where it is, because of '{ $item }' in it: { $why }.
copy-failed-whole = Cannot copy '{ $name }'. The whole folder has to be left out, because of '{ $item }' in it: { $why }.
# Each is the line over the names of the $count items that failed for one reason.
move-failed-many = Cannot move { $count } items: { $why }
copy-failed-many = Cannot copy { $count } items: { $why }
shortcut-failed-many = Cannot create shortcuts to { $count } items: { $why }
restore-failed-many = Cannot restore { $count } items: { $why }
# A flush of the written data failed after the items landed; $why is the error.
put-unflushed = Some of the items may not have been written completely: { $why }
copy-cancelled = The copy was canceled.
# This and the reasons below follow "Cannot copy NAME: " or "Cannot copy 3 items: ".
# $kind is what has the name there already, file or folder.
put-occupied = { $kind ->
    [folder] There is already a folder with the same name in this location.
   *[file] There is already a file with the same name in this location.
}
put-subfolder = The destination folder is a subfolder of the source folder.
put-same-folder = The source and destination file names are the same.
put-same-file = The source and destination are the same file.
# A link on its way to a FAT disk, a phone or a camera.
copy-no-links = The destination drive or device cannot hold links.
# A link where a sandboxed program put or can change it.
copy-lent-link = Links in a folder a sandboxed program can change cannot be copied or moved.
# The copy being made was renamed, or its name taken by another item, before it was finished.
copy-moved = The copy was moved or replaced before it was finished.
# It became another item between being found and being read.
copy-entry-changed = The file or folder changed while it was being copied.
# After "Cannot rename NAME: " or "Cannot move NAME: ". Another program saved a file under the old
# $name just then, which could not get that name back: $why, with no full stop.
move-other-hidden = The file has its new name. But another program saved a file as '{ $name }' in the same moment, and that one is hidden in the folder as '{ $hidden }' now: { $why }.
# Such as "Makefile" beside "makefile" on a FAT disk.
copy-twin-name = Its folder already holds a name this drive reads as the same.
# On a drive that is about full and does not tell what it could not write.
copy-not-sure = Another program is using the new file, so Reprise could not make sure that all of it was written.
# The next three end "Cannot copy ~/Documents/plan.txt: " in a copy that brings a folder up to date.
# A file, a folder or a link where the copy is to hold another of the three.
copy-in-the-way = Something else has this name there
copy-mounted-there = Another drive is mounted there
copy-into-itself = It is the folder the copy goes into
# A name a FAT, exFAT or NTFS drive refuses; it also follows "Cannot rename NAME: ". $char is the
# character, or "control", "space", "dot", or "several" for more than one, which $chars lists,
# each as copy-unfit-char.
copy-unfit-name = { $char ->
    [control] This drive cannot hold a name with a line break or another control character.
    [space] This drive cannot hold a name that ends with a space.
    [dot] This drive cannot hold a name that ends with a dot.
    [several] This drive cannot hold a name with the characters { $chars }.
   *[other] This drive cannot hold a name with the character '{ $char }'.
}
copy-unfit-char = '{ $char }'
# In place of copy-unfit-name for a name whose bytes are no Unicode text, such as one in Latin-1.
copy-unread-name = This drive cannot hold this name, as some letters in it are in an old form the drive does not read. Rename it first.
# The folder on a drive that items go into takes nothing from this person. $kind is root, person (the
# full name is $name) or unknown.
copy-folder-theirs = { $kind ->
    [root] The destination folder on this drive belongs to root, the system's own account, so you cannot put anything in it. An administrator can make the folder yours.
    [unknown] The destination folder on this drive belongs to an account this computer does not have (user ID { NUMBER($uid, useGrouping: "false") }), so you cannot put anything in it. An administrator can make the folder yours.
   *[person] The destination folder on this drive belongs to { $name }, so you cannot put anything in it.
}
# The same for a copy that brings a folder up to date, with the path of the folder there. $kind can
# also be other, when no more is known.
copy-folder-shut = { $kind ->
    [root] { $folder } belongs to root, the system's own account, so you cannot put anything in it. An administrator can make the folder yours.
    [unknown] { $folder } belongs to an account this computer does not have (user ID { NUMBER($uid, useGrouping: "false") }), so you cannot put anything in it. An administrator can make the folder yours.
    [person] { $folder } belongs to { $name }, so you cannot put anything in it.
   *[other] You cannot put anything in { $folder }.
}
# A file or folder that this person may not read. The same $kind, $name and $uid; no full stop.
copy-theirs = { $kind ->
    [root] Access is denied, as it belongs to root, the system's own account
    [unknown] Access is denied, as it belongs to an account this computer does not have (user ID { NUMBER($uid, useGrouping: "false") })
   *[person] Access is denied, as it belongs to { $name }
}
# An item reported as not responding whose drive answered later, after it had landed. $name is
# the name it landed under; $op is move, copy or link.
landed-late-title =
    { $op ->
        [move] Move Finished
        [link] Shortcut Created
       *[copy] Copy Finished
    }
landed-late =
    { $op ->
        [move] The location answered again, and { $name } was moved after all.
        [link] The location answered again, and the shortcut { $name } was created after all.
       *[copy] The location answered again, and { $name } was copied after all.
    }
operation-cancelled = The operation was canceled.
folder-too-deep = The folder is more than { $depth } levels deep.

# Why a move to another drive is refused before it copies; each follows "Cannot move NAME: " or
# "Cannot move 3 items: ".
move-stuck-original = its folder is read-only, so it could not be removed from there after the copy. Copy it instead.
move-read-only-folder = What is in a read-only folder could not be removed after the copy. Copy it instead.
# The box when Undo waits for something in another window.
undo-held-undo = Another undo is still running.
undo-held-rotate = Files are still being renamed or rotated.
undo-held-room = The Recycle Bin is still making room for deleted files.
# An Undo of a move to another drive that put back what it could. $folder and $kept are paths;
# $items is one line per item under $kept, from the left-out-* messages below.
undo-move-part-title = Some Items Were Not Put Back
undo-move-part =
    Undo put the moved items back in { $folder }, except these, which stay in { $kept }:

    { $items }
# $items is one line per item: its path, a colon and undo-rights-changed or another reason.
undo-rights-part =
    Undo put the permissions back, except for these:

    { $items }
# After an item's name and a colon, or after "Cannot undo: ", so with no full stop.
undo-rights-changed = It has changed since
# In the place of undo-rights-changed, for an item moved, renamed or deleted since.
undo-rights-gone = It is no longer there
# Why an Undo leaves a file that replaced another where it is.
undo-restore-held-gone = the file it replaced is no longer in the Recycle Bin
# Why an Undo of a Restore's merge waits, after "Cannot undo: "; it can be tried again.
undo-restore-drive-away = the drive the restored folder is on is not connected
undo-restore-bin-taken = another item has the restored folder's name in the Recycle Bin now
# An Undo, or a Redo when $what is redo, that could not take back everything. $items is one line per
# item, from left-out-failed, undo-in-between or undo-binned-stays.
undo-part = { $what ->
    [redo] Redo did everything but these again:
   *[undo] Undo put everything back but these:
}

    { $items }
# The end of the box about an Undo, or a Redo when $what is redo, that brought nothing back twice.
undo-gives-up = { $what ->
    [redo] Redo failed twice, so this action is no longer on the Redo list.
   *[undo] Undo failed twice, so this action is no longer on the Undo list. The next Undo takes back the action before it.
}
# A deleted or replaced file whose name another one holds.
undo-binned-stays = { $path } stays in the Recycle Bin: an item of that name is there now
# A file that an Undo of a rename could not give its old name back. $path is its folder and the name
# it had before the Undo; $why says what kept it, with no full stop.
undo-in-between = { $path } is now { $name }: { $why }
# Why an Undo failed, each ending a sentence after "Cannot undo: ".
undo-folder-not-empty = the folder is not empty
undo-item-gone = '{ $name }' was moved or deleted since
undo-item-replaced = a different item has the name '{ $name }' now
# The same, when the path of the folder leads to another folder than it did then.
undo-link-changed = a link took the place of the folder of '{ $name }' or was changed since, so nothing was taken from there or put there. Put the folder back in its place
undo-drive-unplugged = the drive { $drive } was unplugged since

## What a copy left out, or a move left where it was
# $path changed between the Yes at the replace prompt and its turn, so it stays. $name is the name
# the item coming in got beside it.
not-replaced-title = Some Items Were Not Replaced
not-replaced = { $path } has changed since you were asked, so it was not replaced. The new item is beside it as { $name }.
# Over the paths of the items.
not-replaced-many = { $count } items have changed since you were asked, so they were not replaced. The new items are beside them under other names
# The file at $path was to be replaced, but the Recycle Bin did not take it or the operation was
# cancelled, and another file took its name meanwhile. $name is the name it has now.
old-beside-title = Existing File Kept Under Another Name
old-beside = The existing file { $path } is still there, but another file holds its name now. It is beside that one as { $name }.
# Over the paths of the files.
old-beside-many = { $count } existing files are still there, but other files hold their names now. They are beside those under other names
# A photo or film with files that go with it (a raw file, edits, subtitles). $folder is the folder of
# the year or month it sorts into.
photo-stays = { $path } and the files that go with it stay where they are, because the folder { $folder } already has a file with the same name as one of them.
# Over the paths of the photos and films.
photo-stays-many =
    { $count ->
        [one] 1 photo or film and the files that go with it stay where they are, because its folder already has a file with the same name as one of them
       *[other] { $count } photos or films and the files that go with them stay where they are, because the folders for them already have files with the same names
    }
left-out-move-title = Some Items Stay Where They Were
left-out-copy-title = Some Items Were Not Copied
# $items is one line per item, from the left-out-* messages below, or a left-out-*-many line over
# the names of the items that share a reason.
left-out-move =
    { $count ->
        [one] This item of { $name } stays where it was:
       *[other] These items of { $name } stay where they were:
    }

    { $items }
left-out-copy =
    { $count ->
        [one] This item of { $name } was not copied:
       *[other] These items of { $name } were not copied:
    }

    { $items }
# The same of the archive $name, extracted into a folder that holds some of its names.
left-out-extract-title = Some Items Were Not Extracted
left-out-extract =
    { $count ->
        [one] This item of { $name } was not extracted:
       *[other] These items of { $name } were not extracted:
    }

    { $items }
# The items a compression left out of the compressed folder it made, or of the one it did not make as
# nothing else was picked.
left-out-compress-title = Some Items Were Not Compressed
left-out-compress =
    { $count ->
        [one] This item was not compressed:
       *[other] These items were not compressed:
    }

    { $items }
left-out-skipped = { $path }
# The same in a box that names other items with their reasons.
left-out-skipped-among = { $path } (skipped)
left-out-special = { $path } (it is not a file or a folder)
left-out-changed = { $path } (it changed while it was moved; the copy may be incomplete)
left-out-stuck = { $path } (it was copied but cannot be removed: { $why })
# $drive is the name of the drive that the item came from or went to.
left-out-unplugged = { $path } (the original was kept, as { $drive } was unplugged during a copy, or a copy to it failed; look at the copy before you delete the original)
left-out-stopped = { $path } (the operation stopped before it)
# A file of an archive, which Extract Here does not put over one there, or of a folder merged into
# one that got a file of that name after the replace prompt.
left-out-taken = { $path } (an item of that name is there already)
# A file answered Yes at the replace prompt.
left-out-kept = { $path } (the one there has changed since you were asked, so it was not replaced)
# $path is the item's folder and name; $why says what kept it, with no full stop.
left-out-failed = { $path }: { $why }
left-out-linked = { $path } (it was moved, but it also stays where it was)
# $why is why the drive did not let it go.
left-out-unfinished = { $path } (an unfinished copy is left there: { $why })
# The same for $count items. Their names follow, a line each, where the box has room for them.
left-out-skipped-many = { $count } items were skipped
left-out-special-many = { $count } items (they are not files or folders)
left-out-changed-many = { $count } items (they changed while they were moved; the copies may be incomplete)
left-out-stuck-many = { $count } items (they were copied but cannot be removed: { $why })
# $fs is "ntfs" for an NTFS drive and "other" for any other one, here and below.
left-out-kept-original-many =
    The originals of { $count } items were kept, as { $drive } was unplugged during a copy, or a copy to it failed. Look at the copies before you delete the originals. { $fs ->
        [ntfs] If you see this again, first copy the files you need from { $drive } to another drive. Then have { $drive } checked for errors on a computer that can check NTFS drives
       *[other] If you see this again, copy the files you need from { $drive } to another drive, and then format { $drive }
    }
left-out-stopped-many = { $count } items (the operation stopped before them)
left-out-taken-many = { $count } items (items of those names are there already)
left-out-kept-many = { $count } items (the ones there have changed since you were asked, so they were not replaced)
left-out-failed-many = { $count } items: { $why }
left-out-linked-many = { $count } items (they were moved, but they also stay where they were)
left-out-unfinished-many = { $count } items (unfinished copies are left there: { $why })
# A copy, an extraction or a zip whose drive or server went away before what was written of it could
# be removed.
# $path is the item left there. $hidden is "no" for the folder that Extract All... made.
unfinished-copy-title = Unfinished Copy Left Behind
half-copy =
    { $hidden ->
        [yes] { $path } is an unfinished copy that could not be removed. It is hidden.
       *[no] { $path } is an unfinished folder that could not be removed.
    } { $fs ->
        [ntfs] If the drive was unplugged or the power went, do not delete it. First copy the files you need from the drive to this computer. Then have the drive checked for errors on a computer that can check NTFS drives. Until then, copy new files to the drive and do not move them. If neither happened, delete it.
       *[other] If the drive was unplugged or the power went, do not delete it, and do not check the drive for errors. First copy the files you need from the drive to this computer. Then format the drive, if it is a USB stick or memory card. Until then, copy new files to the drive and do not move them. If neither happened, delete it, on a server once that answers again.
    }
# The same for $count items. Their paths follow, a line each, where the box has room for them.
half-copy-many =
    { $hidden ->
        [yes] { $count } unfinished copies could not be removed. They are hidden.
       *[no] { $count } unfinished folders could not be removed.
    } { $fs ->
        [ntfs] If the drive was unplugged or the power went, do not delete them. First copy the files you need from the drive to this computer. Then have the drive checked for errors on a computer that can check NTFS drives. Until then, copy new files to the drive and do not move them. If neither happened, delete them.
       *[other] If the drive was unplugged or the power went, do not delete them, and do not check the drive for errors. First copy the files you need from the drive to this computer. Then format the drive, if it is a USB stick or memory card. Until then, copy new files to the drive and do not move them. If neither happened, delete them, on a server once that answers again.
    }
# What was written to a drive a while before it was unplugged. $path is the item there.
unsure-title = Some Items May Be Damaged
pulled-copy =
    { $path } was written before the drive was unplugged, so it may be missing or damaged. Look at it before you delete the original. { $fs ->
        [ntfs] If it is damaged, do not delete or replace it. First copy the files you need from the drive to this computer. Then have the drive checked for errors on a computer that can check NTFS drives.
       *[other] If it is damaged, do not delete or replace it, and do not check the drive for errors: that can damage other files there. First copy the files you need from the drive to this computer. Then format the drive, if it is a USB stick or memory card.
    }
# The same for $count items. Their paths follow, a line each, where the box has room for them.
pulled-copy-many =
    { $count } items were written before the drive was unplugged, so they may be missing or damaged. Look at them before you delete the originals. { $fs ->
        [ntfs] If one is damaged, do not delete or replace it. First copy the files you need from the drive to this computer. Then have the drive checked for errors on a computer that can check NTFS drives.
       *[other] If one is damaged, do not delete or replace it, and do not check the drive for errors: that can damage other files there. First copy the files you need from the drive to this computer. Then format the drive, if it is a USB stick or memory card.
    }
# Copies on a drive or server that takes files but no change of their dates, as some shares do for a
# guest. A move to another drive copies too.
undated-title = Some Dates Were Not Kept
undated = Some items have today's date, because the drive or server did not let them keep their own.
# A move of one item whose source stayed whole.
left-out-kept-changed = { $name } changed while it was moved, so it stays where it was. The copy may be incomplete. Move { $name } again to replace it.
left-out-kept-stuck = { $name } was copied but stays where it was, as it cannot be removed: { $why }
left-out-kept-original =
    The original of '{ $name }' was kept, as { $drive } was unplugged during a copy, or a copy to it failed. Look at the copy before you delete the original. { $fs ->
        [ntfs] If you see this again, first copy the files you need from { $drive } to another drive. Then have { $drive } checked for errors on a computer that can check NTFS drives.
       *[other] If you see this again, copy the files you need from { $drive } to another drive, and then format { $drive }.
    }
left-out-kept-stopped = The move was stopped after { $name } was copied, so it is in both places.
left-out-kept-linked = { $name } was moved, but it also stays where it was. Both are the same file, so a change to one shows in the other.

## Delete prompts
delete-file-title = Confirm File Delete
delete-folder-title = Confirm Folder Delete
delete-multiple-title = Confirm Multiple File Delete
delete-file-recycle = Are you sure you want to send '{ $name }' to the Recycle Bin?
delete-file-erase = Are you sure you want to delete '{ $name }'?
delete-folder-recycle = Are you sure you want to remove the folder '{ $name }' and move all its contents to the Recycle Bin?
delete-folder-erase = Are you sure you want to remove the folder '{ $name }' and all its contents?
delete-multiple-recycle = Are you sure you want to send these { $count } items to the Recycle Bin?
delete-multiple-erase = Are you sure you want to delete these { $count } items?
delete-no-bin-one = This drive has no Recycle Bin.
delete-no-bin-all = None of these items can go to the Recycle Bin.
delete-file-erase-for-good = Are you sure you want to permanently delete '{ $name }'?
delete-folder-erase-for-good = Are you sure you want to permanently remove the folder '{ $name }' and all its contents?
delete-multiple-erase-for-good = Are you sure you want to permanently delete these { $count } items?
# Leads a Delete's box when some of the items are recycled and others deleted permanently, one sentence per group.
delete-no-bin-some =
    { $erased ->
        [one] 1 of these items cannot go to the Recycle Bin and will be deleted permanently.
       *[other] { $erased } of these items cannot go to the Recycle Bin and will be deleted permanently.
    }
delete-in-bin-some =
    { $erased ->
        [one] 1 of these items is already in the Recycle Bin and will be deleted permanently.
       *[other] { $erased } of these items are already in the Recycle Bin and will be deleted permanently.
    }
delete-kept-some =
    { $kept ->
        [one] The other one goes to the Recycle Bin.
       *[other] The other { $kept } go to the Recycle Bin.
    }
# Two sentences of a lead, one after the other.
delete-lead-join = { $first } { $then }
# Leads a Delete's box, or stands in a box of its own, while [recycle_bin] in config.toml cannot be read. $why is a reason of io-why in reprisekit or one of the three below.
bin-settings-unread = The Recycle Bin settings in config.toml cannot be read: { $why }. Until they can be read, Delete always asks, and nothing in the Recycle Bin is erased to make room.
bin-settings-empty = the file is empty
bin-settings-bad-line = line { NUMBER($line, useGrouping: "false") } is not valid
bin-settings-bad-value = the value of { $key } is not valid
# Leads a Delete's box when it takes files of other people of this computer. $people is delete-others-people.
delete-others-file = This file belongs to { $people }.
delete-others-folder = This folder belongs to { $people }.
delete-others-folders = Some of these folders belong to { $people }.
delete-others-in-folder = { $count ->
    [one] 1 file in this folder belongs to { $people }.
   *[other] { $count } files in this folder belong to { $people }.
}
delete-others-among = { $count ->
    [one] 1 file among these items belongs to { $people }.
   *[other] { $count } files among these items belong to { $people }.
}
# Folders of theirs deeper in what goes, with no file of theirs found. $many is yes for several items.
delete-others-inside = { $many ->
    [yes] { $count ->
        [one] 1 folder among these items belongs to { $people }.
       *[other] { $count } folders among these items belong to { $people }.
    }
   *[no] { $count ->
        [one] 1 folder in this folder belongs to { $people }.
       *[other] { $count } folders in this folder belong to { $people }.
    }
}
# A closed folder of another's, or too much to look at. It may follow one of the sentences above.
delete-others-unseen = { $many ->
    [yes] Not everything in these items could be looked at, so they may hold files of other people.
   *[no] Not everything in this folder could be looked at, so it may hold files of other people.
}
# One of the people, whose account this computer does not have.
delete-others-nameless = user ID { NUMBER($uid, useGrouping: "false") }
# The people $first, $second and so on; $others is how many there are beside $first.
delete-others-people = { $others ->
    [0] { $first }
    [1] { $first } and { $second }
   *[other] { $first } and { $others } others
}
# Leads the question of Empty Recycle Bin, which counts hidden items too, while hidden files are not shown.
delete-hidden-in-bin = { $hidden ->
    [one] { $hidden } item in the Recycle Bin is hidden.
   *[other] { $hidden } items in the Recycle Bin are hidden.
}
# Before the question of a Delete, of Empty Recycle Bin and of Clean Up, whose Yes can damage other
# files. No is the button that Enter presses.
# $drives is the name of the drive, or the names of several, and $count says how many.
delete-cut-off =
    An unfinished copy on { $drives } is among what you delete. If { $count ->
       *[other] the drive
    } was unplugged or the power went, deleting it can damage or remove other files on { $drives }, also ones that you save there later: answer No, copy all files you need from { $drives } to another drive, and then format { $drives } with a disk program. If neither happened, answer Yes.
# Why an item stays where it was, or was not put into the Recycle Bin, after "Cannot delete NAME: "
# and the like.
cut-off-stays = it is, or holds, an unfinished copy; if the drive was unplugged or the power went, copy the files you need from the drive to another one, then format it
# The lead sentence and the question, one after the other.
delete-prompt-lead = { $lead } { $question }
# Why a Delete of $count items inside a compressed folder cannot be undone.
delete-zip-no-undo = { $why ->
    [many] This cannot be undone: it is more than { $most } items at once.
    [copy] { $count ->
        [one] This cannot be undone: Undo could not keep a copy of it, as { $reason }
       *[other] This cannot be undone: Undo could not keep a copy of them, as { $reason }
    }
   *[large] { $count ->
        [one] This cannot be undone: it holds more than { $size }.
       *[other] This cannot be undone: they hold more than { $size }.
    }
}
too-big-text = '{ $name }' is too big for the Recycle Bin. Do you want to delete it permanently?
undo-erase-many = The items Undo removes cannot go to the Recycle Bin. Do you want to delete them permanently?
undo-erase-one = '{ $name }' is on a drive that removes files immediately. Do you want to delete it permanently?
undo-erase-no-bin = '{ $name }' is on a drive without a Recycle Bin. Do you want to delete it permanently?
# Why Undo or Redo leaves an item alone. $since is how it got there: copied, extracted, compressed (Compress to made it), restored (Undo put it back from the Recycle Bin), or bin-restored (a Restore from the Recycle Bin put it over the file that held its name).
undo-changed = { $since ->
    [extracted] '{ $name }' has changed since it was extracted
    [compressed] '{ $name }' has changed since it was made
    [restored] '{ $name }' has changed since Undo put it back
    [bin-restored] '{ $name }' has changed since it was restored
    [turned] '{ $name }' has changed since it was rotated
   *[copied] '{ $name }' has changed since it was copied
}
undo-unread = { $since ->
    [restored] '{ $name }' could not be read when Undo put it back, so it may have changed since
    [bin-restored] '{ $name }' could not be read when it was restored, so it may have changed since
   *[copied] '{ $name }' could not be read when it was copied, so it may have changed since
}
delete-failed = Cannot delete '{ $name }': { $why }.
# Why a Delete for good left an item, after "Cannot delete NAME: ".
delete-item-replaced = it was changed or replaced after you were asked, and was not deleted. To delete it as it is now, delete it again
# Why a Delete, or a Restore when $what is restore, does not go on, after "Cannot delete NAME: ".
delete-unplugged = the drive { $drive } was unplugged. { $what ->
    [restore] Look at what is left on it, and restore that again
   *[delete] Look at what is left on it, and delete that again
}
# The line over the names of the $count items that failed for one reason.
delete-failed-many = Cannot delete { $count } items: { $why }

## Rotate on pictures
not-turned-title = Error Rotating Pictures
# $items is one line per picture: its name, a colon and a not-turned-why, or the reason the system gave.
# Pictures that share a reason are named under a not-turned-many line.
not-turned =
    { $count ->
        [one] 1 picture was not rotated:
       *[other] { $count } pictures were not rotated:
    }

    { $items }
# The line over the names of the $count pictures that share a reason, $why.
not-turned-many = { $count } pictures: { $why }
# The same when no picture has another reason.
not-turned-all = { $count } pictures were not rotated: { $why }
# After a file's name and a colon, or after "Cannot undo: ", so with no full stop.
not-turned-why =
    { $why ->
        [exif] This JPEG's Exif cannot be read
        [exif-full] This JPEG's Exif has no room for its orientation
        [exif-conflict] This JPEG has more than one Exif block
        [read-only] The file is read-only
        [changed] Another program changed the file meanwhile
        [png] This PNG cannot be read
        [png-changes] Coding this PNG again would change its pixels
        [too-large] The picture is too large to rotate here
       *[type] The file holds no JPEG or PNG picture
    }
# Where a not-turned-why stands: one thing that coding the PNG again would lose.
not-turned-loses =
    { $lost ->
        [deep] Rotating would cut this PNG from 16 bits a channel to 8
        [profile] Rotating would lose the color profile of this PNG
        [exif] Rotating would lose the Exif of this PNG
        [details] Rotating would lose details of this PNG such as text
       *[animated] Rotating would keep only one frame of this PNG
    }
# Two of these sentences on one line; $more has no full stop either.
not-turned-also = { $why }. { $more }

## Pinned folders and Favorites
# In a box on the desktop or over a file dialog; $error is a sentence of io-why in reprisekit.
pins-not-saved = Cannot save the pinned folders: { $error }
# A server's folder or share, or the user signed in there, and the server: "public on nas".
share-on-host = { $name } on { $host }

## File dialog and typed locations
folder-gone = The folder is no longer available.
not-in-recent = { $name } is not in { $place }. Type the full path to save or open it elsewhere.
folder-missing = The folder { $path } does not exist.
# address is a server's address such as smb://server/share.
server-not-connected = { $address } is not connected. Open it in Explorer first, then try again.
file-not-found = { $path } was not found. Check the file name and try again.
file-name-too-long = The file name is too long. Type a shorter name.
path-not-responding = { $path } is not responding.
folder-unreadable = { $path } can't be read: { $why }
not-a-folder = { $path } is not a folder. Type the name of a folder.
new-folder-failed = Cannot create New Folder: { $why }
shortcut-no-program = Cannot find '{ $program }'. Check the spelling, then try again.
shortcut-no-location = Type the location of an item or a command.

## A location that stops answering
not-responding = The location is not responding.
# Why a file operation failed, after a colon ("Cannot copy photo.png: ..."), so with no full stop.
server-silent = The server { $server } no longer answers
# The same, when the share is no longer connected. Two sentences, no full stop at the end. $address is
# the share's address, such as sftp://ann@nas/, which Explorer's address bar connects to.
server-lost = The connection to { $server } was lost. Open { $address } in a new Explorer window, then try again
# Why a file could not be copied, after a colon ("Cannot copy photo.png: ..."). $size is a file size
# ("2.10 GB"). Two sentences, no full stop at the end.
drive-full-bin = The drive is full. Its Recycle Bin holds { $size }
# A save whose drive went away halfway. $why is why the drive failed ("The server nas no longer
# answers"), $file the name of a hidden file. No full stop at the end.
save-left-under =
    { $text ->
        [new] { $why }. The new version is in the hidden file { $file } in the same folder
        [old] { $why }. The file is damaged. Its old version is in the hidden file { $file } in the same folder
       *[none] { $why }. The file is damaged. Save it again, or save it in another folder
    }
not-responding-unchanged = The location is not responding. Nothing was changed.
not-responding-may-change = The location is not responding. The change may still be made once it answers.

## Renaming
rename-slash = A file name cannot contain the character '/'.
rename-invalid = Cannot rename { $old }: The file name you specified is not valid or too long.
rename-taken = Cannot rename { $old }: A file with the name you specified already exists. Specify a different file name.
rename-failed = Cannot rename { $old }: { $why }
# $name is the name typed, $ending the end of the old name with its dot: .jpg
rename-other-type = Cannot rename { $old }: '{ $name }' does not end in { $ending } as the old name does. The file may then open in the wrong program, or in none.

    To use this name, close the properties, right-click the file and click Rename.
# $name is the name typed, $ending the end of the old name with its dot: .jpg
rename-new-ending = '{ $name }' does not end in { $ending } as the old name does. The file may then open in the wrong program, or in none.

    Do you want to use this name?

## The question before running a script or program, or opening a launcher not allowed to launch yet
ask-run = &Run
ask-run-in-terminal = Run in &Terminal
ask-open-in-notepad = Open in &Notepad
ask-script-text =
    "{ $name }" is a script. Running it can change or delete your files.

    Do you want to run it, or open it in Notepad to read it first?
ask-program-text =
    "{ $name }" is a program. Running it can change or delete your files.

    Do you want to run it?
ask-allow-and-run = &Allow and Run
ask-allow-text =
    "{ $name }" is a program that isn't allowed to run yet. Running it can change or delete your files. Allow it only if you know where it came from.

    Do you want to allow it to run, and run it now?
ask-cannot-run-text =
    "{ $name }" is a program that isn't allowed to run, and { $why ->
        [noexec] the drive it is on is set to run no programs.
       *[other] the drive it is on can't keep the permission to run it.
    } To run it, copy it to your home folder first.
ask-zipped-text =
    "{ $name }" is a program, and programs do not run from inside a compressed folder. To run it, extract the folder first.

    Do you want to open it in Notepad to read it?
ask-link-target = It is a link to { $target }
ask-allow-launching = Allow &Launching
ask-open-as-text = Open as &Text
ask-launcher-changed = This file changed after Reprise showed it. Read it again before you allow it.
ask-launcher-intro = You have not allowed this shortcut to start its program yet. It runs what is below, which can change or delete your files. Allow it only if you know where it came from, or open it as text to read it first.
# One line of the launcher box: a fixed label, then $value from the file.
ask-launcher-line =
    { $field ->
        [file] File: { $value }
        [name] Name: { $value }
        [program] Program: { $value }
        [target] Link to: { $value }
        [command] Command line: { $value }
        [terminal] In the terminal: { $value }
        [folder] Starts in: { $value }
       *[action] Action: { $value }
    }
launcher-refused =
    Reprise can't allow this launcher: { $why }
    You can open it as text to read it.
launcher-not-a-program = It no longer holds a program.
launcher-no-marker = This drive can't keep the mark that allows a launcher, so the file was left as it was.
launcher-is-a-link = It is a link to another file.

## Sizes and rates
# A count with its digits grouped: "13,207,024,435".
count = { NUMBER($n) }
# A size-short with the exact count of bytes: "1.23 KB (1,260 bytes)".
size-with-bytes = { $size } ({ NUMBER($bytes) } bytes)
# A rate in bytes per second: "999 B/s", "2.4 KB/s", "120 KB/s". $places is "tenths" or
# "whole"; $unit is b, kb, mb or gb.
rate =
    { $places ->
        [tenths] { NUMBER($n, minimumFractionDigits: 1, maximumFractionDigits: 1, useGrouping: "false") }
       *[whole] { NUMBER($n, maximumFractionDigits: 0, useGrouping: "false") }
    } { $unit ->
        [kb] KB/s
        [mb] MB/s
        [gb] GB/s
       *[b] B/s
    }

## Other errors
# Why an item could not go to the Recycle Bin, ending a sentence, when the session has none.
no-trash = your Recycle Bin cannot be found
# Why a restore failed ($why), ending a sentence, when the file that held the item's name ($name) went to the Recycle Bin first and could not go back.
restore-held-stays = { $why }; '{ $name }', which held the name, stays in the Recycle Bin
# Why a restore failed, ending a sentence: another item took the restored item's name after the question about it, and was left where it was.
bin-holder-changed = the item holding its name changed as it went to the Recycle Bin
# Why a move, delete or merge refuses $path, ending a sentence.
mount-root = { $path } is the root of a mounted drive
# The same, for a folder $root with a drive mounted at $inner below it.
holds-mount = { $root } contains a mounted drive at { $inner }
# The same two for a folder made as a btrfs subvolume, which is on the drive like any other folder:
# it can be renamed and moved within the drive.
subvolume-root = { $path } is a btrfs subvolume, which Explorer cannot delete, merge or move to another drive
holds-subvolume = { $root } contains the btrfs subvolume { $inner }, which Explorer cannot delete, merge or move to another drive
# Why removing a folder failed, each ending a sentence after "Cannot delete NAME: " or the like.
erase-holds-mount = a folder in it is a mounted drive
erase-folder-replaced = a folder in it was replaced while it was removed
# Why a move failed at a device, pipe or socket inside the folder moved.
special-other-drive = Only files and folders can be moved to another drive.
# The same for a copy.
special-copy = Only files and folders can be copied.
# Why a shortcut could not be made, ending a sentence after "Cannot create a shortcut to NAME: ".
shortcut-unwritable-name = a name with a control character or a space other than a plain one cannot go in a shortcut
# Why a restore failed, each ending a sentence after "Cannot restore NAME: ".
restore-folder-not-a-folder = its original folder, or one above it, is a link or a file now. Cut it and paste it into a folder
restore-folder-other-drive = its original folder is on another drive
restore-record-outside-drive = the Recycle Bin's record puts it outside its drive
restore-no-record = the Recycle Bin has no record of where it came from. Cut it and paste it into a folder
restore-record-unreadable = the Recycle Bin's record of where it came from is unreadable. Cut it and paste it into a folder
restore-changed-since-listed = it has changed since the Recycle Bin was listed
restore-not-in-bin = not an item in the Recycle Bin
restore-no-original = it has no original location
# The same, when the folder it goes back into ($folder) refuses new entries.
restore-folder-denied = you do not have permission to add files to { $folder }
restore-folder-read-only = { $folder } is on a read-only drive
# Why a move, a copy, an Undo or a restore failed, ending a sentence after "Cannot move NAME: " or the like.
move-other-drive = it is on another drive
# The same, when the path of the folder it goes to leads to another folder than at the click.
put-link-changed = a link took the place of its folder or was changed meanwhile, so nothing was put there. Open the folder again to see where it leads, then start anew
# The same; $path is the full path of the item already holding the name.
name-taken = { $path } already exists
# Why a new item could not be made from a template, ending a sentence.
template-not-a-file = the template is not a file
# Why an item cannot go to the Recycle Bin, each ending a sentence.
trash-no-bin = it is on a drive without a Recycle Bin
trash-removes-immediately = its drive removes files immediately when deleted
trash-too-big = it is too big for the Recycle Bin
trash-in-bin = it is in the Recycle Bin already
# Why an item was not moved, copied or restored over another, after "Cannot copy NAME: "; $why is one of the reasons above or of io-why in reprisekit.
replace-bin-refused = { $now ->
    [beside] the existing file could not go to the Recycle Bin: { $why }
   *[there] the existing file could not go to the Recycle Bin and is still there: { $why }
}
drive-bin-unsafe = the drive's Recycle Bin is not safe to use
# Before the question of Empty Recycle Bin and under Clean Up's Recycle Bin, or alone in a box when there is nothing else to delete. $drives is the drives' names with commas between them, $count how many they are.
bin-left-out = { $count ->
    [one] The Recycle Bin of { $drives } could not be read, so its items stay.
   *[other] The Recycle Bins of { $drives } could not be read, so their items stay.
}
# One of $drives above: the Recycle Bin that is on no drive of its own.
bin-of-home = your home folder
# Why an item was not deleted, moved or copied, or why Undo stopped, after "Cannot delete NAME: " and the like. $drive is the drive's name.
bin-drive-away = the drive { $drive } is not connected
# Why emptying the Recycle Bin stopped, after "Cannot empty the Recycle Bin: "; $error is the first failure.
empty-bin-not-deleted =
    { $failed ->
        [one] { $failed } item could not be deleted: { $error }
       *[other] { $failed } items could not be deleted: { $error }
    }
exec-refused = Reprise cannot run '{ $name }' safely: { $why }
# Why Reprise won't run a launcher, ending a sentence; $value is the path, program or terminal named.
launch-refused-why =
    { $why ->
        [quoted] its command line has a field code inside quotes.
        [coded] its program is a field code.
        [characters] its command line holds a tab, a line break or another control character.
        [dots] its program or folder path goes through "." or "..".
        [relative] its program is a relative path and it names no folder to start in.
        [folder] the folder it starts in, { $value }, isn't an absolute path to an existing folder.
        [link] its program is behind a link Reprise can't vouch for: { $value }
        [missing] its program { $value } isn't there or isn't a program.
        [terminal] it runs in a terminal, and Reprise doesn't know how to hand { $value } a command line. Pick another terminal in Settings, Default Programs.
        [other-computer] it opens a file on another computer, { $value }.
        [document] it opens a file and names no program of its own.
        [asks-first] it is an AppImage and asks before it runs, which it can't do here. Open the file from its folder instead.
        [builtin] it names a built-in Reprise action.
        [equals] its program's path holds "=", and the terminal it runs in can't be handed that alone.
        [unmarked] this copy is no longer allowed to launch. It was moved, restored or changed since it was allowed: allow the original again and add it anew.
        [unchecked] whether this copy is allowed to launch can't be checked yet. Try again later.
        [too-long] what it would show is too long to show whole.
       *[other] it is a link to another file, or the program it names is missing or isn't shown on this desktop.
    }
launcher-links-on = '{ $program }' is a link to { $target }. Make a shortcut to that path instead.
link-no-program = Reprise cannot find the program '{ $name }'.
link-no-target = Reprise cannot find '{ $name }'.
no-executable-bit = This file system cannot mark files as executable.

## The home folder's name in places lists and titles: the user's, or plain Home without a user name
places-home-of = { $user }'s Home
places-home = Home
# A folder of another person of this computer, under "Shared with Me".
places-folder-of = { $folder } ({ $user })

## The places lists' recently used files and the drives
places-recent = Recent Items
places-computer = Computer

## The Open and Save dialogs' places bar tiles for the user directories
places-desktop = Desktop
places-documents = Documents
places-downloads = Downloads

## What a drive or device is, named when it carries no label of its own
places-drive-local = Local Disk
places-drive-removable = Removable Disk
places-drive-optical = CD Drive
places-drive-network = Network Drive
places-drive-server = Server
places-drive-phone = Mobile Phone
places-drive-camera = Digital Camera
places-drive-player = Portable Device
places-drive-usb = USB Mass Storage Device

## A drive's name in Computer and the places lists: its label or kind, then where it is mounted (for a plugged-in drive sharing its label with another, its mount folder)
places-drive-name = { $label } ({ $mount })

## The infotips of the shell folders
place-tip-documents = Keeps your documents, pictures and other files together.
place-tip-computer = Shows the drives and devices attached to this computer.
place-tip-home = Holds your own files and settings.
place-tip-recycle-bin = Holds what you have deleted until you empty it.

## Opening a drive
# Unlock Drive's status line, one short line: the prompt is the administrator's, not the drive's.
unlock-late = The prompt was open too long. The drive is still locked.
unlock-unsure = No answer came. Check the drive.
# Why a drive ($what is drive) or a disk image ($what is image) did not open.
mount-late =
    { $what ->
        [image] The password prompt was open too long, so the disk image was not opened. Try again.
       *[drive] The password prompt was open too long, so the drive was not opened. Try again.
    }
mount-unsure =
    { $what ->
        [image] No answer came, so the disk image may not be open. Check it and try again.
       *[drive] No answer came, so the drive may not be open. Check it and try again.
    }
mount-denied =
    { $what ->
        [image] You do not have permission to open this disk image.
       *[drive] You do not have permission to open this drive.
    }
mount-damaged =
    { $what ->
        [image] The file system on this disk image is damaged, or of a kind this computer cannot read.
        [ntfs] The file system on this drive is damaged, or of a kind this computer cannot read. If the drive was unplugged without being ejected first, use a computer that can check NTFS drives. First copy the files you need from the drive there, as the check can damage them. Then have the drive checked for errors.
       *[drive] The file system on this drive is damaged, or of a kind this computer cannot read.
    }
mount-failed =
    { $what ->
        [image] The disk image could not be opened.
       *[drive] The drive could not be opened.
    }
# $why is the drive service's or the system's reason, without its last full stop.
mount-failed-why =
    { $what ->
        [image] The disk image could not be opened: { $why }.
       *[drive] The drive could not be opened: { $why }.
    }
mount-image-empty = { $name } holds no file system that can be opened.
mount-image-locked = { $name } is encrypted. Open it in Explorer and type its passphrase there.
udisks-missing = UDisks2, which opens drives and disk images, is not installed. Install the udisks2 package, then try again.
gio-missing = gio, which opens phones, cameras and network places, is not installed. Install the { $package } package, then try again.
no-answer = No answer came, so the change may not have been made. Check it and try again.

## Ejecting a drive
# The balloon while a drive that is being removed is still written to: its title and its text.
writing-title = Writing to { $disk }
writing-body = Do not unplug it yet.
safe-title = Safe To Remove Hardware
safe-body = The '{ $disk }' device can now be safely removed from the system.
# The balloon after a disk image came off; its title is the image's file name.
image-body = The disk image is no longer mounted.
eject-not-removable = This drive cannot be removed safely.
eject-holds-system = This drive holds part of the system, so it cannot be removed safely.
eject-held = Part of this drive is in use as swap space or by an LVM or RAID volume, so it cannot be removed safely.
eject-not-stopped = Its volumes were unmounted, but the drive could not be stopped and may still be in use.
eject-not-stopped-late = Its volumes were unmounted, but the password prompt for stopping the drive was open too long. The drive may still be in use.
eject-not-stopped-unsure = Its volumes were unmounted, but no answer came about stopping the drive, so data may still be written to it. Do not unplug it. Eject it again in a while.
# The drive was pulled out while its last data was still being written.
eject-cut-short = The drive was removed while data was still being written to it. Files on it may be incomplete or damaged.
eject-late = The password prompt was open too long, so '{ $volume }' was not ejected. Try again.
eject-unsure = No answer came, so data may still be written to '{ $volume }'. Do not unplug it. Eject it again in a while.
# The same for a volume of a disk image, which is only read.
eject-image-unsure = No answer came, so '{ $volume }' may still be in use. Check it and try again.
# $count is how many programs are named: $last, after $rest.
eject-busy =
    { $count ->
        [0] '{ $volume }' is in use: a program is using a file on it. Close any program or window using it, and then try again.
        [1] '{ $volume }' is in use: { $last } is using a file on it. Close any program or window using it, and then try again.
       *[other] '{ $volume }' is in use: { $rest } and { $last } are using files on it. Close any program or window using it, and then try again.
    }
eject-denied = You do not have permission to eject '{ $volume }'.
eject-failed = '{ $volume }' could not be ejected.
already-unmounted-one = '{ $name }' was already unmounted.
# One of the volumes in $rest of already-unmounted-many, where commas separate them.
already-unmounted-name = '{ $name }'
already-unmounted-many = { $rest } and '{ $last }' were already unmounted.

## File search
# Rows of the Start menu and the launcher too, so about 50 characters. $fd is the name of fd's package.
search-no-tool = Install plocate or { $fd } to search for files.
search-no-index = Run sudo updatedb in a terminal to search for files.
search-left-out = Install { $fd } to search for files here.

## The proxy form
proxy-no-server = Type the address of at least one proxy server.
proxy-bad-ignore = The ignored hosts can't hold quotes, $ or \.
proxy-no-script = Type the address of the configuration script.
proxy-bad-script = The configuration script's address can't hold spaces, quotes, $ or \.
proxy-bare-script = The configuration script's address starts with http://, https:// or file://.
proxy-bad-address = The { $label } proxy's address can't hold spaces, quotes, $ or \.
proxy-bad-host = Type the { $label } proxy's address alone, like proxy.example.com. Its port goes into the Port box.
proxy-bad-port = Type the { $label } proxy's port, a number from 1 to 65535.

## Properties sheet
# The changes a box asks to confirm, after "You have chosen to make the following attribute
# changes:". $on is yes for a box that was checked.
attr-change-read-only = { $on ->
    [yes] set read-only
   *[no] unset read-only
}
attr-change-hidden = { $on ->
    [yes] hide
   *[no] unhide
}
attr-change-backup = { $on ->
    [yes] set archive
   *[no] unset archive
}
attr-change-index = { $on ->
    [yes] set index
   *[no] unset index
}
# After "Cannot change Reports: ", when several items in the folder kept what they had, $count of them,
# and $path is the first. $own is yes when the folder itself is the first; $count leaves it out.
attr-items-unchanged = { $own ->
    [yes] it and { $count ->
        [one] 1 item
       *[other] { $count } items
    } in it could not be changed: { $why }
   *[no] { $count ->
        [one] it and 1 item
       *[other] { $count } items
    } in it could not be changed, the first of them { $path }: { $why }
}
# Why "hide" with everything in a folder left the items of one folder as they were.
hidden-too-many = the folder has too many items to hide them one by one.
# After "Cannot change NAME: ". .hidden is the file that lists the folder's hidden items.
hidden-is-a-link = the folder's .hidden is a link
# Several of them on one line: $line holds the ones before $next.
attr-changes = { $line }, { $next }
# $type is the shared type's name.
props-all-of-type = All of type { $type }
props-multiple-types = Multiple Types
# $dir is the shared folder.
props-all-in = All in { $dir }
props-various-folders = Various Folders
# $ext is the upper-case file extension.
props-generic-type = { $ext } File
props-generic-file = File
# A zip's type, wherever a type is named: listings, Properties, Send To.
compressed-folder = Compressed (zipped) Folder
# The Opens with line of a file whose type no program opens.
props-no-program = No program chosen
# $files and $folders are ungrouped counts that pick the plural. $partial is "yes" when the folder was too big to count to the end.
props-contains =
    { $partial ->
        [yes] At least { $files } { $files ->
            [one] File
           *[other] Files
        }, { $folders } { $folders ->
            [one] Folder
           *[other] Folders
        }
       *[no] { $files } { $files ->
            [one] File
           *[other] Files
        }, { $folders } { $folders ->
            [one] Folder
           *[other] Folders
        }
    }
# A size line of a folder too big to count to the end: "At least 1.23 GB (1,320,000,000 bytes)".
props-size-at-least = At least { $size }

## A file's or folder's context menu, on the desktop and in Explorer
item-menu-open = &Open
item-menu-mount = Mo&unt
item-menu-play = &Play
# Adds the picked songs or videos to the playlist of the player their type opens in.
item-menu-add-to-playlist = Add to Play&list
# On a folder in Music, whose other rows hold the keys the two above have.
item-menu-play-songs = Play Son&gs
item-menu-add-songs-to-playlist = Add to Playl&ist
item-menu-open-in-new-tab = Open in New Ta&b
item-menu-open-in-new-window = Open in New &Window
item-menu-explore = E&xplore
item-menu-open-in-terminal = Open in Termina&l
item-menu-pin-to-places = Pin to Pl&aces
item-menu-unpin-from-places = Unpin from Pl&aces
item-menu-disk-usage = Disk &Usage
item-menu-sharing-and-security = S&haring and Security...
item-menu-run-as = Run &as...
item-menu-print = &Print
item-menu-edit = Ed&it
# Opens a shortcut's own file in Notepad.
item-menu-edit-text = Edit as Te&xt
item-menu-rotate-cw = Rot&ate Clockwise
item-menu-rotate-ccw = Rotate Counterc&lockwise
item-menu-sort-photos = Sort into &Folders by Date...
item-menu-set-as-background = Set as Desktop Bac&kground
item-menu-open-with = Open Wit&h
item-menu-extract-all = Extract A&ll...
item-menu-extract-here = E&xtract Here
# $folder is the folder an archive comes out into, "name/", or a word for several folders.
item-menu-extract-to = Extr&act to { $folder }
item-menu-add-password = Add a Pass&word...
item-menu-remove-password = Remove Pass&word...
item-menu-change-password = Chan&ge Password...
item-menu-add-to-start = Add to Start Men&u
item-menu-remove-from-start = Remove from Start Men&u
item-menu-compress-to = Compr&ess to '{ $archive }'
item-menu-send-to = Se&nd To
item-menu-eject = E&ject
item-menu-disconnect = D&isconnect
item-menu-cut = Cu&t
item-menu-copy = &Copy
item-menu-paste = &Paste
item-menu-copy-as-path = Cop&y as Path
item-menu-create-shortcut = Create &Shortcut
item-menu-delete = &Delete
item-menu-rename = Rena&me
item-menu-properties = P&roperties

## The Send To menu's own rows, beside compressed-folder and places-documents
send-to-desktop = Desktop (create shortcut)
send-to-mail = Mail Recipient

## The buttons that Quick Launch starts with
quicklaunch-browser = Launch Web Browser
quicklaunch-showdesktop = Show Desktop
quicklaunch-terminal = Terminal

## Files sent to a phone
# Who the balloon is from.
send-phone-app = Phone
# The balloon once KDE Connect has taken the files, and the one when it did not.
send-phone-title = Sending to { $name }
send-phone-failed-title = Could not send to { $name }
# $file is the name of the only file, or of the first.
send-phone-files = { $count ->
        [one] { $file }
       *[other] { $count } files
    }

## What Properties say of a hash pasted beside a file's own
# $algorithm is SHA-256 or MD5.
checksum-matches = Matches { $algorithm }
checksum-no-match = No match
checksum-not-a-hash = Not a SHA-256 or MD5 hash

## The Type a file view and Properties give an item
type-folder = File Folder
type-shortcut = Shortcut
# A link to a file or folder that is not there.
type-broken-shortcut = Broken Shortcut
# The Target type of such a link in its Properties.
type-target-gone = Not found
type-web-shortcut = Internet Shortcut

## The owner and permissions in an item's Properties
# An account by its full name, with its user name behind it: "Grandpa Joe (joe)".
rights-account = { $name } ({ $login })
# Beside "Owner:", when the item is the reader's own. $name may be a rights-account.
rights-you = { $name } (you)
# In place of a value, for several items.
rights-differ = Differs between the items
# One line each. $rights is one of the lower-case messages below. A $name too long for the line is
# cut at its end when it stands before $rights.
rights-owner = Owner: { $rights }
rights-group = Group { $name }: { $rights }
rights-user = User { $name }: { $rights }
rights-everyone-else = Everyone else: { $rights }
# After three entries of a longer list.
rights-more = { $count ->
        [one] and { $count } more entry
       *[other] and { $count } more entries
    }
rights-none = no access
rights-open = open
rights-open-change = open and change
rights-open-run = open and run
rights-open-change-run = open, change and run
rights-change = change, but not open
rights-run = run, but not open
rights-change-run = change and run, but not open
# For folders.
rights-folder-names = see item names
# Items of the folder, by a name the person has from elsewhere.
rights-folder-known = open items known by name
rights-folder-all = open, add and delete items
# Each may delete the items they own.
rights-folder-all-own = open, add, delete own items
rights-folder-unseen = add and delete, see no names
rights-folder-unseen-own = add, delete own, see no names
# The three rows of the group's choice and everyone else's. In a folder, "open" means list and enter,
# and "change" means add and delete items.
rights-choice-none = No access
rights-choice-open = Can open
rights-choice-change = Can open and change
# In front of the choices. A $name too long for the line is cut at its end.
rights-choice-group = Group { $name }:
# For several items of different groups.
rights-choice-groups = Their groups:
rights-choice-others = Everyone else:
# In place of the permissions, on a FAT drive or a share. Read-only can be set on most of them.
rights-not-told = This drive does not tell who has access.
# Why a change failed: the drive took it and kept what was there.
rights-drive = This drive keeps no permissions.
# Under the greyed choices.
rights-fixed-owner = Only the owner can change this.
rights-fixed-read-only = This drive is read-only.
# A program or folder that acts with its group's rights.
rights-fixed-set-group = Only someone in its group can change this.
# Only the group's choice is greyed: it would change what those people can do too. They are in the
# lines above it: "User anna: open".
rights-fixed-list = This item has rules for single people or groups.
# For several items, one of them a link.
rights-fixed-link = A link among them has no permissions of its own.
# Under "Also for everything inside" of the home folder or of a folder above it. "Do" stands for "get
# new rights". Four lines at most, rights-home-opens with it.
rights-home = Hidden items directly in your home folder get no new rights; only those in other folders do.
# After rights-home, once a choice that lets others open the folder is picked.
rights-home-opens = Others can then open Documents, Pictures and hidden items too, if only this folder kept them closed.
# After rights-home-opens, where new items would not get the choice by themselves. "The box" is "Also for
# everything inside". Six lines at most, all three together.
rights-home-new = With the box ticked, what is made later in the folders inside gets the same rights.
# Under the choices of a folder, three lines at most: what becomes of the files and folders made in it
# later. "The same rights" are the two choices above.
rights-new-passed = Files and folders made in it later get the same rights. Those moved or copied into it keep their own.
# Once a choice is picked that takes rights back.
rights-new-end = Files and folders made in it so far keep their rights, and the folders go on passing them on. The box above ends that for your own.
# The folder was opened some other way, and new items in it do not follow.
rights-new-not-yet = Files and folders made in it later do not get the same rights yet. Pick the choice again to pass it on.
# The folder shows fewer rights than it passes on, as a folder copied into a shared one does.
rights-new-more = Others can change files and folders made in it later. Pick the choice again to end that.
rights-new-drive = This drive cannot pass the choice on: others may not be able to change files made in it later.
# Someone set the rights of new items with another program.
rights-new-own-rules = This folder has rules of its own for new files and folders. A choice here leaves them as they are.
# Under the choices, when a folder above the item, such as a home folder, is closed. $folder is its name.
rights-closed = Folder '{ $folder }' above lets no one else in anyway.
# The same when that folder's group gets in, and it is not the item's group.
rights-closed-but-own = Folder '{ $folder }' above keeps all but its own group out.
# The same when that folder's group gets in, and it is the item's group too.
rights-closed-others = Folder '{ $folder }' above keeps everyone else out anyway.
# The same when that folder lets everyone in but its group.
rights-closed-group = Folder '{ $folder }' above keeps this group out anyway.
# After "Cannot change NAME: ", with no full stop: NAME was replaced while its Properties were open.
rights-another = another item has this name now

## The box after a change of who can open everything inside a folder
rights-kept-title = Some Items Keep Their Permissions
# $items is one line per item, its path, a colon and one of the reasons below, or a
# left-out-failed-many line over the names of those that share a reason.
rights-kept =
    { $count ->
        [one] 1 item was not changed, or only in part:
       *[other] { $count } items were not changed, or only in part:
    }

    { $items }
# The folder "snap" in the home folder.
rights-kept-programs = Programs keep their own data in it
rights-kept-linked-at-home = A link among the hidden items in your home folder leads to it
rights-kept-owner = Only its owner can change it
rights-kept-drive = It is on another drive
rights-kept-list = It has rules for single people or groups, which the group's choice would change
rights-kept-linked = It is also in another folder, and others can put files here
rights-kept-linked-maybe-hidden = It has a second name, which may be among the hidden items
rights-kept-set-group = You are not in its group, so it would lose its set-group right
rights-kept-new = It keeps rules of its own for new files and folders in it
rights-kept-moved = It was moved meanwhile
# The same box says this first, or this alone.
rights-spared = Hidden items directly in your home folder stay as they are; only those in other folders change.
