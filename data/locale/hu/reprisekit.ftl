# reprisekit's own strings. An & marks the next letter as the access key: keep one in a
# translation, on a letter of the translated word.

## Numbers in UI text when the formats locale is C or POSIX, does not load, or has no decimal
## separator: the separator between digit groups and before the fraction.
number-group-separator = { "\u00A0" }
number-decimal-separator = ,

## Sizes
# A size under a kilobyte.
size-bytes = { $bytes } bájt
# A size of a kilobyte or more: three significant digits, cut rather than rounded. $places is
# "hundredths", "tenths" or "whole"; $unit is kb, mb, gb or tb.
size-short =
    { $places ->
        [hundredths] { NUMBER($n, minimumFractionDigits: 2, maximumFractionDigits: 2, useGrouping: "false") }
        [tenths] { NUMBER($n, minimumFractionDigits: 1, maximumFractionDigits: 1, useGrouping: "false") }
       *[whole] { NUMBER($n, maximumFractionDigits: 0, useGrouping: "false") }
    } { $unit ->
        [kb] KB
        [mb] MB
        [gb] GB
       *[tb] TB
    }

## Dialog buttons
ok = OK
cancel = Mégse
apply = &Alkalmaz
close = Bezárás
# Of a file dialog.
open = Meg&nyitás
save = &Mentés
restore-defaults = A&lapértékek
yes = &Igen
yes-to-all = Igen, &mindet
no = &Nem

## Shared by the programs
# Beside the text size, on Settings > Text and Keys and in Welcome.
text-size-restart = Egyes programokat újra kell indítani.
changed-on-disk =
    Ez a fájl megváltozott a lemezen a megnyitása óta: { $name }
    Így is menti?
# In place of changed-on-disk when nothing has the file's name any more. Yes writes it again.
gone-from-disk =
    Ezt a fájlt a megnyitása óta törölték, áthelyezték vagy átnevezték: { $name }
    Újra menti ezen a néven?
# Why a document was not saved, ending a sentence that names it ("notes.txt was not saved: ...").
folder-away = nincs meg a mappája. Lehet, hogy a meghajtója zárolva van, vagy nincs csatlakoztatva.
already-exists =
    Ez a fájl már létezik: { $path }
    Lecseréli?
# A file's name in its window's title while it is not saved: the mark comes first, where a narrow
# task button still shows it.
unsaved-name = *{ $name }
save-as = Mentés másként
filter-all-files = Minden fájl (*.*)
filter-pictures = Képek (*.png;*.jpg;*.jpeg;*.bmp;*.jxl;*.avif)
encode-stopped = A kép kódolása idő előtt leállt.
# Why a program holds off a log off, beside its window's title in the list of programs that must close.
picture-saving = A kép mentése még tart
picture-save-unread = Egy üzenet a kép mentéséről még olvasatlan
file-not-found = Ez a fájl nem található. Lehet, hogy áthelyezték vagy törölték.
password-to-open = „{ $name }” jelszóval védett. A megnyitásához írja be a jelszót.
password-wrong = Helytelen jelszó.
caps-lock-on = A Caps Lock be van kapcsolva.
# In the empty password field of a box that came up while the person types in another window.
type-here-cue = A beíráshoz kattintson ide
# What a screen reader adds to the question of such a box.
asks-elsewhere = A billentyűzet most nem ehhez az ablakhoz tartozik. A válaszhoz váltson át erre az ablakra.
# Enter came after keys typed before the box was ready, so nothing was sent.
keys-too-early = A gépelés túl korán kezdődött, ezért a mező kiürült.
# Enter or the button came in a file dialog (one row) or Open With (two) after text typed as the
# window came up.
keys-before-prompt = Gépelés közben jelent meg az ablak. Ellenőrizze, majd erősítse meg újra.
wpa-key-rule = A WPA-kulcs 8-63 karakterből vagy 64 hexadecimális számjegyből áll.
# A level beside or under its slider, also read as the slider's value, a zoom in a status bar, and
# a list's percent cell as a reader hears it.
percent = { NUMBER($percent, useGrouping: "false") }%
could-not-open = Nem sikerült megnyitni: { $name }
could-not-mount = Nem sikerült csatolni: { $name }
cannot-create = { $name } létrehozása nem sikerült: { $why }
error-deleting = Hiba a fájl vagy mappa törlésekor
new-compressed-folder = Új tömörített (zip) mappa
# After Add to Start Menu on an AppImage; $folder is the Start menu's folder the entry is in.
start-menu-added = „{ $name }” bekerült a Start menübe, ebbe a mappába: { $folder }
# The Undo row naming what it undoes; $kind is move, rename, delete, copy, extract, compress, new, rotate, rights (who can open a file), shortcut (Create Shortcut or Send To > Desktop), sort (Sort into Folders) or restore.
undo-kind = { $kind ->
    [move] Áthelyezés &visszavonása
    [rename] Átnevezés &visszavonása
    [delete] Törlés &visszavonása
    [copy] Másolás &visszavonása
    [extract] Kibontás &visszavonása
    [compress] Tömörítés &visszavonása
    [new] Létrehozás &visszavonása
    [rotate] Forgatás &visszavonása
    [rights] Jogosultságmódosítás &visszavonása
    [shortcut] Parancsikon létrehozásának &visszavonása
    [sort] Rendezés &visszavonása
   *[restore] Visszaállítás &visszavonása
}
# The Redo row naming what it redoes; $kind as for undo-kind.
redo-kind = { $kind ->
    [move] Áthelyezés ú&jra
    [rename] Átnevezés ú&jra
    [delete] Törlés ú&jra
    [copy] Másolás ú&jra
    [extract] Kibontás ú&jra
    [compress] Tömörítés ú&jra
    [new] Létrehozás ú&jra
    [rotate] Forgatás ú&jra
    [rights] Jogosultságmódosítás ú&jra
    [shortcut] Parancsikon létrehozása ú&jra
    [sort] Rendezés ú&jra
   *[restore] Visszaállítás ú&jra
}

## A message box's list
# The last line of a list that leaves items out.
msgbox-more = és még { $count } elem

## Airplane mode when a hardware switch holds the radios off
airplane-mode = &Repülős mód
airplane-killed = Egy hardveres kapcsoló kikapcsolta

## The edit menu of a text box
edit-undo = &Visszavonás
edit-redo = Ú&jra
edit-cut = &Kivágás
edit-copy = &Másolás
edit-paste = &Beillesztés
edit-delete = &Törlés
edit-select-all = Összes kij&elölése

## A sticky note: its strip buttons and its colours
note-new = Új cetli
note-delete = Cetli törlése
note-yellow = &Sárga
note-green = &Zöld
note-pink = &Rózsaszín
note-purple = &Lila
note-blue = K&ék
note-white = &Fehér

## Find and Replace
find-what = &Keresett szöveg:
find-replace-with = C&sere erre:
find-next = Kö&vetkező
find-replace = &Csere
find-replace-all = Összes cs&eréje
find-match-case = Kis- és na&gybetű számít
find-direction = Irány
find-up = &Fel
find-down = &Le
find-title = Keresés
# text is what was looked for.
find-not-found = Nem található: „{ $text }”

## Save changes, asked with Yes, No and Cancel before a changed document closes. $kind is text
## or picture; $name is the document's file name, or Untitled.
save-changes =
    { $kind ->
        [picture] Megváltozott a kép ebben a fájlban: { $name }
       *[text] Megváltozott a szöveg ebben a fájlban: { $name }
    }
    Menti a változásokat?
# A document out of a compressed folder: Yes writes the changes into $archive.
save-changes-archive =
    { $kind ->
        [picture] Megváltozott a kép ebben a fájlban: { $name }
       *[text] Megváltozott a szöveg ebben a fájlban: { $name }
    }
    Bekerüljenek a változások a tömörített mappába ({ $archive })?

## The Font dialog
fontdlg-title = Betűtípus
fontdlg-font = &Betűtípus:
fontdlg-style = Betűs&tílus:
fontdlg-size = &Méret:
# What a screen reader calls the lists under the three fields.
fontdlg-font-list = Betűtípus
fontdlg-style-list = Betűstílus
fontdlg-size-list = Méret
fontdlg-sample = Minta
fontdlg-regular = Normál
fontdlg-italic = Dőlt
fontdlg-bold = Félkövér
fontdlg-bold-italic = Félkövér dőlt

## Page Setup
pagesetup-title = Oldalbeállítás
pagesetup-paper = Papír
pagesetup-size = &Méret:
pagesetup-orientation = Tájolás
pagesetup-portrait = &Álló
pagesetup-landscape = &Fekvő
pagesetup-margins = Margók (milliméter)
pagesetup-left = &Bal:
pagesetup-right = &Jobb:
pagesetup-top = Fel&ső:
pagesetup-bottom = &Alsó:
pagesetup-header = Fejlé&c:
pagesetup-footer = &Lábléc:
pagesetup-scaling = Méretezés
pagesetup-actual-size = E&redeti méret
pagesetup-fit-to-page = &Oldalhoz igazítás
pagesetup-preview = Előnézet
pagesetup-not-a-number = Minden margót számmal, milliméterben kell megadni.
# mm is a whole number of millimeters.
pagesetup-no-room = A margók átfedik egymást, vagy lelógnak a papírról. Legalább { $mm } mm maradjon közöttük az oldalnak.
paper-letter = Letter
paper-legal = Legal
paper-executive = Executive
paper-a3 = A3
paper-a4 = A4
paper-a5 = A5
paper-envelope-10 = 10-es boríték
paper-envelope-dl = DL boríték

## Print
printdlg-title = Nyomtatás
printdlg-printer = Nyomtató
printdlg-name = &Név:
printdlg-status = Állapot:
printdlg-where = Hely:
printdlg-comment = Megjegyzés:
printdlg-ready = Kész
printdlg-printing = Nyomtat
printdlg-stopped = Szünetel
printdlg-stopped-why = Szünetel: { $why }
printdlg-refusing = Nem fogad dokumentumokat
printdlg-none-installed = Nincs telepített nyomtató
printdlg-not-running = A nyomtatási szolgáltatás nem fut
printdlg-looking = Nyomtatók keresése...
# One short line.
printdlg-encrypted = A kiszolgáló titkosítást kér, a Reprise erre nem képes
printdlg-unlisted = A nyomtatók listája nem érhető el
printdlg-range = Nyomtatási tartomány
printdlg-all = &Mind
printdlg-pages = &Oldalak
printdlg-from = &ettől:
printdlg-to = e&ddig:
printdlg-copies = Példányok
printdlg-number-of-copies = &Példányszám:
printdlg-print = Nyomtatás
printdlg-printers = Nyomta&tók...
printdlg-preferences = &Beállítások...
printdlg-bad-range = 1 és { $pages } közötti oldalszámokat adjon meg, az első ne legyen nagyobb az utolsónál.
# most is a whole number of pages.
printdlg-too-many = A Reprise egyszerre legfeljebb { $most } oldalt nyomtat. Válassza az Oldalak lehetőséget, és nyomtassa részletekben a dokumentumot.

## Printing Preferences
printprefs-title = Nyomtatási beállítások
printprefs-about = Ezek a beállítások csak erre a dokumentumra vonatkoznak.
printprefs-paper-size = &Papírméret:
printprefs-two-sided = &Kétoldalas:
printprefs-color = &Szín:
printprefs-quality = &Minőség:
printprefs-paper = { $name } ({ $w } x { $h } { $unit })
printprefs-sides-off = Ki
printprefs-sides-long-edge = Hosszú él (szokásos)
printprefs-sides-short-edge = Rövid él (felfelé lapozva)
printprefs-color-mono = Fekete-fehér
printprefs-color-color = Színes
printprefs-color-auto = Automatikus
printprefs-color-auto-mono = Automatikus fekete-fehér
printprefs-color-process-mono = Fekete-fehér (színekből kevert)
printprefs-quality-draft = Piszkozat
printprefs-quality-normal = Normál
printprefs-quality-high = Kiváló

