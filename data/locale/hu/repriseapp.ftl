# repriseapp's strings: the About boxes and Open With's Browse...

## A program's About box
about-version = Verzió: { $version }
# build is the package's build id, kernel the running kernel's release.
about-version-build = Verzió: { $version } (build: { $build } : { $kernel })
about-video = Videokártya:  { $driver }
about-free-space = Szabad hely (/):  { $size }
about-memory-label = A Reprise által használható fizikai memória:

## A program's File menu: a file it opened or saved lately, n counting from 1
menu-recent-file = &{ $n } { $name }
# One of two files of the same name, with the name of the folder it is in
menu-recent-file-in = &{ $n } { $name } ({ $folder })

## A program's Help menu, ending in its About row
menu-help = Sú&gó
menu-help-topics = &Súgótémakörök

## About Reprise: the label of each group, then its lines
system-reprise = Reprise:
system-os = Operációs rendszer:
system-computer = Számítógép:
system-processor = Processzor:
system-graphics = Videokártya:
system-memory = Memória:
system-disk = Lemez (/):
system-displays = { $count ->
        [one] Kijelző:
       *[other] Kijelzők:
    }
system-session = Munkamenet:
system-version-build = Verzió: { $version } (build: { $build })
# The installed Reprise is newer than the one this session started; version is the older one's.
system-version-running = Kijelentkezésig még ez fut: { $version }
system-interface = { $interface } felület
system-renderer = { $renderer } megjelenítő
# software is the software rasteriser drawing on the CPU (llvmpipe, softpipe).
system-renderer-software = { $renderer } megjelenítő (szoftveres: { $software })
system-kernel-arch = Linux { $kernel } ({ $arch })
system-kernel = Linux { $kernel }
system-memory-available = { $memory } használható
system-disk-free = { $total } ({ $free } szabad)
system-user-login = { $user } ({ $login })
system-uptime = Üzemidő: { $duration }
cpu-cores = { $count } mag
cpu-threads = { $count } szál
cpu-speed = legfeljebb { NUMBER($ghz, minimumFractionDigits: 2, maximumFractionDigits: 2) } GHz
uptime-days = { $count } nap
uptime-hours = { $count } óra
uptime-minutes = { $count } perc
uptime-under-a-minute = kevesebb mint egy perc
# width and height are plain digits.
display-mode = { $width }x{ $height }
display-refresh = { $mode }, { $hz } Hz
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
print-looking = Nyomtatók keresése a hálózaton...
print-not-running = A nyomtatási szolgáltatás (CUPS) nem fut. Telepítse a cups csomagot, engedélyezze a cups.socket egységet, majd próbálja újra.
print-denied = A nyomtatási szolgáltatás nem engedte nyomtatni ezt a fiókot.
# why is the printing service's own message.
print-refused = A nyomtatási szolgáltatás elutasította a dokumentumot: { $why }
# status is a hexadecimal IPP status code, such as 0x0507.
print-status = A nyomtatási szolgáltatás elutasította a dokumentumot (állapotkód: { $status }).
print-http-status = A nyomtatási szolgáltatás ezzel a HTTP-állapotkóddal válaszolt: { NUMBER($status, useGrouping: "false") }.
print-bad-reply = A nyomtatási szolgáltatás olyan választ küldött, amelyet a Reprise nem tud értelmezni.
print-broken = A nyomtatási szolgáltatással megszakadt a kapcsolat.
print-timed-out = A nyomtatási szolgáltatás nem válaszolt időben.
print-encrypted = Ez a nyomtatókiszolgáló titkosított kapcsolatot kér, a Reprise erre nem képes.
# why says what went wrong once the whole document was sent: print-broken, print-timed-out or print-bad-reply.
print-unanswered = { $why } Lehet, hogy a dokumentum így is kinyomtatódott. Mielőtt újra nyomtatja, nézze meg a nyomtatót.
# name is the printer as the Print dialog lists it.
print-unreachable = Ez a nyomtató nem érhető el: { $name }. Ellenőrizze, hogy be van-e kapcsolva, és csatlakozik-e a hálózathoz.
print-not-ready = A nyomtató nem áll készen a nyomtatásra.
# why is the printing service's own message.
print-not-ready-why = A nyomtató nem áll készen a nyomtatásra: { $why }
# name is a printer queue's name.
print-name-taken = Már van ilyen nevű nyomtató: { $name }
# why is the system's own message, such as "No space left on device".
print-spool-failed = A dokumentumot a küldéshez nem sikerült lemezre írni: { $why }
# The file that was being sent.
print-unread = A fájlt nem sikerült beolvasni: { $why }
print-too-large = A dokumentum nagyobb annál, mint amit a nyomtatási szolgáltatás elfogad.
# A printer on the network: name is its own name, host the computer it is on.
print-network-printer = { $name } itt: { $host }
# why is one of the print-* messages above.
print-failed = A dokumentum nyomtatása nem sikerült. { $why }
# The Print dialog's row that writes a PDF file in place of printing, and the title of the Save dialog it opens.
print-save-as-pdf = Mentés PDF-ként
# The Print dialog's Comment on that row for a document that needed a password; one short line.
print-pdf-no-password = A PDF-nek nem lesz jelszava
print-pdf-files = PDF-dokumentumok (*.pdf)
# why says it whole: "the drive is full.".
print-pdf-failed = A PDF nem készült el: { $why }
# The why of print-spool-failed and print-pdf-failed when the text's font cannot go into the PDF. font is the font's own name, such as DejaVuSansMono.
print-font-refused = a betűtípusa ({ $font }) nem ágyazható be a PDF-be. Válasszon másik betűtípust, és nyomtassa újra.
print-pdf-no-dialog = A Mentés ablakot nem sikerült megnyitni, ezért nem készült PDF.
print-pdf-dialog-failed = A Mentés ablak váratlanul bezárult, ezért nem készült PDF.
# The name the Save dialog offers when the document printed is itself a PDF; name is its name without ".pdf".
print-pdf-printed-name = { $name } (nyomtatott)
print-pdf-saved-title = Dokumentum mentve PDF-ként
# name is the document's title, file the PDF's name and folder where it was written.
print-pdf-saved = { $name } mentve ide: { $folder }, ezen a néven: { $file }
print-pdf-open = Megnyitás
print-pdf-show-in-folder = Megjelenítés a mappában
# pages lists the page numbers as the Print dialog's Pages box takes them ("2, 5-7"); count is how many; more is how many of them pages leaves out.
print-pages-blank =
    { $count ->
        [one] A dokumentum a nyomtatóra került, de ezt az oldalt nem sikerült kirajzolni, ezért üres lesz: { $pages }
       *[other] A dokumentum a nyomtatóra került, de ezeket az oldalakat nem sikerült kirajzolni, ezért üresek lesznek: { $more ->
            [0] { $pages }
           *[other] { $pages } és még { $more }
        }
    }
