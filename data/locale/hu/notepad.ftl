# Notepad. An & marks the next letter as the access key.

name = Jegyzettömb
untitled = Névtelen
# The main window's title.
window-title = { $name } - Jegyzettömb
# The title of a file over the open limit, shown a page at a time and never edited.
window-title-read-only = { $name } (írásvédett) - Jegyzettömb
# What a screen reader calls the text area.
edit-name = Szövegszerkesztő
# The status bar; line and column are plain digits.
status-position = { $line }. sor, { $column }. oszlop
# The line ends a save writes; $end is crlf, cr or lf.
status-line-end =
    { $end ->
        [crlf] CRLF
        [cr] CR
       *[lf] LF
    }

## The menu bar
menu-file = &Fájl
menu-new = Ú&j
menu-open = Meg&nyitás...
menu-save = &Mentés
menu-save-as = Mentés má&sként...
menu-page-setup = &Oldalbeállítás...
menu-print-preview = Nyomtatási ké&p...
menu-print = Nyom&tatás...
menu-exit = &Kilépés
menu-edit = &Szerkesztés
menu-undo = &Visszavonás
menu-redo = Ú&jra
menu-cut = &Kivágás
menu-copy = &Másolás
menu-paste = &Beillesztés
menu-delete = &Törlés
menu-find = Ke&resés...
menu-find-next = Következő keresé&se
menu-find-previous = E&lőző keresése
menu-replace = &Csere...
menu-go-to = &Ugrás...
menu-select-all = Összes kij&elölése
menu-time-date = &Dátum és idő
menu-format = F&ormátum
menu-word-wrap = &Sortörés
menu-font = &Betűtípus...
# Opens a menu of the encodings read-again-heading heads; a pick reads the file again.
menu-read-again = Beolvasás más &kódolással
menu-view = &Nézet
menu-zoom = &Nagyítás
menu-zoom-in = &Nagyítás
menu-zoom-out = K&icsinyítés
menu-zoom-reset = &Alapértelmezett méret
menu-status-bar = Állapot&sor
menu-about = A Jegyzettömb &névjegye

## Dialog titles and fields
title-go-to = Ugrás sorra
title-replace = Csere
title-about = A Jegyzettömb névjegye
title-open = Megnyitás
go-to-line-number = &Sor száma:
go-to-past-end = A szövegben nincs ennyi sor.
# After Replace All: how many places in the text it changed.
replaced = { $count } előfordulás lecserélve.
go-to-not-a-line = Írjon be egy sorszámot (1 vagy nagyobb).
encoding-label = &Kódolás:
# Open's first Encoding row: the file's BOM, else whether it is valid UTF-8, else the system's
# language picks the encoding.
encoding-auto = Automatikus felismerés
# The heading over the encodings the status bar's encoding opens: a pick reads the file again.
read-again-heading = A fájl újraolvasása ezzel a kódolással
# An encoding's name in the Encoding rows and the status bar.
encoding-name =
    { $encoding ->
        [utf-8-bom] UTF-8 BOM-mal
        [utf-16-le] UTF-16 LE
        [utf-16-be] UTF-16 BE
        [cp1252] Nyugat-európai (CP1252)
        [cp1250] Közép-európai (CP1250)
        [iso-8859-2] Közép-európai (ISO 8859-2)
       *[utf-8] UTF-8
    }
# A filter keeps its pattern in brackets: the file dialog matches names against it.
filter-text = Szövegfájlok (*.txt)

## Message boxes
# Why Notepad holds off a log off, beside its window's title in the list of programs that must close.
logout-unsaved = A szövegben nem mentett változások vannak
# The same, where the file's folder or the first words tell the text from another. $kept is "yes" when
# Notepad has the text in its recovery file, and offers it again at its next start.
logout-in-folder = { $kept ->
        [yes] Megmaradnak a változások itt: { $folder }
       *[no] Nem mentett változások itt: { $folder }
    }
logout-words = { $kept ->
        [yes] Megmarad: „{ $words }”
       *[no] Nincs mentve: „{ $words }”
    }