## Print Preview
printpreview-title = Nyomtatási kép
printpreview-print = &Nyomtatás...
printpreview-next = &Következő
printpreview-previous = &Előző
printpreview-zoom-in = Na&gyítás
printpreview-zoom-out = K&icsinyítés
printpreview-close = &Bezárás
# page and pages are numbers: the page shown and the document's pages.
printpreview-page = { $page }. oldal / { $pages }
printpreview-laying-out = Az oldalak tördelése...
printpreview-drawing = Az oldal rajzolása...

## The file dialog
filedlg-look-in = &Hely:
filedlg-save-in = &Hely:
filedlg-file-name = &Fájlnév:
filedlg-folder = &Mappa:
filedlg-file-type = Fájl&típus:
filedlg-new-folder = Új mappa
# What a screen reader calls the places down the left side, the Glass dialog's folder tree and
# the file list before its folder is known.
placesbar-name = Helyek
filedlg-navigation = Mappák
filedlg-items = Elemek
filedlg-view-large-thumbnails = Nagy miniatűrök
filedlg-view-thumbnails = Miniatűrök
filedlg-view-tiles = Mozaik
filedlg-view-icons = Ikonok
filedlg-view-list = Lista
filedlg-view-details = Részletek
filedlg-menu-select = &Kiválasztás
filedlg-menu-rename = Átne&vezés
filedlg-menu-view = &Nézet
filedlg-menu-refresh = &Frissítés
filedlg-menu-hidden = &Rejtett elemek
filedlg-menu-new = Ú&j
filedlg-menu-new-folder = &Mappa
filedlg-menu-open = &Megnyitás
filedlg-menu-pin = Rögzítés a &helyek között
filedlg-menu-unpin = Eltávolítás a &helyek közül
filedlg-organize = Rendszerezés
filedlg-new-folder-command = Új mappa
filedlg-menu-organize-new-folder = Ú&j mappa
filedlg-menu-layout = E&lrendezés
filedlg-menu-navigation-pane = &Navigációs panel
filedlg-favorites = Kedvencek
filedlg-search-results = Találatok itt: { $place }
filedlg-search-cut = A keresés korán leállt: { $objects } találat látszik
filedlg-chevron-empty = (Üres)

## The Color dialog
colordlg-title = Szín
colordlg-basic = &Alapszínek:
colordlg-custom = &Egyéni színek:
colordlg-define = Egyéni színek me&gadása >>
colordlg-add = &Hozzáadás az egyéni színekhez
colordlg-preview = Szín|Tiszta
colordlg-hue = Ár&ny:
colordlg-sat = &Tel:
colordlg-lum = &Fény:
colordlg-red = &Vörös:
colordlg-green = &Zöld:
colordlg-blue = &Kék:
colordlg-field = Árnyalat és telítettség
colordlg-lum-bar = Fényesség
# A colour box in Basic or Custom colors, by its place in the grid and its colour.
colordlg-well = { $n }. szín: { $color }

## About boxes
# The About banner's copyright, drawn on two lines: this one, then about-banner-holder.
about-banner-years = Copyright (C) 2026
about-banner-holder = A Reprise szerzői
about-save-report = &Jelentés mentése

## The dialog listing programs that keep a session from ending
endsession-title-log-off = Kijelentkezés
endsession-title-turn-off = Számítógép kikapcsolása
endsession-title-restart = Számítógép újraindítása
endsession-intro-log-off = A kijelentkezéshez be kell zárni ezeket a programokat. Mentse a munkáját, és zárja be őket.
endsession-intro-turn-off = A számítógép kikapcsolásához be kell zárni ezeket a programokat. Mentse a munkáját, és zárja be őket.
endsession-intro-restart = A számítógép újraindításához be kell zárni ezeket a programokat. Mentse a munkáját, és zárja be őket.
endsession-outro = A programok azonnali bezárásához kattintson a Bezárás most gombra. A nem mentett munka elvész, hacsak a lista nem jelzi, hogy megmarad. A Mégse gomb visszavisz a programokhoz.
# The same once programs have closed. $back is "yes" when Cancel starts them again, "no" when it does not.
endsession-outro-closed = A programok azonnali bezárásához kattintson a Bezárás most gombra. A nem mentett munka elvész, hacsak a lista nem jelzi, hogy megmarad. A Mégse gomb visszavisz a programokhoz. { $back ->
        [yes] Ekkor a már bezárt programok újraindulnak, egyesek a dokumentumaik nélkül, néhány pedig zárva marad.
       *[no] A már bezárt programok zárva maradnak.
    }
# The session-end box when Reprise could not ask the programs whether they hold unsaved work.
endsession-intro-unchecked = A Reprise nem tudta ellenőrizni, hogy ezekben a programokban van-e nem mentett munka. Mentse a munkáját, és zárja be őket, mielőtt { $goal ->
        [log-off] a kijelentkezés megtörténik.
        [restart] a számítógép újraindul.
       *[turn-off] a számítógép kikapcsol.
    }
endsession-outro-unchecked = A programok bezárásához kattintson a Bezárás most gombra: a Reprise megkéri őket, hogy záródjanak be, és mindegyik rákérdezhet előbb a mentésre. A Mégse gomb visszavisz a programokhoz.
# The session-end box once a critical battery takes over: there is no Cancel.
endsession-outro-critical = Az akkumulátor kritikusan lemerült, ezért a Reprise néhány másodpercen belül bezárja ezeket a programokat. A nem mentett munka elvész, hacsak a lista nem jelzi, hogy megmarad.
endsession-end-now = Bezárás m&ost

## The Log Off and Turn Off Computer panels
powerpanel-switch-user = Más &fiók
powerpanel-switch-user-tip = Más felhasználó is bejelentkezhet, miközben a programok és a fájlok nyitva maradnak.
powerpanel-lock = &Zárolás
powerpanel-lock-tip = Zárolja a számítógépet. A programok és a fájlok nyitva maradnak, a zárolás feloldása után folytatható a munka.
powerpanel-log-off = &Kijelentkezés
powerpanel-log-off-tip = Bezárja a programokat, és befejezi a Reprise-munkamenetet.
powerpanel-stand-by = Ké&szenlét
powerpanel-stand-by-tip = A munkamenet a memóriában marad, a számítógép pedig alacsony fogyasztású állapotba kerül, így a munka gyorsan folytatható.
powerpanel-hibernate = &Hibernálás
powerpanel-hibernate-tip = Lemezre menti a munkamenetet, és kikapcsolja a számítógépet. A következő bekapcsoláskor a munkamenet visszaáll.
powerpanel-turn-off = Kika&pcsolás
powerpanel-turn-off-tip = Leállítja a Reprise-t, hogy a számítógép biztonságosan kikapcsolható legyen.
powerpanel-restart = Ú&jraindítás
powerpanel-restart-tip = Leállítja, majd újraindítja a Reprise-t.
powerpanel-disconnect = Le&csatlakozás
powerpanel-disconnect-tip = Bontja az összes távoli kapcsolatot. A munkamenet tovább fut, így később újra lehet hozzá kapcsolódni.
powerpanel-restart-into = Indítás &ide...
powerpanel-install-updates = F&rissítés telepítése

## The Turn Off Computer and Log Off panels under Classic, as a box
powerbox-title-turn-off = A Reprise leállítása
powerbox-prompt-turn-off = &Mit tegyen a számítógép?
powerbox-prompt-log-off = &Mit szeretne tenni?
powerbox-help = Sú&gó

## An account by its full name $name and its user name $account
person-named = { $name } ({ $account })

## The login screen
logon-title = Bejelentkezés a Reprise-be
logon-user-name = &Felhasználónév:
logon-password = &Jelszó:
logon-shut-down = Leállítás...
logon-turn-off = Számítógép kikapcsolása
logon-begin = A bejelentkezéshez kattintson a nevére
logon-other-user = Másik felhasználó
logon-earlier-users = Előző felhasználók
logon-later-users = További felhasználók
logon-logged-on = Bejelentkezve
logon-password-cue = Jelszó
logon-incorrect = Helytelen felhasználónév vagy jelszó.
logon-current-incorrect = A jelenlegi jelszó helytelen volt. A jelszó módosításához jelentkezzen be újra.
logon-expired = Ez a jelszó lejárt. Jelentkezzen be vele, módosítsa, majd próbálja újra.
logon-now-playing = Most szól
logon-power-failed = A számítógépet nem sikerült leállítani vagy újraindítani.
logon-failed = A bejelentkezés nem sikerült. Az oka a rendszernaplóban olvasható.
logon-backoff = Túl sok próbálkozás. Várjon egy kicsit, és próbálja újra.
logon-checking = Az előző próbálkozás ellenőrzése még tart. Várjon egy kicsit, és próbálja újra.
logon-session-ended-early = A munkamenet az indulás után azonnal véget ért. A naplója a felhasználói naplóban található.
logon-power-off = Leállítás
logon-verifying = Ellenőrzés...
logon-welcome = Üdvözöljük
logon-power-options = Leállítási lehetőségek
logon-ease-of-access = Kisegítő lehetőségek
logon-user-name-cue = Felhasználónév
logon-admin-shut-down = Mások is be vannak jelentkezve ezen a számítógépen. A leállításhoz írja be egy rendszergazda felhasználónevét és jelszavát.
logon-admin-restart = Mások is be vannak jelentkezve ezen a számítógépen. Az újraindításhoz írja be egy rendszergazda felhasználónevét és jelszavát.
logon-shutting-down = Leállítás...
logon-restarting = Újraindítás...
logon-remote = Távolról kapcsolódva
logon-locked = Zárolva
logon-unlock-title = A Reprise zárolásának feloldása
logon-locked-heading = Ez a számítógép zárolva van.
logon-remote-in-use =
    { $today ->
        [yes] A Távoli asztalon át használják { $time } óta. Az itteni feloldás bontja a távoli kapcsolatot.
       *[no] A Távoli asztalon át használják { $date } { $time } óta. Az itteni feloldás bontja a távoli kapcsolatot.
    }
logon-remote-in-use-from =
    A Távoli asztalon át használják { $today ->
        [yes] { $time }
       *[no] { $date } { $time }
    } óta, innen: { $others ->
        [0] { $address }
       *[other] { $address } és még { $others } számítógép
    }. Az itteni feloldás bontja { $others ->
        [0] a távoli kapcsolatot.
       *[other] a távoli kapcsolatokat.
    }
logon-unlock-begin = A feloldáshoz írja be a jelszavát
logon-unlock-to-power = Az újraindításhoz vagy a kikapcsoláshoz fel kell oldani a számítógépet.

## The box of the login screen's Ease of Access button. $keys is the shortcut.
easeofaccess-high-contrast = &Nagy kontraszt ({ $keys })
easeofaccess-reader = &Képernyőolvasó ({ $keys })
easeofaccess-no-reader = Nincs telepített képernyőolvasó

## The security page Ctrl+Alt+Delete opens
security-title = Reprise-biztonság
security-lock = &Zárolás
security-log-off = &Kijelentkezés...
security-password = &Jelszó módosítása...
security-task-manager = &Feladatkezelő

