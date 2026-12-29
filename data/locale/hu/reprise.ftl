# Reprise desktop: the compositor and its shell. An & marks the next letter as the access key.

## Ending the session
pow-updates-not-set = A frissítések telepítését nem sikerült előkészíteni. { $why }
# The quoted title is a boot entry's.
pow-boot-entry-gone = „{ $title }” már nem szerepel az indítási bejegyzések között.
pow-could-not =
    A Reprise nem tudta { $action ->
        [restart] újraindítani a számítógépet
        [stand-by] készenlétbe helyezni a számítógépet
        [hibernate] hibernálni a számítógépet
       *[turn-off] kikapcsolni a számítógépet
    }.
pow-updates-set = A frissítések a számítógép következő indításakor települnek, és ezen a Reprise nem tudott változtatni.
pow-act-title-turn-off = Számítógép kikapcsolása
pow-act-title-restart = Számítógép újraindítása
pow-act-title-stand-by = Készenlét
pow-act-title-hibernate = Hibernálás
# $title names the action, as in Turn Off Computer; $reason is a sentence.
pow-lock-refused = { $title }: { $reason }
# The heading of the menu that the lock screen's Restart and Turn Off open before they lose work.
pow-lock-unsaved = Nem mentett munka van a nyitott programokban
pow-lock-failed = Egy hiba megakadályozta.
pow-not-allowed =
    Ennek a fióknak nincs joga { $action ->
        [restart] újraindítani a számítógépet
        [stand-by] készenlétbe helyezni a számítógépet
        [hibernate] hibernálni a számítógépet
       *[turn-off] kikapcsolni a számítógépet
    }.
pow-unsupported = Ez a számítógép nem képes rá.
pow-held-unnamed = Egy program megakadályozza.
pow-held = Ezek a programok akadályozzák meg:
pow-critical-waits = { $action ->
    [sleep] Az akkumulátor majdnem teljesen lemerült, ezért a számítógép magától alvó állapotba kerül, amint semmi sem akadályozza. Ha azt szeretné, hogy bekapcsolva maradjon, csatlakoztassa a töltőt.
   *[turnoff] Az akkumulátor majdnem teljesen lemerült, ezért a számítógép magától kikapcsol, amint semmi sem akadályozza, hacsak előbb alvó állapotba nem kerül. Ha azt szeretné, hogy bekapcsolva maradjon, csatlakoztassa a töltőt.
}
# The notice when a charger is plugged in while a critical battery's Turn Off closes the programs.
pow-stays-on = A számítógép bekapcsolva marad
pow-stays-on-plugged-in = Az akkumulátor majdnem teljesen lemerült, de a töltő már csatlakoztatva van, ezért a számítógép nem kapcsol ki.
pow-late = { $minutes } perc alatt sem történt meg.
pow-internal = A Reprise egy belső hibája megakadályozta.
pow-updates-stay = A frissítések a számítógép következő indításakor települnek.
pow-command-not-started = „{ $cmd }” nem indult el: { $error }.
pow-command-failed = „{ $cmd }” hibával állt le ({ $status }).
pow-app-unnamed = Egy program
pow-unchecked = Nem mentett munka lehet benne
# Beside a program the session end asked to close, which put up a box of its own.
pow-asking = Egy kérdésre vár választ
pow-screen-recording = Képernyőfelvétel
pow-screen-recording-reason = A képernyőfelvétel befejezése

## Restart Into
pow-firmware-setup = Firmware-beállítások
# Two boot entries share a title; the id tells them apart.
pow-boot-entry-shared = { $title } ({ $id })

## After a crash
pow-crash-notice = A Reprise összeomlott, majd újraindult. Ide kattintva jelentést menthet, amelyet elolvashat és továbbadhat.

# The notice when a login opens none of the last session's programs, and its button.
pow-not-opened = A programok nem nyíltak meg
pow-not-opened-unfinished = A legutóbb használt programok nem nyíltak meg, mert az előző indítás nem fejeződött be.
pow-not-opened-late = A legutóbb használt programok nem nyíltak meg, mert túl sokáig tartott a programok listájának betöltése.
pow-open-them = Megnyitás

## Desktop context menus
desk-menu-new = &Új
desk-menu-arrange-icons-by = &Ikonok rendezése
desk-menu-widgets = Asztali m&odulok
desk-menu-refresh = &Frissítés
desk-menu-paste = &Beillesztés
desk-menu-paste-shortcut = &Parancsikon beillesztése
desk-menu-undo = &Visszavonás
desk-menu-reprise-settings = &Reprise-beállítások
desk-menu-about-reprise = A Reprise &névjegye
desk-menu-next-desktop-background = Következő &háttér
desk-menu-folder = &Mappa
desk-menu-shortcut = &Parancsikon...
desk-menu-text-document = &Szöveges dokumentum
desk-menu-compressed-folder = &Tömörített (zip) mappa
desk-menu-name = &Név
desk-menu-size = &Méret
desk-menu-type = &Típus
desk-menu-modified = Mó&dosítva
desk-menu-auto-arrange = &Automatikus elrendezés
desk-menu-align-to-grid = &Rácshoz igazítás
desk-menu-copy-here = &Másolás ide
desk-menu-move-here = Át&helyezés ide
desk-menu-create-shortcuts-here = &Parancsikonok létrehozása itt
desk-menu-cancel = Mé&gse
desk-menu-open = &Megnyitás
desk-start-menu-added-title = Hozzáadás a Start menühöz
desk-menu-explore = Megnyitás az Inté&zőben
desk-extract-folders = Mappák
desk-menu-copy = Má&solás
desk-menu-create-shortcut = &Parancsikon létrehozása
desk-menu-delete = &Törlés
desk-menu-rename = Átne&vezés
desk-menu-properties = T&ulajdonságok
desk-menu-choose-program = &Program kiválasztása...
desk-menu-empty-recycle-bin = A &Lomtár ürítése