# While the question of recovered is open; $name as there.
logout-recovered = Megmarad: { $name }
# A button beside Yes and No of changed-on-disk: saves nothing and opens the file as it is now in a
# second window.
show-other-text = &Másik szöveg megnyitása
save-failed =
    Nem sikerült létrehozni ezt a fájlt: { $path }
    Ellenőrizze az elérési utat és a fájlnevet.
# $why says it whole: "you do not have permission to save in /srv.", "the drive is full.".
save-failed-why = { $name } mentése nem sikerült: { $why }
# Save As named the file Notepad keeps the recovered text in: nothing was written or removed.
saveas-recovery-file =
    Ez a fájl őrzi a nem mentett szöveget, amíg másik fájlba nem kerül: { $path }
    Válasszon másik nevet.
undecodable =
    { $path } nem { $encoding ->
        [utf-16] UTF-16
       *[utf-8] UTF-8
    } kódolású szövegfájl.
    Megnyit egy másolatot, amelyben az olvashatatlan karakterek helyén helyettesítő jelek állnak?
cannot-hold =
    { $name } olyan karaktereket is tartalmaz, amelyek { $encoding ->
        [cp1250] közép-európai (CP1250)
        [iso-8859-2] közép-európai (ISO 8859-2)
       *[cp1252] nyugat-európai (CP1252)
    } kódolással nem menthetők.
    Menti inkább UTF-8 kódolással?
not-saved = { $name } mentése nem történt meg.
# After a change of the font, a view or the page setup. $file is the settings file's path, $why one of
# io-why's reasons, such as "Access is denied".
settings-not-saved = A Jegyzettömb nem tudja menteni a beállításait ebbe a fájlba: { $file } ({ $why }). A beállítások az ablak bezárásáig érvényesek.
# $name is the document's name, or recovered-untitled. The counter's no-break spaces keep it on one line.
recovered =
    { $count ->
        [one] Helyreállított, nem mentett szöveg: { $name }
       *[other] Helyreállított, nem mentett szöveg ({ $index }{"\u00A0"}/{"\u00A0"}{ $count }): { $name }
    }
    Megnyitja?
recovered-untitled = Névtelen („{ $line }”)
# Another Notepad opened or removed the recovery file first; $name, here and below, names the text as the recovery prompt does.
recovered-gone = Ez a nem mentett szöveg már nincs meg: { $name }. Egy másik Jegyzettömb-ablak helyreállította vagy eltávolította.
# A path given to open as recovered text that is not one of Notepad's recovery files.
recovered-refused = A Jegyzettömb csak a saját maga által megőrzött szövegeket állítja helyre, és ez a fájl nem ilyen: { $path }
recovered-undecodable =
    { $name } nem mentett szövege nem { $encoding ->
        [utf-16] UTF-16
       *[utf-8] UTF-8
    } kódolású.
    Megnyit egy másolatot, amelyben az olvashatatlan karakterek helyén helyettesítő jelek állnak?
recovered-unread =
    A Jegyzettömb nem tudja beolvasni ezt a nem mentett szöveget: { $name } ({ $error })
    A következő indításkor újra felajánlja.
# A declined recovery file's name in the Recycle Bin; $name is the document's name, an Untitled one's with the date.
recycled-name = { $name } (helyreállított)
# No on the recovery prompt, and the Recycle Bin refused the file; $name as in recovered.
recycle-failed = Ezt a nem mentett szöveget nem sikerült a Lomtárba helyezni: { $name } ({ $error }). A Jegyzettömb megőrzi, és a következő indításkor újra felajánlja.
# OK opens Save As on the file's name.
read-only =
    { $name } írásvédett.
    Az OK gombbal más néven vagy másik mappába mentheti a változásokat.
# The same for a file on a read-only drive.
read-only-drive =
    Írásvédett meghajtón van: { $name }
    Az OK gombbal másik meghajtóra mentheti a változásokat.
update-archive =
    { $name } ebből a tömörített mappából való: { $archive }
    Bekerüljenek a változások a tömörített mappába?