## Calculator
calc-degrees = &Fok
calc-radians = &Radián
calc-grads = &Gradián
calc-history = Előzmények
calc-clear-history = Előzmények &törlése
calc-divide-by-zero = Nullával nem lehet osztani
calc-invalid = Érvénytelen bevitel
calc-overflow = Az eredmény túl nagy
# What a screen reader says for each Calculator key drawn as a symbol or an abbreviation.
calc-key-memory-clear = Memória törlése
calc-key-memory-recall = Memória előhívása
calc-key-memory-store = Tárolás a memóriában
calc-key-memory-add = Hozzáadás a memóriához
calc-key-memory-subtract = Kivonás a memóriából
calc-key-backspace = Utolsó számjegy törlése
calc-key-clear-entry = Bevitel törlése
calc-key-clear = Törlés
calc-key-add = Összeadás
calc-key-subtract = Kivonás
calc-key-multiply = Szorzás
calc-key-divide = Osztás
calc-key-power = Hatványozás
calc-key-equals = Egyenlő
calc-key-negate = Előjelváltás
calc-key-square-root = Négyzetgyök
calc-key-percent = Százalék
calc-key-reciprocal = Reciprok
calc-key-square = Négyzet
calc-key-factorial = Faktoriális
calc-key-sine = Szinusz
calc-key-cosine = Koszinusz
calc-key-tangent = Tangens
calc-key-natural-log = Természetes logaritmus
calc-key-log = Tízes alapú logaritmus
calc-key-pi = Pi
calc-key-e = Euler-szám
calc-key-open = Nyitó zárójel
calc-key-close = Záró zárójel
calc-key-decimal = Tizedesjel
# A trig function on the expression line and in the history; { $operand } is in the angle unit.
calc-trig = { $unit ->
    [radians] { $func }({ $operand } rad)
    [grads] { $func }({ $operand } grad)
   *[degrees] { $func }({ $operand }°)
}

## Character Map
charmap-font = &Betű:
charmap-block = B&lokk:
charmap-search = &Keresés:
charmap-all-blocks = Minden blokk
charmap-to-copy = Má&solandó karakterek:
charmap-select = Ki&választás
charmap-grid = Karakterek
# Where the picked character's name goes, when the search finds nothing in the block shown.
charmap-none = Itt egyik karakter sem felel meg a keresésnek.
# Under the picked character. $count characters answer the search that $font has and the font shown lacks.
charmap-others = Ebben a betűtípusban még { $count } találat van: { $font }
charmap-nowhere = Más telepített betűtípusban sincs ilyen.

## A raster editor's sizing handles
size-handle-right = Szélesség módosítása
size-handle-bottom = Magasság módosítása
size-handle-corner = Szélesség és magasság módosítása

## The frame a picture is cropped to
# A screen reader's name for the frame: its size and its left and top edge's place, in picture pixels, plain digits.
crop-frame = Vágókeret, { $width } x { $height }, helye: { $x }, { $y }

## Key names in a shown chord ("Ctrl+Z", "Super+Shift+Page Up"), and the mark between them. Letters,
## signs and F1-F24 show as they are. A key cap as keycap::key_text spells it.
key-separator = +
key-ctrl = Ctrl
key-shift = Shift
key-alt = Alt
key-super = Super
key-del = Del
key-delete = Delete
key-ins = Ins
key-insert = Insert
key-enter = Enter
key-esc = Esc
key-escape = Escape
key-tab = Tab
key-space = Szóköz
key-backspace = Backspace
key-home = Home
key-end = End
key-pgup = PgUp
key-pgdn = PgDn
key-page-up = Page Up
key-page-down = Page Down
key-left = Balra
key-right = Jobbra
key-up = Fel
key-down = Le
key-print = Print
key-caps-lock = Caps Lock
key-num-lock = Num Lock
key-scroll-lock = Scroll Lock
key-sysrq = SysRq
key-pause = Pause
key-menu = Menü
key-left-ctrl = Bal Ctrl
key-right-ctrl = Jobb Ctrl
key-left-alt = Bal Alt
key-right-alt = Jobb Alt
key-left-shift = Bal Shift
key-right-shift = Jobb Shift
key-left-super = Bal Super
key-right-super = Jobb Super
key-audio-mute = Némítás
key-audio-raise-volume = Hangerő fel
key-audio-lower-volume = Hangerő le
key-audio-mic-mute = Mikrofon némítása
key-audio-play = Lejátszás
key-audio-pause = Szünet
key-audio-stop = Leállítás
key-audio-prev = Előző szám
key-audio-next = Következő szám
key-mon-brightness-up = Fényerő fel
key-mon-brightness-down = Fényerő le
key-kbd-brightness-up = Billentyűzetfény fel
key-kbd-brightness-down = Billentyűzetfény le
key-power-off = Bekapcsológomb
key-sleep = Alvás
## Mouse triggers a shortcut may end in
key-wheel-up = Görgő fel
key-wheel-down = Görgő le
key-wheel-left = Görgő balra
key-wheel-right = Görgő jobbra
key-middle-button = Középső gomb
key-back-button = Vissza gomb
key-forward-button = Előre gomb
# A mouse button past the named ones, by its number.
key-button = { $n }. gomb
## The last page of the welcome wizard
welcome-ready-start-hold = A { $super_key } billentyű (emblémával, az { $alt } mellett) megnyitja a Start menüt. Egy másodpercig nyomva tartva megjelenik az összes gyorsbillentyű.
welcome-ready-start = A { $super_key } billentyű (emblémával, az { $alt } mellett) megnyitja a Start menüt.
welcome-ready-launcher = { $keys } keresőmezőt nyit: írja be egy program nevének néhány betűjét, majd nyomja meg az { $enter } billentyűt.
welcome-ready-clipboard = { $keys } előhozza a korábban másolt elemeket.
welcome-ready-settings = Minden, amit itt kiválasztott, és még sok más is megtalálható a Beállításokban.

## The keyboard shortcut sheet
keysheet-title = Gyorsbillentyűk

## A shortcut box holding no chord
hotkey-none = Nincs

## A mini view: a small live picture of a window, kept above the others
# title is the window's title.
miniview-title = Mini nézet: { $title }

## The Welcome wizard
welcome-interface-classic = Reprise &Classic
welcome-interface-blue = Reprise &Blue
welcome-interface-glass = Reprise &Glass
welcome-interface-title = Üdvözli a Reprise
welcome-import-subtitle = Hozza magával a beállításait, vagy válasszon újakat.
# $desktop is the desktop's name, GNOME or Plasma.
welcome-import-found = Ebben a fiókban egy másik asztal ({ $desktop }) beállításai is megvannak, például a háttér, a betűméret vagy a billentyűzetkiosztás.
welcome-import-how = Az Importálás felsorolja őket, és átveszi azokat, amelyek bejelölve maradnak. A következő oldalakon már ezek lesznek kiválasztva.
welcome-interface-subtitle = Válasszon felületet. Később a Beállítások > Megjelenés oldalon módosítható.
welcome-light = Vi&lágos
welcome-dark = &Sötét
welcome-text-size = &Betűméret:
welcome-look-title = Világos vagy sötét
welcome-look-subtitle = És hogy mekkora betűkkel írjon a Reprise.
welcome-picture-title = Fiókkép
welcome-picture-subtitle = Válasszon képet. Később a Felhasználói fiókok ablakban módosítható.
welcome-picture-pictures = Képek
welcome-background-title = Asztali háttér
welcome-background-subtitle = Válasszon képet. Később a Beállítások > Háttér oldalon módosítható.
# Its access key differs from Back's.
welcome-browse = Ta&llózás...
welcome-ready-title = A Reprise készen áll
welcome-ready-subtitle = Néhány hasznos billentyű.
welcome-skip = &Kihagyás

## An account picture picker
userpicture-browse = &Tallózás...

##

addressbar-address = Cím
addressbar-go = Ugrás

breadcrumb-overflow = Feljebb lévő helyek
breadcrumb-chevron = Mappák itt: { $name }
breadcrumb-history = Korábbi helyek
breadcrumb-refresh = Frissítés

calendar-settings = Dátum és idő beállításai...

# $expander is what the tree draws on a folder with folders inside: box (a plus sign) or arrow
browsefolder-hint = { $expander ->
        [arrow] Almappák megjelenítése: kattintás a mappára.
       *[box] Almappák megjelenítése: kattintás a pluszjelre.
    }
browsefolder-new-folder-label = Ú&j mappa

fingerprints-about = Az ujjlenyomatokkal jelszó nélkül is feloldható a képernyő, és megválaszolhatók a rendszergazdai jelszókérések.
fingerprints-looking = Ujjlenyomat-olvasó keresése...
fingerprints-no-service = Az ujjlenyomatokhoz fprintd kell, de ez nincs telepítve ezen a számítógépen.
fingerprints-no-reader = Ehhez a számítógéphez nincs ujjlenyomat-olvasó csatlakoztatva.
fingerprints-not-authorized = Ebből a munkamenetből nem olvashatók be ujjlenyomatok.
fingerprints-silent = Az ujjlenyomat-szolgáltatás nem válaszol. Zárja be a Tulajdonságok ablakot, és nyissa meg újra.
fingerprints-none-added = Még nincs felvett ujjlenyomat. Felvenni a Hozzáadás gombbal lehet.
fingerprints-all-added = Mind a tíz ujj fel van véve. Az újbóli felvételhez előbb törölni kell egyet.
fingerprints-not-yours = Mindenki maga veszi fel az ujjlenyomatait. Itt csak a sajátjai módosíthatók.

displaypanel-settings = Beállítások...
displaypanel-night-light = Éjszakai fény

favorites-add-title = Hozzáadás a kedvencekhez
favorites-organize-title = Kedvencek rendszerezése

fontsample-pangram = Árvíztűrő tükörfúrógép és jó wxyq. 1234567890

filesheet-calculating = Számítás...
filesheet-name-field = Név

netconnect-connect-title = Kapcsolódás kiszolgálóhoz
netconnect-connect-message = Írja be egy megosztott mappa vagy egy kiszolgáló címét, például smb://szerver/mappa vagy sftp://nev@szerver/mappa.
netconnect-wrong = Helytelen felhasználónév vagy jelszó.

remotepassword-title = Távoli asztali jelszó
remotepassword-has-one = Van beállítva távoli asztali jelszó. A hálózati szintű hitelesítést használó kliensek ezzel jelentkeznek be.
remotepassword-has-none = Nincs beállítva távoli asztali jelszó. A kliensek a bejelentkezési jelszóval, TLS-en át jelentkeznek be.
remotepassword-has-one-short = Van beállítva távoli asztali jelszó.
remotepassword-has-none-short = Nincs beállítva távoli asztali jelszó.
remotepassword-remote-off = A távoli bejelentkezés ki van kapcsolva ezen a számítógépen. Rendszergazda kapcsolhatja be a Beállítások > Bejelentkezéskezelő oldalon.
remotepassword-silent = A Reprise bejelentkezéskezelője nem válaszol. Újabb próbálkozás...
remotepassword-root = A root fiók nem jelentkezhet be távolról, ezért nincs távoli asztali jelszava.
remotepassword-not-in-group = Ehhez a fiókhoz nem állítható be távoli asztali jelszó, mert nem tagja ennek a csoportnak: { $group }. Rendszergazda veheti fel a csoportba.
remotepassword-too-short = A távoli asztali jelszó túl rövid ahhoz, hogy biztonságos legyen. Cserélje hosszabbra.

trayflyout-link = Testreszabás...

searchfield-cue = Keresés
searchfield-cue-in = Keresés: { $name }
searchfield-clear = Törlés

navbuttons-bar = Navigáció
navbuttons-recent = Legutóbbi oldalak
# $place is the folder Back goes to.
navbuttons-back-to = Vissza ide: { $place }
# $place is the folder Forward goes to.
navbuttons-forward-to = Előre ide: { $place }

navrow-splitter = Keresőmező átméretezése

cliphistory-empty = Még nincs másolt elem.
cliphistory-filter = Szűrő
cliphistory-list = A vágólap elemei

emojipicker-no-match = Nincs ilyen emoji.
emojipicker-tabs = Kategóriák
emojipicker-search = Emoji keresése
emojipicker-list = Emojik
emojipicker-tab-recent = Legutóbb használtak
emojipicker-tab-smileys = Mosolyok és érzelmek
emojipicker-tab-people = Emberek és testrészek
emojipicker-tab-animals = Állatok és természet
emojipicker-tab-food = Étel és ital
emojipicker-tab-travel = Utazás és helyek
emojipicker-tab-activities = Tevékenységek
emojipicker-tab-objects = Tárgyak
emojipicker-tab-symbols = Szimbólumok
emojipicker-tab-flags = Zászlók