## Desktop file actions
desk-send-to = Küldés
desk-mail-recipient = E-mail címzettje
desk-mail-no-xdg-email = A Reprise az xdg-email segítségével küld fájlokat e-mailben, de az nincs telepítve. Telepítse az xdg-utils csomagot, majd próbálja újra.
desk-mail-no-program = Nincs beállítva levelezőprogram. Válasszon egyet az Alapértelmezett programok oldalon, majd próbálja újra.
desk-mail-web-browser = Az alapértelmezett levelezőprogram ({ $name }) webböngésző, és nem tud fájlokat csatolni. Válasszon levelezőprogramot az Alapértelmezett programok oldalon, majd próbálja újra.
desk-allow-launching = Indítás engedélyezése
desk-allow-launching-failed = { $name } indítását nem sikerült engedélyezni: { $error }
desk-paste = Beillesztés
# Ctrl+V on the desktop, when the program that copied files did not let Reprise have them.
desk-paste-brought-nothing =
    Nem sikerült semmit beilleszteni. A másik program nem adta át a fájlokat.

    Nyissa meg a mappájukat, és onnan másolja őket.
# A paste on the desktop, when the clipboard got something else before a slow folder answered.
desk-paste-clipboard-changed =
    Nem sikerült semmit beilleszteni. A vágólap tartalma megváltozott, mielőtt a mappa válaszolt.

    Másolja újra, amit be szeretne illeszteni, majd illessze be.
desk-paste-picture-failed = A beillesztett képet nem sikerült menteni: { $error }
desk-new-folder = Új mappa
desk-new-text-document = Új szöveges dokumentum
desk-background-small-title = Asztali háttér
desk-background-failed-title = Hiba az asztali háttér beállításakor
desk-background-failed =
    A képet nem sikerült beállítani asztali háttérként.

    { $error }

## Desktop system icons
# What a screen reader calls the desktop and its icons.
desk-icons = Asztal
# What a screen reader says a desktop icon is, after its name.
desk-kind-system-folder = Rendszermappa
desk-place-documents = Dokumentumok
desk-place-computer = Számítógép
desk-recycle-bin = Lomtár
desk-tip-documents = Levelek, jelentések, más dokumentumok és fájlok.
desk-tip-pictures = Fényképek, képek és grafikák.
desk-tip-music = Zenék és más hangfájlok.
desk-tip-videos = Filmek és más videók.
desk-tip-downloads = Az internetről letöltött fájlok.

## A desktop with more icons than fit
desk-full = Megtelt az asztal
desk-full-body =
    { $count ->
        [one] Egy ikon nem fér el az asztalon.
       *[other] { $count } ikon nem fér el az asztalon.
    } Az Asztal mappában mindegyik látszik.
desk-full-open = Az Asztal mappa megnyitása

## Displays
desk-display-brightness = { $label }: { $percent }%
desk-display-not-adjustable = { $label }: nem állítható
desk-displays-window = Kijelzők
desk-display-switcher-window = Kijelzőváltó

## Desktop widgets
desk-widget-analog = &Analóg óra
desk-widget-digital = &Digitális óra
desk-widget-show-seconds = &Másodpercek megjelenítése
desk-widget-bars = Mérő &sávokkal
desk-widget-graph = Mérő &grafikonnal
desk-widget-remove = &Eltávolítás
desk-widgets-pane = Asztali modulok

##

desk-calendar-window = Naptár
# When an event of the chosen day is: the whole day, or $time, its end, when it began the day before.
desk-calendar-all-day = Egész nap
desk-calendar-until = Eddig: { $time }
# An event that has no name.
desk-calendar-untitled = Névtelen esemény

## Start menu places
start-recent-items = Legutóbbi elemek
start-control-panel = Vezérlőpult
start-printers = Nyomtatók
start-run = Futtatás...
start-help-support = Súgó és támogatás
start-tip-recent = A legutóbb megnyitott fájlok listája.
start-tip-run = Programot, mappát, dokumentumot vagy webhelyet nyit meg a neve alapján.
start-tip-help = Megnyitja a Reprise projekt weboldalát.
start-tip-control-panel = A számítógép megjelenésének és működésének testreszabása, programok hozzáadása és eltávolítása, hálózati kapcsolatok és felhasználói fiókok beállítása.
start-tip-printers = Helyi és hálózati nyomtatók hozzáadása, eltávolítása és beállítása, valamint a folyamatban lévő nyomtatások.
start-tip-on-desktop = Ez a program már kint van az asztalon.
start-tip-no-packagekit = A rendszer csomagjaiból telepített programok eltávolításához PackageKit kell.

## Program context menu
start-open-location = Fájl &helyének megnyitása
start-unpin-taskbar = Rögzítés feloldása a &tálcán
start-pin-taskbar = Rögzítés a &tálcán
start-unpin-start = Rögzítés feloldása a &Start menüben
start-pin-start = Rögzítés a &Start menüben
start-add-to-desktop = Hozzáadás az &asztalhoz
start-remove-from-list = &Eltávolítás a listáról
start-jump-pin = &Rögzítés ezen a listán
start-jump-unpin = &Rögzítés feloldása
start-uninstall = &Program eltávolítása...
# Takes an AppImage's entry out of the Start menu; the file stays.
start-remove-entry = Eltávolítás a Start menü&ből

## A Start menu row's own menu
start-row-delete = &Törlés

## Shut down options
start-install-shut-down = &Frissítés és leállítás
start-install-restart = F&rissítés és újraindítás
start-switch-user = Felhasználó&váltás
start-log-off = &Kijelentkezés
start-lock = &Zárolás
start-shut-down = &Leállítás
start-restart = Ú&jraindítás
start-restart-into = Újraindítás &ide
start-sleep = &Alvás
start-hibernate = &Hibernálás

## Window menu
start-win-restore = &Előző méret
start-win-move = Áthelye&zés
start-win-size = Átmé&retezés
start-win-minimize = &Kis méret
start-win-maximize = &Teljes méret
start-win-roll-down = &Legördítés
start-win-roll-up = &Felgördítés
start-win-always-on-top = &Mindig felül
start-win-open-here = Megnyitás mindig &itt
start-win-mini-view = Mi&ni nézet
start-win-all-desktops = Megjelenítés minden &asztalon
start-win-move-to-desktop = Áthelyezés má&sik asztalra
start-win-move-to-screen = Áthelyezés másik ké&pernyőre
start-win-add-to-tabs = &Hozzáadás lapként ehhez
start-win-leave-tabs = Eltávolítás a lap&csoportból
start-win-close = &Bezárás
start-win-recent-files = Legutóbbi fájl&ok
# The desktop's number; the keyed form marks it as the access key.
start-win-desktop-keyed = &{ $number }. asztal
start-win-desktop = { $number }. asztal
start-win-screen-keyed = &{ $number }. { $name }
start-win-screen = { $number }. { $name }

