# Document Viewer. An & marks the next letter as the access key.

name = Document Viewer
# The main window's title.
window-title = { $name } - Document Viewer

## The menu bar
menu-file = &File
menu-open = &Open...
menu-page-setup = Page Set&up...
menu-print-preview = Print Pre&view...
menu-print = &Print...
menu-exit = E&xit
menu-edit = &Edit
menu-copy = &Copy
menu-select-all = Select &All
menu-find = &Find...
menu-find-next = Find &Next
menu-view = &View
menu-thumbnails = &Thumbnails
menu-bookmarks = &Bookmarks
menu-previous = &Previous Page
menu-next = &Next Page
menu-first = &First Page
menu-last = &Last Page
menu-go-to = &Go to Page
menu-zoom-in = Zoom &In
menu-zoom-out = Zoom &Out
menu-actual-size = &Actual Size
menu-fit-page = Fit Pag&e
menu-fit-width = Fit &Width
# A check row: the pages show two to a row.
menu-two-pages = Two-Page &View
menu-rotate-left = &Rotate Left
menu-rotate-right = Rotate Rig&ht
menu-full-screen = F&ull Screen
menu-status-bar = &Status Bar
menu-about = &About Document Viewer

## The command bar
command-file = File
command-print = Print
command-previous = Previous
command-next = Next
command-zoom = Zoom
command-view = View
# A check row in the File command's menu: the menu bar stays shown.
command-menu-bar = &Menu Bar

## The toolbar
button-sidebar = Sidebar
# Right of the page number field: how many pages there are, plain digits.
page-count = of { $count }
# The toolbar's page number field to a screen reader.
page-field = Page

## The sidebar
side-thumbnails = Thumbnails
side-bookmarks = Bookmarks

## Edit > Copy
# size is in megabytes; lost is how many pages before the cut could not be read and were left out.
copy-cut =
    { $lost ->
        [0] The selection holds too much text to copy. Only its first { $size } MB was copied.
        [one] The selection holds too much text to copy. Only its first { $size } MB was copied, and the text of one page in it could not be read and was left out.
       *[other] The selection holds too much text to copy. Only its first { $size } MB was copied, and the text of { $lost } pages in it could not be read and was left out.
    }
copy-lost =
    { $count ->
        [one] The text of one page could not be read and was left out of the copy.
       *[other] The text of { $count } pages could not be read and was left out of the copy.
    }

## Find

# A Find Next found no match but passed over pages whose text could not be read.
find-not-found-lost =
    { $count ->
        [one] Cannot find "{ $text }". The text of one page could not be read and was not searched.
       *[other] Cannot find "{ $text }". The text of { $count } pages could not be read and was not searched.
    }

## The Open dialog
title-open = Open
open-button = &Open
# A filter keeps its pattern in brackets: the file dialog matches names against it.
filter-pdf = PDF Documents (*.pdf)

## The password box of a protected document
password-title = Password Needed
password-label = &Password:

## Help > About
title-about = About Document Viewer

## The page area and the status bar
opening = Opening { $name }...
searching = Searching page { $page } of { $count }... Esc stops it.
copying = Copying the text of page { $page } of { $count }...
no-document = No document is open.
# Enter is the key; a click on the page asks too.
protected = This document is protected by a password. Press Enter to type it.
unsupported = This document is protected in a way that Document Viewer can't open.
unreadable = Document Viewer can't open this file. It isn't a PDF, or it's damaged.
not-a-file = Document Viewer opens files, not folders or devices.
# size is in gigabytes.
too-large = This file is larger than { $size } GB, the most Document Viewer opens.
# why has no full stop, as in "Access is denied".
unread = Document Viewer can't read this file: { $why }.
lost = Document Viewer couldn't read this file.
page-failed = This page couldn't be shown.
# A page's name to a screen reader; plain digits.
page-name = Page { $number }
zoom = { $percent }%
