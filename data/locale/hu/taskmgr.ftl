# Task Manager: the six pages, the Performance panes and their dialogs.

## Window
title = Feladatkezelő
warning-title = Feladatkezelő - Figyelmeztetés
# $list is applications, processes, services or networking: the page whose list the box picks
# for.
select-columns-title =
    { $list ->
        [applications] Oszlopok kiválasztása: Programok
        [services] Oszlopok kiválasztása: Szolgáltatások
        [networking] Oszlopok kiválasztása: Hálózat
       *[processes] Oszlopok kiválasztása: Folyamatok
    }

## Tabs and columns
tab-applications = Programok
tab-processes = Folyamatok
tab-performance = Teljesítmény
tab-services = Szolgáltatások
# What a screen reader calls the devices down Performance's side.
list-devices = Eszközök
column-status = Állapot
task-untitled = Névtelen ablak
program-not-responding = { $name } (nem válaszol)
# A process name and the title of its window: "reprise-notepad: notes.txt - Notepad".
with-window-title = { $name }: { $title }
# A process's name and what it is for: one of the role- messages below, or a word from its command line.
process-role = { $name }: { $role }
role-renderer = megjelenítő
role-extension = bővítmény
role-gpu = GPU-folyamat
role-zygote = zygote
role-crash-reporter = összeomlás-jelentő
role-utility = segédfolyamat
role-network = hálózati szolgáltatás
role-storage = tárolási szolgáltatás
role-audio = hangszolgáltatás
role-video-capture = videofelvételi szolgáltatás
section-background = Háttérben futó programok
section-reprise = Reprise-folyamatok
apps-summary = { $programs } program és { $processes } folyamat fut

## Menus
menu-file = &Fájl
menu-options = &Beállítások
menu-view = &Nézet
menu-new-task = Ú&j feladat (Futtatás...)
menu-all-details = Minden folyamat &részletei
all-details-failed = Nem lehet minden folyamat részleteit megjeleníteni. Ha a Reprise frissült, miközben a Feladatkezelő nyitva volt, zárja be a Feladatkezelőt, és indítsa el újra.
all-details-stopped = A Feladatkezelő már nem tudja minden folyamat részleteit megjeleníteni, mert leállt az a program, amely beolvassa őket. Az újraindításához kattintson a Fájl menü Minden folyamat részletei parancsára.
menu-exit = &Kilépés a Feladatkezelőből
menu-always-on-top = Mindig &felül
menu-refresh = &Frissítés most
menu-update-speed = Frissítési &sebesség
menu-cpu-history = &CPU-előzmények
menu-select-columns = &Oszlopok kiválasztása...
menu-about = A Feladatkezelő &névjegye
title-about = A Feladatkezelő névjegye
speed-high = &Gyors
speed-normal = &Normál
speed-low = &Lassú
speed-paused = &Szünetel
history-one-graph = &Egy grafikon, minden CPU
history-per-cpu = Külön grafikon &CPU-nként

## Page buttons and status bar
end-task = Fel&adat leállítása
switch-to = Á&tváltás
new-task = Ú&j feladat...
all-users = Minden felhasználó f&olyamatai
apps-end-process = Folyamat &leállítása
# The Processes page's rows: the user's own, or every user's once Show processes from all users is ticked.
status-processes =
    { $shown ->
        [own] Saját folyamatok: { $count }
       *[all] Összes folyamat: { $count }
    }
status-cpu = CPU-használat: { $percent }%
status-memory = Memória: { $percent }%

## Applications menu
menu-end-process-tree = Folyamatfa l&eállítása
menu-minimize = &Kis méret
menu-maximize = Teljes &méret
menu-go-to-process = U&grás a folyamatra

## Process menu
menu-show-in-folder = Megjelenítés a &mappában
menu-end-process = Folyamat &leállítása
menu-details = &Részletek...
menu-properties = T&ulajdonságok