notifyhistory-dnd-label = Ne zavarjanak
notifyhistory-clear-label = Ürítés
notifyhistory-group-clear-label = Törlés
# What a screen reader says of a program whose notifications are folded away.
notifyhistory-collapsed = összecsukva
# The chip past the notifications that show: how many more wait.
notifysheet-more = még { NUMBER($count, useGrouping: "false") }
notifyhistory-empty-label = Nincs értesítés
notifyhistory-list = Értesítések
notifyhistory-replied-label = Elküldve
notifyhistory-no-app = Egyéb

openwith-title = Megnyitás ezzel
# $target is what the program is for: opening a link (a web address) or a file, or starting at log on.
openwith-prompt = { $target ->
        [link] Válassza ki, melyik program nyissa meg ezt a hivatkozást:
        [startup] Válassza ki, melyik program induljon el bejelentkezéskor:
       *[file] Válassza ki, melyik program nyissa meg ezt a fájlt:
    }
# In place of openwith-prompt over a list without recommended programs. Two lines in all.
openwith-prompt-unknown = { $target ->
        [link] Nincs olyan telepített program, amely megnyitja az ilyen hivatkozásokat. Telepítsen egyet, vagy válasszon itt:
       *[file] Nincs olyan telepített program, amely megnyitja az ilyen fájlokat. Telepítsen egyet, vagy válasszon itt:
    }
openwith-recommended = Ajánlott programok:
openwith-others = Egyéb programok:
# A program whose name another program shares, told apart by $tell: its maker (GNOME, Reprise),
# how it was installed (openwith-origin-snap) or, failing those, its desktop entry's id.
openwith-same-name = { $name } ({ $tell })
# What tells a program from another of its name when it was installed as a Snap or a Flatpak, or is an
# AppImage in the Start menu.
openwith-origin-snap = Snap
openwith-origin-flatpak = Flatpak
openwith-origin-appimage = AppImage
openwith-group = &Programok
# $target is what is being opened: link (a web address), file, or untyped, a file whose name has no
# known type and no ending a program can be kept for: the box beside this text is greyed.
openwith-always = { $target ->
        [link] &Mindig a kiválasztott program nyissa meg az ilyen hivatkozásokat
        [untyped] Ilyen végű névhez nem rendelhető program
       *[file] &Mindig a kiválasztott program nyissa meg az ilyen fájlokat
    }

newshortcut-title = Parancsikon létrehozása

attrs-attr-intro = Ezek az attribútumok fognak megváltozni:
attrs-attr-question = Csak erre a mappára vonatkozzon a módosítás, vagy az összes almappára és fájlra is?
attrs-set-attr-question = Csak a kijelölt elemekre vonatkozzon a módosítás, vagy az összes almappára és fájlra is?

locationprompt-title = Tartózkodási hely
locationprompt-detail-text = A megjegyzett válasz a Beállítások Adatvédelem oldalán törölhető.

osd-not-adjustable = Nem állítható

access-attention = Figyelmet kér
access-quick-more-name = További gyorsindítási gombok

tooltip-notify-more-name = További műveletek

launcher-windows-heading = Ablakok
launcher-programs-heading = Programok
launcher-settings-heading = Beállítások
# What a screen reader calls the list of matches under the search field.
launcher-results = Találatok

# $files is what becomes of the files that both folders have: a question follows for each ("asked"), for each but those found to be the same ("asked-unless-same"), or for none, as an answer was given for all files ("answered"), or only for those that would not go to the Recycle Bin ("answered-unless-gone"). In the two "answered-unless-same" ones the user chose to skip the files that are the same. "replaced" is a folder in a zip, where no question follows and no Recycle Bin keeps the old file, so Undo ends there. A restore has none of those three.
replacebox-merge-text = { $op ->
    [restore] { $files ->
        [asked-unless-same] A meglévő mappa fájljai megmaradnak. Ha egy visszaállítandó fájlnak ugyanaz a neve, mint egy meglévőnek, a Reprise rákérdez, kivéve, ha a tartalmuk is azonos. Így is visszaállítja a mappát?
        [answered] A meglévő mappa fájljai megmaradnak. Az azonos nevű fájlokra az összesre adott válasz érvényes. Így is visszaállítja a mappát?
        [answered-unless-gone] A meglévő mappa fájljai megmaradnak. Az azonos nevű fájlokra az összesre adott válasz érvényes, de a Reprise rákérdez minden olyan fájlra, amely véglegesen törlődne. Így is visszaállítja a mappát?
       *[asked] A meglévő mappa fájljai megmaradnak. Ha egy visszaállítandó fájlnak ugyanaz a neve, mint egy meglévőnek, a Reprise rákérdez. Így is visszaállítja a mappát?
    }
   *[put] { $files ->
        [asked-unless-same] A meglévő mappa fájljai megmaradnak. Ha egy érkező fájlnak ugyanaz a neve, mint egy meglévőnek, a Reprise rákérdez, kivéve, ha a tartalmuk is azonos. Egyesíti a két mappát?
        [answered] A meglévő mappa fájljai megmaradnak. Az azonos nevű fájlokra az összesre adott válasz érvényes. Egyesíti a két mappát?
        [answered-unless-gone] A meglévő mappa fájljai megmaradnak. Az azonos nevű fájlokra az összesre adott válasz érvényes, de a Reprise rákérdez minden olyan fájlra, amely véglegesen törlődne. Egyesíti a két mappát?
        [answered-unless-same] A meglévő mappa fájljai megmaradnak. Az azonos nevű fájlokra az összesre adott válasz érvényes, de az azonos tartalmú fájlok kimaradnak. Egyesíti a két mappát?
        [answered-unless-same-or-gone] A meglévő mappa fájljai megmaradnak. Az azonos nevű fájlokra az összesre adott válasz érvényes, de az azonos tartalmú fájlok kimaradnak, és a Reprise rákérdez minden olyan fájlra, amely véglegesen törlődne. Egyesíti a két mappát?
        [replaced] Ha egy érkező fájlnak ugyanaz a neve, mint egy meglévőnek, lecseréli azt, és a régi fájl véglegesen törlődik. A Reprise nem kérdez rá egyenként. Ha lesz ilyen csere, ez és a korábbi műveletek nem vonhatók vissza. A többi fájl megmarad. Egyesíti a két mappát?
       *[asked] A meglévő mappa fájljai megmaradnak. Ha egy érkező fájlnak ugyanaz a neve, mint egy meglévőnek, a Reprise rákérdez. Egyesíti a két mappát?
    }
}

traycustomize-all-icons = &Minden ikon és értesítés mindig látszik a tálcán
traycustomize-current = Jelenlegi elemek
traycustomize-past = Korábbi elemek

mixer-balance = Egyensúly:
mixer-volume = Hangerő:
mixer-advanced = Speciális
mixer-default = Alap

volumepopup-volume = Hangerő
volumepopup-output = Kimenet:
volumepopup-input = Bemenet:
volumepopup-now-playing = Most szól
volumepopup-settings = Hangbeállítások...
volumepopup-no-device = Nincs hangeszköz

startpanel-all-programs = Minden program
startpanel-power-log-off = Kijelentkezés
startpanel-power-lock = Zárolás
startpanel-power-restart = Újraindítás
startpanel-log-off = Kijelentkezés
startpanel-search-cue = Programok és fájlok keresése
startpanel-user-accounts = Felhasználói fiókok
startpanel-see-more = További találatok

colorbutton-other-label = &Egyéb...

sample-message = Üzenet szövege
sample-message-title = Üzenet
sample-inactive-window = Inaktív ablak
sample-active-window = Aktív ablak
sample-normal = Normál
sample-disabled = Letiltott
sample-selected = Kijelölt
sample-window-text = Ablak szövege

## The dialog that sorts photos, or any files, into folders by date
# The two dates to sort by, side by side, each in half the dialog's width: when a photo was taken, or when any file was last changed (the Date Modified column).
sortphotos-date-taken = A &készítés dátuma
sortphotos-date-modified = A &módosítás dátuma
sortphotos-by-year = É&v szerint (2024)
sortphotos-by-month = Év és &hónap szerint (2024-07)
# The files are a photo's raw file, its edits and the short film of a Live Photo, and a film's subtitles.
sortphotos-along = Az összetartozó fájlok &együtt mozogjanak
# Over the list of folders; $count below is the photos that go into one.
sortphotos-folders = A fájlok ezekbe a ma&ppákba kerülnek:
# The same when the sort is for the whole folder, not some files picked in it. $what is files, or photos when only photos and films move.
sortphotos-folders-whole = { $what ->
        [photos] A mappa összes fényképe és videója ezekbe a ma&ppákba kerül:
       *[files] A mappa összes fájlja ezekbe a ma&ppákba kerül:
    }
sortphotos-photos = { $count } fájl
# Photos and films that carry no date, but whose name does, like IMG_20230501_120010.jpg.
sortphotos-by-name = { $count } fájl dátuma a nevéből származik.
# In the tip of a folder. $names are up to ten of those files' names, $more how many others there are.
sortphotos-by-name-tip = { $more ->
        [0] Dátum a név alapján: { $names }
       *[other] Dátum a név alapján: { $names } és még { $more }
    }
# In the list's notes while each file's date is read; $count is 0 until the files are listed.
sortphotos-reading = { $count ->
        [0] A fájlok dátumának beolvasása...
       *[other] A dátumok beolvasása: { $done } / { $count } fájl...
    }
sortphotos-go-along = { $count } fájl együtt mozog azzal, amelyikhez tartozik.
sortphotos-undated = { $count } fájl a helyén marad, mert nincs olvasható dátuma.
# Photos in a folder that already has the name they would move to.
sortphotos-placed = { $count } fájl már a mappájában van.
# Files named after another one (a photo's edits, film or raw file, a film's subtitles), which a sort leaves.
sortphotos-companions = { $count } fájl a helyén marad, mert egy másik fájl nevét viseli.
# In half the list's width, beside the name of a photo or film that stays.
sortphotos-no-date = nincs dátuma, marad
# In half the list's width, beside a folder's name that a file has already: the photos that stay.
sortphotos-blocked = { $count } marad, a név foglalt
# That row's tip. $name is the file's name, like 2024.
sortphotos-blocked-tip = Egy fájl neve megegyezik a mappáéval: { $name }. Nevezze át, hogy ezek a fájlok is a mappába kerülhessenek.
sortphotos-none = Ebben a mappában nincsenek fényképek vagy videók.
# The same when any file could be sorted, by the date it was changed.
sortphotos-no-files = Ebben a mappában nincs rendezhető fájl.
sortphotos-sort = &Rendezés

## The Rename dialog for several items
batchrename-replace-text = &Szöveg cseréje
batchrename-find = &Keresés:
batchrename-replace-with = &Csere erre:
batchrename-ignore-case = Kis- és na&gybetű mindegy
# Before the field that takes the text every new name starts with.
batchrename-front = Szöveg az &elejére:
batchrename-number-the-names = Nevek s&zámozása
batchrename-base-name = &Alapnév:
# Every number gets the digits of the last one, so that the names list in order everywhere.
batchrename-zeros = &Vezető nullák (01)
batchrename-date-taken = A készítés &dátuma (2024-07-15 20.05.00)
# The date in the Date Modified column.
batchrename-date-modified = A &módosítás dátuma (2024-07-15 20.05.00)
batchrename-keep-extensions = Kiter&jesztések megtartása
batchrename-preview = Elő&nézet:

##

binsheet-do-not-move-files-to-the =
    A fájlok ne kerüljenek a &Lomtárba.
    Törléskor azonnal távolítsa el őket