# OK opens Save As on the file's name.
locked-archive =
    { $name } egy jelszóval védett tömörített mappából való, amely nem frissíthető: { $archive }
    Az OK gombbal más néven vagy másik mappába mentheti a változásokat.
# OK opens Save As on the file's name; a save a moment later asks to update the folder.
archive-still-reading =
    { $name } egy tömörített mappából való, amelyet a Reprise még olvas: { $archive }
    Kis idő múlva próbálja újra a mentést, vagy az OK gombbal mentse a változásokat más néven vagy másik mappába.
# Yes shows an empty document under the name; the file is made by its first save.
open-make-new = Nincs ilyen fájl: { $name }. Létrehozza?
# The file of the document shown, deleted meanwhile and opened again.
open-not-found =
    { $path }
    A fájl nem található.
    Ellenőrizze, hogy jól adta-e meg a fájl nevét.
# The $error of open-failed for a file whose folder is missing too.
open-folder-away = Nincs meg a mappája. Lehet, hogy a meghajtója zárolva van, vagy nincs csatlakoztatva.
# A file whose size says it is within the limit but which reads past it, so it cannot be shown a page at a time.
open-too-large =
    Ez a fájl túl nagy: { $path }
    A Jegyzettömb legfeljebb { $limit } méretű fájlt nyit meg. A szerkesztéséhez használjon másik programot.
open-not-a-file =
    Nem lehet megnyitni: { $path }
    Ez nem fájl.
open-denied =
    Nem lehet megnyitni: { $path }
    A hozzáférés megtagadva.
# error is the system's own message.
draw-failed =
    A Jegyzettömb nem tudja kirajzolni az ablakát: { $error }.
    Zárjon be néhány programot, és próbálja újra.
# error is the system's own message.
open-failed =
    Nem lehet megnyitni: { $path }
    { $error }
# The $error of open-failed and paged-read-failed when the job that read the file ended early.
read-stopped = A Jegyzettömb nem tudta végig beolvasni
# A file shown a page at a time grew, or changed, shrank, or was replaced or removed, after it opened.
paged-changed =
    { $how ->
        [grown] { $name } nagyobb lett a lemezen, mióta a Jegyzettömb megnyitotta. Az azóta hozzáírt szöveg nem látszik.
       *[other] { $name } megváltozott a lemezen, mióta a Jegyzettömb megnyitotta, ezért lehet, hogy az oldalak már nem egyeznek vele.
    }
    A jelenlegi tartalmához nyissa meg újra.
# The box of an open whose read has not answered yet; its one button is Cancel.
opening = Megnyitás: { $name }...
# The box of a save whose file has not answered yet; its one button is Cancel.
saving = Mentés: { $name }...
# What the box of a long read of a file shown a page at a time says it does, above how far it got.
paged-counting = Sorok megszámolása: { $name }...
paged-reading = Beolvasás: { $name }...
paged-searching = „{ $query }” keresése ebben: { $name }...
paged-copying = { $name } másolása ide: { $path }...
# $doing is one of the four above; percent is plain digits.
paged-walk =
    { $doing }
    { $percent }% kész.
# A read of a file shown a page at a time, cancelled a while ago, has not returned.
paged-stuck = A Jegyzettömb nem tudja leállítani a beolvasást, mert a lemez nem válaszol: { $name }. A Jegyzettömb ettől még bezárható.
# Save As of a file shown a page at a time, which shrank since it opened: nothing was written.
paged-copy-shrank = { $name } kisebb lett a lemezen, mióta a Jegyzettömb megnyitotta, ezért nem készült másolat ide: { $path }
# Save As wrote the copy, but it cannot be opened, so the window goes on showing the original.
paged-follow-failed =
    { $name } átmásolva ide: { $path }, de a Jegyzettömb nem tudja megnyitni a másolatot, ezért továbbra is az eredeti fájlt mutatja.
    { $error }
# error is a sentence: "The location is not responding."
paged-read-failed =
    A Jegyzettömb nem tudja beolvasni: { $name }
    { $error }