## Details sheet
details-title = { $ended ->
        [yes] { $name } ({ NUMBER($pid, useGrouping: "false") }) részletei (befejeződött)
       *[no] { $name } ({ NUMBER($pid, useGrouping: "false") }) részletei
    }
details-tab-general = Általános
details-name = Név:
details-pid = PID:
details-parent-label = Szülőfolyamat:
# The parent process's link: its name and PID.
details-parent = { $name } ({ NUMBER($pid, useGrouping: "false") })
# A parent no longer listed, shown by its PID alone.
details-parent-pid = { NUMBER($pid, useGrouping: "false") }
# A process with no parent: the first process, or one whose parent is outside its namespace.
details-parent-none = Nincs
details-user = Felhasználó:
details-started = Elindítva:
details-run-time = Futásidő:
details-state-label = Állapot:
details-priority = Prioritás:
details-program-file = Programfájl:
details-working-folder = Munkamappa:
details-command-line = Parancssor:
details-unit = Egység:
details-sandbox-label = Elkülönítés:
details-state = { $state ->
        [running] Fut
        [sleeping] Alszik
        [disk] Lemezre vár
        [stopped] Megállítva
        [traced] Hibakereső állította meg
        [zombie] Befejeződött, a szülőjére vár
        [idle] Tétlen
       *[other] Ismeretlen
    }
details-state-ended = Befejeződött
details-priority-value = { $priority } (nice { $nice })
# A value /proc does not show for another user's process.
details-denied = Hozzáférés megtagadva
details-percent = { $percent }%
details-date-time = { $date } { $time }
details-sandbox = { $kind ->
        [flatpak] Flatpak
        [flatpak-app] Flatpak ({ $app })
        [snap] Snap
        [snap-app] Snap ({ $app })
        [container] Konténer
        [namespace] Saját folyamatnévtér
       *[none] Nincs
    }
details-cpu-usage = Használat:
details-user-time = Felhasználói idő:
details-system-time = Kernelidő:
details-resident = Rezidens:
details-private = Saját:
details-proportional = Arányos:
details-shared = Megosztott:
details-swap = Swap:
details-peak = Rezidens csúcsérték:
details-group-activity = Tevékenység
details-faults = Laphibák:
details-faults-value = { NUMBER($minor) } kisebb, { NUMBER($major) } nagyobb
details-disk-read = Lemezolvasás:
details-disk-write = Lemezírás:
# A disk total and its rate now: "1,024 K (12 KB/s)".
details-io-value = { $total } ({ $rate })
details-gpu = GPU:
details-gpu-memory = GPU-memória:
details-oom = OOM-pontszám:
details-tab-threads = Szálak
details-tab-files = Fájlok és hálózat
details-files-cut = A lista nem tartalmaz minden megnyitott fájlt.
details-col-name = Név
details-col-tid = TID
details-col-state = Állapot
details-col-fd = FD
details-col-kind = Típus
details-col-path = Elérési út
# What an open file descriptor refers to; "other" is a kernel object such as an event or timer.
details-fd-kind = { $kind ->
        [file] Fájl
        [folder] Mappa
        [device] Eszköz
        [pipe] Csővezeték
        [socket] Socket
       *[other] Egyéb
    }
# A socket on the Files and network tab: its protocol, local address and port, the address and
# port it is connected to, and its state (a net-state word).
details-socket-tcp = TCP { $local }->{ $remote } ({ $state })
# A TCP socket connected to no peer, such as a listener.
details-socket-tcp-unconnected = TCP { $local } ({ $state })
details-socket-udp = UDP { $local }->{ $remote }
details-socket-udp-unconnected = UDP { $local }
# A socket that is not a TCP or UDP socket Task Manager can list (a local socket, one in another
# network namespace, or one that closed meanwhile), by its inode number.
details-socket-other = Socket { NUMBER($inode, useGrouping: "false") }