## Menus
start-menu-start = Start menü
start-menu-window = Ablakmenü
start-menu-context = Helyi menü
start-menu-all-programs = Minden program
start-menu-shut-down-options = Leállítási lehetőségek
start-empty = (Üres)
start-clear-recent = Legutóbbi elemek listájának &törlése
start-recent-not-cleared = A legutóbbi elemek listáját nem sikerült törölni: { $why }.
start-recent-not-removed = Az elemet nem sikerült eltávolítani a listáról: { $why }.

## Start panel and launcher
start-panel-name = Start menü
start-launcher-name = Indító
start-search-calculator = Számológép
# The counts are plain digits.
start-search-programs = Programok ({ $count })
start-search-settings = Beállítások ({ $count })
# Under the entry "Uninstall a Program": what opens.
start-search-uninstall-detail = A telepített programok listája
# A found section's heading and its row count.
start-search-found = { $heading } ({ $count })
# After the name of a program to install that comes as one of the system's packages, as in
# "GIMP (package)"; others say Snap or Flatpak there.
start-search-package = csomag
# Words people type for a kind of program, comma separated: a search finds a program of that kind
# by the start of one. Add the everyday words of your language.
start-search-words-game = játékok, játszani
start-search-words-email = email, e-mail, levelezés, levelek, posta
start-search-words-video = filmek, videók, mozi
start-search-words-audio = zenék, zeneszámok, dalok
start-search-words-writing = írás, levélírás, szövegszerkesztő
# What people type for the Recycle Bin besides its name, comma separated, found by the start of one.
start-search-words-recycle-bin = kuka, szemetes, szemétkosár, törölt fájlok
# What people type for a row of Shut down options besides its label, comma separated. Only a phrase
# typed whole finds the row.
start-search-words-restart = újraindít, reboot, gép újraindítása, a gép újraindítása, számítógép újraindítása, a számítógép újraindítása
start-search-words-shut-down = leállít, kikapcsol, kikapcsolás, gép kikapcsolása, a gép kikapcsolása, számítógép kikapcsolása, a számítógép kikapcsolása, gép leállítása, a gép leállítása, számítógép leállítása, a számítógép leállítása
start-search-words-log-off = kijelentkezni, kilépés, kiléptetés, kijelentkeztetés, logout
start-search-words-lock = zárol, képernyő zárolása, a képernyő zárolása, képernyőzár, gép zárolása, számítógép zárolása, lezárás
start-search-words-switch-user = felhasználó váltása, másik felhasználó, más fiók, másik fiók, fiókváltás, fiók váltása
start-search-words-sleep = készenlét, alvó mód, alvó állapot, alvó üzemmód, altatás, felfüggesztés
start-search-words-hibernate = hibernálni, hibernált állapot, felfüggesztés lemezre
# What people type for the entry "Uninstall a Program", comma separated, found by the start of one.
start-search-words-uninstall = eltávolítás, eltávolítani, program eltávolítása, programok eltávolítása, program törlése, programok törlése, programtörlés, programok telepítése és törlése
# What people type for the list of installed programs, comma separated, found by a whole one.
start-search-words-installed = programok, telepített
start-search-files = Fájlok
start-search-contents = Tartalom

## Taskbar menu
bar-menu-rename-desktop = Asztal át&nevezése...
bar-menu-toolbars = &Eszköztárak
bar-menu-cascade = &Lépcsőzetes elrendezés
bar-menu-tile-horizontally = &Vízszintes mozaikelrendezés
bar-menu-tile-vertically = &Függőleges mozaikelrendezés
bar-menu-undo = { $arrange ->
    [cascade] Lépcsőzetes elrendezés vi&sszavonása
   *[tile] Mozaikelrendezés vi&sszavonása
}
bar-menu-show-desktop = &Asztal megjelenítése
bar-menu-task-manager = Fela&datkezelő
bar-menu-lock-taskbar = Tálca &zárolása
bar-menu-quick-launch = &Gyorsindítás

## Quick Launch button menu
bar-quick-delete = &Törlés
# { $why } is a whole sentence, such as bar-quick-no-program.
bar-quick-not-added = { $name } nem került fel a tálcára: { $why }
bar-quick-not-removed = A gombot nem sikerült eltávolítani a tálcáról: { $why }
bar-quick-no-program = A fájl nem indít programot
bar-quick-odd-name = A nevében olyan karakterek vannak, amelyek parancsikonban nem használhatók

## Jump lists
bar-jump-pinned = Rögzített
bar-jump-recent = Legutóbbi
bar-jump-tasks = Feladatok
bar-jump-pin = Rögzítés a tálcán
bar-jump-unpin = Rögzítés feloldása a tálcán
bar-jump-close-window = Ablak bezárása
bar-jump-close-all-windows = Minden ablak bezárása
bar-move-to-desktop = Áthelyezés másik asztalra

## Grouped task buttons
bar-group-minimize = Csoport kis méretre
bar-group-close = Csoport bezárása
# The label of a group whose app id is empty.
bar-group-name-fallback = Ablak
# A group of several windows: the program's name and the window count.
bar-group-title = { $name } ({ $count })

## Tooltips
# The second line of the maximize button's tip; keys is the bound shortcut.
bar-tip-snap-layouts = Illesztési elrendezések: { $keys }
bar-tip-hide-inactive-icons = Inaktív ikonok elrejtése
bar-tip-show-hidden-icons = Rejtett ikonok megjelenítése
bar-tip-start = Kattintson ide a kezdéshez
bar-tip-show-desktop = Asztal megjelenítése
# Ends a desktop's tip past the windows it lists.
bar-tip-pager-more = és még { $count }
bar-tip-more-windows = További ablakok
bar-tip-network-speed = Hálózati sebesség

