# Image Viewer. An & marks the next letter as the access key.

name = Image Viewer
# The main window's title.
window-title = { $name } - Image Viewer

## The menu bar
menu-file = &File
menu-open = &Open...
menu-save-as = Save &As...
menu-edit-picture = &Edit
menu-show-in-folder = Show in &Folder
menu-set-background = Set as Desktop &Background
# Dim after the row above, greyed for a picture of a type the desktop does not show.
menu-set-background-other-type = Save as PNG or JPEG first
menu-page-setup = Page Set&up...
menu-print-preview = Print Pre&view...
menu-print = &Print...
menu-exit = E&xit
menu-edit = &Edit
menu-copy = &Copy
menu-delete = &Delete
menu-view = &View
menu-previous = &Previous Picture
menu-next = &Next Picture
menu-first = &First Picture
menu-last = &Last Picture
menu-zoom-in = Zoom &In
menu-zoom-out = Zoom &Out
menu-fit = Fit to &Window
menu-actual-size = &Actual Size
menu-full-screen = F&ull Screen
menu-slide-show = &Slide Show
menu-status-bar = Status &Bar
menu-image = &Image
menu-rotate-cw = Rotate &Clockwise
menu-rotate-ccw = Rotate C&ounterclockwise
menu-flip-horizontal = Flip &Horizontal
menu-flip-vertical = Flip &Vertical
menu-resize = Re&size...
menu-crop = Cro&p
menu-about = &About Image Viewer

## The menu a right-click opens during a slide show
# One row, worded for what it does: plays a paused show, pauses a playing one.
slides-play = &Play
slides-pause = &Pause
slides-next = &Next
slides-back = &Back
# Check rows: the pictures come in a random order; the show starts over after the last one.
slides-shuffle = S&huffle
slides-loop = &Loop
# A check row: each picture's Title, as typed in its Properties, shows over it.
slides-titles = &Titles
# How long each picture shows: 30, 10, 6, 3 or 1.5 seconds.
slides-slowest = Sl&owest (30 seconds)
slides-slower = Slo&wer (10 seconds)
slides-slow = &Slow (6 seconds)
slides-medium = &Medium (3 seconds)
slides-fast = &Fast (1.5 seconds)
slides-exit = E&xit Slide Show

## The command bar
command-file = File
command-print = Print
command-edit = Edit
# A check row in the File command's menu: the menu bar stays shown.
command-menu-bar = &Menu Bar

## The Open dialog
title-open = Open
open-button = &Open
# A filter keeps its pattern in brackets: the file dialog matches names against it.
filter-pictures = All Pictures ({ $globs })
filter-all = All Files (*.*)

## Save As
title-save-as = Save As
save-button = &Save
replace = { $path } already exists.
    Do you want to replace it?
# Save As onto the picture it was opened on, saying what is lost: $why by coding it again, $lost and
# $text of what the file says about the picture. $text is a title, keywords and the like that
# programs keep in the file.
replace-shown =
    { $name } is the picture shown. { $why ->
        [animated] Saving over it keeps only the frame shown.
        [jpeg] Saving it again as a JPEG lowers its quality.
        [white] Saving over it as a BMP draws its transparency on white.
       *[other] Saving over it keeps 8 bits a channel and drops details such as its print size.
    }{ $lost ->
        [profile] { " " }Its color profile is dropped.
        [exif] { " " }Its Exif is dropped.
        [both] { " " }Its color profile and its Exif are dropped.
       *[none] { "" }
    }{ $text ->
        [comment] { " " }Its comment is dropped.
        [part] { " " }Some of its text is dropped.
        [all] { " " }Its text, such as a title or keywords, is dropped.
       *[none] { "" }
    }
    Do you want to replace it?

## Image > Resize, before its Save As
title-resize = Resize
# Resize's error when the save needs more memory than it may use: "filter" when Nearest
# Neighbor would fit, else "size".
resize-too-large =
    { $fix ->
        [filter] The picture is too large to resize with this filter.
       *[size] The picture is too large to resize to this size.
    }

## Image > Crop, before its Save As
# The bar over the picture while the frame is on it: opens Save As for what the frame holds.
crop-button = Cro&p...
# In front of the shapes the frame can keep, each lying or standing: any, 1:1, 3:2, 4:3, 4:5 and 16:9.
crop-shape = Shape:
crop-free = F&ree
crop-square = S&quare
crop-three-two = &3:2
crop-four-three = &4:3
crop-four-five = 4:&5
crop-sixteen-nine = &16:9
# In the status bar while the frame is on the picture. $enter and $escape are key names.
crop-hint = Drag on the picture to frame what to keep. { $enter } crops, { $escape } leaves.
# Over the replace question when the cropped picture goes over the file it came from.
crop-over = The file keeps only what the frame holds. The rest of the picture is lost.
# Save As's error when the picture's file changed after the frame was put on it.
crop-changed = { $name } changed after it was opened. Cancel and crop it again.
# Save As's error when the picture's file cannot be read any more.
crop-unreadable = { $name } can no longer be read, so nothing was saved. Its date and camera would be lost.