## Processes columns
col-name = Folyamat neve
col-pid = PID
col-user = Felhasználó
col-cpu = CPU
col-memory = Memória
col-disk = Lemez
col-disk-read = Olvasás/s
col-disk-write = Írás/s
col-disk-read-total = Összes olvasás
col-disk-write-total = Összes írás
col-gpu = GPU
col-cmdline = Parancssor
col-swap = Swap
col-gpu-memory = GPU-mem.
col-connections = Kapcsolatok
col-tcp-in = TCP be
col-tcp-out = TCP ki
value-unreadable = -

## Select Columns dialog
intro = Jelölje be, mely oszlopok látszanak ezen a lapon.
pick-pid = PID (folyamatazonosító)
pick-cpu = CPU-használat
pick-memory = Memóriahasználat
pick-threads = Szálak száma
pick-disk = Lemezolvasás és -írás
pick-disk-read = Lemezolvasás másodpercenként
pick-disk-write = Lemezírás másodpercenként
pick-gpu = GPU-használat
pick-gpu-memory = GPU-memória
pick-tcp-in = Fogadott TCP-adat másodpercenként
pick-tcp-out = Küldött TCP-adat másodpercenként

## End Process and End Program boxes
end-process-text =
    { $name } (PID: { $pid }) leállításakor elveszhetnek az adatai, és lehet, hogy a rá támaszkodó programok nem működnek tovább.

    Biztosan leállítja ezt a folyamatot?
# $left counts the processes under it of other users, which someone who is no administrator cannot end.
end-tree-text =
    { $under ->
        [0] { $name } (PID: { $pid }) leállításakor elveszhetnek az adatai, és lehet, hogy a rá támaszkodó programok nem működnek tovább.
        [one] { $name } (PID: { $pid }) és az alatta futó folyamat leállításakor elveszhetnek az adataik, és lehet, hogy a rájuk támaszkodó programok nem működnek tovább.
       *[other] { $name } (PID: { $pid }) és az alatta futó { $under } folyamat leállításakor elveszhetnek az adataik, és lehet, hogy a rájuk támaszkodó programok nem működnek tovább.
    }{ $left ->
        [0] {""}
        [one] {" "}Egy másik felhasználó alatta futó folyamata tovább fut.
       *[other] {" "}Más felhasználók alatta futó { $left } folyamata tovább fut.
    }

    Biztosan leállítja { $under ->
        [0] ezt a folyamatot
       *[other] ezeket a folyamatokat
    }?
end-now-title = Program leállítása - { $name }
end-now-asked =
    { $name } nem reagál a leállítási kérésre.

    Az azonnali leállításhoz kattintson a Leállítás most gombra. A nem mentett munka elvész.
end-now-open =
    { $name } nem záródott be.

    Az azonnali leállításhoz kattintson a Leállítás most gombra. A nem mentett munka elvész.
end-now-hung =
    { $name } nem válaszol.

    Az azonnali leállításhoz kattintson a Leállítás most gombra. A nem mentett munka elvész.
end-now = Leállítás m&ost
end-failed = A folyamatot nem sikerült leállítani. Ha a Reprise frissült, miközben a Feladatkezelő nyitva volt, zárja be a Feladatkezelőt, és indítsa el újra.

## Performance device list
device-memory = Memória
device-disk = { $index }. lemez ({ $name })
device-net = { $kind } ({ $name })
device-gpu = { $index }. GPU
device-sensors = Érzékelők
gpu-asleep = Alszik
gpu-no-data = Nincs használati adat
sensors-none = Nincs
net-kind =
    { $kind ->
        [ethernet] Ethernet
        [wifi] Wi-Fi
        [bridge] Híd
        [tunnel] Alagút
       *[other] Hálózat
    }
net-unavailable = Nem érhető el
tile-send = Küldés: { $rate }
tile-receive = Fogadás: { $rate }
# A device row as a screen reader describes it: its model, then its reading.
tile-description = { $detail }, { $figure }
gpu-named = { $driver } GPU

