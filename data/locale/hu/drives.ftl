# Drives: the Safely Remove Hardware icon and its balloons.

# The tray icon's tooltip and the program's title.
tip = Hardver biztonságos eltávolítása
# A volume or drive with no name of its own.
removable-disk = Cserélhető lemez

## The Safely Remove Hardware menu
safely-remove = Biztonságos eltávolítás: { $device }
# $drive is a drive's name or a disk image's file name; $volumes are its mounted volumes, comma separated.
safely-remove-drive = Biztonságos eltávolítás: { $drive } - { $volumes }
# The greyed row of a drive or device while it is being removed.
removing = Eltávolítás: { $device }...
nothing-to-remove = Nincs eltávolítható meghajtó vagy eszköz

## A new drive
# A volume without a label: its size, such as "7.45 GB", and its drive's name.
arrival-name = { $size } { $drive }
new-drive = Új meghajtó: { $name }
locked-body = Ez a meghajtó zárolva van. A rajta lévő fájlok használatához oldja fel.
unlock-and-open = Feloldás és megnyitás
unlock = Feloldás
new-drive-body = A rajta lévő fájlok használatához nyissa meg.
open = Megnyitás
mount = Csatolás
mounted-body = Csatolva itt: { $path }. A megnyitásához kattintson ide.
# Under the title "Could not mount BACKUP": an NTFS drive that Explorer can still open read-only.
opens-read-only = A meghajtót valószínűleg kiadás nélkül húzták ki. A Számítógép ablakból írásvédetten megnyitható, és a fájljai lemásolhatók.

## A new phone or camera
new-device = Új eszköz: { $name }
open-device-body = A megnyitásához kattintson ide.
open-problem-failed = A Reprise nem tudta megnyitni: „{ $disk }”

## Removing a drive
eject-failed = Nem sikerült kiadni: { $disk }
busy-body = „{ $volumes }” eltávolítása nem sikerült. Lehet, hogy használatban van. Zárja be az összes programot és ablakot, amely használja, majd próbálja újra. Ha így is eltávolítja, félbeszakad, ami még másolódik rá vagy róla.
remove-anyway = Eltávolítás így is
# Why a phone or camera did not eject or open; $disk is its name.
device-problem-no-answer = „{ $disk }” nem válaszolt.
eject-problem-failed = A Reprise nem tudta kiadni: „{ $disk }”
# $detail is the file system's own error text
device-problem-other = „{ $disk }” hibát jelzett ({ $detail }).

## Low disk space
low-space-title = Kevés a szabad hely
# $free and $total are sizes such as "812 MB".
low-space-body = A lemezen ({ $mount }) már csak { $free } szabad (összesen { $total }).
low-space-open = Megnyitás
low-space-clean-up = Takarítás...
empty-bin = A Lomtár ürítése

## Thunderbolt devices
authorize-title = Engedélyezi ezt az eszközt: { $device }?
authorize-body = Ez a Thunderbolt-eszköz addig nem működik, amíg nem engedélyezi, utána viszont hozzáfér a számítógép memóriájához. Csak akkor engedélyezze, ha megbízik benne.
authorize-once = Engedélyezés egyszer
authorize-always = Engedélyezés mindig
authorize-ignore = Mellőzés
authorize-failed = Nem sikerült engedélyezni: { $device }
change-not-started = A Reprise nem tudta elindítani a módosítást: { $error }
