# Explorer. An & marks the next letter as the access key.

menu-undo-row-undo = &Visszavonás
menu-redo-row-redo = Ú&jra
menu-modes-large-thumbnails = Na&gy miniatűrök
menu-modes-thumbnails = &Miniatűrök
menu-modes-tiles = Mo&zaik
menu-modes-icons = Iko&nok
menu-modes-list = Lis&ta
menu-modes-details = Ré&szletek
menu-sort-columns-name = &Név
menu-sort-columns-size = &Méret
menu-sort-columns-type = &Típus
menu-sort-columns-modified = Mó&dosítva
menu-sort-columns-track = &Szám
menu-sort-columns-title = &Cím
menu-sort-columns-artist = &Előadó
menu-sort-columns-album = Al&bum
menu-sort-columns-length = &Hossz
menu-sort-columns-taken = &Készült
menu-sort-columns-dimensions = Ké&pméret
menu-bin-sort-columns-original-location = &Eredeti hely
menu-bin-sort-columns-date-deleted = Törö&lve
menu-bin-sort-columns-size = &Méret
menu-bin-sort-columns-type = &Típus
menu-new-folder = &Mappa
menu-new-shortcut = &Parancsikon...
menu-new-text-document = &Szöveges dokumentum
menu-new-compressed-folder = &Tömörített (zip) mappa
menu-toolbars-standard-buttons = &Szokásos gombok
menu-toolbars-address-bar = &Címsáv
menu-toolbars-links = &Hivatkozások
menu-toolbars-lock-the-toolbars = &Eszköztárak rögzítése
menu-toolbars-customize = &Testreszabás...
menu-explorer-bar-favorites = &Kedvencek
menu-explorer-bar-history = &Előzmények
menu-explorer-bar-folders = &Mappák
menu-explorer-bar-tip-of-the-day = A &nap tippje
menu-arrange-show-in-groups = Cs&oportosítás
menu-arrange-auto-arrange = &Automatikus elrendezés
menu-arrange-align-to-grid = &Rácshoz igazítás
# Show in Groups' headers. A view sorted by Name heads its items by first letter; $range is digits, a-h, i-p, q-z or other.
group-letters = { $range ->
    [digits] 0 - 9
    [a-h] A - H
    [i-p] I - P
    [q-z] Q - Z
   *[other] Egyéb
}
# A view sorted by Size; $band is folders, tiny (under 16 KB), small (under 1 MB), medium (under 128 MB), large (under 1 GB) or huge.
group-size = { $band ->
    [folders] Mappák
    [tiny] Apró
    [small] Kicsi
    [medium] Közepes
    [large] Nagy
   *[huge] Óriási
}
# A view sorted by a date; $age is later (than today), today, yesterday, this-week, last-week, this-month, last-month, this-year or long-ago.
group-age = { $age ->
    [later] Később
    [today] Ma
    [yesterday] Tegnap
    [this-week] Korábban a héten
    [last-week] Múlt héten
    [this-month] Korábban ebben a hónapban
    [last-month] Múlt hónapban
    [this-year] Korábban ebben az évben
   *[long-ago] Régen
}
# A view sorted by a date, the items of one year before this one, such as 1965.
group-year = { $year }
# A view sorted by Artist or Album heads the songs by the tag. $field is artist or album: the header of the files without one.
group-song-none = { $field ->
    [artist] Nincs előadó
   *[album] Nincs album
}
group-song-folders = Mappák
# A view sorted by a song or picture column heads the files that are still being read.
group-song-unread = Még nincs beolvasva
# A view sorted by Length; $span is unknown (not a sound or video file, or read without a length), minute (under 1 minute), five (under 5 minutes), ten, half-hour, hour or longer.
group-length = { $span ->
    [minute] 1 percnél rövidebb
    [five] 1-5 perc
    [ten] 5-10 perc
    [half-hour] 10-30 perc
    [hour] 30-60 perc
    [longer] Egy óránál hosszabb
   *[unknown] Ismeretlen hosszúságú
}
# A view sorted by Date Taken or Dimensions heads the files without one; $field is taken or dimensions.
group-picture-none = { $field ->
    [taken] Nincs készítési dátum
   *[dimensions] Ismeretlen képméret
}
menu-go-to-back = &Vissza
menu-go-to-forward = &Előre
menu-go-to-up-one-level = Egy szinttel &feljebb
menu-go-to-home-page = &Kezdőlap
menu-go-to-documents = &Dokumentumok
menu-go-to-home = Saját &mappa
menu-go-to-computer = &Számítógép
menu-go-to-network = &Hálózat
menu-open-with-choose-program = &Program kiválasztása...
menu-restore = &Visszaállítás
menu-bar-empty-recycle-bin = A &Lomtár ürítése
menu-new = &Új
menu-extract-all = Összes kib&ontása...
menu-bar-create-shortcut = &Parancsikon létrehozása
menu-bar-delete = &Törlés
menu-rename = Át&nevezés
menu-properties = T&ulajdonságok
menu-bar-connect-to-server = Kap&csolódás kiszolgálóhoz...
menu-bar-new-window = Új a&blak
menu-bar-close = Bezárá&s
menu-bar-cut = &Kivágás
menu-bar-copy = &Másolás
menu-bar-paste = &Beillesztés
menu-paste-shortcut = &Parancsikon beillesztése
menu-bar-copy-to-folder = Má&solás mappába...
menu-bar-move-to-folder = Át&helyezés mappába...
menu-bar-select-all = Összes kij&elölése
menu-bar-invert-selection = Kijelölés meg&fordítása
menu-bar-toolbars = &Eszköztárak
menu-bar-status-bar = Áll&apotsor
menu-bar-explorer-bar = &Oldalsáv
menu-arrange-icons-by = &Ikonok rendezése
menu-bar-hidden-items = &Rejtett elemek
menu-bar-choose-details = Részletek &kiválasztása...
choose-details-intro = Válassza ki, milyen részletek látszódjanak a mappákban.
menu-bar-go-to = &Ugrás
menu-bar-refresh = &Frissítés
menu-bar-add-to-favorites = &Hozzáadás a kedvencekhez...
menu-bar-organize-favorites = &Kedvencek rendszerezése...
menu-bar-synchronize = &Szinkronizálás...
menu-bar-folder-options = &Mappabeállítások...
# In Tools, Organize and the menu of a folder's background; an item's own menu words it in reprisefs.
menu-sort-files = Rendezés &dátum szerinti mappákba...
menu-bar-help-and-support = &Súgó és támogatás
menu-bar-about-explorer = Az Intéző &névjegye
menu-bar-file = &Fájl
menu-bar-edit = &Szerkesztés
menu-view = &Nézet
menu-bar-favorites = &Kedvencek
menu-bar-tools = &Eszközök
menu-bar-help = Sú&gó
menu-open = &Megnyitás
print-no-default = Nincs alapértelmezett nyomtató. Állítson be egyet a Nyomtatók ablakban.
print-no-printer = Nincs nyomtató. Vegyen fel egyet a Nyomtatók ablakban.
print-why-cups = { $file } nyomtatása nem sikerült: { $why }
# why says that the file may have been printed all the same.
print-why-unanswered = { $file }: { $why }
menu-item-extract = &Kibontás
# $folder is the name of the folder the items picked in a compressed folder come out into.
menu-item-extract-to = &Kibontás ide: { $folder }
menu-item-copy = Má&solás
menu-item-delete = &Törlés
menu-shell-row-open-in-new-tab = Megnyitás ú&j lapon
menu-shell-row-open-in-new-window = Megn&yitás új ablakban
menu-shell-row-explore = Megnyitás az Inté&zőben
menu-bin-item-cut = &Kivágás
menu-bin-item-copy-as-path = Másolás &elérési útként
menu-bin-item-delete = &Törlés
menu-background-refresh = &Frissítés
menu-background-customize-this-folder = &Mappa testreszabása...
menu-background-paste = &Beillesztés
menu-tree-collapse = Össze&csukás
menu-tree-expand = &Lenyitás
# Its key is not the file list's: every letter of Collapse is taken but the L.
menu-tree-open-in-terminal = Megnyitás a term&inálban
menu-tree-sharing-and-security = Megosztás és biztonság...
menu-tree-send-to = &Küldés
menu-tree-cut = Ki&vágás
menu-tree-copy = Má&solás
menu-tree-delete = &Törlés
menu-drop-copy-here = &Másolás ide
menu-drop-move-here = Át&helyezés ide
menu-drop-create-shortcuts-here = &Parancsikonok létrehozása itt
menu-drop-cancel = Mé&gse

