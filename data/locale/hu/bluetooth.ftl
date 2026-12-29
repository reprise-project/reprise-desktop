# Bluetooth Devices. An & marks the next letter as the access key.

app-title = Bluetooth-eszközök
wizard-title = Bluetooth-eszköz hozzáadása varázsló

## The Devices sheet
devices-tab-devices = Eszközök
devices-tab-options = Beállítások
devices-add = &Hozzáadás...
devices-remove = &Eltávolítás
devices-connect = &Kapcsolódás
devices-disconnect = &Lecsatlakozás
devices-properties = T&ulajdonságok
devices-no-adapter = Nem található Bluetooth-adapter.
# $package is the system package with the Bluetooth service, such as bluez.
devices-no-bluez = A Bluetooth-támogatás nincs telepítve. Telepítse a következő csomagot, majd nyissa meg újra a Bluetooth-eszközök ablakot: { $package }
devices-radio-off = A Bluetooth ki van kapcsolva. Bekapcsolni a Beállítások lapon lehet.

## Device groups in the list
group-audio = Hang
group-input = Beviteli eszközök
group-phones = Telefonok
group-computers = Számítógépek
group-other = Egyéb eszközök

## Device kinds
kind-headphones = Fejhallgató
kind-headset = Mikrofonos fejhallgató
kind-speaker = Hangszóró
kind-gamepad = Játékvezérlő
kind-keyboard = Billentyűzet
kind-mouse = Egér
kind-phone = Telefon
kind-computer = Számítógép
kind-other = Bluetooth-eszköz

## Device status lines; the percent is a plain number
status-connected = Kapcsolódva
status-disconnected = Nincs kapcsolódva
status-connected-battery = Kapcsolódva, akkumulátor: { $percent }%
status-disconnected-battery = Nincs kapcsolódva, akkumulátor: { $percent }%
# A device in the tray menu and tooltip: its alias, an em dash, its battery.
battery-row = { $alias } — { $percent }%

## The Options tab
options-radio-group = Bluetooth-adó
options-power = &Bluetooth bekapcsolása
options-discovery-group = Láthatóság
options-discoverable = Más eszközök is megtalálhatják ezt a &számítógépet
options-discovery-note =
    Ha be van kapcsolva, más eszközök láthatják ezt a számítógépet,
    és párosítást kérhetnek tőle.
options-discovery-note-timed =
    { $minutes } percig más eszközök láthatják ezt a számítógépet,
    és párosítást kérhetnek tőle. Utána magától kikapcsol.
options-battery-group = Akkumulátor
options-battery-label = &Figyelmeztetés ennél a töltöttségnél:
options-battery-units = %
options-battery-note = A kapcsolódó eszközökre vonatkozik. 0: nincs figyelmeztetés.
options-files-group = Fájlátvitel
options-receive = Fájlok f&ogadása párosított eszközöktől
options-receive-note-on =
    A Reprise minden fájl előtt rákérdez. Az elfogadott
    fájlok a Letöltések mappába kerülnek.
options-receive-note-missing =
    Fájlok fogadásához a BlueZ OBEX szolgáltatása (obexd) kell.
    Telepítse ezt a csomagot: { $package }
# Why no files arrive although the box above is ticked.
options-receive-note-refused =
    Most nem érkeznek fájlok.
    { $why }
receive-other-program = Már egy másik program fogadja a Bluetooth-fájlokat.
receive-no-answer = A fájlátviteli szolgáltatás (obexd) nem válaszol.

## The Properties sheet
props-tab-general = Általános
props-title = { $name } tulajdonságai
# What a screen reader calls the device's name field beside its icon.
props-name = Eszköz neve
props-type = Típus:
props-address = Cím:
props-status = Állapot:
props-battery = Akkumulátor:
props-battery-value = { $percent }%