## Help > About
title-about = About Image Viewer

## The picture area and the status bar
no-picture = No picture is open.
cannot-open = This picture cannot be shown.
not-found = This file cannot be found. It may have been moved or deleted.
too-large = This picture is too large to show.
# An iPhone's picture with libde265, its optional decoder, missing.
no-heic-decoder = To show HEIC pictures, install the libde265 package (libde265-0 on Debian and Ubuntu).
# The shown picture's place in its folder; both are plain digits.
position = { $at } of { $count }
# Width and height in pixels, plain digits.
dimensions = { $width } x { $height }
zoom = { $percent }%
# The status bar's first panel: the file's name and the Title typed in its Properties.
titled = { $name } - { $title }
# In the status bar while a picture is written.
saving = Saving the picture...
# Delete or Copy was pressed before the next picture opened, so nothing was done.
still-opening = The picture is still opening. Try again when it shows.
# In the status bar when the next picture was opened so soon after Delete that Delete did nothing.
delete-left = { $name } was not deleted, as another picture was opened right after.
# In the status bar after a crop or a resized copy was saved under another name.
saved-as = Saved as { $name }.
# In the status bar after a rotate that turned the view and left the file as it is.
turned-on-screen =
    { $why ->
        [exif] This JPEG's Exif cannot be read.
        [exif-full] This JPEG's Exif has no room for its orientation.
        [exif-conflict] This JPEG's Exif blocks cannot be made to agree.
        [read-only] The file is read-only.
        [copy] This copy turns on screen only.
        [over] Leaving the picture asks to save the turn.
       *[type] Only a JPEG turns in its file.
    }

## Message boxes
# Why Image Viewer holds off a log off, beside its window's title in the list of programs that must close.
logout-turned = The picture is turned on screen only and not saved
logout-saving = The picture is still being saved
logout-save-unread = A message about saving the picture has not been read
# Before leaving a picture turned on screen only. Yes opens Save As, No goes on without the turn.
save-turn = { $name } is turned on screen only. Do you want to save the turned picture?
# Before leaving a PNG turned on screen only that a save over its file keeps whole. Yes saves it
# turned over its file.
save-turn-over = Do you want to save the turned picture to { $name }?
# Before leaving a PNG turned on screen only that a save over its file would lose part of: this
# line, a turn-loss line for each part, then save-turn-copy. Yes opens Save As.
save-turn-loses = { $name } is turned on screen only. Saving it turned over its file would lose part of it:
# One line of the list under save-turn-loses.
turn-loss =
    { $what ->
        [deep] Its 16 bits a channel would drop to 8.
        [profile] Its color profile would be dropped.
        [exif] Its Exif would be dropped.
        [details] Details such as text would be dropped.
       *[animated] Only the frame shown would be kept.
    }
save-turn-copy = Do you want to save the turned picture under a name you choose?
# Why a turned PNG was not saved over its file, after "Cannot save { $name }:".
turn-not-whole = Coding it again would change its pixels.
turn-unreadable = The file could not be read again.
delete-failed = Cannot delete { $name }: { $error }
save-failed = Cannot save { $name }: { $error }
# After Save As wrote a JPEG XL whose encoder refused the picture's color profile.
saved-without-profile = { $name } was saved without its color profile, which the JPEG XL encoder cannot read. Its colors may look different.
# After a save under a new name of a picture whose Exif is broken.
saved-without-exif = { $name } was saved without its Exif, such as the date taken and the camera, which cannot be read.
# Another program changed the file after it opened, so a rotate or flip wrote nothing.
file-changed = { $name } changed after it was opened, so it was not turned. It now shows as it is.
# Save As's error when the picture's file changed after it opened and no longer decodes.
changed-unreadable = { $name } changed after it was opened and can no longer be read.
# Save As's error when the picture would go over its own file, which another program changed after it
# opened. Also over Save As when a turned picture could not be saved to its file for that.
over-changed = { $name } changed after it was opened, so it was not replaced. Save under another name.
# Save As's error when the picture would go over its own file, which cannot be read any more.
over-unreadable = { $name } can no longer be read, so it was not replaced. Save under another name.
no-recycle-bin = Cannot find the Recycle Bin.
# Delete or Shift+Delete found another file under the picture's name, so nothing was deleted. "turned"
# is a picture turned on screen only; at "left" another picture is open by now.
delete-changed =
    { $shown ->
        [turned] { $name } changed on the disk after it was opened, so it was not deleted. The turned picture stays on screen. To keep it, save it under another name with Save As. To see the new picture, open the file again.
        [left] { $name } changed on the disk after it was opened, so it was not deleted.
       *[again] { $name } changed on the disk after it was opened, so it was not deleted. It now shows as it is.
    }
# Set as Desktop Background on two or more screens; "this screen" is the one the viewer's window is on.
background-which-screens = Do you want this picture as the background of every screen, or only of this screen?
background-all-screens = &All Screens
background-this-screen = &This Screen
background-failed =
    The picture could not be set as the desktop background.

    { $error }