pane-tasks-system-tasks = Rendszerműveletek
pane-tasks-view-system-information = Rendszerinformációk megtekintése
pane-tasks-add-or-remove-programs = Programok telepítése és eltávolítása
pane-tasks-change-a-setting = Beállítások módosítása
pane-tasks-network-tasks = Hálózati műveletek
pane-tasks-connect-to-a-server = Kapcsolódás kiszolgálóhoz
pane-tasks-recycle-bin-tasks = Lomtárműveletek
pane-tasks-file-and-folder-tasks = Fájlok és mappák
pane-tasks-folder-tasks = Mappaműveletek
pane-folder-tasks-make-a-new-folder = Új mappa létrehozása
pane-folder-tasks-publish-this-folder-to-the-web = Mappa közzététele a weben
pane-folder-tasks-share-this-folder = Mappa megosztása
pane-folder-tasks-rename-this-file = Fájl átnevezése
pane-folder-tasks-move-this-file = Fájl áthelyezése
pane-folder-tasks-copy-this-file = Fájl másolása
pane-folder-tasks-publish-this-file-to-the-web = Fájl közzététele a weben
pane-folder-tasks-e-mail-this-file = Fájl küldése e-mailben
pane-folder-tasks-delete-this-file = Fájl törlése
pane-folder-tasks-rename-this-folder = Mappa átnevezése
pane-folder-tasks-move-this-folder = Mappa áthelyezése
pane-folder-tasks-copy-this-folder = Mappa másolása
pane-folder-tasks-delete-this-folder = Mappa törlése
pane-folder-tasks-move-the-selected-items = Kijelölt elemek áthelyezése
pane-folder-tasks-copy-the-selected-items = Kijelölt elemek másolása
pane-folder-tasks-publish-the-selected-items-to-the = Kijelölt elemek közzététele a weben
pane-folder-tasks-e-mail-the-selected-items = Kijelölt elemek küldése e-mailben
pane-folder-tasks-delete-the-selected-items = Kijelölt elemek törlése
pane-picture-tasks = Képműveletek
pane-picture-tasks-view-as-a-slide-show = Megtekintés diavetítésként
pane-picture-tasks-set-as-desktop-background = Beállítás asztali háttérként
pane-picture-tasks-edit-this-picture = Kép szerkesztése
pane-music-tasks = Zeneműveletek
pane-video-tasks = Videóműveletek
pane-other-places-other-places = Egyéb helyek
pane-pinned-pinned = Rögzített helyek
pane-build-taskpane-details = Részletek