# files lists the names of the pictures that did not read ("a.jpg, b.png"); count is how many; more is how many of them files leaves out.
print-files-left-out =
    { $count ->
        [one] Ezt a képet nem sikerült kinyomtatni, ezért kimaradt a dokumentumból: { $files }
       *[other] Ezeket a képeket nem sikerült kinyomtatni, ezért kimaradtak a dokumentumból: { $more ->
            [0] { $files }
           *[other] { $files } és még { $more }
        }
    }
# As print-files-left-out, when none of the pictures read, so nothing was printed.
print-files-none =
    { $count ->
        [one] Nem sikerült kinyomtatni: { $files }
       *[other] Nem sikerült kinyomtatni: { $more ->
            [0] { $files }
           *[other] { $files } és még { $more }
        }
    }
# The title of the box over files that did not print; file is the first one's name.
print-files-failed =
    { $count ->
        [one] Nem sikerült kinyomtatni: { $file }
       *[other] { $count } fájlt nem sikerült kinyomtatni
    }
print-refused-folder = { $file } mappa, és csak fájlok nyomtathatók.
print-refused-not-file = { $file } nem szokványos fájl, és csak fájlok nyomtathatók.
print-refused-unreadable = { $file } beolvasása nem sikerült: { $why }
# The line under the refusals: what was printed all the same. file is the first one's name.
print-sent-anyway =
    { $count ->
        [one] Nyomtatóra küldve ({ $printer }): { $file }
       *[other] A többi { $count } fájl a nyomtatóra került ({ $printer }).
    }

## Open With's Browse...: the file dialog for a program
browse-programs-title = Tallózás
browse-programs-programs = Programok
browse-programs-all-files = Minden fájl

## The Open and Save dialogs: the title of the box that says why a file kept its name
file-dialog-rename = Átnevezés
# A picked file or folder whose path has to be written down as text.
file-dialog-not-utf8 = „{ $path }” itt nem használható, mert a neve nem UTF-8 kódolású. Nevezze át, majd válassza ki újra.

