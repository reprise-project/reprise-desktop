# repriseapp's strings: the About boxes and Open With's Browse...

## A program's About box
about-version = Version { $version }
# build is the package's build id, kernel the running kernel's release.
about-version-build = Version { $version } (Build { $build } : { $kernel })
about-video = Video:  { $driver }
about-free-space = Free space on /:  { $size }
about-memory-label = Physical memory available to Reprise:

## A program's File menu: a file it opened or saved lately, n counting from 1
menu-recent-file = &{ $n } { $name }
# One of two files of the same name, with the name of the folder it is in
menu-recent-file-in = &{ $n } { $name } ({ $folder })

## A program's Help menu, ending in its About row
menu-help = &Help
menu-help-topics = &Help Topics

## About Reprise: the label of each group, then its lines
system-reprise = Reprise:
system-os = Operating system:
system-computer = Computer:
system-processor = Processor:
system-graphics = Graphics:
system-memory = Memory:
system-disk = Disk (/):
system-displays =
    { $count ->
        [one] Display:
       *[other] Displays:
    }
system-session = Session:
system-version-build = Version { $version } (build { $build })
# The installed Reprise is newer than the one this session started; version is the older one's.
system-version-running = Still running { $version } until you log off
system-interface = { $interface } interface
system-renderer = { $renderer } renderer
# software is the software rasteriser drawing on the CPU (llvmpipe, softpipe).
system-renderer-software = { $renderer } renderer (software: { $software })
system-kernel-arch = Linux { $kernel } ({ $arch })
system-kernel = Linux { $kernel }
system-memory-available = { $memory } available
system-disk-free = { $total } ({ $free } free)
system-user-login = { $user } ({ $login })
system-uptime = Up { $duration }
cpu-cores =
    { $count ->
        [one] { $count } core
       *[other] { $count } cores
    }
cpu-threads =
    { $count ->
        [one] { $count } thread
       *[other] { $count } threads
    }
cpu-speed = up to { NUMBER($ghz, minimumFractionDigits: 2, maximumFractionDigits: 2) } GHz
uptime-days =
    { $count ->
        [one] { $count } day
       *[other] { $count } days
    }
uptime-hours =
    { $count ->
        [one] { $count } hour
       *[other] { $count } hours
    }
uptime-minutes =
    { $count ->
        [one] { $count } minute
       *[other] { $count } minutes
    }
uptime-under-a-minute = less than a minute
# width and height are plain digits.
display-mode = { $width }x{ $height }
display-refresh = { $mode } at { $hz } Hz
display-scale = { $mode }, { $percent }%
display-named = { $mode } ({ $name })

## Sizes
size-kb = { NUMBER($kb) } KB
size-gb = { NUMBER($gb, minimumFractionDigits: 1, maximumFractionDigits: 1) } GB

## Scanning
# label is a scanner's maker and model, device the scanning service's name for it, shown when two scanners share a label.
scan-device-repeated = { $label } ({ $device })