place-title-desktop = Asztal
place-title-documents = Dokumentumok
place-title-computer = Számítógép
place-title-recycle-bin = Lomtár
place-title-network = Hálózat
place-row-item-system-folder = Rendszermappa
place-build-computer-files-stored-on-this-computer = A számítógépen tárolt fájlok
place-build-computer-file-folder = Fájlmappa
# The folders that other people of this computer let the reader open.
place-build-computer-shared-with-me = Velem megosztva
place-build-computer-hard-disk-drives = Merevlemezek
place-build-computer-devices-with-removable-storage = Cserélhető adathordozók
place-build-computer-portable-devices = Hordozható eszközök
place-build-computer-network-locations = Hálózati helyek

volumes-unlock-event-removable-disk = Cserélhető lemez
# The status line while a drive, phone or disk image is being mounted; $name is its name.
volumes-mounting = Csatolás: { $name }...
# The box over an NTFS drive that was not ejected, titled "Could not open BACKUP", and its button.
volumes-offer-read-only =
    A meghajtót valószínűleg kiadás nélkül húzták ki, ezért most semmi sem menthető rá.

    Előbb nyissa meg írásvédetten, és másolja le róla a szükséges fájlokat. A Reprise ekkor semmit sem ír a meghajtóra. Ezután futtasson rajta hibaellenőrzést egy olyan számítógépen, amely képes NTFS-meghajtókat ellenőrizni. A fájlokat még az ellenőrzés előtt másolja le, mert az kárt tehet bennük.
volumes-open-read-only = Megnyitás írásvédetten
volumes-label-limit-title = Túl hosszú név
volumes-label-limit = Ennek a meghajtónak a neve legfeljebb { $n } karakterből állhat.
volumes-label-bytes = A név túl hosszú ehhez a meghajtóhoz. { $n } ékezet nélküli betű fér el benne, egy ékezetes vagy nem latin betű két vagy több ilyen helyét foglalja el.
volumes-system-drive-reprise-doesn-t-rename-the-system = A Reprise nem nevezi át a rendszer saját meghajtóit.
volumes-read-only-drive = { $name } írásvédett, ezért nem nevezhető át.
volumes-drive-changed-the-drive-changed-nothing-was-renamed = A meghajtó közben megváltozott, ezért az átnevezés elmaradt.
volumes-leading-hyphen-a-drive-s-name-cannot-start = A meghajtó neve nem kezdődhet kötőjellel (-).
volumes-too-long-text-the-name-is-too-long-for = A név túl hosszú ehhez a meghajtóhoz (legfeljebb { $n } karakter lehet).
volumes-bad-char-control = A meghajtó nevében nem lehet vezérlőkarakter.
volumes-bad-char-space = Ennek a meghajtónak a nevében nem lehet szóköz.
volumes-bad-char-listed =
    A meghajtó nevében nem lehetnek ezek a karakterek:
    { $chars }
volumes-relabel-failed-text-you-do-not-have-permission-to = Nincs jogosultsága ezt átnevezni: { $name }
volumes-relabel-failed-text-name-is-in-use-close-any = { $name } használatban van. Zárja be az összes programot és ablakot, amely használja, majd próbálja újra.
volumes-relabel-failed-text-cannot-rename-name = { $name } átnevezése nem sikerült.
volumes-problem-ejecting = Nem sikerült kiadni: { $name }
volumes-eject-device-title = Kiadás: { $name }
volumes-eject-device-in-use = „{ $name }” kiadása nem sikerült. Lehet, hogy használatban van. Így is kiadja? Ami még másolódik rá vagy róla, az félbeszakad.
eject = Kiadás

## Why gio could not disconnect a share, or open or eject a phone or camera; $name is the share or device
gio-problem-unknown-host = Nem található: „{ $name }”.
gio-problem-refused = „{ $name }” elutasította a kapcsolatot.
gio-problem-denied = „{ $name }” megtagadta a hozzáférést.
gio-problem-no-answer = „{ $name }” nem válaszolt.
gio-problem-no-folder = „{ $name }” csatolva van, de a gvfs nem ad hozzá mappát.
# $detail is the file system's own error text
gio-problem-other = „{ $name }” hibát jelzett ({ $detail }).

##

dialogs-failed-buttons-skip = &Kihagyás
dialogs-failed-buttons-skip-all = Összes ki&hagyása
dialogs-failed-buttons-retry = Újra&próbálás
dialogs-title-open-with = Megnyitás ezzel
dialogs-title-confirm-attribute-changes = Attribútumok módosításának megerősítése
dialogs-title-advanced-attributes = Speciális attribútumok
dialogs-title-change-icon = Ikoncsere
dialogs-title-change-icon-for-name-folder = Mappaikon cseréje: { $name }
dialogs-title-about-explorer = Az Intéző névjegye
dialogs-title-choose-details = Részletek kiválasztása
dialogs-title-move-items = Elemek áthelyezése
dialogs-title-copy-items = Elemek másolása
dialogs-title-extract-all = Tömörített (zip) mappák kibontása
sort-photos-title = Rendezés dátum szerinti mappákba
explorer = Intéző
browse = Tallózás
launcher-allow-failed-title = Indítás engedélyezése
launcher-allow-failed = { $name } indítását nem sikerült engedélyezni: { $error }

folder-options-title-folder-options = Mappabeállítások