binsheet-configure-drives-independently = Meghajtónként &külön beállítás
binsheet-use-one-setting-for-all-drives = Közös &beállítás minden meghajtóra
binsheet-maximum-size-of-recycle-bin = A Lomtár legna&gyobb mérete
binsheet-percent-of-each-drive = (a meghajtók méretének százaléka)
binsheet-display-delete-confirmation-dialog = Megerősítés kérése &törlés előtt
# A number of days follows, then binsheet-days.
binsheet-delete-items-older-than = &Régi elemek törlése:
binsheet-days = nap után
binsheet-size-of-drive = Meghajtó mérete:
binsheet-space-reserved = Fenntartott hely:
binsheet-maximum-size-of-recycle-bin-percent = A Lomtár legna&gyobb mérete (%)
binsheet-global = Globális

filesheet-attrs-choose-the-settings-you-want-for = Válassza ki a kijelölt elemek beállításait
filesheet-attrs-archive-and-index-attributes = Archiválás és indexelés
filesheet-attrs-compress-or-encrypt-attributes = Tömörítés és titkosítás
filesheet-attrs-compress-contents-to-save-disk-space = &Tömörítés a lemezterület kíméléséhez
filesheet-attrs-encrypt-contents-to-secure-data = Tit&kosítás az adatok védelméhez
filesheet-attrs-details = &Részletek
filesheet-attrs-apply-changes-to-this-folder-only = Csak erre a mappára vonatkozzon
filesheet-attrs-apply-changes-to-this-folder-subfolders = Az almappákra és a fájlokra is vonatkozzon
filesheet-attrs-apply-changes-to-the-selected-items = Csak a kijelölt elemekre vonatkozzon
filesheet-attrs-apply-changes-to-the-selected-items-2 = Az almappákra és a fájlokra is vonatkozzon

filesheet-bin-origin = Eredeti hely:
filesheet-bin-deleted = Törölve:
filesheet-bin-attributes = Attribútumok
filesheet-bin-archive = Archi&válható
filesheet-bin-compressed = &Tömörített
filesheet-bin-encrypt-contents = T&itkosított
filesheet-bin-restore = Visszaállítás

filesheet-drive-file-system = Fájlrendszer:
filesheet-drive-used-space = Foglalt hely:
filesheet-drive-free-space = Szabad hely:
filesheet-drive-capacity = Kapacitás:
filesheet-drive-device = Eszköz:
filesheet-drive-eject = &Kiadás

filesheet-checksums-sha256 = SHA-256:
filesheet-checksums-md5 = MD5:
# The SHA-256 sum's Copy button is edit-copy; this one takes another access key.
filesheet-checksums-copy-md5 = Máso&lás
filesheet-checksums-calculate = &Kiszámítás
filesheet-checksums-compare-with = Összehasonlítás &ezzel:

filesheet-customize-what-kind-of-folder-do-you = Milyen mappa legyen?
filesheet-customize-use-this-folder-type-as-a = Mappa&típus sablonként:
filesheet-customize-also-apply-this-template-to-all = A sablon az összes al&mappára is vonatkozzon
filesheet-customize-folder-pictures = Mappaképek
filesheet-customize-for-thumbnails-view-you-can-put =
    Miniatűr nézetben egy kép
    emlékeztethet arra, hogy mi
    van a mappában.
filesheet-customize-preview = Előnézet:
filesheet-customize-choose-picture = &Kép választása...
filesheet-customize-restore-default = Alapért&elmezett
filesheet-customize-folder-icons = Mappaikonok
filesheet-customize-for-all-views-except-thumbnails-you =
    A miniatűrök kivételével minden nézetben más ikon
    kerülhet a szokásos „mappa” ikon helyére.
filesheet-customize-change-icon = &Ikoncsere...
filesheet-customize-look-for-icons-in-this-file = &Ikonok keresése ebben a fájlban:
# The screen-reader name of an icon in that list that is a picture file, which has no name of its own.
iconlist-picture-from-a-file = Kép egy fájlból
filesheet-customize-select-an-icon-from-the-list = &Válasszon ikont a listából:

filesheet-general-type = Típus:
filesheet-general-type-of-file = Fájltípus:
filesheet-general-description = Leírás:
filesheet-general-location = Hely:
filesheet-general-size = Méret:
filesheet-general-size-on-disk = Lemezterület:
filesheet-general-contains = Tartalma:
filesheet-general-created = Létrehozva:
filesheet-general-modified = Módosítva:
filesheet-general-accessed = Hozzáférés:
filesheet-general-opens-with = Program:
filesheet-general-change = &Módosítás...
filesheet-general-advanced = &Speciális...
filesheet-general-owner = Tulajdonos:
# Over lines such as "Owner: open and change" and "Everyone else: no access".
filesheet-general-permissions = Jogosultságok:
filesheet-general-read-only = Írásvé&dett
filesheet-general-hidden = &Rejtett
# Under the choices of who can open a folder: they go to its files and folders too.
filesheet-general-allow-inside = A &benne lévőkre is
filesheet-general-executable = &Futtatható
filesheet-general-hidden-items-show-with-view-hidden = Megjelenítésük: Nézet > Rejtett elemek.

filesheet-inert-local-sharing-and-security = Helyi megosztás és biztonság
# "General" is the sheet's first tab, "Permissions" a heading on it, and "Shared with Me" a group of
# the Computer window. Five lines at most.
filesheet-inert-share-with-people-here = Ha ezt a mappát a számítógép más felhasználóival is meg szeretné osztani, használja az Általános lap Jogosultságok részét. A Számítógép ablak Velem megosztva csoportja csak a saját mappákat és a közvetlenül bennük lévő, módosítható mappákat sorolja fel.
filesheet-inert-make-this-folder-private = A mappa legyen &privát
filesheet-inert-network-sharing-and-security = Hálózati megosztás és biztonság
filesheet-inert-this-computer-shares-no-folders-on =
    Ez a számítógép nem oszt meg mappákat a hálózaton.
    A megosztáshoz fájlkiszolgáló kell, például Samba,
    amelyet a Reprise-en kívül kell beállítani.
filesheet-inert-if-you-understand-the-security-risks =
    Ha tisztában van a biztonsági kockázatokkal,
    a fájlkiszolgálón maga is megoszthatja a mappát.
filesheet-inert-learn-more-about-sharing-and-security = További információ a megosztásról és a biztonságról.
filesheet-inert-if-you-have-problems-with-this =
    Ha ez a program nem működik jól, de egy korábbi
    rendszeren még jól működött, válassza ki az annak
    megfelelő kompatibilis módot.
filesheet-inert-compatibility-mode = Kompatibilis mód
filesheet-inert-run-this-program-in-compatibility-mode = P&rogram futtatása kompatibilis módban:
filesheet-inert-display-settings = Megjelenítés
filesheet-inert-run-in-256-colors = Futtatás 256 &színnel
filesheet-inert-run-in-640-x-480-screen = Futtatás 640 x 480 képpontos &felbontással
filesheet-inert-disable-visual-themes = &Vizuális témák kikapcsolása
filesheet-inert-input-settings = Bevitel
filesheet-inert-turn-off-advanced-text-services-for = Speciális szövegszolgáltatások kikapcsolása
filesheet-inert-learn-more-about-program-compatibility = További információ a programok kompatibilitásáról.

filesheet-links-normal-window = Normál ablak
filesheet-links-minimized = Kis méret
filesheet-links-maximized = Teljes méret
filesheet-links-target-type = Cél típusa:
filesheet-links-target-location = Cél helye:
filesheet-links-target = &Cél:
filesheet-links-start-in = &Indítás helye:
filesheet-links-shortcut-key = &Gyorsbillentyű:
filesheet-links-run = &Futtatás:
filesheet-links-comment = &Megjegyzés:
filesheet-links-url = &URL-cím:
filesheet-links-find-target = Cé&l keresése...
filesheet-links-change-icon = Iko&ncsere...
filesheet-links-advanced = &Speciális...
filesheet-links-visits = Látogatások:
filesheet-links-unknown = Ismeretlen

filesheet-summary-title = &Cím:
filesheet-summary-subject = &Tárgy:
filesheet-summary-category = &Kategória:
filesheet-summary-keywords = Cí&mkék:
filesheet-summary-comments = &Jegyzet:
# When a photo was taken and with what, below the fields of the Summary page.
filesheet-summary-taken = Készült:
filesheet-summary-camera = Kamera:
filesheet-summary-advanced = &Speciális >>
filesheet-summary-there-are-no-summary-properties-in = A kijelölt elemeknek nincsenek közös összegzési adataik
filesheet-summary-simple = << &Egyszerű

filesheet-general = Általános

folderopts-browse-folders = Mappák megnyitása
folderopts-open-each-folder-in-the-same = Minden mappa &ugyanabban az ablakban
folderopts-open-each-folder-in-its-own = Minden mappa saját a&blakban
folderopts-click-items-as-follows = Kattintás az elemekre
folderopts-single-click-to-open-an-item = Megnyitás &egy kattintással, kijelölés rámutatással
folderopts-double-click-to-open-an-item = Megnyitás &dupla, kijelölés egy kattintással
folderopts-hidden-files-and-folders = Rejtett fájlok és mappák
folderopts-do-not-show-hidden-files-and = A &rejtett fájlok és mappák ne látszódjanak
folderopts-show-hidden-files-and-folders = Rejtett fájlok és mappák &megjelenítése
folderopts-hide-extensions-for-known-file-types = Ismert fájltípusok &kiterjesztésének elrejtése
folderopts-show-pop-up-description-for-folder = Leírá&s megjelenítése az elemekre mutatva
folderopts-do-not-cache-thumbnails = Miniatűrök gyorsí&tótárazásának kikapcsolása
folderopts-types-about = Az egyes fájltípusokat megnyitó programok az Alapértelmezett programok oldalon választhatók ki.
folderopts-default-programs = &Programok beállítása...

importsheet-changes = Változások
importsheet-list = Talált beállítások
importsheet-shortcuts = Gyorsbillentyűk: a Beállítások Gyorsbillentyűk oldalán adhatók meg
importsheet-found-but-reprise-has-no-setting = Megvan, de a Reprise-ben nincs ilyen beállítás
importsheet-reprise-found-no-gnome-or-plasma = A Reprise nem talált GNOME- vagy Plasma-beállításokat ebben a fiókban.
importsheet-nothing-found = Nincs talált beállítás.
importsheet-found-these = A Reprise ezeket a beállításokat találta itt: { $source }. Jelölje be, amelyeket át szeretne hozni. Az Importálás gombig semmi sem változik.
importsheet-found-these-all-set = A Reprise ezeket a beállításokat találta itt: { $source }. Mindegyik be van már állítva, vagy nincs megfelelője a Reprise-ben.
importsheet-import-from = Importálás i&nnen:
importsheet-import = &Importálás
importsheet-imported = Importálva

traycustomize-name = Név
traycustomize-behavior = Viselkedés
traycustomize-icons = Ikonok
traycustomize-behaviors = Viselkedés

## traycustomize (Classic and Glass wording)
traycustomize-classic-auto = Elrejtés, ha inaktív
traycustomize-classic-hide = Mindig rejtett
traycustomize-classic-show = Mindig látható
traycustomize-classic-mute = Rejtett, értesítés nélkül
traycustomize-glass-show = Ikon és értesítések megjelenítése
traycustomize-glass-mute = Ikon és értesítések elrejtése
traycustomize-glass-hide = Csak az értesítések megjelenítése
traycustomize-title-classic = Értesítések testreszabása
traycustomize-title-glass = Az értesítési terület ikonjai
traycustomize-intro-classic =
    A Reprise a tálcán tartja az aktív és a sürgős elemek ikonjait, a tétleneket pedig a nyíl mögé rejti. Itt bármelyik elem viselkedése módosítható.