## The Add Bluetooth Device wizard
wizard-the-device = Az eszköz
wizard-welcome-title = Üdvözli a Bluetooth-eszköz hozzáadása varázsló
wizard-welcome-subtitle = Készítse elő az eszközt, hogy megtalálható legyen.
wizard-intro = Ez a varázsló Bluetooth-eszközt ad hozzá a számítógéphez: fejhallgatót, hangszórót, billentyűzetet, egeret, játékvezérlőt vagy telefont.
wizard-how = Kapcsolja be az eszközt, és tegye láthatóvá. A leírásában megtalálja, hogyan: sok eszközön egy gombot kell nyomva tartani, amíg egy fény villogni nem kezd.
wizard-ready = Az eszköz &készen áll, és megtalálható.
wizard-select-title = Válassza ki a hozzáadandó Bluetooth-eszközt.
wizard-select-subtitle = Ha nincs a listán, ellenőrizze, hogy be van-e kapcsolva, és látható-e, majd kattintson az Új keresés gombra.
wizard-search-again = Új &keresés
wizard-searching = Bluetooth-eszközök keresése...
wizard-none-found = Nem található eszköz.
wizard-search-finished = A keresés befejeződött.
# What a screen reader calls the list of devices the search found.
wizard-found-list = Talált eszközök
wizard-adding-title = Hozzáadás: { $name }
wizard-adding-subtitle = Az eszköz hozzáadásához kövesse az alábbi lépéseket.
wizard-connecting = Kapcsolódás ide: { $name }...
wizard-added = { $name } hozzáadva, a kapcsolat létrejött.
wizard-added-unconnected = { $name } hozzáadva, de a kapcsolat nem jött létre: { $error }
wizard-added-unconnected-hint = Kapcsolja be az eszközt, és kapcsolódjon hozzá a Bluetooth-eszközök ablakban.
wizard-failed = { $name } hozzáadása nem sikerült.
wizard-failed-hint = Új kereséshez kattintson a Vissza gombra, a varázsló bezárásához pedig a Befejezés gombra.
wizard-finish-title = A Bluetooth-eszköz hozzáadása varázsló befejezése
wizard-adapter-removed = A Bluetooth-adaptert eltávolították.
wizard-radio-off = A Bluetooth-t kikapcsolták.

## The Pairing Request box and the wizard's pairing step
pair-title = Bluetooth-párosítási kérés
pair-type-pin = Írja be ennek az eszköznek a PIN-kódját: { $name }. Ha nem ismeri, keresse meg az eszköz leírásában. Sok eszközé 0000.
pair-type-passkey = Írja be azt a hatjegyű párosítókulcsot, amely ezen az eszközön látszik: { $name }
pair-show-passkey = Írja be ezt a párosítókulcsot az eszközön ({ $name }), majd nyomja meg rajta az { $enter } billentyűt:
pair-confirm-passkey = Ellenőrizze, hogy az eszközön ({ $name }) is ez a párosítókulcs látszik-e:
pair-authorize = { $name } párosítást kér ezzel a számítógéppel.
pair-pin-label = &PIN-kód:
pair-passkey-label = &Kulcs:
pair-match = &Igen, a két kulcs megegyezik
pair-differ = &Nem, a két kulcs eltér
pair-allow = Párosítás &engedélyezése
pair-deny = Párosítás el&utasítása
pair-trust = Automatikus kapcsolódás ehhez az &eszközhöz

## Removing a device
remove-title = Eszköz eltávolításának megerősítése
remove-text =
    Biztosan eltávolítja ezt az eszközt: { $alias }?
    Ha később újra használni szeretné, ismét hozzá kell adnia.