rename-title = Átnevezés
# After why a rename of $count items or more failed, when that many could not get their old names back.
rename-names-kept = { $count ->
    [one] 1 elem megtartja az új nevét. A visszavonás visszaadja a régit.
   *[other] { $count } elem megtartja az új nevét. A visszavonás visszaadja a régieket.
}
rename-not-responding = A hely nem válaszol. A régi nevek visszatérnek, amint újra válaszol.
rename-replan-not-a-valid-name = érvénytelen név
# Beside a new name in the Rename preview.
rename-replan-slash = nem lehet benne /
# Beside a new name that the drive refuses, as FAT and exFAT do. $char is the character, or "control" (a line break or another control character), "space" or "dot", the last two at the end of the name.
rename-replan-unfit = { $char ->
    [control] a meghajtó nem enged sortörést
    [space] a meghajtó nem enged záró szóközt
    [dot] a meghajtó nem enged záró pontot
   *[other] a meghajtó nem engedi: { $char }
}
rename-replan-name-in-use = a név foglalt
# Beside an item that keeps its name when photos are named by the date they were taken.
rename-replan-no-date = nincs dátuma
# Beside a folder when files are named by the date they were modified.
rename-replan-folder = a mappák neve marad
# Beside a photo or film that is named by the date the camera wrote in it, and one whose old name gives the date.
rename-replan-date-in-file = dátum a fájlból
rename-replan-date-in-name = dátum a nevéből
# Beside a file that gets the new name of the one it belongs to: a photo's raw file, a film's subtitles.
rename-replan-along = vele együtt
# Beside a photo or film that a picked file belongs to, and that gets a new name with it though it was not picked itself.
rename-replan-not-picked = nincs kijelölve
# Beside a new name that would mix up what belongs together: a photo with another photo's raw file.
rename-replan-other-file = egy másik fájl neve
# Under the empty preview, while the files beside the picked ones are looked up.
rename-replan-reading-folder = Összetartozó fájlok keresése a mappában...
# Under the empty preview. $name is the folder, $why the reason, like "Access is denied".
rename-replan-folder-unread = A mappa ({ $name }) nem olvasható: { $why }
# Under either of the two before. "Keep extensions" is the check box of this dialog.
rename-replan-each-by-itself = Ha a Kiterjesztések megtartása ki van kapcsolva, minden fájl külön kap új nevet.

## Open over many items
# Drives among the items, which only mount when opened alone. $name is the one there is.
open-many-unmounted =
    { $count ->
        [one] { $name } nincs csatolva, ezért nem nyílt meg. A csatolásához nyissa meg önmagában.
       *[other] { $count } meghajtó nincs csatolva, ezért nem nyílt meg. A csatolásukhoz nyissa meg őket egyenként.
    }

##

browse-rename-error-title-error-renaming-file-or-folder = Hiba a fájl vagy mappa átnevezésekor
browse-make-error-title-error-creating-folder = Hiba a mappa létrehozásakor
browse-prompt-move = Áthelyezés
browse-prompt-copy = Másolás
# Over the folder list. $how is move, copy or extract; browse-prompt-move, browse-prompt-copy and
# browse-items-extract are the buttons.
browse-prompt-one = { $how ->
    [move] Jelölje ki, melyik mappába kerüljön át „{ $name }”, majd kattintson az Áthelyezés gombra.
    [extract] Jelölje ki, melyik mappába kerüljön „{ $name }” tartalma, majd kattintson a Kibontás gombra. A fájlok egy új mappába kerülnek, amely az archívum nevét kapja.
   *[copy] Jelölje ki, melyik mappába kerüljön „{ $name }” másolata, majd kattintson a Másolás gombra.
}
# The same for several items.
browse-prompt-many = { $how ->
    [move] Jelölje ki, melyik mappába kerüljön át a kijelölt { $count } elem, majd kattintson az Áthelyezés gombra.
    [extract] Jelölje ki, melyik mappába kerüljön a kijelölt { $count } elem tartalma, majd kattintson a Kibontás gombra. Minden archívum fájljai egy új mappába kerülnek, amely az archívum nevét kapja.
   *[copy] Jelölje ki, melyik mappába kerüljön a kijelölt { $count } elem másolata, majd kattintson a Másolás gombra.
}
new-folder-name = Új mappa
browse-items-extract = Kibontás

paste-title = Beillesztés
# Ctrl+V in a folder window, when the program that copied files did not let Explorer have them.
paste-brought-nothing =
    Nem sikerült semmit beilleszteni. A másik program nem adta át a fájlokat.

    Nyissa meg a mappájukat, és onnan másolja őket.
