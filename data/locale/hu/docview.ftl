# Document Viewer. An & marks the next letter as the access key.

name = Dokumentumnézegető
# The main window's title.
window-title = { $name } - Dokumentumnézegető

## The menu bar
menu-file = &Fájl
menu-open = &Megnyitás...
menu-save-copy = Másolat menté&se...
menu-show-in-folder = Megjelenítés a m&appában
menu-page-setup = &Oldalbeállítás...
menu-print-preview = Nyomtatási ké&p...
menu-print = Nyom&tatás...
menu-exit = &Kilépés
menu-edit = &Szerkesztés
menu-copy = &Másolás
menu-select-all = Összes kij&elölése
menu-find = Ke&resés...
menu-find-next = Következő keresé&se
menu-find-previous = E&lőző keresése
menu-view = &Nézet
menu-thumbnails = &Miniatűrök
menu-bookmarks = &Könyvjelzők
menu-previous = &Előző oldal
menu-next = Kö&vetkező oldal
menu-first = E&lső oldal
menu-last = &Utolsó oldal
menu-go-to = U&grás oldalra
menu-zoom-in = &Nagyítás
menu-zoom-out = K&icsinyítés
menu-actual-size = E&redeti méret
menu-fit-page = &Oldalhoz igazítás
menu-fit-width = S&zélességhez igazítás
# A check row: the pages show two to a row.
menu-two-pages = Ké&t oldal egymás mellett
menu-rotate-ccw = Forgatás &balra
menu-rotate-cw = Forgatás &jobbra
menu-full-screen = Teljes ké&pernyő
menu-status-bar = Állapot&sor
menu-about = A Dokumentumnézegető né&vjegye

## The command bar
command-file = Fájl
command-print = Nyomtatás
command-previous = Előző
command-next = Következő
command-zoom = Nagyítás
command-view = Nézet
# A check row in the File command's menu: the menu bar stays shown.
command-menu-bar = Me&nüsor

## The toolbar
button-sidebar = Oldalsáv
# Right of the page number field: how many pages there are, plain digits.
page-count = / { $count }
# The toolbar's page number field to a screen reader.
page-field = Oldal

## The sidebar
side-thumbnails = Miniatűrök
side-bookmarks = Könyvjelzők

## Edit > Copy
# size is in megabytes. copy-lost may stand under it.
copy-cut = A kijelölt szöveg túl hosszú. Csak az első { $size } MB került a vágólapra.
copy-lost =
    { $count ->
        [one] Egy oldal szövegét nem sikerült beolvasni, ezért az kimaradt a másolatból.
       *[other] { $count } oldal szövegét nem sikerült beolvasni, ezért ezek kimaradtak a másolatból.
    }

## Find

# A Find Next found no match but passed over pages whose text could not be read.
find-not-found-lost =
    { $count ->
        [one] Nem található: „{ $text }”. Egy oldal szövegét nem sikerült beolvasni, ezért az kimaradt a keresésből.
       *[other] Nem található: „{ $text }”. { $count } oldal szövegét nem sikerült beolvasni, ezért ezek kimaradtak a keresésből.
    }

## The Open dialog
title-open = Megnyitás
# A filter keeps its pattern in brackets: the file dialog matches names against it.
filter-pdf = PDF-dokumentumok (*.pdf)

## File > Save a Copy
title-save-copy = Másolat mentése
save-failed = { $name } mentése nem sikerült: { $error }

## The password box of a protected document
password-title = Jelszó szükséges
password-label = &Jelszó:

## Help > About
title-about = A Dokumentumnézegető névjegye

## The page area and the status bar
opening = Megnyitás: { $name }...
saving = Mentés: { $name }...
searching = Keresés: { $page }. oldal / { $count }... Leállítás: Esc.
copying = Szöveg másolása: { $page }. oldal / { $count }...
no-document = Nincs megnyitott dokumentum.
# Enter is the key; a click on the page asks too.
protected = Ezt a dokumentumot jelszó védi. A beírásához nyomja meg az Enter billentyűt.
unsupported = A Dokumentumnézegető nem ismeri ennek a dokumentumnak a védelmét, ezért nem tudja megnyitni.
unreadable = A Dokumentumnézegető nem tudja megnyitni ezt a fájlt. Nem PDF, vagy megsérült.
not-a-file = A Dokumentumnézegető csak fájlokat nyit meg, mappákat és eszközöket nem.
# size is in gigabytes.
too-large = Ez a fájl nagyobb { $size } GB-nál, ekkorát a Dokumentumnézegető már nem nyit meg.
# why has no full stop, as in "Access is denied".
unread = A Dokumentumnézegető nem tudja beolvasni ezt a fájlt: { $why }.
lost = A Dokumentumnézegető nem tudta beolvasni ezt a fájlt.
page-failed = Ezt az oldalt nem sikerült megjeleníteni.
# A page's name to a screen reader; plain digits.
page-name = { $number }. oldal
zoom = { $percent }%