## Notification bell tip
bar-bell-unseen = { $count } új értesítés
# $time is the end of a timed Do Not Disturb.
bar-bell-dnd =
    Ne zavarjanak: bekapcsolva{ $why ->
        [until] , eddig: { $time }
        [fullscreen] , amíg egy ablak teljes képernyős
        [sharing] , amíg a képernyő meg van osztva
        [scheduled] , a csendes órák idejére
       *[manual] {""}
    }
# The seconds left, drawn in the tray cell.
bar-shot-countdown-cell = { $seconds }
bar-shot-countdown = Képernyőkép { $seconds } másodperc múlva. Kattintással leállítható.

## Accessibility names
bar-taskbar-name = Tálca
bar-switcher-name = Ablakváltó
bar-previews-name = Ablakok előnézete
bar-flyout-name = Rejtett ikonok
bar-snap-layouts-name = Illesztési elrendezések
bar-overview-windows = Ablakok
bar-overview-snap-assist = Illesztési segéd
bar-switcher-desktop = Asztal
# The Alt+Tab panel's title while its list holds more than it shows at once: $n is the chosen
# entry's place among all $count.
bar-switcher-paged-title = { $n } / { $count }: { $title }
bar-media-playing = Lejátszás folyamatban
bar-media-paused = Szünetel

## Run and Rename Desktop
dlg-run-title = Futtatás
dlg-new-task-title = Új feladat létrehozása
dlg-run-text = Írja be egy program, mappa, dokumentum vagy webhely nevét, és a Reprise megnyitja.
dlg-run-open = &Név:
dlg-run-browse = &Tallózás...
# Under each of the four causes below: $pin is button for a Quick Launch button or a pinned task
# button, icon for a desktop icon and entry for a Start menu entry.
dlg-pin-remove-question = { $pin ->
    [button] Eltávolítja ezt a gombot?
    [entry] Eltávolítja ezt a bejegyzést a Start menüből?
   *[icon] Eltávolítja ezt az ikont?
}
# A click on a button, icon or entry whose program was uninstalled or moved; $name is its own.
dlg-pin-program-gone = „{ $name }” nem indítható el: a program nincs a helyén. Eltávolították, áthelyezték vagy átnevezték, vagy nincs csatlakoztatva a meghajtója.
# The same for one that opens a file, $file, such as an AppImage.
dlg-pin-file-gone = „{ $name }” nem nyitható meg: a fájl ({ $file }) nincs a helyén. Áthelyezték, átnevezték vagy törölték, vagy nincs csatlakoztatva a meghajtója.
# The same where the folder the program starts in, $folder, is what is missing.
dlg-pin-folder-gone = „{ $name }” nem indítható el: a program indítási mappája ({ $folder }) nincs a helyén. A programot eltávolították vagy áthelyezték, vagy nincs csatlakoztatva a meghajtója.
# The same for a program Wine ran.
dlg-pin-wine-gone = „{ $name }” nem indítható el: a Wine-ban már nincs meg ez a program. Eltávolították, vagy törölték a parancsikonját a Wine-ban.
# The same with more of its Start menu entries left: $count in all, $names one a line.
dlg-pin-wine-left =
    „{ $name }” nem indítható el: a Wine-ban már nincs meg ez a program. Eltávolították, vagy törölték a parancsikonját a Wine-ban.

    A Start menüben még { $count } bejegyzése maradt:
    { $names }

    Eltávolítja mindet?
# A shortcut or menu entry opens this file.
dlg-file-gone = „{ $file }” nem nyitható meg: a fájl nincs a helyén. Áthelyezték, átnevezték vagy törölték, vagy nincs csatlakoztatva a meghajtója.
# The box for a program that ended with an error right after its start, without a window.
# $library is the name of a shared library (libfuse.so.2), $line the last line of its output.
start-failed-library = { $name } nem indult el, mert ez a szükséges programkönyvtár nincs telepítve: { $library }
start-failed-said =
    { $name } az indítás után azonnal hibával leállt:

    { $line }
# After a click on Launch Web Browser, or on a menu entry or shortcut that opens a web address.
start-no-browser-title = Webböngésző
start-no-browser = Nincs telepített webböngésző. Telepítsen egyet, például a Firefoxot, majd próbálja újra.
start-failed = { $name } az indítás után azonnal hibával leállt.
# The box for a program that was never run.
start-silent = { $name } nem indult el: nem válaszol a mappája, vagy az egyik olyan mappa, ahol a rendszer a programokat keresi. Próbálja újra, amikor a meghajtó vagy a hálózat ismét elérhető.
start-no-thread = { $name } nem indult el: a rendszerben nincs hely még egy programnak. Zárjon be néhányat, majd próbálja újra.
start-refused = { $name } nem indult el: { $why }.
# The notice for a program that crashed with a window open, and its button.
start-crashed = { $name } váratlanul bezárult
start-again = Indítás újra
dlg-run-not-found = Nem található: „{ $word }”. Ellenőrizze, hogy jól írta-e be, és próbálja újra.
dlg-run-waits = A beírt hely még nem válaszolt. Amint válaszol, a Reprise megnyitja. Ha mást szeretne megnyitni, írja be most.
# $address is a file:// address such as file://nas/share, $share the same as smb://nas/share.
dlg-run-other-computer = „{ $address }” nem nyitható meg: egy másik számítógépen lévő fájlra mutat. Az ottani megosztott mappa megnyitásához ezt írja be: { $share }
# $address is one that another program would open, such as mailto:bob@example.com or steam://run/1.
dlg-run-no-opener = „{ $address }” nem nyitható meg: egyik telepített program sem nyit meg ilyen címeket.
# The path is a program whose file name is not valid UTF-8.
dlg-not-utf8 = „{ $path }” nem használható: a neve nem UTF-8 kódolású.
dlg-rename-desktop-title = Asztal átnevezése
# The number is the desktop's position, from 1.
dlg-rename-desktop-text = Írja be az asztal nevét. Ha üresen hagyja, a neve ez lesz: { $number }. asztal
dlg-rename-desktop-name = &Név:

## Confirm Delete on desktop icons
dlg-confirm-delete-title = Törlés megerősítése
dlg-hide-restore-folder = A mappa tartalma nem törlődik. Az ikont a Reprise-beállítások Háttér oldalán lehet visszatenni az asztalra.
dlg-hide-restore = Később a Reprise-beállítások Háttér oldalán állítható vissza.
# The restore variable is one of the two sentences above.
dlg-hide-text =
    Biztosan törli ezt az ikont az asztalról: { $label }?

    { $restore }
dlg-start-row-delete-text = Biztosan törli ezt a Start menüből: { $label }?
dlg-icons-restore = Később a Reprise-beállítások Háttér oldalán állíthatók vissza.
dlg-icons-restore-files =
    A törlendő elemek között van olyan, amely nem állítható vissza a Lomtárból.
    Ezek később a Reprise-beállítások Háttér oldalán állíthatók vissza.
dlg-icons-text =
    Biztosan törli ezeket az ikonokat az asztalról?

    { $restore }

## Accessibility key shortcut prompts
# Under the question of each shortcut, but not on the login screen.
dlg-shortcut-settings-hint = A gyorsbillentyű kikapcsolásához kattintson a Beállítások... gombra.
dlg-key-aid-sticky-title = Beragadó billentyűk
dlg-key-aid-sticky-text =
    A Shift billentyű ötszöri megnyomása a Beragadó billentyűk gyorsbillentyűje. Ha be vannak kapcsolva, a Shift, a Ctrl, az Alt és a Super billentyűt elég a többi előtt megnyomni, nem kell velük együtt nyomva tartani.

    Bekapcsolja a Beragadó billentyűket?
    Ha nem szeretné bekapcsolni, kattintson a Nem gombra.
dlg-key-aid-slow-title = Lassú billentyűk
dlg-key-aid-slow-text =
    A jobb Shift billentyű nyolc másodperces nyomva tartása a Lassú billentyűk gyorsbillentyűje. Ha be vannak kapcsolva, egy billentyű csak akkor számít, ha egy pillanatig nyomva van, a rövid leütések hatástalanok.

    Bekapcsolja a Lassú billentyűket?
    Ha nem szeretné bekapcsolni, kattintson a Nem gombra.
dlg-key-aid-mouse-title = Egérvezérlés billentyűkkel
dlg-key-aid-mouse-text =
    A bal Alt, a bal Shift és a Num Lock együttes megnyomása az egérvezérlés gyorsbillentyűje. Ha be van kapcsolva, a számbillentyűzet mozgatja a mutatót, és kattintani is lehet vele.

    Bekapcsolja az egérvezérlést a billentyűkkel?
    Ha nem szeretné bekapcsolni, kattintson a Nem gombra.
dlg-high-contrast-title = Nagy kontraszt
dlg-high-contrast-on-text =
    A Super, az Alt és a H együttes megnyomása a nagy kontraszt gyorsbillentyűje. Ha be van kapcsolva, a képernyő egymástól erősen elütő, könnyebben olvasható színeket használ.

    Bekapcsolja a nagy kontrasztot?
    Ha nem szeretné bekapcsolni, kattintson a Nem gombra.
dlg-high-contrast-off-text =
    A Super, az Alt és a H együttes megnyomása a nagy kontraszt gyorsbillentyűje. Kikapcsolás után visszatér a megszokott megjelenés.

    Kikapcsolja a nagy kontrasztot?
    Ha bekapcsolva szeretné hagyni, kattintson a Nem gombra.

##

dlg-end-program-title = Program leállítása - { $program }
dlg-end-program-text =
    Ez a program nem válaszol.
    Ha vissza szeretne térni az asztalra, és időt hagyna a programnak, hogy újra működjön, kattintson a Mégse gombra.
    Az azonnali leállítással minden elvész, amit a program még nem mentett. A program azonnali leállításához kattintson a Leállítás most gombra.
dlg-end-program-end = Leállítás m&ost
win-not-responding = { $title } (nem válaszol)

## Run's Browse dialog
dlg-browse-title = Tallózás
dlg-browse-programs = Programok
dlg-browse-all-files = Minden fájl

## File jobs
dlg-job-undo = Visszavonás
dlg-job-redo = Újra
dlg-job-rotate-failed = Hiba a képek forgatásakor
dlg-job-new-shortcut = Új parancsikon
dlg-job-explorer-failed = Az Intézőt nem sikerült elindítani: { $error }.

## The keyboard shortcut sheet
dlg-keys-run = Futtatás: { $command }
dlg-keys-start = Indítás: { $app }
dlg-keys-separator = {", "}
# A program's global shortcut: its name, then what the shortcut does.
dlg-keys-global = { $program }: { $what }

## Desktop file actions
dlg-edit-rename = Átnevezés
dlg-edit-rename-failed = { $name } átnevezése nem sikerült: { $error }
dlg-edit-error = Hiba

## Clipboard history, emoji and colour pickers
dlg-clip-title = Vágólapelőzmények
# The size of an image in the clipboard history, in plain digits.
dlg-clip-image = Kép, { $width }x{ $height }
# Copied files in the clipboard history. $names is one or more file names, $more how many
# others there are, $twin yes when another row has the same names, else no, and $folder the
# folder they were in.
dlg-clip-files =
    { $twin ->
        [yes] { $more ->
            [0] { $names }, innen: { $folder }
           *[other] { $names } és még { $more }, innen: { $folder }
        }
       *[no] { $more ->
            [0] { $names }
           *[other] { $names } és még { $more }
        }
    }
dlg-emoji-title = Emoji
dlg-colour-title = Színválasztó
dlg-colour-copied-title = Szín másolva
dlg-colour-copied-text = Ez a szín a vágólapon van: { $hex }

## Screenshots
screenshot-saved = Képernyőkép mentve
screenshot-not-saved = A képernyőképet nem sikerült menteni
# The error's reason on the first line.
screenshot-not-saved-body =
    { $error }
    A kép a vágólapon van.