fileops-write-pasted-the-pasted-picture = A beillesztett kép
# A cut Recycle Bin item from a drive's own Recycle Bin, pasted into a folder on another drive.
fileops-bin-paste-off-drive = { $name } nem illeszthető be ide. Ami egy meghajtó saját Lomtárában van, az csak ugyanennek a meghajtónak a mappáiba illeszthető be.
# A cut Recycle Bin item pasted into a folder inside a Recycle Bin, opened as a folder.
fileops-bin-paste-into-bin = { $name } nem illeszthető be a Lomtár egyik mappájába.
fileops-new-item-new-text-document = Új szöveges dokumentum
fileops-new-from-template-new = Létrehozás
fileops-item-made-error-creating-file-or-folder = Hiba a fájl vagy mappa létrehozásakor
# The file opened, but "Always use the selected program" could not be saved. $why is the system's reason.
fileops-default-not-kept = Nem sikerült megjegyezni, hogy az ilyen fájlokat ez a program nyissa meg: { $program } ({ $why })
# A program picked in Open With that was uninstalled while the menu or the window was open.
fileops-program-gone = Ez a program már nincs telepítve. Válasszon másikat.
fileops-undo-last-error = Hiba
# The caption of a box over Add to Playlist on the desktop's songs or videos.
play-enqueue-title = Hozzáadás a lejátszási listához
# Play all, Play selection or Play with no installed program for these files. "Open With" is the item menu's row.
play-no-player-title = Lejátszás
# Play all in a folder of folders, or Play Songs or Add to Playlist on a folder's menu. $plays: what the folder is for.
play-folder-none = { $plays ->
    [videos] Nincs videó ebben a mappában: „{ $folder }”.
   *[songs] Nincs zeneszám ebben a mappában: „{ $folder }”.
}
# $folder is the folder picked or one in it, and $why the system's reason: "Access is denied"
play-folder-unread = „{ $folder }” nem olvasható: { $why }
# The folder holds more items than are looked through. $count is how many are.
play-folder-none-among = { $plays ->
    [videos] „{ $folder }” első { $count } eleme között nincs videó. Nyisson meg benne egy mappát, és ott játssza le a videókat.
   *[songs] „{ $folder }” első { $count } eleme között nincs zeneszám. Nyisson meg benne egy mappát, és ott játssza le a zeneszámokat.
}
# Before the songs start or, with $enqueue "yes", go to the playlist. $count is how many.
play-folder-part = { $enqueue ->
    [yes] „{ $folder }” túl nagy ahhoz, hogy a teljes tartalma a lejátszási listára kerüljön. Csak az első { $count } zeneszám kerül rá.
   *[no] „{ $folder }” túl nagy ahhoz, hogy a teljes tartalmát le lehessen játszani. Csak az első { $count } zeneszám szólal meg.
}
# Before the other songs of the folder start or, with $enqueue "yes", go to the playlist. $folder is
# one in it, and $why the system's reason: "Access is denied"
play-folder-shut = { $enqueue ->
    [yes] „{ $folder }” zeneszámai nem kerülnek a lejátszási listára, mert a mappa nem olvasható: { $why }
   *[no] „{ $folder }” zeneszámai nem szólalnak meg, mert a mappa nem olvasható: { $why }
}
# Add to Playlist, where the player of the first song or video has no way to be handed more files.
play-cannot-enqueue =
    { $program } le tudja játszani ezeket a fájlokat, de az Intéző nem tudja felvenni őket a lejátszási listájára.

    Ha másik programot használna, válassza ki az egyik fájlon a Megnyitás ezzel paranccsal, majd próbálja újra.
play-no-player-music =
    Nincs olyan telepített program, amely lejátssza ezeket a zeneszámokat.

    Telepítsen egy zenelejátszót, majd próbálja újra, vagy válasszon programot az egyik zeneszámon a Megnyitás ezzel paranccsal.
play-no-player-videos =
    Nincs olyan telepített program, amely lejátssza ezeket a videókat.

    Telepítsen egy videólejátszót, majd próbálja újra, vagy válasszon programot az egyik videón a Megnyitás ezzel paranccsal.
# Set as Desktop Background on a picture's menu failed; $error is the reason.
background-failed-title = Hiba az asztali háttér beállításakor
# The question whether to center or enlarge a small picture.
background-small-title = Asztali háttér
background-failed =
    A képet nem sikerült beállítani asztali háttérként.

    { $error }
# Undo of Create Shortcut or Send To > Desktop; $name is the one shortcut's.
fileops-undo-shortcuts = { $count ->
    [one] Biztosan a Lomtárba helyezi ezt a parancsikont: „{ $name }”? Amit megnyit, az a helyén marad.
   *[other] Biztosan a Lomtárba helyez { $count } parancsikont? Amit megnyitnak, az a helyén marad.
}
# Undo of a copy; $folder holds the one copy, $question asks what Delete of the copies asks.
fileops-undo-copies = { $count ->
    [one] A visszavonás csak azt a másolatot távolítja el, amely ebben a mappában van: „{ $folder }”. { $question }
   *[other] A visszavonás csak a másolatokat távolítja el. { $question }
}
# Undo of a copy or an extraction over $count files that were there, before the same question.
fileops-undo-replaced = { $count ->
    [one] A visszavonás a lecserélt fájlt visszateszi a helyére. { $question }
   *[other] A visszavonás { $count } lecserélt fájlt visszatesz a helyére. { $question }
}
undo-failed-title = Hiba a fájlművelet visszavonásakor
redo-failed-title = Hiba a fájlművelet megismétlésekor
# $e is the reason, a sentence without its full stop.
undo-failed = A visszavonás nem sikerült: { $e }.
redo-failed = A megismétlés nem sikerült: { $e }.
# After "Cannot undo: " or "Cannot redo: ". $e is the system's reason: "The drive is full"
undo-list-unsaved = a visszavonási listát nem sikerült menteni: { $e }

copy-holds-off-copying-files = Fájlok másolása
copy-holds-off-moving-files = Fájlok áthelyezése
copy-holds-off-deleting-files = Fájlok törlése
copy-holds-off-emptying-the-recycle-bin = A Lomtár ürítése
copy-holds-off-restoring-files = Fájlok visszaállítása
copy-holds-off-extracting-files = Fájlok kibontása
copy-holds-off-compressing-files = Fájlok tömörítése
copy-holds-off-in-zip = Tömörített mappa módosítása
copy-holds-off-creating-shortcuts = Parancsikonok létrehozása
copy-holds-off-rotating-pictures = Képek forgatása
copy-holds-off-renaming-files = Fájlok átnevezése
copy-holds-off-changing-permissions = Jogosultságok módosítása
copy-holds-off-changing-attributes = Attribútumok módosítása
copy-holds-off-password = { $doing ->
    [remove] Jelszó eltávolítása
    [change] Jelszó módosítása
   *[add] Jelszó hozzáadása
}

