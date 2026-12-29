# Image Viewer. An & marks the next letter as the access key.

name = Képnézegető
# The main window's title.
window-title = { $name } - Képnézegető

## The menu bar
menu-file = &Fájl
menu-open = &Megnyitás...
menu-save-as = Mentés má&sként...
menu-edit-picture = Sz&erkesztés
menu-show-in-folder = Megjelenítés a m&appában
menu-set-background = Beállítás asztali &háttérként
# Dim after the row above, greyed for a picture of a type the desktop does not show.
menu-set-background-other-type = Előbb mentse PNG-ként vagy JPEG-ként
menu-page-setup = &Oldalbeállítás...
menu-print-preview = Nyomtatási ké&p...
menu-print = Nyom&tatás...
menu-properties = T&ulajdonságok
menu-exit = &Kilépés
menu-edit = &Szerkesztés
menu-copy = &Másolás
menu-delete = &Törlés
menu-view = &Nézet
menu-previous = &Előző kép
menu-next = Kö&vetkező kép
menu-first = E&lső kép
menu-last = &Utolsó kép
menu-zoom-in = &Nagyítás
menu-zoom-out = K&icsinyítés
menu-fit = &Ablakhoz igazítás
menu-actual-size = E&redeti méret
menu-full-screen = Teljes ké&pernyő
menu-slide-show = &Diavetítés
menu-status-bar = Állapot&sor
menu-image = &Kép
menu-rotate-cw = Forgatás &jobbra
menu-rotate-ccw = Forgatás &balra
menu-flip-horizontal = &Vízszintes tükrözés
menu-flip-vertical = &Függőleges tükrözés
menu-resize = Át&méretezés...
menu-crop = &Körbevágás
menu-about = A Képnézegető né&vjegye

## The menu a right-click opens during a slide show
# One row, worded for what it does: plays a paused show, pauses a playing one.
slides-play = Le&játszás
slides-pause = Szü&net
slides-next = &Következő
slides-back = &Előző
# Check rows: the pictures come in a random order; the show starts over after the last one.
slides-shuffle = Véletlen so&rrend
slides-loop = &Ismétlés
# A check row: each picture's Title, as typed in its Properties, shows over it.
slides-titles = &Címek
# How long each picture shows: 30, 10, 6, 3 or 1.5 seconds.
slides-slowest = Leg&lassabb (30 másodperc)
slides-slower = L&assabb (10 másodperc)
slides-slow = La&ssú (6 másodperc)
slides-medium = Kö&zepes (3 másodperc)
slides-fast = &Gyors (1,5 másodperc)
slides-exit = &Diavetítés befejezése

## The command bar
command-file = Fájl
command-print = Nyomtatás
command-edit = Szerkesztés
# A check row in the File command's menu: the menu bar stays shown.
command-menu-bar = Me&nüsor

## The Open dialog
title-open = Megnyitás
# A filter keeps its pattern in brackets: the file dialog matches names against it.
filter-pictures = Minden kép ({ $globs })

##

# Save As onto the picture it was opened on, saying what is lost: $why by coding it again, $lost and
# $text of what the file says about the picture. $text is a title, keywords and the like that
# programs keep in the file.
replace-shown =
    { $name } a most megnyitott kép. { $why ->
        [animated] Ha felülírja, csak a látható képkocka marad meg.
        [jpeg] Ha újra JPEG-ként menti, romlik a minősége.
        [white] Ha BMP-ként felülírja, az átlátszó részei fehérek lesznek.
       *[other] Ha felülírja, csatornánként 8 bit marad belőle, és egyes részletek elvesznek.
    }{ $lost ->
        [profile] { " " }Elvész a színprofilja.
        [exif] { " " }Elvesznek az Exif-adatai.
        [both] { " " }Elvész a színprofilja, és elvesznek az Exif-adatai.
       *[none] { "" }
    }{ $text ->
        [comment] { " " }Elvész a megjegyzése.
        [part] { " " }Elvész a szövegeinek egy része.
        [all] { " " }Elvesznek a szövegei, például a címe vagy a címkéi.
       *[none] { "" }
    }
    Lecseréli?