screenshot-not-taken = Nem készült képernyőkép
screenshot-unread = A képernyő képét nem sikerült beolvasni.
screenshot-window-closed = Az ablak bezárult, mielőtt a kép elkészült.
screenshot-window-off-screen = Az ablak már nincs a képernyőn.
screenshot-saving = Képernyőképek mentése...
screenshot-saving-body = A munkamenet a mentés után ér véget.
screenshot-action-edit = Szerkesztés
screenshot-action-folder = Megjelenítés a mappában
screenshot-note-busy = PNG formátumú lett, mert a korábbi képernyőképek kódolása még tartott.
screenshot-note-memory = PNG formátumú lett, mert a kódolásához több mint { $megabytes } MB kellett volna.
screenshot-note-late = PNG formátumú lett, mert a kódolása tovább tartott { $minutes } percnél.
screenshot-note-no-library = PNG formátumú lett, mert nem töltődött be a kódolásához szükséges JPEG XL programkönyvtár. Frissítés után jelentkezzen ki, majd be.
screenshot-note-killed = PNG formátumú lett, mert a kódolót leállították.
screenshot-note-codec = PNG formátumú lett, mert a kódolása nem sikerült: { $error }.
screenshot-no-home = Nincs saját mappa, ahová menteni lehetne.
screenshot-cannot-make = { $path } létrehozása nem sikerült: { $error }
capture-cannot-write = Nem lehet írni ide: { $path } ({ $error })

## Screen recording
recording-saved = Képernyőfelvétel mentve
recording-saved-silent = Képernyőfelvétel mentve, hang nélkül
recording-not-finished = A képernyőfelvétel nem fejeződött be
recording-cut-short = A fájl lezárása közben leállították, ezért lehet, hogy hiányos.
recording-failed = A képernyőfelvétel nem sikerült
recording-refused = A felvétel nem indult el
recording-already-runs = Már készül egy felvétel. Előbb állítsa le azt.
recording-still-saving = Az előző felvétel mentése még tart. Próbálja újra, ha elkészült.
recording-stopped-early = A képernyőfelvétel idő előtt leállt
# { $reason } is a whole sentence: the recorder's last stderr line, or a recording- message like
# recording-screen-changed.
recording-stopped-early-body =
    { $reason }
    Mentve ezen a néven: { $name }
recording-screen-changed = Megváltozott a képernyő méretezése vagy tájolása.
recording-window-lost = Megszakadt az ablak képe.
recording-not-written = A felvételt nem sikerült befejezni: { $error }
recording-not-started = { $program } nem indult el: { $error }.
recording-wait-failed = { $program } leállását nem sikerült megvárni: { $error }.
recording-window-closed = Az ablak bezárult, mielőtt a felvétel elindult.
recording-off-screen = A kiválasztott rész egyik képernyőn sincs rajta.
recording-library-missing = Nem töltődött be egy programkönyvtár, amelyre a felvevőnek szüksége van.
recording-status = A felvevő leállt (állapotkód: { $code }).
recording-killed = A felvevőt leállították.
recording-action-open = Megnyitás
recording-tip-finishing = A felvétel befejezése...
recording-tip-overdue =
    A felvétel befejezése...
    Kattintással azonnal leállítható. Ekkor a felvétel hiányos lehet.
recording-tip-starting =
    A felvétel indítása...
    Kattintással megszakítható.
# { $time } is minutes:seconds or hours:minutes:seconds.
recording-tip-running =
    Képernyőfelvétel készül, { $time }
    Kattintással leállítható.

## Region picker
region-title-record = Felvétel készítése egy területről
region-title-screenshot = Képernyőkép egy területről

## On-screen display
osd-muted = Némítva
osd-volume = Hangerő
osd-mic-muted = Mikrofon némítva
osd-mic-on = Mikrofon bekapcsolva
# The mic panel's device name while a playback device's monitor is the default recording device.
osd-monitor-of = Kimenet hangja: { $device }
osd-keyboard-backlight = Billentyűzetfény
osd-play-pause = Lejátszás / Szünet
osd-previous = Előző
osd-next = Következő
# The media player's name, then what the key did.
osd-player = { $name }: { $verb }
osd-wireless-on = Vezeték nélküli eszközök bekapcsolva
osd-wireless-held = A vezeték nélküli eszközöket egy hardveres kapcsoló tartja kikapcsolva
osd-wireless-off = Vezeték nélküli eszközök kikapcsolva
osd-touchpad-on = Érintőpad bekapcsolva
osd-touchpad-off = Érintőpad kikapcsolva
osd-airplane-on = Repülős mód bekapcsolva
osd-airplane-off = Repülős mód kikapcsolva
osd-rotation-on = Elforgatás zárolva
osd-rotation-off = Elforgatás feloldva
# A screen reader's name for the on-screen panel.
osd-sound-on = Hang bekapcsolva
osd-access-name = Képernyőkijelzés
# At a permission prompt that ignores a program controlling the desktop from afar; { $name } is
# the program.
prompt-notice-refused = { $name } erre nem válaszolhat.
prompt-notice-own-input = Használja ennek a számítógépnek a saját egerét vagy billentyűzetét.
# Spoken when the keyboard layout is switched; $name is the layout, "English (US)".
osd-layout-access = Billentyűzetkiosztás: { $name }
media-brightness = Fényerő

##

screen-reader-on = Képernyőolvasó bekapcsolva
screen-reader-off = Képernyőolvasó kikapcsolva
screen-reader-missing = A képernyőolvasóhoz telepítse az Orca programot
screen-reader-failed = A képernyőolvasó nem indult el
screen-reader-stuck = A képernyőolvasó nem állt le

## Keyboard layout menu
layout-menu-settings = &Beállítások...

##

night-light-off = Kikapcsolva
night-light-panel-paused = Szünetel eddig: { $time }
night-light-panel-until = eddig: { $time }
night-light-panel-from = ettől: { $time }
night-light-menu-resume = Éjszakai fény &visszakapcsolása
night-light-menu-resumes-at = Visszakapcsol ekkor: { $time }
night-light-menu-disable-hour = &Kikapcsolás 1 órára
night-light-menu-disable-tomorrow = Kikapcsolás &holnapig
night-light-tip-paused = Az éjszakai fény szünetel eddig: { $time }
night-light-tip-kelvin = Éjszakai fény: { $kelvin } K
night-light-tip-starts = Az éjszakai fény bekapcsol ekkor: { $time }
night-light-tip = Éjszakai fény