shares-connect-answered-that-is-not-a-server-address = Ez nem egy kiszolgáló címe. A cím így kezdődik: smb://, sftp://, ftp:// vagy dav://.

chrome-build-toolbar-back = Vissza
folders = Mappák
chrome-crumb-menu-empty = (Üres)
# In place of the subfolders until they are listed
chrome-crumb-menu-reading = Beolvasás...

removing-poll-removal-error-restoring-file-or-folder = Hiba a fájl vagy mappa visszaállításakor
removing-poll-removal-cannot-restore-name-error = „{ $name }” visszaállítása nem sikerült: { $error }.
restore-through-link-title = Visszaállítás megerősítése
# Before a Restore of items that go back through a link. $name is the only item, $from the folder it
# was in and $to where that is; of several, $from is the link and $to where it leads.
restore-through-link =
    { $count ->
        [one] „{ $name }” eredeti helye: { $from }. Onnan most egy hivatkozás ide vezet: { $to }. Oda állítja vissza?
       *[other] { $count } elem innen vagy egy benne lévő mappából való: { $from }. Ez most hivatkozás, és ide vezet: { $to }. Oda állítja vissza őket?
    }
removing-poll-removal-error-changing-permissions = Hiba a jogosultságok módosításakor
removing-poll-removal-cannot-change-permissions = { $name } jogosultságainak módosítása nem sikerült: { $error }
# A question before the change of who can open everything inside a folder, when it is too large for
# Undo; Yes and No answer it.
removing-no-undo-title = Jogosultságok módosítása
removing-no-undo =
    Túl sok elem van benne ahhoz, hogy ezt később vissza lehessen vonni.

    Így is módosítja, hogy ki nyithatja meg őket?
removing-poll-removal-cannot-empty-the-recycle-bin-error = A Lomtár ürítése nem sikerült: { $error }

new-shortcut-answered-all-files = Minden fájl
new-shortcut-write-shortcut-a-shortcut-cannot-hold-that-name = Ilyen név vagy hely parancsikonban nem tárolható.
new-shortcut-write-shortcut-new-shortcut = Új parancsikon
new-shortcut-write-shortcut-the-shortcut = A parancsikon

bin-props-title-recycle-bin-properties = A Lomtár tulajdonságai

status-panels-objects-selected = { $selected } elem kijelölve
status-details-text-compressed-folder = Tömörített (zip) mappa
status-details-title = Cím: { $title }
status-details-artist = Előadó: { $artist }
status-details-album = Album: { $album }
status-details-track = Szám: { NUMBER($track, useGrouping: "false") }
status-details-length = Hossz: { $length }
status-details-date-taken = Készült: { $when }
status-details-camera = Kamera: { $camera }
status-infotip-lines-dimensions-w-x-h = Képméret: { $w } x { $h }
status-folder-tip-text-folder-is-empty = A mappa üres
status-folder-tip-text-denied = A hozzáférés megtagadva
status-folder-tip-text-folders = Mappák
status-folder-tip-text-files = Fájlok

send-to-send-not-responding-send-to = Küldés
send-to-mail-recipient = E-mail címzettje
send-to-mail-no-xdg-email = A Reprise az xdg-email segítségével küld fájlokat e-mailben, de az nincs telepítve. Telepítse az xdg-utils csomagot, majd próbálja újra.
send-to-mail-no-program = Nincs beállítva levelezőprogram. Válasszon egyet az Alapértelmezett programok oldalon, majd próbálja újra.
send-to-mail-web-browser = Az alapértelmezett levelezőprogram ({ $name }) webböngésző, és nem tud fájlokat csatolni. Válasszon levelezőprogramot az Alapértelmezett programok oldalon, majd próbálja újra.

# The box after a drop from another program (a browser, say) that brought nothing to put in the folder.
drag-brought-nothing-title = Áthúzás
drag-brought-nothing =
    Semmi sem került a mappába. A másik program nem adott át fájlt, képet vagy webcímet.

    Egy kész letöltés másolásához nyissa meg a letöltés mappáját, és onnan húzza át a fájlt.
drag-write-links-cannot-create-name-every-name-is = { $name } létrehozása nem sikerült: minden név foglalt

checksums-start-checksums-cannot-calculate-the-checksums-e = Az ellenőrzőösszegek kiszámítása nem sikerült: { $e }
checksums-take-checksums-cannot-read-the-file-e = A fájl nem olvasható: { $e }

folder-tree-favorites = Kedvencek

favorites-take-favorites-failed-explorer-cannot-save-your-favorites-e =
    Az Intéző nem tudja menteni a kedvenceket.

    { $e }

extracting-to-clipboard = Vágólap
# The balloon once the items copied in a compressed folder are out, while another window was in front.
extracting-copied = { $count } elem másolva
extracting-copied-ready = Beilleszthető, ha előtérbe hozza azt az Intéző-ablakot, amelyből másolt
extracting-not-copied = Nem történt másolás
extracting-not-copied-closed = Bezárult az az Intéző-ablak, amelyből másolt. Nyissa meg a tömörített mappát, és másoljon újra.
# Where a file of a compressed folder is copied to be opened, after "to" in its progress dialog.
extracting-to-open = Ideiglenes fájlok