## Performance panes
installed = { $size } beépítve
# The memory installed and its type: "16.0 GB DDR5".
installed-kind = { $size } { $kind }
adapter-heading =
    { $kind ->
        [ethernet] Ethernet-kártya
        [wifi] Wi-Fi-kártya
        [bridge] Híd
        [tunnel] Alagút
       *[other] Hálózati kártya
    }: { $name }
scaled-title = { $title } (skála: { $scale })
gpu-note-asleep = A GPU alszik. A Feladatkezelő nem olvassa le, hogy ne ébressze fel.
gpu-note-no-data = Nincs használati adat.
gpu-note-own-processes = A használat csak a saját folyamatokat tartalmazza.
sensor = Érzékelő
sensor-value = Érték
sensors-asleep = Az eszköz alszik, ezért nincs leolvasva
sensors-heading-none = Ez a számítógép nem közöl érzékelőadatokat.
# The scrolling column of a pane's figures, as a screen reader names it.
figures-column = Adatok
sensors-heading = { $count } érzékelőchip

## Pane figures
# Every process on the system, whoever runs it.
figure-procs = Összes folyamat
figure-programs = Programok
figure-uptime = Üzemidő
figure-cpu-speed = Sebesség
figure-cpu-base = Alapsebesség
figure-sockets = Foglalatok
figure-cores = Magok
figure-logical = Logikai CPU-k
figure-virt = Virtualizáció
figure-guest = Virtuális gép
figure-cpu-temp = Hőmérséklet
figure-cpu-fan = Ventilátor
figure-cpu-watts = Fogyasztás
figure-cpu-driver = Illesztőprogram
figure-cpu-governor = Szabályozó
figure-cpu-epp = Energiapreferencia
figure-l1 = L1 gyorsítótár
figure-l2 = L2 gyorsítótár
figure-l3 = L3 gyorsítótár
figure-mem-used = Használatban
figure-mem-avail = Elérhető
figure-mem-committed = Lefoglalva
figure-mem-cached = Gyorsítótárban
figure-mem-total = Összesen
figure-mem-slots = Használt foglalatok
figure-mem-form = Kialakítás
figure-mem-type = Típus
figure-disk-active = Aktív idő
figure-disk-response = Válaszidő
figure-disk-read = Olvasási sebesség
figure-disk-write = Írási sebesség
figure-disk-size = Kapacitás
figure-disk-formatted = Formázva
figure-disk-system = Rendszerlemez
figure-disk-link = Csatolófelület
figure-disk-serial = Sorozatszám
figure-disk-wwn = WWN
figure-disk-read-total = Olvasva
figure-disk-written = Írva
figure-net-down = Fogadás
figure-net-up = Küldés
figure-net-name = Interfész
figure-net-status = Állapot
figure-net-speed = Kapcsolat sebessége
figure-net-mac = MAC-cím
figure-net-v4 = IPv4-cím
figure-net-v6 = IPv6-cím
figure-net-rx = Fogadva
figure-net-tx = Elküldve
figure-gpu-busy = Használat
figure-gpu-core = Magórajel
figure-gpu-mem-clock = Memóriaórajel
figure-gpu-video = Videomotor
figure-vram-dedicated = Dedikált
figure-vram-shared = Megosztott
figure-gpu-bus = Buszcím
figure-gpu-link = PCIe-kapcsolat