## Lock screen
lock-incorrect = Helytelen jelszó. Próbálja újra.
lock-unavailable = A jelszót nem sikerült ellenőrizni. Próbálja újra.
lock-expired-summary = A jelszó lejárt
lock-expired-body = Módosítsa most. Amikor legközelebb új munkamenetbe jelentkezik be, új jelszót kell választania.
lock-finger-too-many = Túl sok próbálkozás ujjlenyomattal. A feloldáshoz írja be a jelszót.
lock-backoff = Túl sok helytelen jelszó. Várjon { $seconds } másodpercet, majd próbálja újra.

## A drop on the desktop
# The box after a drop from another program (a browser, say) that brought nothing to put there.
drop-brought-nothing-title = Áthúzás
drop-brought-nothing =
    Ide nem került semmi. A másik program nem adott át sem fájlt, sem képet, sem webcímet.

    Ha egy kész letöltést szeretne átmásolni, nyissa meg a mappáját, és onnan húzza ide.

## Notifications
notify-center-name = Értesítések
notify-more = még { $count } értesítés
notify-age-now = most
notify-age-minutes = { $minutes } perce
notify-age-hours = { $hours } órája
# The button that sends an inline reply.
notify-reply-send = Küldés
# A notification's inline reply action the sending program gave no label.
notify-action-reply = Válasz
# { $count } balloons from the app { $app }.
notify-burst-title = { $app }: { $count } új értesítés
notify-program-no-balloons = Értesítések &elrejtése
notify-program-no-sounds = &Hangok kikapcsolása
notify-program-clear = &Törlés
dnd-menu-on = &Ne zavarjanak
dnd-menu-until = &Ne zavarjanak eddig: { $time }
dnd-menu-hour = Ne zavarjanak 1 ó&ráig
dnd-menu-tomorrow = Ne zavarjanak &holnapig

## Privacy indicators
privacy-captured-screen-and-window = Kép készült a képernyőről és egy ablakról
privacy-captured-window = Kép készült egy ablakról
privacy-captured-screen = Kép készült a képernyőről
privacy-app-unnamed = Egy program
# The next messages list apps: { $count } is how many, { $one } the only one, { $rest } all but
# the last, comma separated, and { $last } the last.
privacy-controlling =
    { $count ->
        [0] Egy program vezérli ezt a számítógépet
        [1] { $one } vezérli ezt a számítógépet
       *[other] { $rest } és { $last } vezérli ezt a számítógépet
    }
privacy-using-camera =
    { $count ->
        [0] Egy program használja a kamerát
        [1] { $one } használja a kamerát
       *[other] { $rest } és { $last } használja a kamerát
    }
privacy-using-microphone =
    { $count ->
        [0] Egy program használja a mikrofont
        [1] { $one } használja a mikrofont
       *[other] { $rest } és { $last } használja a mikrofont
    }
privacy-shared-screen-and-window = A képernyő és egy ablak meg van osztva
privacy-shared-window = Egy ablak meg van osztva
privacy-shared-screen = A képernyő meg van osztva
privacy-sharing =
    { $count ->
        [1] { $one } { $shared ->
            [both] megosztja a képernyőt és egy ablakot
            [window] megoszt egy ablakot
           *[screen] megosztja a képernyőt
        }
       *[other] { $rest } és { $last } { $shared ->
            [both] megosztja a képernyőt és egy ablakot
            [window] megoszt egy ablakot
           *[screen] megosztja a képernyőt
        }
    }
# The sharing indicator's menu; { $app } is the app.
sharing-menu-stop =
    &Leállítás: { $app } { $shared ->
        [both] megosztja a képernyőt és egy ablakot
        [window] megoszt egy ablakot
       *[screen] megosztja a képernyőt
    }
sharing-menu-stop-unnamed =
    &Leállítás: egy program { $shared ->
        [both] megosztja a képernyőt és egy ablakot
        [window] megoszt egy ablakot
       *[screen] megosztja a képernyőt
    }
sharing-menu-stop-control = &Leállítás: { $app } vezérli ezt a számítógépet
sharing-menu-stop-control-unnamed = &Leállítás: egy program vezérli ezt a számítógépet
sharing-menu-disconnect = &Távoli asztal lecsatlakoztatása

## Location
# { $count } is how many programs, { $one } the only one, { $rest } all but the last, comma
# separated, and { $last } the last.
location-using =
    { $count ->
        [0] Egy program lekérdezi a tartózkodási helyet
        [1] { $one } lekérdezi a tartózkodási helyet
       *[other] { $rest } és { $last } lekérdezi a tartózkodási helyet
    }

## Accessibility aids (StickyKeys, SlowKeys, BounceKeys, MouseKeys)

misc-aid-sticky-shortcut = a { $shift } billentyű ötszöri megnyomása
misc-aid-slow-shortcut = a jobb { $shift } billentyű nyomva tartása nyolc másodpercig
misc-aid-mouse-shortcut = bal { $alt }+bal { $shift }+{ $num_lock }
misc-aid-sticky-what = A { $shift }, a { $ctrl }, az { $alt } és a { $super_key } billentyűt elég a többi előtt megnyomni, nem kell velük együtt nyomva tartani.
misc-aid-slow-what = Egy billentyű csak akkor számít, ha egy pillanatig nyomva van.
# $state is paused while MouseKeys waits for Num Lock, else active
misc-aid-mouse-what =
    { $state ->
        [paused] A kezdéshez nyomja meg a { $num_lock } billentyűt: ezután a számbillentyűzet mozgatja a mutatót. A { $ctrl } nyomva tartásával gyorsabb, a { $shift } nyomva tartásával egészen lassú.
       *[active] A számbillentyűzet mozgatja a mutatót. A { $ctrl } nyomva tartásával gyorsabb, a { $shift } nyomva tartásával egészen lassú.
    }