props-title = Tulajdonságok
props-cannot-show = { $name } tulajdonságai nem jeleníthetők meg: { $e }
props-build-bin-props-general = Általános
props-volume-locked = Titkosított (zárolva)
# The caption of one Properties sheet for several items: the first one's name, maybe cut short.
props-set-caption = { $first }, ...
props-find-target-problem-with-shortcut = Hibás parancsikon
props-apply-props-cannot-change-the-icon-of-name = { $name } ikonjának cseréje nem sikerült: { $e }
props-apply-props-cannot-change-the-picture-of-name = { $name } képének cseréje nem sikerült: { $e }
props-apply-props-no-permission-for-the-picture-of-name = Nincs jogosultsága lecserélni ennek a képét: { $name }
props-apply-props-directory-is-a-link = { $name } nem módosítható: a .directory fájlja hivatkozás.

shares-problem-disconnecting = Nem sikerült bontani a kapcsolatot: { $name }
shares-disconnect-title = Kapcsolat bontása: { $name }
shares-disconnect-busy = „{ $name }” kapcsolatát nem sikerült bontani. Lehet, hogy használatban van. Így is bontja a kapcsolatot? Ami még másolódik rá vagy róla, az félbeszakad.
bin-props-local-disk = Helyi lemez ({ $top })
status-panels-objects = { $objects } elem
# The count while typing in the Search field narrows the folder; Enter searches the subfolders too.
status-narrowed = { $objects } elem ebben a mappában; keresés az almappákban is: Enter
status-objects-free = { $objects } elem (szabad lemezterület: { $free })
# The folder is on a drive that is mounted read-only.
status-objects-read-only = { $objects } elem (írásvédett meghajtó)
# A compressed folder that holds links, which its listing leaves out; Extract All... brings them out.
status-objects-links =
    { $objects } elem ({ $links ->
        [one] { $links } hivatkozás nem látszik, az Összes kibontása azt is kibontja
       *[other] { $links } hivatkozás nem látszik, az Összes kibontása azokat is kibontja
    })
status-bin-original-location = Eredeti hely: { $dir }
status-shortcut-location = Hely: { $dir }
# The title of the box that says it where there is no status bar.
start-menu-added-title = Hozzáadás a Start menühöz
status-details-items-selected = { $count } elem kijelölve
status-in-folder = Mappa: { $dir }
status-infotip-type = Típus: { $kind }
status-infotip-date-modified = Módosítva: { $when }
status-infotip-size = Méret: { $size }
# $partial is "yes" when the folder was too big to count to the end.
status-folder-tip-size =
    { $partial ->
        [yes] Méret: legalább { $size }
       *[no] Méret: { $size }
    }
status-folder-tip-names = { $label }: { $names }
search-caption = Találatok itt: { $place }
# The title of a window opened to search a folder, before a search has run.
search-opened-caption = Keresés itt: { $place }
# The buttons under the folder view's no-match note, which search the whole file system or the home folder for the text.
search-again-computer = Keresés a &számítógépen
search-again-home = Keresés a saját &mappában
# The folder view's note when typing in the Search field leaves none of the folder's own items; Enter searches the subfolders too.
search-no-match-here = Ebben a mappában nincs találat; keresés az almappákban is: Enter.
# The status bar, or Glass's details pane, when a search found more than a window lists; up to about 45 characters.
search-only-first = Csak az első { $objects } találat látszik
# In the same place, when the search was cut off by its time limit; up to about 45 characters.
search-out-of-time = A keresés { $seconds } másodperc után leállt
# The status bar, or Glass's details pane, while Enter's search below the folder runs, and the folder view's note in place of the one above.
search-running = Keresés...
# The folder view's note when Enter's search below the folder finds nothing; the search matches names and the kind, size and date terms, never what files hold.
search-no-results = Egyetlen elem sem felel meg a keresésnek. A keresés a nevet, a fajtát, a méretet és a dátumot nézi, a fájlok tartalmát soha.
# The Search field's terms list: the keys a term starts with. Picking one types its English keyword (kind:, size:, modified:), which a search reads in every language.
search-term-kind = Fajta:
search-term-size = Méret:
search-term-modified = Módosítva:
# The values the terms list offers after Kind:.
search-kind-folder = Mappa
search-kind-document = Dokumentum
search-kind-picture = Kép
search-kind-music = Zene
search-kind-video = Videó
search-kind-program = Program
search-kind-archive = Archívum
# The values the terms list offers after Size:, each with the sizes it holds.
search-size-empty = Üres (0 bájt)
search-size-tiny = Apró (legfeljebb 16 KB)
search-size-small = Kicsi (16 KB és 1 MB között)
search-size-medium = Közepes (1 MB és 128 MB között)
search-size-large = Nagy (128 MB és 1 GB között)
search-size-huge = Óriási (1 GB felett)
# The values the terms list offers after Date modified:.
search-modified-today = Ma
search-modified-yesterday = Tegnap
search-modified-week = Ezen a héten
search-modified-month = Ebben a hónapban
search-modified-year = Ebben az évben
folder-empty = Ez a mappa üres.
folder-only-hidden = Ebben a mappában csak { $count } rejtett elem van.
network-needs-gvfs = A kiszolgálók kereséséhez gvfs kell, de ez nincs telepítve. Telepítse ezt a csomagot: { $package }, majd próbálja újra.
network-needs-smb = Az SMB-kiszolgálók kereséséhez a gvfs SMB-modulja kell, de ez nincs telepítve. Telepítse ezt a csomagot: { $package }, majd próbálja újra.
folder-unreadable = Ez a mappa nem olvasható.
folder-denied = Ez a mappa nem nyitható meg. A hozzáférés megtagadva.
# $why is a sentence with no full stop: "The server nas no longer answers".
folder-silent = { $why }.
# A choice's own row, for several items whose permissions are not the same.
props-choice-differs = Elemenként eltérő
# The size of a folder the user may not open.
props-size-not-known = Nem ismert
props-change-failed = { $name } módosítása nem sikerült: { $e }
# Cancel, or a drive that stopped answering, ended a change of several items, or of a folder and
# everything in it, after $count items.
props-change-cut = A módosítás félbeszakadt. { $count } elem már módosult, és így is marad. A többi változatlan.
props-dialog-title = { $caption } tulajdonságai