## Performance units
unit-ghz = { NUMBER($ghz, minimumFractionDigits: 2, maximumFractionDigits: 2, useGrouping: "false") } GHz
unit-mhz = { NUMBER($mhz, useGrouping: "false") } MHz
unit-gbps = { NUMBER($gbps, maximumFractionDigits: 1, useGrouping: "false") } Gb/s
unit-mbps = { NUMBER($mbps, useGrouping: "false") } Mb/s
unit-mts = { NUMBER($mts, useGrouping: "false") } MT/s
unit-ms = { NUMBER($ms, minimumFractionDigits: 1, maximumFractionDigits: 1, useGrouping: "false") } ms
# A size in binary units: "512 MB", "1.5 GB". $places is "tenths" below 100 of a unit above
# bytes, else "whole"; $unit is b, kb, mb, gb or tb.
bytes =
    { $places ->
        [tenths] { NUMBER($n, minimumFractionDigits: 1, maximumFractionDigits: 1, useGrouping: "false") }
       *[whole] { NUMBER($n, maximumFractionDigits: 0, useGrouping: "false") }
    } { $unit ->
        [kb] KB
        [mb] MB
        [gb] GB
        [tb] TB
       *[b] B
    }
percent = { NUMBER($n, maximumFractionDigits: 0, useGrouping: "false") }%
# A process's memory in KB: "3,892 K".
size-kb = { NUMBER($kb) } K
# A process's disk rate: "2,048 KB/s".
rate-kbs = { NUMBER($kb) } KB/s
# A count of processes, threads or cores: "1,204".
count = { NUMBER($n) }
# A CPU or GPU meter's reading.
meter-percent = { NUMBER($n, maximumFractionDigits: 0, useGrouping: "false") }%
celsius = { NUMBER($n, maximumFractionDigits: 0, useGrouping: "false") } °C
# The Memory row of the device list: "826 MB (21%)".
memory-figure = { $used } ({ $percent })
sensor-celsius = { NUMBER($n, minimumFractionDigits: 1, maximumFractionDigits: 1, useGrouping: "false") } °C
sensor-rpm = { NUMBER($n, maximumFractionDigits: 0) } ford./perc
sensor-volts = { NUMBER($n, minimumFractionDigits: 2, maximumFractionDigits: 2, useGrouping: "false") } V
sensor-watts = { NUMBER($n, minimumFractionDigits: 1, maximumFractionDigits: 1, useGrouping: "false") } W
sensor-amps = { NUMBER($n, minimumFractionDigits: 2, maximumFractionDigits: 2, useGrouping: "false") } A
# Days, then hours, minutes and seconds as two digits each: "3:04:05:06".
uptime = { NUMBER($days, useGrouping: "false") }:{ $hours }:{ $minutes }:{ $seconds }

## Figure values
value-yes = Igen
value-no = Nem
# Memory in use beside memory in all, or slots holding a module beside slots in all.
used-of-total = { $used } / { $total }
disk-nvme = NVMe
disk-ssd = SSD
disk-hdd = HDD
disk-removable = Cserélhető
disk-sd = SD-kártya
disk-emmc = eMMC
net-connected = Kapcsolódva
net-disconnected = Nincs kapcsolódva
# A GPU's or disk's PCIe link: its generation, a version number written "4.0" (a local decimal
# separator is fine), and its lanes: "PCIe 4.0 x16".
pcie-link = PCIe { NUMBER($generation, minimumFractionDigits: 1) } x{ $width }
# A disk's PCIe link below the most the drive supports: "PCIe 3.0 x2 (supports 4.0 x4)".
disk-link-pcie-below = PCIe { NUMBER($generation, minimumFractionDigits: 1) } x{ $width } (támogatott: { NUMBER($max_generation, minimumFractionDigits: 1) } x{ $max_width })
# A SATA port's rate or a USB device's speed: "SATA 6 Gb/s", "USB 480 Mb/s".
disk-link-sata = SATA { $speed }
disk-link-usb = USB { $speed }
# Under a disk's link, when its PCIe link trained to fewer lanes than both ends support.
disk-link-lanes = x{ $now } módban működik x{ $of } helyett
# Under a disk's link, when its slot supports less than the drive.
disk-link-slot = A foglalat korlátozza: PCIe { NUMBER($generation, minimumFractionDigits: 1) } x{ $width } (a meghajtó ezt támogatja: { NUMBER($drive_generation, minimumFractionDigits: 1) } x{ $drive_width })
# Under a disk's link, when a USB 3 drive runs at USB 2 speed.
disk-link-usb2 = USB 3-as meghajtó USB 2-es porton vagy kábelen
part-not-mounted = Nincs csatolva
# A partition's first line as a screen reader reads it: its device and file system.
part-access-name = { $name } { $fs }
part-access-usage = { $used } / { $total } használatban ({ $share })
# An unmounted partition's size as a screen reader reads it.
part-access-size = { $total }