# $what is the aid's description, $keys the shortcut that turns it off
misc-aid-on-body-shortcut = { $what } Kikapcsolás: { $keys }.
misc-aid-off-body-shortcut = Visszakapcsolás: { $keys }.
misc-aid-off-body-settings = Ide kattintva a Beállításokban visszakapcsolható.
misc-aid-sticky-on-title = Beragadó billentyűk: bekapcsolva
misc-aid-sticky-off-title = Beragadó billentyűk: kikapcsolva
misc-aid-slow-on-title = Lassú billentyűk: bekapcsolva
misc-aid-slow-off-title = Lassú billentyűk: kikapcsolva
misc-aid-mouse-on-title = Egérvezérlés billentyűkkel: bekapcsolva
misc-aid-mouse-off-title = Egérvezérlés billentyűkkel: kikapcsolva
misc-sticky-tip = Beragadó billentyűk
# $keys is a comma-separated list of modifier names
misc-sticky-tip-held = Nyomva a következő billentyűig: { $keys }
misc-sticky-tip-locked = Nyomva marad: { $keys }
# The key delay tray cell's lines; $s is the aid's delay in seconds
misc-delay-tip-slow = Lassú billentyűk: egy billentyűt { NUMBER($s, minimumFractionDigits: 1) } másodpercig kell nyomva tartani
misc-delay-tip-bounce = Billentyűpergés-szűrés: ugyanannak a billentyűnek { NUMBER($s, minimumFractionDigits: 1) } másodpercen belüli újabb megnyomása nem számít
# $keys is the SlowKeys shortcut as misc-aid-slow-shortcut words it
misc-delay-tip-slow-off = A Lassú billentyűk kikapcsolása: { $keys }.
misc-mousekeys-tip =
    Egérvezérlés billentyűkkel
    A billentyűk a { $button ->
        [middle] középső
        [right] jobb
       *[left] bal
    } egérgombbal kattintanak
misc-mousekeys-tip-held =
    A { $button ->
        [middle] középső
        [right] jobb
       *[left] bal
    } egérgomb nyomva van tartva
misc-mousekeys-tip-paused = Szünetel, amíg a Num Lock ki van kapcsolva

## Keyboard shortcuts taken

misc-shortcuts-taken-someone = Egy program
misc-shortcuts-taken-title = { $name } átvette a gyorsbillentyűket
misc-shortcuts-taken-body = Visszavétel: { $keys }

## Debug overlay

misc-debug-renders = Rajzolás/s
misc-debug-cpu-render = CPU/rajzolás
misc-debug-flip-interval = Képváltási köz
misc-debug-handoff-commit = Átadás + commit
misc-debug-damage = Újrarajzolt rész
misc-debug-clients = Kliensek
misc-debug-windows = Ablakok
misc-debug-surfaces = Rajzfelületek
misc-debug-memory = Memória

## Config file notices

misc-config-notice-title = Beállításfájl
misc-config-keeps-settings = A Reprise megtartja az előző beállításokat.
misc-config-started-defaults = A Reprise az alapértékekkel indult el.
misc-config-late-at-start = A config.toml mappája nem válaszolt, ezért a Reprise az alapértékekkel indult el. A saját beállítások akkor lépnek életbe, amikor a mappa válaszol.
# $layout is what config.toml calls it: hungarian, us (nosuch)
misc-config-layout-refused = Nincs ilyen billentyűzetkiosztás: { $layout }. Ezért a Reprise figyelmen kívül hagyta a config.toml kiosztásait.
# $line is "none" when the place is not known, $then says what Reprise runs with
misc-config-broken =
    { $name }{ $line ->
        [none] {""}
       *[other] , { $line }. sor, { $column }. oszlop
    }: { $message }.
    { $then } A fájl megnyitásához kattintson ide.
# $reason is the I/O error kind
misc-config-unreadable =
    Nem sikerült beolvasni: { $file } ({ $reason }).
    { $then }
# $interface is classic or blue, $scheme the name config.toml gives, $used the scheme worn instead
misc-config-scheme-missing = A config.toml olyan színsémát ad meg, amely a Reprise { $interface ->
        [blue] Blue
       *[classic] Classic
    } felületén nincs meg: { $scheme }. Helyette ez érvényes: { $used }
misc-config-dropped-kept = A Reprise ezt figyelmen kívül hagyta a config.toml fájlban: { $keys }. Az előző érték maradt érvényben.
misc-config-dropped-reset = A Reprise ezt figyelmen kívül hagyta a config.toml fájlban: { $keys }. Az alapérték lépett életbe.
# $keys has the keys of $kept and $reset
misc-config-dropped-mixed = A Reprise ezt figyelmen kívül hagyta a config.toml fájlban: { $keys }. Az előző érték maradt érvényben itt: { $kept }. Az alapérték lépett életbe itt: { $reset }.
# The line under a misc-config-dropped message that names one key; $why is the config reader's own text
misc-config-mistake = A hiba: { $why }
misc-config-open = A fájl megnyitásához kattintson ide.
misc-quicklaunch-browser = Webböngésző indítása
misc-quicklaunch-show-desktop = Asztal megjelenítése
misc-quicklaunch-terminal = Terminál

## X11

misc-xwayland-down-title = Az X11-programok nem futtathatók
misc-xwayland-down-body = Az Xwayland nem indult el. Az X11-et igénylő programok a következő bejelentkezésig nem nyílnak meg.
misc-xwayland-ended-title = Az X11-programok bezárultak
misc-xwayland-ended-body = Egyikük lefoglalta az X-kiszolgálót, ezért az asztal nem tudott tovább működni. A programok újra elindíthatók.

# The notice when the Remote Desktop server is off because it failed.
remote-desktop = Távoli asztal
remote-desktop-failed = A Távoli asztal nem indult el
remote-desktop-failed-why = { $why ->
    [library] Nem töltődött be egy szükséges programkönyvtár. A részletek a naplóban olvashatók.
    [crashing] Többször egymás után összeomlott. A részletek a naplóban olvashatók.
   *[status] Leállt (állapotkód: { $status }). A részletek a naplóban olvashatók.
}
# The notice when a picture or text copied on the computer that is connected took too long.
remote-desktop-paste-late = A távoli számítógépről nem került át semmi
remote-desktop-paste-late-why = A másolat nem érkezett meg időben. Másoljon ott kisebb képet vagy kevesebb szöveget, vagy próbálja újra.