traycustomize-intro-glass =
    A rejtett ikonok és értesítéseik nem jelzik a változásokat. A rejtett ikonok az értesítési terület melletti nyílra kattintva bármikor megnézhetők.
traycustomize-heading = Válassza ki, mely ikonok és értesítések jelenjenek meg a tálcán
traycustomize-prompt-classic = Jelöljön ki egy elemet, majd válassza ki a viselkedését:
traycustomize-prompt-glass = Jelöljön ki egy elemet, majd válassza ki a viselkedését:
traycustomize-restore-glass = Az ikonok alapértelmezett viselkedésének visszaállítása
traycustomize-system-button = &Rendszerikonok...
traycustomize-title-system = Rendszerikonok
traycustomize-heading-system = Rendszerikonok be- és kikapcsolása
traycustomize-intro-system-classic =
    Kapcsolja ki azokat az ikonokat, amelyekre nincs szükség. Eltűnnek a tálcáról, de az értesítéseik továbbra is megjelennek.
traycustomize-intro-system-glass = A kikapcsolt rendszerikon eltűnik az értesítési területről. Az értesítései továbbra is megjelennek.
traycustomize-prompt-system = Jelöljön ki egy ikont, majd kapcsolja be vagy ki:
traycustomize-on = Be
traycustomize-off = Ki

##

systemicon-clock = Óra
systemicon-network = Hálózat
systemicon-power = Energia
systemicon-layout = Billentyűzetkiosztás

filesheet-summary-author = S&zerző:

## filesheet tabs
filesheet-tab-summary = Összegzés
filesheet-tab-sharing = Megosztás
filesheet-tab-compatibility = Kompatibilitás
filesheet-tab-customize = Testreszabás
filesheet-tab-shortcut = Parancsikon
filesheet-tab-web-document = Webdokumentum
filesheet-tab-checksums = Ellenőrzőösszegek

## filesheet attrs (the kind of item is `folder` or `file`)
filesheet-attrs-options =
    Válassza ki ennek a { $kind ->
        [folder] mappának
       *[file] fájlnak
    } a beállításait.
filesheet-attrs-ready =
    { $kind ->
        [folder] A mappa
       *[file] A fájl
    } &archiválható
filesheet-attrs-index =
    { $kind ->
        [folder] A mappa
       *[file] A fájl
    } &indexelhető a gyors kereséshez
filesheet-attrs-subfolders-asked = A módosítások alkalmazásakor a Reprise megkérdezi, hogy az összes almappára és fájlra is vonatkozzanak-e.

##

classic-taskbar-start = Start
# Blue writes the word on its Start button in small letters.
blue-taskbar-start = start

arrange-monitor-arrangement = Kijelzők elrendezése
# What a screen reader says of a monitor: its corner on the desktop, in pixels.
arrange-monitor-place = Helye: { NUMBER($x, useGrouping: "false") }, { NUMBER($y, useGrouping: "false") }

## A view's column picker: Task Manager's Select Columns, Explorer's Choose Details
columnpick-move-up = &Feljebb
columnpick-move-down = &Lejjebb
columnpick-width = Az oszlop &szélessége (képpont):

##

favorites-favorites-shared-with-gtk-programs-file = &Kedvencek (a GTK-programok fájlablakaival közösek):
favorites-move-down = Le&jjebb
favorites-name = &Név:
favorites-rename = Átne&vezés
favorites-address = Cím:

fontview-face = &Változat:
fontview-this-file-is-not-a-font = Ez a fájl nem olyan betűtípus, amelyet a Reprise olvasni tud.

locationprompt-remember-my-choice-for-this-program = A &válasz megjegyzése ennél a programnál
locationprompt-allow = &Engedélyezés
locationprompt-deny = El&utasítás

mixer-output = Kimenet

namebox-name = &Név:

netconnect-address = &Cím:
netconnect-user-name = &Felhasználónév:
netconnect-domain = &Tartomány:
netconnect-password = &Jelszó:
netconnect-connect = &Kapcsolódás

newshortcut-type-the-location-of-the-item = Az elem &helye vagy egy parancs:
newshortcut-or-pick-a-program = Vagy egy &program:
newshortcut-what-do-you-want-the-shortcut = Mit nyisson meg a parancsikon?
newshortcut-type-a-name-for-this-shortcut = A parancsikon &neve:
newshortcut-click-finish-to-create-the-shortcut = A parancsikon létrehozásához kattintson a Befejezés gombra.
newshortcut-name-the-shortcut = A parancsikon elnevezése
newshortcut-what-do-you-want-to-call = Mi legyen a neve?
newshortcut-name-has-a-slash = A név nem tartalmazhat perjelet (/).
newshortcut-name-is-dots = A név nem lehet csak . vagy .. önmagában.
newshortcut-name-too-long = Ez túl hosszú fájlnévnek.

# Before the name of a file, or the address of a link.
openwith-file = { $target ->
        [link] Hivatkozás:
       *[file] Fájl:
    }

pagelist-pages = Oldalak

# Under the name of a page list row that starts a program of its own, while the keyboard rests on it.
propsheet-link-hint = A program megnyitása: { $enter }
# In place of propsheet-link-hint once a click or Enter on the row started the program.
propsheet-link-opened = A program saját ablakban nyílt meg.

palette-colors = Színek

# The existing file is shown between the two lines, and the new one under the second.
replacebox-would-you-like-to-replace-the = { $op ->
    [restore]
        A Lomtárba helyezi a meglévő fájlt, és lecseréli
        erre a fájlra?
   *[put]
        Lecseréli a meglévő fájlt
        erre a fájlra?
}
# Under the question, where the existing file does not go to a Recycle Bin: its drive has none, or one too small for it and the others replaced with it, or too little room to keep it, or it is in a zip.
replacebox-for-good = A meglévő fájl véglegesen törlődik. Ez és a korábbi műveletek nem vonhatók vissza.

tabstrip-close-tab = Lap bezárása
tabstrip-new-tab = Új lap
tabstrip-new-tab-menu = Új lap menü
tabstrip-scroll-back = Lapok görgetése balra
tabstrip-scroll-forward = Lapok görgetése jobbra

toolbox-tools = Eszközök

# A peak meter beside a volume slider, for screen readers.
peakmeter-level = Jelszint

volumepopup-access_tree-input = Bemenet

wizard-back = < &Vissza
wizard-finish = Befejezés
wizard-next = &Tovább >

startpanel-access-start-menu = Start menü

taskbar-access-start = Start
taskbar-access-quick-launch = Gyorsindítás
taskbar-access-running-applications = Futó programok
taskbar-access-show-more-windows = További ablakok
taskbar-access-show-hidden-icons = Rejtett ikonok megjelenítése
taskbar-access-hide-inactive-icons = Inaktív ikonok elrejtése
taskbar-access-notification-area = Értesítési terület
taskbar-access-network-speed = Hálózati sebesség
taskbar-access-show-desktop = Asztal megjelenítése

remotepassword-no-manager = A Reprise bejelentkezéskezelője nem fut. A távoli asztali jelszavakhoz szükség van rá.
remotepassword-not-yours = Mindenki maga állítja be a távoli asztali jelszavát. Itt csak a sajátja módosítható.

## Messages that took a value, and enum labels
installsheet-title-install = { $name } - Szoftver telepítése
installsheet-title-uninstall = { $name } - Program eltávolítása
installsheet-reading = Keresés: { $name }...
installsheet-ask-install = Telepíti ezt: { $name }?
installsheet-ask-uninstall = Eltávolítja ezt: { $name }?
# One line under the question. The end of a long $program is cut, so it comes last.
installsheet-still-open = Még fut, és nyitva marad: { $program }
# In its place where the open program can save nothing once it is uninstalled.
installsheet-save-first = Még fut. Előbb mentse a munkáját: { $program }
installsheet-ask-reinstall = { $name } { $version } már telepítve van. Újratelepíti?
installsheet-ask-update = { $name } telepített verziója { $from }, az új { $to }. Frissíti?
installsheet-ask-downgrade = { $name } telepített verziója { $from }, ez régebbi: { $to }. Lecseréli erre?
# $who is me for a copy of this user alone, else all.
installsheet-there = { $who ->
    [me] { $name } már telepítve van, csak ebben a fiókban.
   *[other] { $name } már telepítve van, a számítógép minden felhasználójának.
}
installsheet-installing = Telepítés: { $name }...
installsheet-uninstalling = Eltávolítás: { $name }...
installsheet-installed = { $name } telepítése kész.
installsheet-uninstalled = { $name } eltávolítása kész.
installsheet-not-installed = { $name } telepítése nem történt meg.
installsheet-not-uninstalled = { $name } eltávolítása nem történt meg.
installsheet-cannot-install = A Reprise nem tudja telepíteni ezt: { $name }
installsheet-cannot-uninstall = A Reprise nem tudja eltávolítani ezt: { $name }
installsheet-install = &Telepítés
installsheet-uninstall = &Eltávolítás
installsheet-run = &Indítás
# Opens the box that removes the shared parts an uninstall left on the disk.
installsheet-clean-up = Ta&karítás...
installsheet-only-me = Csak ne&kem
# A check box beside Uninstall: the program's settings go as well.
installsheet-settings = A &beállításai is
installsheet-reinstall = Új&ratelepítés
batchrename-undated = { $count } elemnek nincs dátuma, ezért nem kap új nevet.
# Files with the name of a renamed one and another ending, like a film's subtitles, which the rename leaves out.
batchrename-left = { $count } fájl neve marad, mert egy másik fájlét viseli.
batchrename-bad-names = { $count } új név nem használható.
locationprompt-question = { $program } le szeretné kérdezni a tartózkodási helyet. Engedélyezi?
# What a screen reader says for the app id under a question for a permission. Keep more than 40
# letters before { $id }: a program's name shows at most 40, so none can say this sentence.
askingapp-id = A rendszer ezt a programot a következő alkalmazásazonosítóról ismeri: { $id }
colorpick-for-app = Szín egy programnak: kattintson a képernyő egy pontjára.
colorpick-for = Színt kér: { $app }. Kattintson a képernyő egy pontjára.
# The tip's second line, under one of the two above.
colorpick-keys = Billentyűzettel: lépjen egy pontra a nyilakkal, majd { $enter }. Megszakítás: { $esc } vagy jobb kattintás.
regionselect-shot-app = Képernyőkép egy programnak: húzással jelöljön ki egy területet.
regionselect-shot-for = Képernyőképet kér: { $app }. Húzással jelöljön ki egy területet.
regionselect-shot = Képernyőkép: jelöljön ki egy területet húzással, vagy kattintson egy ablakra. Váltás felvételre: { $v }.
regionselect-record = Felvétel: jelöljön ki egy területet húzással, vagy kattintson egy ablakra. Váltás képernyőképre: { $v }.
# The mode tip's second line, under the one above.
regionselect-keys = Billentyűzettel: ablak ({ $tab } vagy a nyilak), képernyő ({ $s }), terület ({ $shift } + nyilak), végül { $enter }. Megszakítás: { $esc } vagy jobb kattintás.
regionselect-keys-area = Billentyűzettel: képernyő ({ $s }), terület ({ $shift } + nyilak), végül { $enter }. Megszakítás: { $esc } vagy jobb kattintás.
# What a screen reader says of the window or the screen that the keys marked: its name, and its size.
regionselect-marked = { $name }, { $size }
replacebox-title-file = Fájlcsere megerősítése
replacebox-title-folder = Mappacsere megerősítése
replacebox-keep-both = &Mindkettő
replacebox-skip = &Kihagyás
## Gives this answer to every later question of the same kind in the put.
replacebox-for-all = Ugyanez az ö&sszesre
## Whatever the answer, leaves out every later file of the put that is byte for byte the file there.
replacebox-skip-same = { $moves ->
    [yes] A többi azonos &fájl kihagyása (nem kerülnek át)
   *[no] A többi azonos &fájl kihagyása
}
## In the place of that check box while the later files are compared.
replacebox-comparing = Fájlok összehasonlítása: { $done } / { $count }
## What the Cancel button leaves undone, whatever was answered before.
replacebox-cancels = { $work ->
    [move] A Mégse gomb után egyik elem sem kerül át.
    [zip] A Mégse gomb után semmi sem kerül a tömörített mappába.
    [restore] A Mégse gomb után egyik elem sem áll vissza.
    [extract] A Mégse gomb után semmi sem kerül ki az archívumból.
   *[copy] A Mégse gomb után egyik elem sem másolódik át.
}
## The size line of a picture: the file's size, then its width and height in pixels.
replacebox-size-dims = { $size }, { NUMBER($w, useGrouping: "false") } x { NUMBER($h, useGrouping: "false") }
## The size line of the incoming file, once both files were read and hold the same bytes.
replacebox-same = { $size }, a tartalma azonos a meglévő fájléval
## The date line under a file.
replacebox-modified = módosítva: { $date }
snappicker-layout-suggestion = { $index }. elrendezés, összesen { $count }, javaslat
snappicker-layout = { $index }. elrendezés, összesen { $count }
snappicker-zone-titled = { $index }. zóna, összesen { $count }, { $title }
snappicker-zone = { $index }. zóna, összesen { $count }
tooltip-app-said = { $app }: { $text }
tooltip-answer-with = Válasz: { $key }
projection-extend = Kiterjesztés
projection-duplicate = Megkettőzés
# $display is the number of the display.
projection-only = Csak { $display }.
projection-row-extend = A kijelzők kiterjesztése
projection-row-duplicate = A kijelzők megkettőzése
projection-row-only = Megjelenítés csak itt: { $display }. kijelző
frame-minimize = Kis méret
frame-restore-down = Előző méret
frame-maximize = Teljes méret
frame-window-menu = Ablakmenü
saver-blank = Üres
saver-starfield = Csillagmező
saver-mystify = Táncoló vonalak
saver-logo = Pattogó embléma
saver-photos = Fényképek
# On the Photos screen saver when its folder holds no pictures.
saver-no-pictures-in = Itt nincs megjeleníthető kép: { $folder }
saver-no-pictures = Nincs megjeleníthető kép
# Image Viewer, and the Photos screen saver when its folder holds HEIC pictures alone, while libde265,
# their optional decoder, is missing.
no-heic-decoder = A HEIC-képek megjelenítéséhez telepíteni kell a libde265 csomagot (Debianon és Ubuntun: libde265-0).
taskbar-unread = { $title }, { $count } olvasatlan
taskbar-desktop-n = { $n }. asztal
toolbar-back = Vissza
toolbar-forward = Előre
toolbar-up = Fel
toolbar-views = Nézetek
toolbar-create-new-folder = Új mappa létrehozása