## Pane meters and graphs
graph-cpu-history = CPU-használat előzményei
graph-mem-history = Memóriahasználat előzményei
graph-disk-active-history = Aktív idő
graph-disk-read-history = Olvasás
graph-disk-write-history = Írás
graph-gpu-history = GPU-használat előzményei
graph-vram-history = Videomemória előzményei

## Pane groups
group-totals = Összesítés
group-processor = Processzor
group-cpu-power = Energia és szabályozás
group-cache = Gyorsítótár
group-physical = Fizikai memória
group-modules = Modulok
group-disk-totals = Rendszerindítás óta
group-partitions = Partíciók
group-throughput = Átviteli sebesség
group-net-totals = Kapcsolódás óta
group-net-adapter = Hálózati kártya
group-vram = Videomemória
group-gpu-device = Eszköz

## Services page
col-svc-description = Leírás
col-svc-startup = Indítás
col-svc-group = Csoport
svc-running = Fut
svc-finished = Befejeződött
svc-starting = Indul
svc-stopping = Leáll
svc-stopped = Leállítva
svc-failed = Hibás
# Shown in the empty list.
services-unread = A szolgáltatásokat nem sikerült beolvasni. Az újrapróbáláshoz nyomja meg az F5 billentyűt.
startup-automatic = Automatikus
startup-manual = Kézi
startup-disabled = Letiltva
startup-on-demand = Igény szerint
group-user = Saját
group-system = Rendszer
system-services = &Rendszerszolgáltatások is
svc-filter = &Szűrő:
svc-failed-only = Csak a &hibásak

## Service menu
menu-start = &Indítás
menu-stop = &Leállítás
menu-restart = Ú&jraindítás
menu-start-at-login = Indítás &bejelentkezéskor
menu-open-log = Napló &megnyitása

## Stop box and failures
stop-text =
    { $name } leállításakor a rá épülő szolgáltatások is leállnak, és lehet, hogy az ezt használó programok nem működnek tovább.

    Biztosan leállítja ezt a szolgáltatást?
start-failed =
    { $name } elindítása nem sikerült.

    { $why }
stop-failed =
    { $name } leállítása nem sikerült.

    { $why }
restart-failed =
    { $name } újraindítása nem sikerült.

    { $why }
enable-failed =
    { $name } indítását bejelentkezéskor nem sikerült bekapcsolni.

    { $why }
disable-failed =
    { $name } indítását bejelentkezéskor nem sikerült kikapcsolni.

    { $why }
disable-unchanged =
    { $name } indítását bejelentkezéskor nem sikerült kikapcsolni.

    A számítógép minden felhasználójánál elindul bejelentkezéskor. Ezt nem a saját beállításai szabályozzák, ezért itt nem kapcsolható ki.
enable-unchanged =
    { $name } indítását bejelentkezéskor nem sikerült bekapcsolni.

    A systemd semmit sem változtatott rajta.
job-not-sent = Ezt a szolgáltatást a Feladatkezelő nem tudja módosítani.

## Service log
log-title = { $name } naplója
log-refresh = &Frissítés
log-reading = Napló beolvasása...
log-none = A naplóban nincs megtekinthető sor erről a szolgáltatásról.
# journalctl's own words may follow in a paragraph of their own.
log-unread = A naplót nem sikerült beolvasni.