## The prompt for a file a device sends, and its balloons
offer-title = Bluetooth-fájlátvitel
offer-accept = &Elfogadás
offer-decline = El&utasítás
offer-sender = { $sender } fájlt szeretne küldeni.
offer-file = Fájl: { $name }
offer-size = Méret: { $size }
offer-destination = Az elfogadott fájlok a Letöltések mappába kerülnek.
received-summary = Fájl érkezett
received-body = { $name } a Letöltések mappába került. Küldő: { $sender }
# A file received earlier, which could not be moved to Downloads until now.
received-late-body = { $name } most már a Letöltések mappában van.
received-open = Megnyitás
received-show-in-folder = Megjelenítés a mappában
kept-summary = A fájl nem a Letöltések mappában van
# $why ends with a full stop: "The drive is full."
kept-body = { $name } megérkezett, de nem sikerült áthelyezni a Letöltések mappába: { $why } Most itt van: { $folder }. A Reprise következő indításakor kerül át a Letöltések mappába.
not-received-summary = A fájl nem érkezett meg
not-received-body = { $name } nem érkezett meg. Küldő: { $sender }
# Reprise ended while these were on their way, though the sender may show them as sent.
left-behind-body = { $count ->
    [one] Egy Bluetooth-kapcsolaton küldött fájl mentése elmaradt, amikor a Reprise legutóbb leállt. Küldje el újra.
   *[other] { $count } Bluetooth-kapcsolaton küldött fájl mentése elmaradt, amikor a Reprise legutóbb leállt. Küldje el őket újra.
}

## Battery warning balloon
battery-low-summary = Egy Bluetooth-eszköz hamarosan lemerül
battery-low-body = { $alias }: { $percent }% töltöttség maradt.

## The notification area icon
tray-title = Bluetooth
tray-show = &Bluetooth-eszközök megjelenítése
tray-add = Bluetooth-eszköz &hozzáadása
tray-turn-off = Bluetooth &kikapcsolása
tray-turn-on = Bluetooth be&kapcsolása
# A file on its way, as a menu row and a line of the tooltip.
tray-receiving = Fogadás: { $name }, { NUMBER($percent, useGrouping: "false") }%
tray-receiving-unsized = Fogadás: { $name }
tray-stop-receiving = Fogadás &leállítása
tray-no-adapter = Nincs Bluetooth-adapter
tray-off = A Bluetooth ki van kapcsolva
tray-connected =
    { $count ->
        [0] Bluetooth: nincs kapcsolódó eszköz
       *[other] Bluetooth: { $count } kapcsolódó eszköz
    }

## Failure boxes
failure-power-on = A Bluetooth bekapcsolása nem sikerült
failure-power-off = A Bluetooth kikapcsolása nem sikerült
failure-discovery = A láthatóság módosítása nem sikerült
failure-search = Az eszközök keresése nem sikerült
failure-connect = Nem sikerült kapcsolódni
failure-disconnect = Nem sikerült lecsatlakozni
failure-remove = Az eszközt nem sikerült eltávolítani
failure-change = Az eszköz módosítása nem sikerült
failure-airplane-on = A repülős mód bekapcsolása nem sikerült
failure-airplane-off = A repülős mód kikapcsolása nem sikerült
failure-receive = A fájlok fogadását nem sikerült bekapcsolni
failure-stop-receiving = A fájl fogadását nem sikerült leállítani

## BlueZ errors in plain words
error-pairing-refused = Az eszköz nem fogadta el a párosítást.
error-pairing-cancelled = A párosítás megszakadt.
error-unreachable = Az eszköz nem érhető el. Ellenőrizze, hogy be van-e kapcsolva, és elég közel van-e.
error-key-missing = Az eszköz már nem ismeri ezt a számítógépet. Távolítsa el, majd adja hozzá újra.
error-not-ready = A Bluetooth nem áll készen. Ellenőrizze, hogy be van-e kapcsolva.
error-busy = A Bluetooth egy másik kéréssel foglalkozik. Próbálja újra egy kis idő múlva.
error-already-added = Ez az eszköz már hozzá van adva.
error-gone = Az eszköz már nem érhető el.
error-blocked = A Bluetooth-t a számítógép egyik kapcsolója vagy billentyűje kikapcsolta.
