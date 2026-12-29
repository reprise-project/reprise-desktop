# Disk Usage. An & marks the next letter as the access key.

name = Lemezhasználat

# The spoken name of the list of the folder's entries.
list = Tartalom

## The column headers
column-name = Név
column-size = Méret
column-share = Arány
column-files = Fájlok

## The buttons
back = < &Vissza
up = &Fel
browse = &Tallózás...
refresh = F&rissítés
explore = Megnyitás az Inté&zőben
cleanup = Ta&karítás...
# Back on the command bar, which draws no arrow before it.
commandbar-back = &Vissza

## An entry's shortcut menu
menu-open = &Megnyitás
menu-trash = Áthelyezés a &Lomtárba

## The list and the status line
# The Size cell of a folder that is another drive's mount point.
another-drive = Másik meghajtó
# The Size cell of a folder that cannot be read.
cannot-be-read = Nem olvasható
# The Size cell of a folder holding one that cannot be read.
size-at-least = Legalább { $size }
# $size is a file size such as "4.0 KB".
status-sized = { $count } fájl, { $size }
status-counting = Számolás... Eddig { $count } fájl, { $size }
# $size and $count are for the folders that could be read.
status-at-least = Legalább { $count } fájl, { $size }. { $missed } mappa nem olvasható.
# The line under the status: the disk the folder is on. $free and $total are sizes such as "4.0 KB".
disk-space = Szabad hely ezen a lemezen: { $free } / { $total }
unreadable = A mappa nem olvasható.

## Browse...'s folder dialog
title-browse = Mappa tallózása

## Clean Up
cleanup-title = Takarítás
cleanup-intro = A Takarítás a nélkülözhető fájlokat távolítja el. Jelölje be, mi törölhető.
cleanup-files = &Eltávolítandó fájlok:
# The parts, each a row in the list.
cleanup-recycle-bin = Lomtár
cleanup-thumbnails = Miniatűrök
cleanup-caches = Programok gyorsítótárai
# A row under Program caches. $name is the name of a program's folder in the cache folder, such as
# "mozilla".
cleanup-cache = Gyorsítótár: { $name }
# The last row: the caches too small for a row of their own.
cleanup-cache-others = Egyéb gyorsítótárak
cleanup-flatpak = Nem használt Flatpak-futtatókörnyezetek
cleanup-packages = Letöltött csomagok
cleanup-journals = Régi rendszernaplók
# A part's size while it is still being counted.
cleanup-counting = Számolás...
# $size is a file size such as "4.0 KB".
cleanup-total = Eltávolítandó összesen: { $size }
cleanup-description = Leírás
cleanup-about-recycle-bin = A törölt fájlok a Lomtárban várakoznak. Az ürítése véglegesen törli őket, minden meghajtón.
cleanup-about-thumbnails = A fájlok kis képei, amelyek a mappákban látszanak. Ha szükség van rájuk, a mappák újra elkészítik őket.
cleanup-about-caches = Fájlok, amelyek gyorsítják a programok indulását és betöltését. A legtöbbet a programok újra elkészítik. A visszavonáshoz őrzött másolatok, valamint az archívumból megnyitott és a Bluetooth-kapcsolaton fogadott fájlok megmaradnak.
cleanup-about-flatpak = Futtatókörnyezetek, amelyeket egyetlen telepített Flatpak-program sem használ. A Flatpak dönti el, melyek ezek, és maga távolítja el őket.
cleanup-about-packages-pacman = A korábbi telepítésekből és frissítésekből megőrzött csomagok. Mindegyiknek a két legújabb verziója megmarad, hogy vissza lehessen térni rájuk. Rendszergazdai jogosultság kell hozzá.
cleanup-about-packages-apt = Az apt által a telepítéshez letöltött csomagok és az összes csomag jegyzéke. Az apt újra letölti őket, ha szükség van rájuk. Rendszergazdai jogosultság kell hozzá.
cleanup-about-packages-held = Egy frissítés az újraindításkor települ, és szüksége van ezekre a csomagokra. A telepítése után törölhetők.
cleanup-about-journals = A { $days } napnál régebben kezdett rendszernaplófájlok. Az újabbak megmaradnak. Rendszergazdai jogosultság kell hozzá.
cleanup-confirm = Véglegesen törli ezeket a fájlokat?
# A line of the confirm box. $part is a part's name, $size its size.
cleanup-confirm-row = { $part }: { $size }
# A line of the confirm box for a part that empties a folder. $folder is the folder's path.
cleanup-confirm-folder-row = { $part } ({ $folder }): { $size }
# A line under Program caches' line, one per cache. $name is the name of a program's folder
# in the cache folder, quoted so that none reads as the line of the caches together.
cleanup-confirm-cache = - „{ $name }”: { $size }
cleanup-confirm-cache-others = - Egyéb gyorsítótárak: { $size }
# A line under the Flatpak part's line, one per runtime Flatpak would remove. $runtime is its
# id, arch and branch, such as "org.gnome.Platform/x86_64/47".
cleanup-confirm-runtime = - { $runtime } ({ $installation ->
        [system] rendszerszintű telepítés
       *[user] saját telepítés
    })
# Lines under the Downloaded packages and Old system logs lines, saying which files go.
cleanup-confirm-packages-pacman = - minden csomagból az összes verzió, a két legújabb kivételével
cleanup-confirm-packages-apt = - az apt által letöltött összes csomag és az összes csomag jegyzéke
cleanup-confirm-journals = - a { $days } napnál régebben kezdett naplófájlok
# The status line while Clean Up removes what was confirmed.
cleanup-removing = Fájlok eltávolítása...
# The box after a removal. $size is a file size such as "4.0 KB".
cleanup-freed = A Takarítás { $size } helyet szabadított fel.
cleanup-failed = Néhány fájlt nem sikerült eltávolítani.
# $reason is the system's error message.
cleanup-failed-row = { $part }: { $reason }
# A $reason: the packages are those of an update that installs at the next restart.
cleanup-held = egy újraindításra váró frissítésnek szüksége van rájuk
# A $reason: the password prompt was cancelled or refused.
cleanup-not-allowed = rendszergazda nem engedélyezte