## Image > Resize, before its Save As
title-resize = Átméretezés
# Resize's error when the save needs more memory than it may use: "filter" when Nearest
# Neighbor would fit, else "size".
resize-too-large =
    { $fix ->
        [filter] Ezzel a szűrővel a kép túl nagy az átméretezéshez.
       *[size] A kép túl nagy ahhoz, hogy erre a méretre át lehessen méretezni.
    }

## Image > Crop, before its Save As
# The bar over the picture while the frame is on it: opens Save As for what the frame holds.
crop-button = &Körbevágás...
# In front of the shapes the frame can keep, each lying or standing: any, 1:1, 3:2, 4:3, 4:5 and 16:9.
crop-shape = Alak:
crop-free = &Szabad
crop-square = &Négyzet
crop-three-two = &3:2
crop-four-three = &4:3
crop-four-five = 4:&5
crop-sixteen-nine = &16:9
# In the status bar while the frame is on the picture. $enter and $escape are key names.
crop-hint = Húzással keretezze be a megtartandó részt. Körbevágás: { $enter }, kilépés: { $escape }.
# Over the replace question when the cropped picture goes over the file it came from.
crop-over = A fájlban csak a kereten belüli rész marad meg. A kép többi része elvész.

## Help > About
title-about = A Képnézegető névjegye

## The picture area and the status bar
no-picture = Nincs megnyitott kép.
cannot-open = Ezt a képet nem lehet megjeleníteni.
# In the empty box, once a picture takes longer than half a second to open.
opening = A kép megnyitása még tart.
too-large = Ez a kép túl nagy a megjelenítéshez.
# why has no full stop, as in "Access is denied".
unread = A Képnézegető nem tudja beolvasni ezt a képet: { $why }.
# The shown picture's place in its folder; both are plain digits.
position = { $at } / { $count }
# Width and height in pixels, plain digits.
dimensions = { $width } x { $height }
# A TIFF of several pages, of which the first is shown. $count is plain digits.
page = 1. oldal / { $count }
zoom = { $percent }%
# The status bar's first panel: the file's name and the Title typed in its Properties.
titled = { $name } - { $title }
# In the status bar while a picture is written.
saving = A kép mentése...
# Delete or Copy was pressed before the next picture opened, so nothing was done.
still-opening = A kép megnyitása még tart. Próbálja újra, amikor már látszik.
# In the status bar when the next picture was opened so soon after Delete that Delete did nothing.
delete-left = { $name } nem törlődött, mert közvetlenül utána másik kép nyílt meg.
# In the status bar after a crop or a resized copy was saved under another name.
saved-as = Mentve ezen a néven: { $name }
# In the status bar after a rotate that turned the view and left the file as it is, and dim after the
# rows that flip, greyed for such a file.
turned-on-screen =
    { $why ->
        [exif] Ennek a JPEG-nek az Exif-adatai nem olvashatók be.
        [exif-full] Ennek a JPEG-nek az Exif-adataiban nincs hely a tájolásnak.
        [exif-conflict] Ebben a JPEG-ben több Exif-blokk van.
        [read-only] A fájl írásvédett.
        [copy] Ez a másolat csak a képernyőn fordul el.
        [over] Továbblépéskor menthető az elforgatott kép.
       *[type] Csak a JPEG-képek forgathatók el a fájljukban.
    }