## Compressed folders
archive-open-failed-title = Tömörített (zip) mappák
archive-open-failed = { $name } megnyitása nem sikerült: { $why }
zipkey-title = Jelszó szükséges
zipkey-extract = „{ $name }” jelszóval védett. A kibontásához írja be a jelszót.
zipkey-label = &Jelszó:
zipkey-add-title = Jelszó hozzáadása
zipkey-add = Írjon be egy jelszót ehhez: „{ $name }”. A fájljai csak ezzel nyithatók meg és bonthatók ki.
zipkey-confirm-label = Jelszó &megerősítése:
zipkey-mismatch = A két jelszó nem egyezik. Írja be őket újra.
zipkey-remove-title = Jelszó eltávolítása
zipkey-remove = Az eltávolításhoz írja be „{ $name }” jelszavát. Ezután a fájljai jelszó nélkül íródnak újra.
zipkey-change-title = Jelszó módosítása
zipkey-change-old = Írja be „{ $name }” jelenlegi jelszavát.
zipkey-change-new = Írjon be egy új jelszót ehhez: „{ $name }”. A fájljai a régi jelszó helyett ezzel nyithatók meg és bonthatók ki.
zipkey-new-label = Ú&j jelszó:
# The view of a password-protected compressed folder, its button asking for the password again.
zipkey-note = Ez a mappa jelszóval védett.
zipkey-note-button = &Jelszó megadása...
zipkey-another = Egyes fájljaihoz másik jelszó kell.
# most is the longest password bsdtar reads, in bytes.
zipkey-too-long = A jelszó legfeljebb { $most } bájt hosszú lehet.
archive-copy-failed = { $name } megnyitása a tömörített mappából nem sikerült: { $why }
archive-runs = { $name } program, és a programok nem futnak tömörített mappából. Előbb bontsa ki a mappát, majd onnan futtassa.
archive-copy-out-failed = { $name } tartalmának kimásolása nem sikerült: { $why }
# Why Undo keeps no copy of what a Delete takes out of a compressed folder on an encrypted drive. It
# follows "This cannot be undone: Undo could not keep a copy of it, as", or "of them, as".
zip-delete-copy-not-encrypted = a másolat nem lenne titkosítva.

##

props-picture-all-pictures = Minden kép ({ $globs })
# The file picked in Change Icon's Browse... for a shortcut is not a picture.
props-picture-no-icon = { $name } nem használható ikonként, mert nem olyan kép, amely itt megjeleníthető.

## The command bar under Glass, and its Organize menu
commandbar-organize = Rendszerezés
commandbar-open = Megnyitás
commandbar-print = Nyomtatás
commandbar-mount = Csatolás
commandbar-extract-all = Összes fájl kibontása
commandbar-slide-show = Diavetítés
commandbar-play-selection = Kijelöltek lejátszása
commandbar-play-all = Összes lejátszása
commandbar-new-folder = Új mappa
commandbar-properties = Tulajdonságok
commandbar-disconnect = Kapcsolat bontása
commandbar-system-properties = Rendszer tulajdonságai
commandbar-connect-to-server = Kapcsolódás kiszolgálóhoz
commandbar-open-settings = Beállítások megnyitása
commandbar-empty-recycle-bin = A Lomtár ürítése
commandbar-restore-all-items = Összes elem visszaállítása
commandbar-restore-this-item = Elem visszaállítása
commandbar-restore-the-selected-items = Kijelölt elemek visszaállítása
organize-layout = E&lrendezés
organize-menu-bar = &Menüsor
organize-details-pane = &Részletek panel
organize-preview-pane = &Előnézeti panel
organize-navigation-pane = &Navigációs panel
organize-folder-and-search-options = Ma&ppa- és keresési beállítások
organize-close = Be&zárás

## The details pane along the window's foot
details-pane-items = { $count } elem
details-pane-selected = { $count } elem kijelölve
details-pane-date-modified = Módosítva:
details-pane-date-span = { $first } - { $last }
details-pane-size = Méret:
details-pane-space-free = Szabad hely:
# The label before "Read-only", in place of the free space, in a folder on such a drive.
details-pane-drive = Meghajtó:
details-pane-read-only = Írásvédett
details-pane-total-size = Összes hely:
details-pane-original-location = Eredeti hely:
details-pane-date-deleted = Törölve:
details-pane-dimensions = Képméret:
details-pane-title = Cím:
details-pane-artist = Előadó:
details-pane-album = Album:
details-pane-track = Szám:
details-pane-length = Hossz:
details-pane-date-taken = Készült:
details-pane-camera = Kamera:
details-pane-dimensions-value = { NUMBER($w, useGrouping: "false") } x { NUMBER($h, useGrouping: "false") }
details-pane-track-value = { NUMBER($track, useGrouping: "false") }

## The preview pane right of the view
preview-pane-name = Előnézeti panel
preview-pane-select = Az előnézethez jelöljön ki egy fájlt.
preview-pane-none = Nincs elérhető előnézet.
