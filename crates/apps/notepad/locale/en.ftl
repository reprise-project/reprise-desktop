# Notepad. An & marks the next letter as the access key.

name = Notepad
untitled = Untitled
# The main window's title.
window-title = { $name } - Notepad
# The title of a file over the open limit, shown a page at a time and never edited.
window-title-read-only = { $name } (Read-only) - Notepad
# What a screen reader calls the text area.
edit-name = Text editor
# The status bar; line and column are plain digits.
status-position = Ln { $line }, Col { $column }
# The line ends a save writes; $end is crlf, cr or lf.
status-line-end =
    { $end ->
        [crlf] CRLF
        [cr] CR
       *[lf] LF
    }

## The menu bar
menu-file = &File
menu-new = &New
menu-open = &Open...
menu-save = &Save
menu-save-as = Save &As...
menu-page-setup = Page Set&up...
menu-print-preview = Print Pre&view...
menu-print = &Print...
menu-exit = E&xit
menu-edit = &Edit
menu-undo = &Undo
menu-redo = R&edo
menu-cut = Cu&t
menu-copy = &Copy
menu-paste = &Paste
menu-delete = De&lete
menu-find = &Find...
menu-find-next = Find &Next
menu-find-previous = Find Pre&vious
menu-replace = &Replace...
menu-go-to = &Go To...
menu-select-all = Select &All
menu-time-date = Time/&Date
menu-format = F&ormat
menu-word-wrap = &Word Wrap
menu-font = &Font...
# Opens a menu of the encodings read-again-heading heads; a pick reads the file again.
menu-read-again = &Read Again As
menu-view = &View
menu-zoom = &Zoom
menu-zoom-in = Zoom &In
menu-zoom-out = Zoom &Out
menu-zoom-reset = &Restore Default Zoom
menu-status-bar = &Status Bar
menu-about = &About Notepad

## Dialog titles and fields
title-go-to = Go To Line
title-replace = Replace
title-about = About Notepad
title-open = Open
go-to-line-number = &Line Number:
go-to-past-end = The line number is beyond the total number of lines.
# After Replace All: how many places in the text it changed.
replaced =
    { $count ->
        [one] { $count } occurrence was replaced.
       *[other] { $count } occurrences were replaced.
    }
go-to-not-a-line = Type a line number of 1 or more.
encoding-label = &Encoding:
# Open's first Encoding row: the file's BOM, else whether it is valid UTF-8, else the system's
# language picks the encoding.
encoding-auto = Auto-Detect
# The heading over the encodings the status bar's encoding opens: a pick reads the file again.
read-again-heading = Read the file again as
# An encoding's name in the Encoding rows and the status bar.
encoding-name =
    { $encoding ->
        [utf-8-bom] UTF-8 with BOM
        [utf-16-le] UTF-16 LE
        [utf-16-be] UTF-16 BE
        [cp1252] Western (CP1252)
        [cp1250] Central European (CP1250)
        [iso-8859-2] Central European (ISO 8859-2)
       *[utf-8] UTF-8
    }
# A filter keeps its pattern in brackets: the file dialog matches names against it.
filter-text = Text Documents (*.txt)

## Message boxes
# Why Notepad holds off a log off, beside its window's title in the list of programs that must close.
logout-unsaved = The text has unsaved changes
# The same, where the file's folder or the first words tell the text from another. $kept is "yes" when
# Notepad has the text in its recovery file, and offers it again at its next start.
logout-in-folder = { $kept ->
        [yes] Kept: changes in { $folder }
       *[no] Not saved: changes in { $folder }
    }
logout-words = { $kept ->
        [yes] Kept: "{ $words }"
       *[no] Not saved: "{ $words }"
    }
# While the question of recovered is open; $name as there.
logout-recovered = Kept: { $name }
# A button beside Yes and No of changed-on-disk: saves nothing and opens the file as it is now in a
# second window.
show-other-text = &Show Other Text
save-failed =
    Cannot create the { $path } file.
    Make sure that the path and file name are correct.
# $why says it whole: "you do not have permission to save in /srv.", "the drive is full.".
save-failed-why = { $name } was not saved: { $why }
# Save As named the file Notepad keeps the recovered text in: nothing was written or removed.
saveas-recovery-file =
    { $path } holds this unsaved text until it is saved to another file.
    Choose another name.
undecodable =
    { $path } is not a { $encoding ->
        [utf-16] UTF-16
       *[utf-8] UTF-8
    } text file.
    Do you want to open a copy with the unreadable characters replaced?
cannot-hold =
    { $name } has characters that { $encoding ->
        [cp1250] Central European (CP1250)
        [iso-8859-2] Central European (ISO 8859-2)
       *[cp1252] Western (CP1252)
    } cannot hold.
    Do you want to save it as UTF-8 instead?