## A Details list's header menu, under its row per column
menu-header-size-column-to-fit = Oszlop &igazítása a tartalomhoz
menu-header-size-all-columns-to-fit = &Minden oszlop igazítása a tartalomhoz
menu-header-more = &Továbbiak...

## A toolbar under a menu bar
# A button's tip: its menu row's name and key.
button-tip = { $name } ({ $key })

## Unlock Drive: the passphrase box of a locked drive
unlock-title = Meghajtó feloldása
# name is the drive's name.
unlock-message = „{ $name }” titkosítva van. A feloldásához írja be a jelszavát.
unlock-label = &Jelszó:
# While what was typed is tried, a second or more.
unlock-checking = Ellenőrzés...
unlock-wrong = Helytelen jelszó.
# Enter or OK came after keys the box dropped while it was not yet taking input; the field was cleared.

## A window's nav row under a Settings heading: its first crumb, which opens Settings
navrow-control-panel = Vezérlőpult
# What a Control Panel window says of text typed into its address that names no page, heading or program.
navrow-not-found = Nem található: „{ $typed }”. Ellenőrizze, hogy jól írta-e be, és próbálja újra.

## Save As for a picture: Files of type, the quality row under it, and a failed encode
filter-png = PNG (*.png)
filter-jpeg = JPEG (*.jpg;*.jpeg;*.jpe)
filter-jxl = JPEG XL (*.jxl)
filter-bmp = Bitkép (*.bmp;*.dib)
quality-label = M&inőség:
quality-best = Legjobb (100)
quality-high = Kiváló (90)
quality-good = Jó (75)
quality-small = Kis méret (50)

## A picture's Resize group: By, the two sides with their unit, Maintain aspect ratio and the filter
resize-group = Átméretezés
resize-by = Alap:
resize-by-percentage = &Százalék
resize-by-pixels = &Képpont
resize-horizontal = &Vízszintes:
resize-vertical = &Függőleges:
resize-percent = %
resize-pixels = képpont
resize-keep-ratio = Méretarány me&gtartása
resize-filter = S&zűrő:
resize-nearest = Legközelebbi szomszéd
resize-bilinear = Bilineáris
resize-bicubic = Bikubikus
resize-lanczos = Lanczos
resize-bad-size = 1 és { $max } közötti egész számot adjon meg.

## The Font dialog: what OK refuses
font-not-listed = Nincs ilyen nevű betűtípus: { $font }. Válasszon egyet a listából.
font-size-range = A betűméret 1 és { NUMBER($max, useGrouping: "false") } közötti egész szám lehet.

## The Properties of another item were asked for while an open sheet has changes. name is the open sheet's item.
discard-changes = Elveti ennek az elemnek a módosításait: { $name }?
discard = &Elvetés

## Why airplane mode, or one radio, could not be turned on or off
airplane-busy = A repülős mód egy másik átkapcsolása még folyamatban van.
# A line for each radio that did not turn. $why is a sentence.
airplane-radio =
    { $radio ->
        [wlan] Wi-Fi: { $why }
        [wwan] Mobil széles sáv: { $why }
       *[bluetooth] Bluetooth: { $why }
    }

## Connecting to a server: the box that waits, the password box and its status line once OK is pressed
shares-login-title-connect-to-host = Kapcsolódás ide: { $host }
shares-connecting-to-host = Kapcsolódás ide: { $host }...
shares-connect-answered-connecting = Kapcsolódás...
# Why connecting failed; one short line each.
shares-problem-no-gio = Az ilyen kiszolgálókhoz a gvfs és a hozzájuk tartozó háttérmodulja kell, de ezek nincsenek telepítve.
shares-problem-unknown-host = Nem található kiszolgáló: „{ $host }”. Ellenőrizze a nevet és a hálózatot.
shares-problem-unclear = Nem lehet kapcsolódni ide: „{ $host }”. Ellenőrizze a címet és a hálózatot.
shares-problem-refused = „{ $host }” elutasította a kapcsolatot.
shares-problem-denied = „{ $host }” nem fogadta el a felhasználónevet vagy a jelszót.
shares-problem-no-answer = „{ $host }” nem válaszolt. Ellenőrizze a hálózatot.
shares-problem-no-folder = A kapcsolat létrejött, de a megosztásnak nincs mappája. Fut a gvfsd-fuse?
# $detail is the file system's own error text
shares-problem-other = Nem lehet kapcsolódni ide: „{ $host }” ({ $detail }).