## Printing
# In Print's Comment row, while the printers on this list can be used and others may still join it.
print-looking = Looking for printers on the network...
print-not-running = The printing service (CUPS) is not running. Install cups and enable cups.socket, then try again.
print-denied = The printing service did not let this account print.
# why is the printing service's own message.
print-refused = The printing service refused the document: { $why }
# status is a hexadecimal IPP status code, such as 0x0507.
print-status = The printing service refused the document (status { $status }).
print-http-status = The printing service answered with HTTP status { NUMBER($status, useGrouping: "false") }.
print-bad-reply = The printing service sent a reply Reprise cannot read.
print-broken = The connection to the printing service broke off.
print-timed-out = The printing service did not answer in time.
print-encrypted = This print server wants an encrypted connection, which Reprise does not have.
# why says what went wrong once the whole document was sent: print-broken, print-timed-out or print-bad-reply.
print-unanswered = { $why } The document may have been printed all the same. Look at the printer before you print it again.
# name is the printer as the Print dialog lists it.
print-unreachable = { $name } cannot be reached. Check that the printer is switched on and connected to the network.
print-not-ready = The printer did not get ready to print.
# why is the printing service's own message.
print-not-ready-why = The printer did not get ready to print: { $why }
# name is a printer queue's name.
print-name-taken = Another printer is already called { $name }.
# why is the system's own message, such as "No space left on device".
print-spool-failed = The document could not be written to disk to send: { $why }
# The file that was being sent.
print-unread = The file could not be read: { $why }
print-too-large = The document is larger than the printing service accepts.
# A printer on the network: name is its own name, host the computer it is on.
print-network-printer = { $name } on { $host }
# why is one of the print-* messages above.
print-failed = The document was not printed. { $why }
# The Print dialog's row that writes a PDF file in place of printing, and the title of the Save dialog it opens.
print-save-as-pdf = Save as PDF
# The Print dialog's Comment on that row for a document that needed a password; one short line.
print-pdf-no-password = The PDF will have no password
print-pdf-files = PDF Documents (*.pdf)
# why says it whole: "the drive is full.".
print-pdf-failed = The PDF was not written: { $why }
# The why of print-spool-failed and print-pdf-failed when the text's font cannot go into the PDF. font is the font's own name, such as DejaVuSansMono.
print-font-refused = its font { $font } cannot be put into a PDF. Choose another font and print it again.
print-pdf-no-dialog = The Save dialog could not be opened, so no PDF was written.
print-pdf-dialog-failed = The Save dialog closed unexpectedly, so no PDF was written.
# The name the Save dialog offers when the document printed is itself a PDF; name is its name without ".pdf".
print-pdf-printed-name = { $name } (printed)
print-pdf-saved-title = Document saved as PDF
# name is the document's title, file the PDF's name and folder where it was written.
print-pdf-saved = { $name } was saved as { $file } in { $folder }.
print-pdf-open = Open
print-pdf-show-in-folder = Show in Folder
# pages lists the page numbers as the Print dialog's Pages box takes them ("2, 5-7"); count is how many; more is how many of them pages leaves out.
print-pages-blank =
    { $count ->
        [one] The document was sent to the printer, but page { $pages } could not be drawn and prints blank.
       *[other] The document was sent to the printer, but pages { $more ->
            [0] { $pages }
           *[other] { $pages } and { $more } more
        } could not be drawn and print blank.
    }
# files lists the names of the pictures that did not read ("a.jpg, b.png"); count is how many; more is how many of them files leaves out.
print-files-left-out =
    { $count ->
        [one] { $files } could not be printed and was left out of the document.
       *[other] { $more ->
            [0] { $files }
           *[other] { $files } and { $more } more
        } could not be printed and were left out of the document.
    }
# As print-files-left-out, when none of the pictures read, so nothing was printed.
print-files-none =
    { $count ->
        [one] { $files } could not be printed.
       *[other] { $more ->
            [0] { $files }
           *[other] { $files } and { $more } more
        } could not be printed.
    }
# The title of the box over files that did not print; file is the first one's name.
print-files-failed =
    { $count ->
        [one] Could not print { $file }
       *[other] Could not print { $count } files
    }
print-refused-folder = { $file } is a folder, and only files print.
print-refused-not-file = { $file } is not a regular file, and only files print.
print-refused-unreadable = { $file } could not be read: { $why }
# The line under the refusals: what was printed all the same. file is the first one's name.
print-sent-anyway =
    { $count ->
        [one] { $file } was sent to { $printer }.
       *[other] The other { $count } files were sent to { $printer }.
    }

## Open With's Browse...: the file dialog for a program
browse-programs-title = Browse
browse-programs-programs = Programs
browse-programs-all-files = All Files