not-saved = { $name } was not saved.
# After a change of the font, a view or the page setup. $file is the settings file's path, $why one of
# io-why's reasons, such as "Access is denied".
settings-not-saved = Notepad cannot save its settings in { $file }: { $why }. They hold until this window closes.
# $name is the document's name, or recovered-untitled. The counter's no-break spaces keep it on one line.
recovered =
    { $count ->
        [one] The unsaved text of { $name } was recovered.
       *[other] The unsaved text of { $name } was recovered ({ $index }{"\u00A0"}of{"\u00A0"}{ $count }).
    }
    Do you want to open it?
recovered-untitled = Untitled ("{ $line }")
# Another Notepad opened or removed the recovery file first; $name, here and below, names the text as the recovery prompt does.
recovered-gone = The unsaved text of { $name } is no longer kept: another Notepad window recovered or removed it.
# A path given to open as recovered text that is not one of Notepad's recovery files.
recovered-refused = Notepad recovers only the text it kept itself, and { $path } is not such a file.
recovered-undecodable =
    The unsaved text of { $name } is not { $encoding ->
        [utf-16] UTF-16
       *[utf-8] UTF-8
    } text.
    Do you want to open a copy with the unreadable characters replaced?
recovered-unread =
    Notepad cannot read the unsaved text of { $name }: { $error }
    Notepad offers it again at its next start.
# A declined recovery file's name in the Recycle Bin; $name is the document's name, an Untitled one's with the date.
recycled-name = { $name } (recovered)
# No on the recovery prompt, and the Recycle Bin refused the file; $name as in recovered.
recycle-failed = The unsaved text of { $name } could not go to the Recycle Bin: { $error }. Notepad keeps it and offers it again at the next start.
# OK opens Save As on the file's name.
read-only =
    { $name } is read-only.
    Click OK to save your changes under another name or in another folder.
# The same for a file on a read-only drive.
read-only-drive =
    The drive { $name } is on is read-only.
    Click OK to save your changes on another drive.
update-archive =
    { $name } came out of the compressed folder { $archive }.
    Do you want to update { $archive } with your changes?
# OK opens Save As on the file's name.
locked-archive =
    { $name } came out of the password-protected compressed folder { $archive }, which cannot be updated.
    Click OK to save your changes under another name or in another folder.
# OK opens Save As on the file's name; a save a moment later asks to update the folder.
archive-still-reading =
    { $name } came out of the compressed folder { $archive }, which Reprise is still reading.
    Try saving again in a moment, or click OK to save your changes under another name or in another folder.
# Yes shows an empty document under the name; the file is made by its first save.
open-make-new = { $name } is not there. Make a new file?
# The file of the document shown, deleted meanwhile and opened again.
open-not-found =
    { $path }
    File not found.
    Please verify the correct file name was given.
# The $error of open-failed for a file whose folder is missing too.
open-folder-away = Its folder is not there. Its drive may be locked or unplugged.
# A file whose size says it is within the limit but which reads past it, so it cannot be shown a page at a time.
open-too-large =
    The file { $path } is too large for Notepad, which opens files up to { $limit }.
    Use another editor to edit the file.
open-not-a-file =
    Cannot open { $path }.
    It is not a file.
open-denied =
    Cannot open { $path }.
    Access is denied.
# error is the system's own message.
draw-failed =
    Notepad cannot draw its window: { $error }.
    Close some programs and try again.
# error is the system's own message.
open-failed =
    Cannot open { $path }.
    { $error }
# The $error of open-failed and paged-read-failed when the job that read the file ended early.
read-stopped = Notepad could not finish reading it
# A file shown a page at a time grew, or changed, shrank, or was replaced or removed, after it opened.
paged-changed =
    { $how ->
        [grown] { $name } has grown on disk since Notepad opened it. Text added since is not shown.
       *[other] { $name } has changed on disk since Notepad opened it, so pages may not match it any more.
    }
    Open it again to read it as it is now.
# The box of an open whose read has not answered yet; its one button is Cancel.
opening = Opening { $name }...
# The box of a save whose file has not answered yet; its one button is Cancel.
saving = Saving { $name }...
# What the box of a long read of a file shown a page at a time says it does, above how far it got.
paged-counting = Counting the lines of { $name }...
paged-reading = Reading { $name }...
paged-searching = Searching { $name } for "{ $query }"...
paged-copying = Copying { $name } to { $path }...
# $doing is one of the four above; percent is plain digits.
paged-walk =
    { $doing }
    { $percent }% done.
# A read of a file shown a page at a time, cancelled a while ago, has not returned.
paged-stuck = Notepad cannot stop reading { $name }: the disk it is on does not respond. You can still close Notepad.
# Save As of a file shown a page at a time, which shrank since it opened: nothing was written.
paged-copy-shrank = { $name } has shrunk on disk since Notepad opened it, so it was not copied to { $path }.
# Save As wrote the copy, but it cannot be opened, so the window goes on showing the original.
paged-follow-failed =
    { $name } was copied to { $path }, but Notepad cannot open the copy and goes on showing { $name }.
    { $error }
# error is a sentence: "The location is not responding."
paged-read-failed =
    Notepad cannot read { $name }.
    { $error }