## Message boxes
# Why Image Viewer holds off a log off, beside its window's title in the list of programs that must close.
logout-turned = A kép csak a képernyőn van elforgatva, nincs mentve
# Before leaving a picture turned on screen only. Yes opens Save As, No goes on without the turn.
save-turn = { $name } csak a képernyőn van elforgatva. Menti az elforgatott képet?
# Before leaving a PNG turned on screen only that a save over its file keeps whole. Yes saves it
# turned over its file.
save-turn-over = Menti az elforgatott képet ide: { $name }?
# Before leaving a PNG turned on screen only that a save over its file would lose part of: this
# line, a turn-loss line for each part, then save-turn-copy. Yes opens Save As.
save-turn-loses = { $name } csak a képernyőn van elforgatva. Ha elforgatva a saját fájljába menti, a kép egy része elvész:
# One line of the list under save-turn-loses.
turn-loss =
    { $what ->
        [deep] A csatornánkénti 16 bitből 8 marad.
        [profile] Elvész a színprofilja.
        [exif] Elvesznek az Exif-adatai.
        [details] Elvesznek egyes részletek, például a szövegek.
       *[animated] Csak a látható képkocka marad meg.
    }
save-turn-copy = Menti az elforgatott képet más néven?
# Why a turned PNG was not saved over its file, after "Cannot save { $name }:".
turn-not-whole = Az újbóli kódolás megváltoztatná a képpontjait.
turn-unreadable = A fájlt nem sikerült újra beolvasni.
save-failed = { $name } mentése nem sikerült: { $error }
# After Save As wrote a JPEG XL whose encoder refused the picture's color profile.
saved-without-profile = { $name } mentése kész, de a színprofilja nem került bele, mert a JPEG XL-kódoló nem tudja beolvasni. Lehet, hogy a színek másképp látszanak.
# After a save under a new name of a picture whose Exif is broken, or "large" for a JPEG to hold.
saved-without-exif =
    { $why ->
        [large] { $name } mentése kész, de az Exif-adatok (például a készítés dátuma és a kamera) nem kerültek bele, mert nem férnek el egy JPEG-ben.
       *[unreadable] { $name } mentése kész, de az Exif-adatok (például a készítés dátuma és a kamera) nem kerültek bele, mert nem olvashatók be.
    }
# After a save under a new name of a picture with text that the new file has no place for.
saved-without-text =
    { $text ->
        [comment] { $name } mentése kész, de a kép megjegyzése nem került bele.
        [part] { $name } mentése kész, de a kép szövegeinek egy része nem került bele.
       *[all] { $name } mentése kész, de a kép szövegei (például a cím vagy a címkék) nem kerültek bele.
    }
# Another program changed the file after it opened, so a rotate or flip wrote nothing.
file-changed = { $name } a megnyitása óta megváltozott, ezért a program nem forgatta el. Most a jelenlegi állapota látszik.
# Save As's error when the picture's file changed after it opened and no longer decodes.
changed-unreadable = { $name } a megnyitása óta megváltozott, és már nem olvasható be.
# Save As's error when the picture would go over its own file, which another program changed after it
# opened. Also over Save As when a turned picture could not be saved to its file for that.
over-changed = { $name } a megnyitása óta megváltozott, ezért a program nem cserélte le. Mentse más néven.
# Save As's error when the picture would go over its own file, which cannot be read any more.
over-unreadable = { $name } már nem olvasható be, ezért a program nem cserélte le. Mentse más néven.
# Delete or Shift+Delete found another file under the picture's name, so nothing was deleted. "turned"
# is a picture turned on screen only; at "left" another picture is open by now.
delete-changed =
    { $shown ->
        [turned] { $name } a megnyitása óta megváltozott a lemezen, ezért nem törlődött. Az elforgatott kép a képernyőn marad. A megtartásához mentse más néven a Mentés másként paranccsal. Az új kép megtekintéséhez nyissa meg újra a fájlt.
        [left] { $name } a megnyitása óta megváltozott a lemezen, ezért nem törlődött.
       *[again] { $name } a megnyitása óta megváltozott a lemezen, ezért nem törlődött. Most a jelenlegi állapota látszik.
    }
# Set as Desktop Background on two or more screens; "this screen" is the one the viewer's window is on.
background-which-screens = Minden képernyőn ez a kép legyen a háttér, vagy csak ezen a képernyőn?
background-all-screens = &Minden képernyő
background-this-screen = &Csak ez a képernyő
background-failed =
    A képet nem sikerült beállítani asztali háttérként.

    { $error }
