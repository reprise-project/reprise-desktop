# Terminal: the toolbar, menus, the Options sheet and its question boxes.

## Window
title = Terminál
options-title = Terminálbeállítások
profile-title = Profil
tab-name = Terminál
# What a screen reader calls the part of the window that shows the shell and the programs in it.
output = Kimenet

## Toolbar and menus
new-tab = Új lap
copy = Másolás
paste = Beillesztés
find = Keresés
settings = Beállítások
login-shell = Bejelentkezési shell
link-open = Hivatkozás me&gnyitása
link-copy = Hivatkozás &címének másolása
menu-copy = &Másolás
menu-paste = &Beillesztés
menu-select-all = Összes kij&elölése
menu-find = &Keresés...
menu-new-tab = Ú&j lap
menu-settings = Beállítá&sok...

## Boxes
close = &Bezárás
close-tab-text =
    Ezen a lapon még fut egy program.
    Így is bezárja a lapot?
# $count is how many of the window's tabs run a program.
close-window-text =
    { $count ->
        [one] Ebben az ablakban még fut egy program.
       *[other] Ebben az ablakban még programok futnak.
    }
    Így is bezárja az ablakot?
# Why a terminal holds off a log off, beside its window's title in the list of programs that must close.
logout-running = Még fut egy program
paste-yes = &Beillesztés
paste-question =
    A beillesztendő szövegben sortörések vannak, ezért lehet, hogy a program minden sort azonnal futtat:

    { $lines }

    Így is beilleszti?

# Why a tab did not open. $program is what was to run in it, as its path or its name.
start-missing = { $program } nincs telepítve, vagy hibás a neve.
# $why is one of io-why's reasons, such as "Access is denied".
start-failed = { $program } indítása nem sikerült: { $why }.
# After one of the two above, when the shell set in Terminal Options did not start.
start-login-shell = Helyette a bejelentkezési shell fut.
start-shell-setting = A shell módosításához kattintson a Beállítások gombra, és nyissa meg az Általános lapot.

# At the start, about the settings file. $file is its path, $keys the names of the lines it could not use.
settings-dropped =
    { $count ->
        [one] Ennek a sornak az értéke nem olvasható: { $keys } ({ $file }). A Terminál az alapértéket használja helyette.
       *[other] Ezeknek a soroknak az értéke nem olvasható: { $keys } ({ $file }). A Terminál az alapértékeket használja helyettük.
    }
# $line is the number of the line where the file stops making sense.
settings-broken = Hiba van ebben a fájlban: { $file } ({ NUMBER($line, useGrouping: "false") }. sor). A Terminál az alapértelmezett beállításokat használja.
# $why is one of io-why's reasons, such as "Access is denied".
settings-unread = { $file } nem olvasható ({ $why }), ezért a Terminál az alapértelmezett beállításokat használja.
# After the one above.
settings-unread-then = A Terminál nem módosítja a fájlt, és amint olvasható lesz, onnan veszi a beállításokat.
# After settings-dropped or settings-broken. .bad is the end of the copy's name: keep it as it is.
settings-kept = Javítsa ki a fájlt, és nyissa meg újra a Terminált, vagy módosítson egy beállítást: ekkor a fájl lecserélődik, a mostani tartalma pedig .bad végződésű másolatban megmarad.
# After OK or Apply on the Options sheet.
settings-not-saved = A Terminál nem tudja menteni a beállításokat ebbe a fájlba: { $file }. Az ok: { $why }. A beállítások a Terminál bezárásáig érvényesek.

## Options sheet
tab-general = Általános
tab-appearance = Megjelenés
tab-profiles = Profilok
shell-label = &Shell (ha üres, a bejelentkezési shell fut):
# The box over the sheet after OK or Apply. $program is what the shell field holds.
shell-refused =
    { $program } nincs telepítve, vagy hibás a neve.

    Írja be a shell nevét vagy elérési útját kapcsolók nélkül, vagy ürítse ki a mezőt a bejelentkezési shell használatához.
cursor-group = Szövegkurzor
cursor-block = &Tömb
cursor-bar = &Vonal
cursor-underline = Alá&húzás
blink = V&illogó szövegkurzor
confirm-paste = Többsoros beillesztés &megerősítése
scrollback = Visszagörgethető sor&ok:
tabs-position = &Lapok (új ablakokban):
tabs-below = Az eszköztár alatt
tabs-caption = A címsorban
font-label = Betűtípus:
# The terminal's font beside the Font... button: its family and its size in points.
font-current = { $family }, { NUMBER($size, useGrouping: "false") } pt
font-button = &Betűtípus...
scheme-label = &Színséma:
scheme-reprise = Reprise
scheme-light = Világos
scheme-dark = Sötét
background-group = Háttér
see-through = Á&ttetsző a Glass felületen
opacity = &Fedettség:
profiles-intro = Minden profil egy paranccsal bővíti az Új lap menüt.
profile-add = &Hozzáadás...
profile-edit = &Szerkesztés...
profile-remove = &Eltávolítás
profile-name = &Név:
profile-command = &Parancs:
