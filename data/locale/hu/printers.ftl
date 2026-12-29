# Printers: the folder, the printer properties and the Add Printer wizard.

## Printers folder: context menu
folder-open = &Megnyitás
folder-set-default = Beállítás &alapértelmezettként
folder-resume = Nyomtatás &folytatása
folder-pause = Nyomtatás &szüneteltetése
folder-cancel-all = Összes dokumentum v&isszavonása
folder-sharing = Me&gosztás...
folder-delete = &Törlés
folder-rename = Át&nevezés
folder-properties = T&ulajdonságok
folder-add-printer = &Nyomtató hozzáadása
folder-refresh = &Frissítés

## Printers folder: task pane
folder-task-open = Nyomtatási sor megtekintése
folder-task-set-default = Beállítás alapértelmezettként
folder-task-resume = Nyomtatás folytatása
folder-task-pause = Nyomtatás szüneteltetése
folder-task-cancel-all = Összes dokumentum visszavonása
folder-task-share = Nyomtató megosztása
folder-task-rename = Nyomtató átnevezése
folder-task-delete = Nyomtató törlése
folder-task-properties = Nyomtató tulajdonságai
folder-task-add = Nyomtató hozzáadása
folder-tasks = Nyomtatóműveletek
folder-details = Részletek

## Printers folder: details
folder-reading = Nyomtatók listájának beolvasása...
folder-cups-not-running = A nyomtatási szolgáltatás (CUPS) nem fut
folder-cups-install = A nyomtatók kezeléséhez telepítse a cups csomagot, és engedélyezze a cups.socket egységet.
folder-default-printer = Alapértelmezett nyomtató
folder-detail-status = Állapot: { $status }
folder-detail-documents = Dokumentumok: { $count }
folder-detail-model = Modell: { $model }
folder-detail-location = Hely: { $location }
folder-printers = Nyomtatók
folder-no-printers = Még nincs nyomtató. A nyomtatáshoz adjon hozzá egyet.
folder-system-folder = Rendszermappa
folder-group-scanners = Lapolvasók
folder-task-scanner-properties = Lapolvasó tulajdonságai
folder-scanner-maker = Gyártó: { $value }
folder-scanner-model = Modell: { $value }
folder-scanner-kind = Típus: { $value }
folder-scanner-device = Eszköz: { $value }
# The title of a printer's or a scanner's Properties.
properties-title = { $name } tulajdonságai

## Printers folder under Glass: the command bar, then the details pane's facts
folder-cmd-organize = &Rendszerezés
folder-cmd-add = Nyomtató &hozzáadása
folder-cmd-open = Nyomtatási &sor megtekintése
folder-cmd-default = Beállítás &alapértelmezettként
folder-cmd-pause = Nyomtatás szünete&ltetése
folder-cmd-resume = Nyomtatás &folytatása
folder-cmd-cancel-all = Összes dokumentum &visszavonása
folder-cmd-share = &Megosztás
folder-fact-status = Állapot:
folder-fact-documents = Dokumentumok:
folder-fact-model = Modell:
folder-fact-location = Hely:
folder-fact-maker = Gyártó:
folder-fact-device = Eszköz:
# count is how many printers and scanners the list shows.
folder-items = { $count } elem

## Printers folder: rename and columns
folder-name-too-long = A nyomtató neve legfeljebb 127 karakter hosszú lehet.
folder-name-hyphen = A nyomtató neve nem kezdődhet kötőjellel.
folder-name-characters = A nyomtató nevében ezek a karakterek nem szerepelhetnek: / \ # ? ' " @
folder-column-name = Név
folder-column-documents = Dokumentumok
folder-column-status = Állapot
folder-column-comments = Megjegyzés
folder-column-location = Hely
folder-column-model = Modell

## Printer properties
props-tab-general = Általános
props-tab-sharing = Megosztás
props-tab-ports = Portok
props-tab-device = Eszközbeállítások
# What a screen reader calls the printer's name field beside its icon.
props-name = Nyomtató neve
props-reading-features = A nyomtató jellemzőinek beolvasása...
props-yes = Igen
props-no = Nem
props-feature-color = Színes: { $value }
props-feature-duplex = Kétoldalas: { $value }
props-feature-paper = Papír: { $size }
props-not-accepting = Nem fogad dokumentumokat
props-conn-ipp = Hálózati nyomtató (IPP)
props-conn-dnssd = Hálózati nyomtató (a hálózaton található)
props-conn-socket = Hálózati nyomtató (nyers TCP/IP)
props-conn-lpd = Hálózati nyomtató (LPD)
props-conn-smb = Megosztott nyomtató egy másik számítógépen (SMB)
props-conn-usb = USB-nyomtató
props-conn-parallel = Nyomtató a párhuzamos porton
props-conn-serial = Nyomtató a soros porton
props-conn-pdf = PDF-fájlba nyomtat
props-conn-file = Fájlba nyomtat
props-conn-implicit = Másik számítógép által megosztott nyomtató
props-conn-other = Egyéb
props-location = &Hely:
props-comment = &Megjegyzés:
props-features = Jellemzők
props-test-page = &Tesztoldal nyomtatása
props-sharing-about = Ez a nyomtató megosztható a hálózat többi számítógépével.
props-no-share = &Nincs megosztva
props-share = &Megosztva
props-sharing-note = Más számítógépek csak akkor látják a megosztott nyomtatót, ha a CUPS megosztja a nyomtatókat (cupsctl --share-printers).
props-ports-about = A dokumentumok az itt megadott címen lévő nyomtatóra kerülnek.
props-uri = &Cím (URI):
props-uri-needed = Írja be a nyomtató címét szóközök nélkül, például így: ipp://printer.local/ipp/print
props-connection = Kapcsolat:
props-examples-title = Példák:
props-reading-settings = A nyomtató beállításainak beolvasása...
props-device-about = A dokumentumok ezekkel a beállításokkal nyomtatódnak ki, hacsak nem kérnek mást.
props-not-offered = Ezen a nyomtatón nem érhető el
props-settings-unreadable = A beállításokat nem sikerült beolvasni. { $why }

## Add Printer wizard
wizard-searching = Nyomtatók keresése...
wizard-not-running = A CUPS nem fut. Telepítse a cups csomagot, és engedélyezze a cups.socket egységet.
wizard-search-asks = A nyomtatók kereséséhez kattintson az Új keresés gombra.
wizard-found-network =
    { $count ->
        [0] Nem található nyomtató a hálózaton.
       *[other] { $count } nyomtató található a hálózaton.
    }
wizard-found-local =
    { $count ->
        [0] Nem található nyomtató.
       *[other] { $count } nyomtató található.
    }
wizard-found-radio = A számítógép által &megtalált nyomtató:
wizard-search-again = Új &keresés
wizard-typed-radio = A nyomtató nincs a listában. A &címe:
wizard-address-hint = Számítógépnév, IP-cím vagy URI (socket://host:9100)
# What a screen reader calls the list under the first choice and the field under the second.
wizard-found-list = Megtalált nyomtatók
wizard-address = Nyomtató címe
# What a screen reader calls the driver list on the driver page.
wizard-driver-list = Illesztőprogramok
wizard-choose-title = Nyomtató kiválasztása
wizard-choose-subtitle = Válasszon egy megtalált nyomtatót, vagy írja be a címét.
wizard-driver-file = Illesztőprogram-fájl: { $file }
wizard-reading-drivers = Illesztőprogramok listájának beolvasása...
wizard-no-driver = Nincs a keresésnek megfelelő illesztőprogram.
wizard-search = Ke&resés:
wizard-have-disk = &Saját lemez...
wizard-driver-title = Nyomtatószoftver telepítése
wizard-driver-subtitle = Válassza ki a nyomtató gyártóját és modelljét, vagy egy illesztőprogram-fájlt.
wizard-name = Nyomtató &neve:
wizard-name-hint = A névben a szóközök helyére aláhúzásjel kerül.
wizard-default = Beállítás &alapértelmezett nyomtatóként
wizard-test-page = Tesztoldal n&yomtatása
wizard-name-title = Nyomtató elnevezése
wizard-name-subtitle = Nyomtatáskor a programok ezt a nevet mutatják.
wizard-adding = Nyomtató hozzáadása...
wizard-denied-title = Rendszergazda szükséges
wizard-denied-subtitle = Ehhez a számítógéphez csak rendszergazda adhat hozzá nyomtatót.

## CUPS errors
cups-denied = Nincs jogosultsága a nyomtatók módosításához. Ezt csak rendszergazda teheti meg.
cups-print-denied = Nincs jogosultsága nyomtatni ezen a nyomtatón. Erről egy rendszergazda dönt.
cups-job-denied = Nincs jogosultsága módosítani ezt a dokumentumot. Ezt csak az teheti meg, aki kinyomtatta, vagy egy rendszergazda.
cups-needs-helper = { $denied } Kérjen meg egy rendszergazdát, hogy végezze el a módosítást.
cups-not-authorized = Semmi sem változott: ehhez rendszergazdai jelszó kell.
cups-add-unfinished =
    { $dismissed ->
        [yes] { $name } felkerült a nyomtatók közé, de a jelszókérés még a beállítása előtt bezárult, ezért lehet, hogy meg van osztva, szünetel, vagy nem fogad dokumentumokat.
       *[no] { $name } felkerült a nyomtatók közé, de lehet, hogy meg van osztva, szünetel, vagy nem fogad dokumentumokat: { $why }
    }
cups-add-skipped =
    { $skipped ->
        [default] { $unfinished } Nem ez lett az alapértelmezett nyomtató.
        [test] { $unfinished } A tesztoldal nyomtatása elmaradt.
       *[both] { $unfinished } Nem ez lett az alapértelmezett nyomtató, és a tesztoldal nyomtatása elmaradt.
    }
# The print server is another computer.
cups-password-elsewhere = Ez a cím felhasználónevet vagy jelszót tartalmaz, amely titkosítás nélkül jutna el a nyomtatókiszolgálóhoz. Hagyja ki a címből, vagy azon a számítógépen állítsa be a címet.
cups-server-moved = Időközben megváltozott a beállított nyomtatókiszolgáló, ezért nem történt semmi. A listában már az új kiszolgáló nyomtatói láthatók.
cups-refused-status = A CUPS elutasította a kérést (állapotkód: 0x{ $code }).
cups-test-page-unreadable = A tesztoldalt nem sikerült beolvasni ({ $path }: { $why }).
# The test page's name in the print queue.
test-page-job = Tesztoldal
cups-no-home = Nincs saját mappa, amelybe a beállítás kerülhetne.
cups-default-not-saved = Az alapértelmezett nyomtatót nem sikerült menteni: { $why }.
cups-file-unreadable = { $path } beolvasása nem sikerült: { $why }.
cups-file-name-not-utf8 = A cups-pk-helper nem tudja megnyitni ezt a fájlt, mert a neve nem UTF-8 kódolású: { $path }. Nevezze át a fájlt, majd próbálja újra.
cups-case-clash = { $new } és { $old } csak a kis- és nagybetűkben különbözik, ez pedig a nyomtatók nevében nem számít.
cups-name-taken = Már van ilyen nevű nyomtató: { $name }
# $why: why the rename stopped, a sentence.
cups-rename-undo-failed = { $why } { $new } eltávolítása nem sikerült, és lehet, hogy { $old } nem fogad új dokumentumokat. Ellenőrizze mindkettőt a Nyomtatók mappában.
cups-rename-busy = { $old } akkor nevezhető át, ha már nem vár rá és nem is nyomtatódik rajta dokumentum.
cups-rename-kept = { $old } akkor nevezhető át, ha a rajta elakadt dokumentumokat újraindították vagy visszavonták.
cups-gone = { $old } már nincs meg.
cups-rename-default-failed = { $old } új neve { $new }, de nem sikerült alapértelmezett nyomtatóvá tenni.

## Printer and job states, device kinds, setting choices
printer-ready = Kész
printer-printing = Nyomtat
printer-printing-message = Nyomtat: { $message }
printer-paused = Szünetel
printer-error-with = Hiba: { $reason }
printer-error = Hiba
job-waiting = Várakozik
job-paused = Szünetel
job-printing = Nyomtatás
job-stopped = Leállítva
job-deleting = Törlés
job-error = Hiba
job-printed = Kinyomtatva
device-network-driverless = hálózati, nem kell illesztőprogram
device-network = hálózati
device-local = ehhez a számítógéphez csatlakozik
device-local-serial = ehhez a számítógéphez csatlakozik, sorozatszám: { $serial }
device-label = { $name } ({ $how })

## Print queue
queue-untitled = Névtelen
queue-menu-printer = &Nyomtató
queue-menu-document = &Dokumentum
queue-pause = &Szüneteltetés
queue-resume = &Folytatás
queue-restart = Ú&jraindítás
queue-cancel = &Visszavonás
queue-column-document = Dokumentum neve
queue-column-owner = Tulajdonos
queue-column-pages = Oldalak
queue-column-size = Méret
queue-column-submitted = Elküldve
queue-status = { $count } dokumentum a sorban
queue-close = &Bezárás

##

tray-could-not-print = { $name } nyomtatása nem sikerült
tray-could-not-print-many = { $count } dokumentum nyomtatása nem sikerült
tray-printing = { $name } nyomtatása
tray-printing-message = { $name } nyomtatása: { $message }
tray-pending = { $user }: { $count } dokumentum várakozik

## Notifications and dialogs
notify-no-subscription = A CUPS nem hozta létre a feliratkozást.
notify-subscription-refused = A CUPS elutasította a feliratkozást (állapotkód: 0x{ $status }).
balloon-problem-title = Nyomtatóhiba
balloon-problem = { $name } hibát jelez: { $status }.
balloon-problem-message = { $name }: { $message }
balloon-printed-title = Dokumentum kinyomtatva
balloon-printed = { $name } kinyomtatva ezen: { $printer }
balloon-not-printed-title = A dokumentum nyomtatása nem sikerült
balloon-not-printed = { $name } nyomtatása nem sikerült ezen: { $printer }
balloon-test-page-title = Tesztoldal nyomtatása
balloon-test-page = Tesztoldal elküldve ide: { $printer }
balloon-rename-title = Átnevezés
rename-title = Nyomtató átnevezése
rename-text =
    { $old } új neve { $new } lesz, a címéből pedig kimarad a felhasználónév és a jelszó. Ezután megnyílik a Tulajdonságok ablak Portok lapja, ahol a cím újra beírható.
    Átnevezi a nyomtatót?
cancel-all-title = Összes dokumentum visszavonása
cancel-all-text = Biztosan visszavonja az összes várakozó dokumentumot ({ $count }) ezen a nyomtatón: { $printer }?
delete-title = Nyomtató törlése
delete-text =
    Biztosan törli ezt a nyomtatót: { $printer }?
    A rá várakozó dokumentumok nyomtatása elmarad.
have-disk-title = Saját lemez
have-disk-filter-ppd = Nyomtató-illesztőprogramok (*.ppd)
have-disk-filter-all = Minden fájl (*.*)
wizard-window-title = Nyomtató hozzáadása varázsló

## Failure titles
fail-pause = A nyomtatót nem sikerült szüneteltetni
fail-resume = A nyomtatást nem sikerült folytatni
fail-cancel-all = A dokumentumokat nem sikerült visszavonni
fail-set-default = Az alapértelmezett nyomtatót nem sikerült beállítani
fail-delete = A nyomtatót nem sikerült törölni
fail-rename = A nyomtatót nem sikerült átnevezni
fail-modify = A nyomtatót nem sikerült módosítani
fail-test-page = A tesztoldalt nem sikerült kinyomtatni
fail-cancel-job = A dokumentumot nem sikerült visszavonni
# A line of the box over dropped files that did not print. why is a sentence.
drop-refused = { $file }: { $why }
drop-no-default = Nincs alapértelmezett nyomtató. Húzza a fájlokat egy nyomtatóra, vagy állítson be egy alapértelmezettet.
drop-no-printer = Nincs nyomtató, amelyre nyomtatni lehetne. Előbb adjon hozzá egyet.
fail-pause-job = A dokumentumot nem sikerült szüneteltetni
fail-resume-job = A dokumentumot nem sikerült folytatni
fail-restart-job = A dokumentumot nem sikerült újraindítani
fail-add = A nyomtatót nem sikerült hozzáadni

## cups-pk-helper
pkhelper-failed = A cups-pk-helper nem tudta elvégezni a módosítást.
pkhelper-failed-with = A cups-pk-helper nem tudta elvégezni a módosítást ({ $why }).
pkhelper-no-bus = A rendszerbusz nem érhető el ({ $why }).

## pkexec and CUPS's tools
pkexec-failed = { $tool } nem tudta elvégezni a módosítást.
pkexec-no-tool = { $tool } nincs telepítve.
pkexec-uri-password-change = Jelszót tartalmazó nyomtatócím csak rendszergazdai fiókból állítható be.
pkexec-refused = Ez a módosítás csak rendszergazdai fiókból végezhető el.