## The Open and Save dialogs: the title of the box that says why a file kept its name
file-dialog-rename = Rename
# A picked file or folder whose path has to be written down as text.
file-dialog-not-utf8 = '{ $path }' cannot be used here, as its name is not UTF-8. Rename it, then pick it again.

## A Details list's header menu, under its row per column
menu-header-size-column-to-fit = Size Column to &Fit
menu-header-size-all-columns-to-fit = Size &All Columns to Fit
menu-header-more = &More...

## A toolbar under a menu bar
# A button's tip: its menu row's name and key.
button-tip = { $name } ({ $key })

## Unlock Drive: the passphrase box of a locked drive
unlock-title = Unlock Drive
# name is the drive's name.
unlock-message = '{ $name }' is encrypted. Type its passphrase to unlock it.
unlock-label = &Passphrase:
# While what was typed is tried, a second or more.
unlock-checking = Checking...
unlock-wrong = The passphrase is not correct.
# Enter or OK came after keys the box dropped while it was not yet taking input; the field was cleared.

## A window's nav row under a Settings heading: its first crumb, which opens Settings
navrow-control-panel = Control Panel
# What a Control Panel window says of text typed into its address that names no page, heading or program.
navrow-not-found = Cannot find '{ $typed }'. Check the spelling and try again.

## Save As for a picture: Files of type, the quality row under it, and a failed encode
filter-png = PNG (*.png)
filter-jpeg = JPEG (*.jpg;*.jpeg;*.jpe)
filter-jxl = JPEG XL (*.jxl)
filter-bmp = Bitmap (*.bmp;*.dib)
quality-label = &Quality:
quality-best = Best (100)
quality-high = High (90)
quality-good = Good (75)
quality-small = Small (50)

## A picture's Resize group: By, the two sides with their unit, Maintain aspect ratio and the filter
resize-group = Resize
resize-by = By:
resize-by-percentage = &Percentage
resize-by-pixels = P&ixels
resize-horizontal = &Horizontal:
resize-vertical = &Vertical:
resize-percent = %
resize-pixels = pixels
resize-keep-ratio = &Maintain aspect ratio
resize-filter = &Filter:
resize-nearest = Nearest neighbor
resize-bilinear = Bilinear
resize-bicubic = Bicubic
resize-lanczos = Lanczos
resize-bad-size = Please enter a whole number from 1 to { $max }.

## The Font dialog: what OK refuses
font-not-listed = There is no font named { $font }. Pick one from the list.
font-size-range = Type a whole number of points from 1 to { NUMBER($max, useGrouping: "false") }.

## The Properties of another item were asked for while an open sheet has changes. name is the open sheet's item.
discard-changes = Discard the changes for { $name }?
discard = &Discard

## Why airplane mode, or one radio, could not be turned on or off
airplane-busy = Another airplane mode change is still running.
# A line for each radio that did not turn. $why is a sentence.
airplane-radio =
    { $radio ->
        [wlan] Wi-Fi: { $why }
        [wwan] Mobile broadband: { $why }
       *[bluetooth] Bluetooth: { $why }
    }

## Connecting to a server: the box that waits, the password box and its status line once OK is pressed
shares-login-title-connect-to-host = Connect to { $host }
shares-connecting-to-host = Connecting to { $host }...
shares-connect-answered-connecting = Connecting...
# Why connecting failed; one short line each.
shares-problem-no-gio = Connecting to this kind of server needs gvfs and its backend for it, which are not installed.
shares-problem-unknown-host = Can't find the server '{ $host }'. Check the name and the network.
shares-problem-unclear = Can't connect to '{ $host }'. Check the address and the network.
shares-problem-refused = '{ $host }' refused the connection.
shares-problem-denied = '{ $host }' turned down the user name or password.
shares-problem-no-answer = '{ $host }' did not answer. Check the network.
shares-problem-no-folder = Connected, but the share has no folder. Is gvfsd-fuse running?
# $detail is the file system's own error text
shares-problem-other = Can't connect to '{ $host }' ({ $detail }).