## A command bar: its name, the » button holding the commands that do not fit, a split command's arrow, the help mark
commandbar-bar = Parancsok
commandbar-more = További parancsok
# command is the name of the command or button the arrow belongs to.
commandbar-more-options = { $command }: lehetőségek
commandbar-help = Súgó
commandbar-preview-pane = Előnézeti panel
mixer-mute-all = Összes némítása
mixer-mute = Némítás
mixer-select = Kiválasztás
# The Volume Control window's group boxes under Glass: the output device, the programs playing sound, the recording devices.
mixer-group-device = Eszköz
mixer-group-applications = Programok
mixer-group-devices = Eszközök
fontview-install = &Telepítés
fontview-installing = Telepítés...
fontview-installed-system = Telepítve (rendszer)
fontview-installed-linked = Telepítve (hivatkozás)
fontview-failed = A betűtípus telepítése nem sikerült: { $why }
fontview-remove = &Eltávolítás
fontview-removing = Eltávolítás...
fontview-removed = Eltávolítva
fontview-remove-failed = A betűtípus eltávolítása nem sikerült: { $why }
# The line under the font's names, saying where it is installed.
fontview-note-user = A saját betűtípusok mappájában van. Az eltávolítás a Lomtárba helyezi.
fontview-note-removed = A betűtípus a Lomtárban van.
fontview-note-system = Minden felhasználónak telepítve. Eltávolításához azt a csomagot kell eltávolítani, amellyel érkezett.
fontview-note-linked = Egy olyan mappában van, amelyre a saját betűtípusok mappája hivatkozik. Eltávolításához ott kell törölni.
favorites-missing = Ez a mappa nincs meg. Lehet, hogy a meghajtója nincs csatlakoztatva.
favorites-unsupported = Az Intéző nem tud ilyen címet megnyitni.
filepreview-type = Típus: { $kind }
filepreview-size = Méret: { $size }
filepreview-modified = Módosítva: { $modified }
palette-primary-secondary = Elsődleges: { $primary }, másodlagos: { $secondary }
remotepassword-create = Távoli asztali jelszó &létrehozása...
remotepassword-change = A távoli asztali jelszó &módosítása...
remotepassword-remove = A távoli asztali jelszó &eltávolítása...
netconnect-remember = Jelszó &megjegyzése
netconnect-remember-keyring = Jelszó &megjegyzése (kulcstartó kell hozzá)
filesheet-checksums-working = Számítás... { NUMBER($percent, useGrouping: "false") }%
osd-lock-on = { $name } bekapcsolva
osd-lock-off = { $name } kikapcsolva
# Under a link, before the host it leads to, as in "Opens: example.org".
openwith-host = Célhely:
openwith-file-line = { $target ->
        [link] { $prompt } Hivatkozás: { $file }
       *[file] { $prompt } Fájl: { $file }
    }
notifyhistory-replied-at = { $replied }, { $time }
notifyhistory-note-detail = { $body }, { $time }
notifyhistory-dnd-until = Ne zavarjanak eddig: { $time }

## A ribbon: its name, the quick access toolbar, a split command's arrow
ribbon-name = Menüszalag
ribbon-quick-access = Gyorselérési eszköztár

## filesheet general: the Attributes label
filesheet-general-attributes = Attribútumok:

## calendar: titles and dates (month and weekday names follow LC_TIME)
calendar-title = { NUMBER($year, useGrouping: "false") }. { $month }
## $order is the order the LC_TIME locale's short date puts day, month and year in (dmy, mdy, ymd);
## $sep is what it writes between a leading year and the month.
calendar-date =
    { $order ->
        [dmy] { $day }. { $month } { NUMBER($year, useGrouping: "false") }
        [ymd] { NUMBER($year, useGrouping: "false") }{ $sep }{ $month } { $day }.
       *[mdy] { $month } { $day }, { NUMBER($year, useGrouping: "false") }
    }
calendar-previous-month = Előző hónap
calendar-next-month = Következő hónap
calendar-clock = Óra
calendar-today = Ma
calendar-agenda-day =
    { $order ->
        [dmy] { $weekday }, { $day }. { $month }
       *[other] { $month } { $day }., { $weekday }
    }
calendar-agenda-year =
    { $order ->
        [dmy] { $weekday }, { $day }. { $month } { NUMBER($year, useGrouping: "false") }
        [ymd] { NUMBER($year, useGrouping: "false") }{ $sep }{ $month } { $day }., { $weekday }
       *[mdy] { $weekday }, { $month } { $day }, { NUMBER($year, useGrouping: "false") }
    }
calendar-more-events = még { $count } esemény
calendar-no-events = Nincs esemény
# The last row of the clock's event list. Keep it short: the list is narrow.
calendar-unread = Nem minden naptár válaszolt

## Transport names, colour filters, user pictures, column titles
media-previous = Előző
media-next = Következő
media-pause = Szünet
media-play = Lejátszás
userpic-sunset = Naplemente
userpic-mountains = Hegyek
userpic-sailboat = Vitorlás
userpic-flower = Virág
userpic-planet = Bolygó
userpic-fish = Hal
userpic-balloon = Léggömb
userpic-tree = Fa
details-name = Név
details-size = Méret
details-type = Típus
details-date-modified = Módosítva
details-total-size = Összes hely
details-free-space = Szabad hely
details-original-location = Eredeti hely
details-date-deleted = Törölve
details-in-folder = Mappa
details-track = Szám
details-title = Cím
details-artist = Előadó
details-album = Album
details-length = Hossz
details-date-taken = Készült
details-dimensions = Képméret
shellview-free-of = { $free } szabad / { $total }
# A file's size in the Size column, in whole kilobytes: "12,057 KB".
shellview-size-kb = { NUMBER($kb) } KB
# A view or list while its search text matches none of its names.
shellview-no-match = Egyetlen elem sem felel meg a keresésnek.

## fingerprints, importsheet, deskwidget
fingerprints-reader = Olvasó: { $name }
fingerprints-reader-none = Olvasó: nincs
fingerprints-list-label = &Felvett ujjlenyomatok:
fingerprints-add = &Hozzáadás...
fingerprints-delete = &Törlés
fingerprints-delete-all = Összes tö&rlése
importsheet-setting = Beállítás
importsheet-now = Most
importsheet-new = Új
importsheet-found = { $what }: { $new } ({ $now })
importsheet-change = { $what }: { $new }
importsheet-change-now = { $what }: { $new } (most: { $now })
deskwidget-clock = Ó&ra
deskwidget-calendar = &Naptár
deskwidget-meter = Rendszer&mérő
deskwidget-cpu = CPU
deskwidget-memory = Memória

## Copy, move and delete progress
# What a finished job dealt with, as $what in the lines below it: $name is its first item and
# $more how many others there were. A balloon says "Copied 3 items", then "'a.txt' and 2 more to Pictures".
copyprogress-done-what =
    { $more ->
        [0] „{ $name }”
       *[other] „{ $name }” és még { $more }
    }
# $doing says what the job did. rename, restore and delete stand for the same in a compressed folder.
copyprogress-done =
    { $count } { $doing ->
        [copy] elem átmásolva
        [move] elem áthelyezve
        [restore] elem visszaállítva
        [extract] elem kibontva
        [compress] elem tömörítve
        [shortcut] parancsikon létrehozva
        [rotate] elem elforgatva
        [rename] elem átnevezve
        [rights] elem jogosultságai módosítva
        [attrs] elem attribútumai módosítva
        [new] elem létrehozva
       *[delete] elem törölve
    }
copyprogress-done-copy-body = { $what } ide: { $to }
copyprogress-done-delete-body = { $what } innen: { $from }
copyprogress-done-compress-body = Ide: { $to }
copyprogress-done-shortcut-body = { $what } itt: { $to }
copyprogress-done-rotate-body = { $what } itt: { $from }
copyprogress-done-password = { $doing ->
    [remove] Jelszó eltávolítva
    [change] Jelszó módosítva
   *[add] Jelszó hozzáadva
}
# $doing is what a job did to items in a compressed folder: delete, rename, new or restore.
copyprogress-done-in-zip-body = { $doing ->
    [delete] Innen: { $zip }
   *[other] Itt: { $zip }
}
copyprogress-done-empty = A Lomtár kiürült
copyprogress-title-copy = Másolás...
copyprogress-title-move = Áthelyezés...
copyprogress-title-delete = Törlés...
copyprogress-title-empty = A Lomtár ürítése...
copyprogress-title-restore = Visszaállítás...
copyprogress-title-extract = Kibontás...
copyprogress-title-compress = Tömörítés...
copyprogress-title-shortcut = Parancsikonok létrehozása...
copyprogress-title-rotate = Forgatás...
copyprogress-title-rename = Átnevezés...
copyprogress-title-rights = Jogosultságok módosítása...
copyprogress-title-attrs = Attribútumok módosítása...
copyprogress-title-password = { $doing ->
    [remove] A jelszó eltávolítása...
    [change] A jelszó módosítása...
   *[add] Jelszó hozzáadása...
}
copyprogress-title-in-zip = { $doing ->
    [rename] Átnevezés...
    [new] Létrehozás...
    [restore] Visszaállítás...
   *[delete] Törlés...
}
copyprogress-title-properties = Tulajdonságok beolvasása...
# $doing is as in copyprogress-done, and add, change and remove are a password job. $size is "none"
# for a job counted in items alone. $dest is "no" for one that has no folder to write to, such as Delete.
copyprogress-header =
    { $count } elem{ $size ->
        [none] {""}
       *[other] { " " }({ $size })
    } { $doing ->
        [copy] másolása
        [move] áthelyezése
        [empty] végleges törlése
        [restore] visszaállítása
        [extract] kibontása
        [compress] tömörítése
        [shortcut] parancsikonjának létrehozása
        [rotate] forgatása
        [rename] átnevezése
        [rights] jogosultságainak módosítása
        [attrs] attribútumainak módosítása
        [add] titkosítása
        [change] újratitkosítása
        [remove] visszafejtése
        [new] létrehozása
        [properties] tulajdonságainak beolvasása
       *[delete] törlése
    } innen: { $from }{ $dest ->
        [no] {""}
       *[yes] , ide: { $to }
    }