## Users page
tab-users = Felhasználók
col-user-login = Felhasználó
col-user-full-name = Teljes név
col-session-id = ID
col-session-client = Munkamenet
# Shown in the empty list.
sessions-unread = A munkameneteket nem sikerült beolvasni. Az újrapróbáláshoz nyomja meg az F5 billentyűt.
user-status =
    { $status ->
        [active] Aktív
        [locked] Zárolva
       *[disconnected] Lecsatlakozva
    }
# Where a session is used from: the computer's own screen (on virtual terminal $vt), or a remote client at $host.
user-session =
    { $kind ->
        [vt] Konzol (VT { $vt })
        [rdp] Távoli asztal
        [rdp-from] Távoli asztal innen: { $host }
        [remote] Távoli
        [remote-from] Távoli, innen: { $host }
       *[console] Konzol
    }
users-disconnect = &Lecsatlakoztatás
users-log-off = &Kijelentkeztetés
log-off-own-text =
    A Reprise előbb megkéri a programokat, hogy záródjanak be, így a munkáját még mentheti.

    Biztosan kijelentkezik?
# $whose is "mine" for another session of the user running Task Manager (session $session, over ssh for one), "theirs" for another user's.
log-off-text =
    { $whose ->
        [mine]
            Ez a saját munkamenete ({ $session }). A kijelentkezéskor leállnak a programjai, és minden elvész, ami nincs mentve bennük.

            Biztosan kijelentkezik ebből a munkamenetből?
       *[theirs]
            { $user } kijelentkeztetésekor leállnak a programjai, és minden elvész, ami nincs mentve bennük.

            Biztosan kijelentkezteti ezt a felhasználót?
    }
log-off-failed =
    { $user } kijelentkeztetése nem sikerült.

    { $why }
disconnect-failed =
    { $user } lecsatlakoztatása nem sikerült.

    { $why }
# Why the session Task Manager runs in was not logged off ($verb "log-off") or disconnected.
own-session-refused =
    { $verb ->
        [log-off] A képernyő zárolva van.
       *[disconnect] A képernyő zárolva van, vagy nincs bejelentkezési képernyő, amelyre át lehetne váltani.
    }
own-session-no-answer = A Reprise nem válaszol. Várjon egy kicsit, majd próbálja újra.

## Networking page
tab-networking = Hálózat
col-net-process = Folyamat
col-net-protocol = Protokoll
col-net-local = Helyi cím
col-net-remote = Távoli cím
col-net-remote-host = Távoli számítógép
col-net-sent-rate = Küldés/s
col-net-received-rate = Fogadás/s
col-net-rtt = Oda-vissza
col-net-retransmits = Újraküldések
col-net-send-queue = Küldési sor
col-net-receive-queue = Fogadási sor
# A connection's smoothed round-trip time.
net-rtt = { NUMBER($ms, minimumFractionDigits: 1, maximumFractionDigits: 1) } ms
net-unknown-process = Ismeretlen
# The group heading of closed connections (TIME_WAIT) no process holds any more.
net-no-process = Nincs folyamat
net-group = { $name } (PID: { NUMBER($pid, useGrouping: "false") })
net-protocol = { $protocol ->
        [tcp] TCP
       *[udp] UDP
    }
net-state = { $state ->
        [established] Kapcsolódva
        [syn-sent] Kapcsolódás
        [syn-received] Elfogadás
        [fin-wait] Lezárás
        [time-wait] Várakozás
        [closed] Lezárva
        [close-wait] Lezárásra vár
        [last-ack] Utolsó nyugta
        [listening] Figyel
        [closing] Lezárás
       *[other] Egyéb
    }
net-hide-listening = Figyelő portok &elrejtése
net-hide-loopback = &Loopback elrejtése
net-group-by-process = &Csoportosítás folyamatonként