copyprogress-finishing-to = Befejezés: írás ide: { $to }...
copyprogress-finishing = Befejezés...
copyprogress-cancelling = Megszakítás...
copyprogress-paused = Szünetel
copyprogress-paused-percent = Szünetel - { NUMBER($percent, useGrouping: "false") }% kész
copyprogress-percent = { NUMBER($percent, useGrouping: "false") }% kész
copyprogress-preparing-copy = A másolás előkészítése...
copyprogress-preparing-move = Az áthelyezés előkészítése...
copyprogress-preparing-restore = A visszaállítás előkészítése...
copyprogress-preparing-extract = A kibontás előkészítése...
copyprogress-preparing-compress = A tömörítés előkészítése...
copyprogress-preparing-shortcut = A parancsikonok létrehozásának előkészítése...
copyprogress-preparing-rotate = A forgatás előkészítése...
copyprogress-preparing-rename = Az átnevezés előkészítése...
copyprogress-preparing-rights = A jogosultságok módosításának előkészítése...
copyprogress-preparing-attrs = Az attribútumok módosításának előkészítése...
copyprogress-preparing-zip = A zip újraírásának előkészítése...
copyprogress-preparing-properties = A tulajdonságok beolvasása...
copyprogress-preparing-delete = A törlés előkészítése...
copyprogress-waiting-other = Várakozás egy másik módosításra itt: „{ $to }”...
copyprogress-waiting-heading = Várakozás...
copyprogress-from-to = Innen: „{ $from }”, ide: „{ $to }”
copyprogress-from = Innen: „{ $from }”
copyprogress-waiting = még { $count } várakozik
copyprogress-speed-items = Sebesség: { $count } elem/s
copyprogress-speed-bytes = Sebesség: { $size }/s
copyprogress-name = Név:
copyprogress-time-remaining = Hátralévő idő:
copyprogress-items-remaining = Hátralévő elemek:
copyprogress-items-left = { $count } ({ $size })
copyprogress-fewer-details = Kevesebb &részlet
copyprogress-more-details = Több &részlet
copyprogress-resume = &Folytatás
copyprogress-pause = &Szünet
# How long a job still takes. $span says which of $hours, $minutes and $seconds are told; $place is
# "row" behind copyprogress-time-remaining, else "line" for a line of its own.
copyprogress-left =
    { $span ->
        [few] Néhány másodperc
        [seconds] Kb. { $seconds } másodperc
        [minutes] Kb. { $minutes } perc
        [hours] Kb. { $hours } óra
       *[hours-minutes] Kb. { $hours } óra { $minutes } perc
    }{ $place ->
        [row] {""}
       *[line] { " " }van hátra
    }

## folderopts tabs
folderopts-tab-view = Nézet
folderopts-tab-file-types = Fájltípusok

## Messages naming a kind of item or a count
replacebox-contains =
    Ebben a mappában már van ilyen nevű { $kind ->
        [folder] mappa
       *[file] fájl
    }: „{ $name }”
replacebox-folder-contains =
    Már van „{ $name }” nevű { $kind ->
        [folder] mappa
       *[file] fájl
    } itt: „{ $dir }”
overview-close = Bezárás: { $title }
overview-desktops = Asztalok
notifyhistory-group = { $name } ({ $count })

## Restore Defaults with an access key
filesheet-customize-restore-defaults = A&lapértékek

## A call that may open a password prompt, as reprisebus reports it
polkit-gave-up = A jelszókérés túl sokáig volt nyitva, ezért lehet, hogy a módosítás nem történt meg. Ellenőrizze, és próbálja újra.
polkit-timed-out = A jelszókérés túl sokáig volt nyitva, ezért semmi sem változott. Próbálja újra.
polkit-not-allowed = Ehhez a módosításhoz nincs jogosultsága.
polkit-no-service = Az ezt végző rendszerszolgáltatás nem fut. Indítsa el a szolgáltatást, vagy indítsa újra a számítógépet, majd próbálja újra.
thunderbolt-device = Thunderbolt-eszköz

## What a reader adds to a push button with the administrator shield
shield-button-description = Rendszergazdai jelszó kell hozzá

##

addfinger-title = Ujjlenyomat hozzáadása
addfinger-pick = Válassza ki, melyik ujjának a lenyomatát veszi fel. A már felvett ujjak szürkék.
addfinger-waiting = Várakozás az ujjlenyomat-olvasóra...
addfinger-start = &Kezdés
addfinger-retry = Újra&próbálás
addfinger-scans = Beolvasások
addfinger-count = { $done } / { $of } beolvasás
addfinger-how-press =
    Helyezze a { $finger ->
        [left-thumb] bal hüvelykujját
        [left-index-finger] bal mutatóujját
        [left-middle-finger] bal középső ujját
        [left-ring-finger] bal gyűrűsujját
        [left-little-finger] bal kisujját
        [right-thumb] jobb hüvelykujját
        [right-index-finger] jobb mutatóujját
        [right-middle-finger] jobb középső ujját
        [right-ring-finger] jobb gyűrűsujját
       *[right-little-finger] jobb kisujját
    } az olvasóra, majd emelje fel. Ismételje meg, valahányszor a sáv továbblép, amíg meg nem telik.
addfinger-how-swipe =
    Húzza végig a { $finger ->
        [left-thumb] bal hüvelykujját
        [left-index-finger] bal mutatóujját
        [left-middle-finger] bal középső ujját
        [left-ring-finger] bal gyűrűsujját
        [left-little-finger] bal kisujját
        [right-thumb] jobb hüvelykujját
        [right-index-finger] jobb mutatóujját
        [right-middle-finger] jobb középső ujját
        [right-ring-finger] jobb gyűrűsujját
       *[right-little-finger] jobb kisujját
    } az olvasón. Ismételje meg, valahányszor a sáv továbblép, amíg meg nem telik.
addfinger-added =
    A { $finger ->
        [left-thumb] bal hüvelykujj
        [left-index-finger] bal mutatóujj
        [left-middle-finger] bal középső ujj
        [left-ring-finger] bal gyűrűsujj
        [left-little-finger] bal kisujj
        [right-thumb] jobb hüvelykujj
        [right-index-finger] jobb mutatóujj
        [right-middle-finger] jobb középső ujj
        [right-ring-finger] jobb gyűrűsujj
       *[right-little-finger] jobb kisujj
    } lenyomata felvéve. Mostantól a képernyő is feloldható vele.
addfinger-again-press = Emelje fel az ujját, majd helyezze ismét az olvasóra.
addfinger-again-swipe = Húzza végig újra.
addfinger-hint-retry = A beolvasás nem sikerült. Próbálja újra.
addfinger-hint-too-short = Túl rövid volt a mozdulat. Húzza végig újra.
addfinger-hint-not-centred = Helyezze az ujját az olvasó közepére.
addfinger-hint-lift = Emelje fel az ujját, és próbálja újra.
addfinger-error-failed = Az ujjlenyomatot nem sikerült felvenni.
addfinger-error-full = Az olvasóban nincs hely több ujjlenyomatnak. Előbb töröljön egyet.
addfinger-error-duplicate = Ez az ujjlenyomat már fel van véve, másik ujjként vagy másik felhasználónál.
addfinger-error-disconnected = Az ujjlenyomat-olvasó kapcsolata megszakadt.
addfinger-error-reader = Az ujjlenyomat-olvasó hibát jelzett.
finger-hand-left = Bal kéz
finger-hand-right = Jobb kéz
finger-digit =
    { $finger ->
        [left-thumb] Hüvelykujj
        [left-index-finger] Mutatóujj
        [left-middle-finger] Középső ujj
        [left-ring-finger] Gyűrűsujj
        [left-little-finger] Kisujj
        [right-thumb] Hüvelykujj
        [right-index-finger] Mutatóujj
        [right-middle-finger] Középső ujj
        [right-ring-finger] Gyűrűsujj
       *[right-little-finger] Kisujj
    }
finger-name =
    { $finger ->
        [left-thumb] Bal hüvelykujj
        [left-index-finger] Bal mutatóujj
        [left-middle-finger] Bal középső ujj
        [left-ring-finger] Bal gyűrűsujj
        [left-little-finger] Bal kisujj
        [right-thumb] Jobb hüvelykujj
        [right-index-finger] Jobb mutatóujj
        [right-middle-finger] Jobb középső ujj
        [right-ring-finger] Jobb gyűrűsujj
       *[right-little-finger] Jobb kisujj
    }

detailspane-name = Részletek panel
# name ends with its own colon ("Size:"); value is its value ("4.2 KB").
detailspane-fact = { $name } { $value }

## A list's column header
# figure is a live reading the column shows after its name, such as the machine's total "34%".
listview-header-figure = { $title } { $figure }

## The box that opens or closes a list or tree row
# What a screen reader calls the box; name is its row's name, action what a click does.
expander-name = { $action ->
        [collapse] Összecsukás: { $name }
       *[expand] Lenyitás: { $name }
    }

# Why a file could not be saved, ending a sentence that names it ("Cannot save photo.png: ...").
# $folder is the folder it was saved in, $name the file's name.
write-why =
    { $kind ->
        [file-read-only] ez a fájl írásvédett: { $name }
        [denied] nincs jogosultsága menteni ide: { $folder }
        [read-only] írásvédett meghajtón van: { $folder }
        [full] a meghajtó megtelt.
        [quota] elfogyott a meghajtón használható tárhelye.
        [changed] a fájl a mentés közben megváltozott. Próbálja újra.
        [device] a meghajtó nem olvasható vagy nem írható.
        [too-large] a fájl túl nagy ehhez a meghajtóhoz.
        [long-name] a név túl hosszú.
        [busy] a fájl használatban van.
        [silent] nem válaszol: { $folder }
        [not-a-folder] ez nem mappa: { $folder }
       *[missing] már nem létezik: { $folder }
    }

# Why copying, moving or deleting an item failed, after a colon ("Cannot copy photo.png: ...") or
# inside brackets, so with no full stop.
io-why =
    { $kind ->
        [denied] A hozzáférés megtagadva
        [read-only] A meghajtó írásvédett
        [full] A meghajtó megtelt
        [quota] Elfogyott a meghajtón használható tárhely
        [too-large] A fájl túl nagy ehhez a meghajtóhoz
        [long-name] A név túl hosszú
        [busy] A fájl vagy mappa használatban van
        [silent] A hely nem válaszol
        [device] A meghajtó nem olvasható vagy nem írható
        [not-a-folder] Fájl van ott, ahol mappának kellene lennie
       *[missing] A fájl vagy mappa már nem létezik
    }
io-why-no-program = A program nincs telepítve
# io-why or a failure's own words, less their full stop, where a message ends on them.
io-why-ended = { $why }.
