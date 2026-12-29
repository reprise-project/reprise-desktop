# Network Connections: the connection list, status, key and VPN dialogs, the hotspot and the tray.

# The connection list, as a screen reader calls it
folder-list = Kapcsolatok

## Create Hotspot
hotspot-title = Hotspot létrehozása
hotspot-intro = Más eszközök Wi-Fi-n át használhatják ennek a számítógépnek a kapcsolatát.
hotspot-ssid = Hálózat &neve:
hotspot-password = &Jelszó:
hotspot-show = &Karakterek megjelenítése
hotspot-security = &Biztonság:
hotspot-security-wpa2 = WPA2 Personal
hotspot-security-wpa3 = WPA3 Personal
hotspot-band = &Sáv:
hotspot-band-automatic = Automatikus
hotspot-band-24 = 2,4 GHz
hotspot-band-5 = 5 GHz
hotspot-hint = A jelszó 8-63 karakterből állhat.
hotspot-start = &Indítás
hotspot-warning = A hotspot indítása bontja a számítógép mostani kapcsolatát ({ $joined }). Ez a hotspot leállításáig így is marad.

## Window and dialogs
network-title = Hálózati kapcsolatok
network-status-title = Állapot
network-delete-title = Kapcsolat törlésének megerősítése
network-rename-refused = { $name } átnevezése nem sikerült
# $files is "yes" when its import wrote certificate and key files. They do not go to the Recycle Bin.
network-delete-text =
    { $files ->
        [yes] Biztosan törli ezt a kapcsolatot: „{ $name }”? A benne tárolt jelszavak és kulcsok is törlődnek. A hozzá tartozó tanúsítvány- és kulcsfájlok, amelyeket a NetworkManager tárol, szintén törlődnek, véglegesen.
       *[no] Biztosan törli ezt a kapcsolatot: „{ $name }”? A benne tárolt jelszavak és kulcsok is törlődnek.
    }
# $files is a line for each file: its path, a colon and why it is still there.
network-files-left =
    A kapcsolat törlődött, de ezek a fájljai megmaradtak. Titkos kulcs is lehet köztük, ezért törölje őket kézzel.

    { $files }
network-ip6-title = IPv6 az alagúton kívül
# $name is the connection; $live is "yes" while it is connected.
network-ip6-text =
    Ebben a kapcsolatban ki van kapcsolva az IPv6: „{ $name }”. Az alagútba tartozó IPv6-forgalom ezért a szokásos kapcsolaton megy át, és az alagút nem védi.

    { $live ->
        [yes] Bekapcsolja az IPv6-ot, hogy ez a forgalom az alagútban maradjon? A kapcsolat megszakad, majd újraindul.
       *[no] Bekapcsolja az IPv6-ot, hogy ez a forgalom az alagútban maradjon?
    } Az alagútnak nincs saját IPv6-címe, ezért lehet, hogy a csak IPv6-on elérhető webhelyek nem nyílnak meg, amíg él a kapcsolat.
network-import-title = Importálás
network-choose-file-title = Fájl kiválasztása
network-filter-vpn = VPN-fájlok (*.conf;*.ovpn;*.pcf)
network-filter-keys = Tanúsítványok és kulcsok (*.crt;*.pem;*.key)
network-import-commands = A NetworkManager nem tudja végrehajtani a fájl következő sorait: { $lines }. Az ezekben lévő tűzfalszabály vagy vészkapcsoló (kill switch) nem lép életbe.
network-import-too-big = { $path } túl nagy ahhoz, hogy kapcsolatfájl legyen.
network-import-unreadable = { $path } beolvasása nem sikerült: { $why }.

## Import plan
# $kind is the plugin's name ("openvpn"), $package the system package that installs it ("network-manager-openvpn").
import-plugin-missing = Ez a fájl { $label } típusú, de a NetworkManager ehhez való bővítménye nincs telepítve. Telepítse a következő csomagot, majd importálja újra a fájlt: { $package }
# $package is the system package of NetworkManager's OpenVPN plugin.
import-no-plugin = A NetworkManagerhez egyetlen VPN-bővítmény sincs telepítve. Telepítse a VPN-hez valót (például: { $package }), majd importálja újra a fájlt.

## Wireless network chooser
chooser-hidden-network = Kapcsolódás rejtett hálózathoz...
chooser-intro =
    A lista egyik elemére kattintva kapcsolódhat egy elérhető
    vezeték nélküli hálózathoz, vagy többet tudhat meg róla.
chooser-heading = Válasszon vezeték nélküli hálózatot
# The network list, as a screen reader calls it
chooser-list = Vezeték nélküli hálózatok
# A network of the list, as a screen reader tells of it after its name: $security is one of the chooser-security-* lines, $signal one of the tray-signal-* words, $tag "Connected", "Connecting", "Automatic" or "Manual".
chooser-row-about = { $security }, jelerősség: { $signal }
chooser-row-about-tagged = { $security }, jelerősség: { $signal }, { $tag }
chooser-automatic = Automatikus
chooser-manual = Kézi
chooser-security-open = Nem biztonságos vezeték nélküli hálózat
chooser-security-owe = Biztonságos vezeték nélküli hálózat (Enhanced Open)
chooser-security-wpa2 = Biztonságos vezeték nélküli hálózat (WPA2)
chooser-security-wpa3 = Biztonságos vezeték nélküli hálózat (WPA3)
chooser-security-enterprise = Biztonságos vezeték nélküli hálózat (802.1X)
chooser-security-configure = Ezt a hálózatot előbb be kell állítani
chooser-security-wep-saved = Biztonságos vezeték nélküli hálózat (WEP)
chooser-forget = Hálózat el&felejtése
chooser-forget-title = Hálózat elfelejtése
# $name is the network, $profiles how many saved profiles it has, $shared "yes" when every user of the computer shares one, $secret what it signs in with: "key", "password" (802.1X) or "none" (an open network).
chooser-forget-ask =
    { $shared ->
        [yes]
            { $profiles ->
                [one] Elfelejti ezt a hálózatot: { $name }? A mentett beállításai a kulccsal vagy jelszóval együtt a számítógép minden felhasználójánál törlődnek.
               *[other] Elfelejti ezt a hálózatot: { $name }? A mentett profiljai ({ $profiles }) a kulcsokkal vagy jelszavakkal együtt a számítógép minden felhasználójánál törlődnek.
            }
       *[no]
            { $profiles ->
                [one] Elfelejti ezt a hálózatot: { $name }? A mentett beállításai a kulccsal vagy jelszóval együtt törlődnek.
               *[other] Elfelejti ezt a hálózatot: { $name }? A mentett profiljai ({ $profiles }) a kulcsokkal vagy jelszavakkal együtt törlődnek.
            }
    }
chooser-turn-on = Wi-Fi bekapcsolása
# "Network Tasks" is folder-tasks, the list beside this text.
chooser-wifi-off = A Wi-Fi ki van kapcsolva. Bekapcsolni a Hálózati műveletek között lehet.
chooser-looking = Hálózatok keresése...
chooser-none-in-range = Nincs elérhető hálózat
chooser-refresh = Hálózatok listájának frissítése
chooser-related = Kapcsolódó műveletek
chooser-learn = A vezeték nélküli hálózatokról
chooser-advanced = Speciális beállítások módosítása

## Network Connections folder
folder-type-lan = LAN vagy szélessávú internet
folder-type-vpn = Virtuális magánhálózat
folder-starting-hotspot = Hotspot indítása
folder-connected = Kapcsolódva
folder-connecting = Kapcsolódás
folder-disconnected = Nincs kapcsolódva
# $state is "Connected", "Connecting" or "Disconnected". The connection sends IPv6 traffic past its tunnel.
folder-ip6-outside = { $state }, IPv6 az alagúton kívül
folder-disable = &Letiltás
folder-enable = &Engedélyezés
folder-status = Áll&apot
folder-repair = &Javítás
folder-view-wireless = Elérhető &vezeték nélküli hálózatok
folder-stop-hotspot = &Hotspot leállítása
folder-create-hotspot = &Hotspot létrehozása...
folder-disconnect = &Lecsatlakozás
folder-connect = &Kapcsolódás
folder-keep-ip6 = &IPv6 az alagúton át...
folder-delete = &Törlés
folder-rename = Át&nevezés
folder-properties = T&ulajdonságok
folder-saved-keys = Mentett hálózati &kulcsok...
folder-task-wireguard = WireGuard-kapcsolat létrehozása
folder-task-import = VPN-kapcsolat importálása
folder-task-hotspot = Hotspot létrehozása
folder-task-stop-hotspot = Hotspot leállítása
folder-task-keys = Mentett hálózati kulcsok kezelése
folder-task-disable = Hálózati eszköz letiltása
folder-task-enable = Hálózati eszköz engedélyezése
folder-task-repair = Kapcsolat javítása
folder-task-wireless = Elérhető vezeték nélküli hálózatok
folder-task-rename = Kapcsolat átnevezése
folder-task-status = Kapcsolat állapota
folder-task-properties = Kapcsolat beállításai
folder-task-connect = Kapcsolódás a VPN-hez
folder-task-disconnect = Lecsatlakozás a VPN-ről
folder-task-keep-ip6 = IPv6 az alagúton át
folder-task-delete = Kapcsolat törlése
folder-tasks = Hálózati műveletek
folder-other-places = Egyéb helyek
folder-control-panel = Vezérlőpult
folder-documents = Dokumentumok
folder-computer = Számítógép
folder-details = Részletek
folder-nm-not-running = A NetworkManager nem fut
folder-system-folder = Rendszermappa
folder-column-name = Név
folder-column-type = Típus
folder-column-status = Állapot
folder-column-device = Eszköz neve

## Network Connections under Glass: the command bar, then the details pane's facts
folder-cmd-organize = &Rendszerezés
folder-cmd-disable = Hálózati eszköz &letiltása
folder-cmd-enable = Hálózati eszköz &engedélyezése
folder-cmd-connect = &Kapcsolódás a VPN-hez
folder-cmd-disconnect = &Lecsatlakozás a VPN-ről
folder-cmd-keep-ip6 = &IPv6 az alagúton át
folder-cmd-status = Kapcsolat áll&apota
folder-cmd-repair = Kapcsolat &javítása
folder-cmd-wireless = Elérhető &vezeték nélküli hálózatok
folder-cmd-create-hotspot = &Hotspot létrehozása
folder-cmd-stop-hotspot = &Hotspot leállítása
folder-cmd-wireguard = Wire&Guard-kapcsolat létrehozása
folder-cmd-import = VPN-kapcsolat &importálása
folder-fact-status = Állapot:
folder-fact-device = Eszköz:
folder-fact-type = Típus:
# count is how many connections the list shows.
folder-items = { $count } elem

## Connection status
status-tab-general = Általános
status-tab-support = Támogatás
status-title = { $name } állapota
status-elapsed-days = { $days } nap { $time }
status-disabled = Letiltva
status-cable-unplugged = Hálózati kábel kihúzva
status-acquiring = Hálózati cím lekérése
status-limited = Nincs vagy hiányos kapcsolat
status-not-connected = Nincs kapcsolódva
status-wifi-off = A Wi-Fi ki van kapcsolva
status-dhcp = DHCP által kiosztott
status-manual = Kézzel megadott
status-note-ok =
    A Reprise nem talált hibát ebben a
    kapcsolatban. Ha nem tud kapcsolódni,
    kattintson a Javítás gombra.
status-note-repair =
    Az újbóli kapcsolódáshoz kattintson
    a Javítás gombra.
# "Wi-Fi" is tray-wifi.
status-note-wifi-off =
    Bekapcsolás: jobb kattintás a hálózat
    ikonjára, majd Wi-Fi.
status-connection = Kapcsolat
status-status = Állapot:
status-duration = Időtartam:
status-speed = Sebesség:
status-speed-unknown = Ismeretlen
status-signal = Jelerősség:
status-hotspot = Hotspot:
status-activity = Forgalom
status-sent = Elküldve
status-received = Fogadva
status-bytes = Bájt:
status-per-second = Bájt/s:
status-properties = T&ulajdonságok
status-disable = &Letiltás
status-view-wireless = &Vezeték nélküli hálózatok
status-connection-status = A kapcsolat állapota
status-address-type = Cím típusa:
status-ip = IP-cím:
status-mask = Alhálózati maszk:
status-gateway = Alapértelmezett átjáró:
status-details = &Részletek...

## The Status sheet's Details box
details-title = Hálózati kapcsolat részletei
details-heading = A hálózati kapcsolat részletei:
details-mac = Fizikai cím
details-dhcp = DHCP engedélyezve
details-ip = IPv4-cím
details-mask = Alhálózati maszk
details-lease-obtained = Bérlet kezdete
details-lease-expires = Bérlet vége
details-gateway = Alapértelmezett átjáró
details-dhcp-server = DHCP-kiszolgáló
details-dns = DNS-kiszolgálók
details-ip6 = IPv6-cím
details-ip6-link-local = Helyi (link-local) IPv6-cím
details-yes = Igen
details-no = Nem
# A lease time: the short date, then the clock.
details-when = { $date } { $time }

## A wired connection's TCP/IP Properties, from its Status sheet
ipprops-title = Az internetprotokoll (TCP/IP) tulajdonságai
ipprops-intro =
    Az IP-beállítások automatikusan is lekérhetők, ha a
    hálózat ezt támogatja. Ha nem, a szükséges adatokat
    a hálózati rendszergazdától kaphatja meg.
ipprops-auto-ip = IP-cím &automatikus lekérése
ipprops-manual-ip = A &következő IP-cím használata:
ipprops-address = &IP-cím:
ipprops-mask = Al&hálózati maszk:
ipprops-gateway = Alapértelmezett át&járó:
ipprops-auto-dns = &DNS-kiszolgáló címének automatikus lekérése
ipprops-manual-dns = A következő D&NS-kiszolgálók használata:
ipprops-dns1 = &Elsődleges DNS-kiszolgáló:
ipprops-dns2 = &Másodlagos DNS-kiszolgáló:

## Tray menu and tooltip
# The name of the icon.
tray-title = Hálózat
tray-enable = &Engedélyezés
tray-status = Áll&apot
tray-repair = &Javítás
tray-wifi = &Wi-Fi
tray-open-folder = Hálózati &kapcsolatok megnyitása
tray-signal-excellent = kiváló
tray-signal-very-good = nagyon jó
tray-signal-good = jó
tray-signal-low = gyenge
tray-signal-very-low = nagyon gyenge
tray-speed-gbps = { NUMBER($value, minimumFractionDigits: 1, maximumFractionDigits: 1) } Gbps
tray-speed-mbps = { NUMBER($value, minimumFractionDigits: 1, maximumFractionDigits: 1) } Mbps
tray-airplane-on = A repülős mód be van kapcsolva
tray-sign-in = Be kell jelentkezni a hálózatba
tray-no-adapters = Nincs hálózati kártya
tray-cable-unplugged = Egy hálózati kábel ki van húzva.
tray-speed-line = Sebesség: { $speed }
tray-status-connected = Állapot: kapcsolódva
tray-wifi-name = { $name } ({ $ssid })
tray-signal-line = Jelerősség: { $word }
tray-sign-in-body = Ez a hálózat csak bejelentkezés után enged az internetre. A bejelentkezési oldal megnyitásához kattintson ide.
tray-ip6-outside = Az IPv6 az alagúton kívül megy
tray-ip6-outside-body = Létrejött a kapcsolat ({ $name }), de az IPv6-forgalom elkerüli az alagutat, és a szokásos kapcsolaton megy át. Ha azt szeretné, hogy az alagútban maradjon, kattintson ide.
# In its place for a tunnel whose settings name no IPv6 at all. The click opens its properties, where
# "Peers" and "Allowed IPs" are.
tray-ip6-not-routed-body = Létrejött a kapcsolat ({ $name }), de az IPv6-forgalom elkerüli az alagutat, és a szokásos kapcsolaton megy át. Ha azt szeretné, hogy az alagútban maradjon, kattintson ide, a Partnerek lapon az Engedélyezett IP-k mezőbe írja be ezt is: ::/0, majd kapcsolódjon újra.
tray-balloon-connected-to =
    Kapcsolódva ide: { $ssid }
    Jelerősség: { $word }
tray-balloon-now-connected = Kapcsolódva: { $name }

## Wireless network key dialog
key-title = Vezeték nélküli hálózat kulcsa
key-intro = „{ $ssid }” hálózati kulcsot kér (más néven WEP- vagy WPA-kulcsot). A hálózati kulcs segít távol tartani az illetékteleneket ettől a hálózattól.
key-type-key = Írja be a kulcsot, majd kattintson a Kapcsolódás gombra.
key-hidden-intro =
    Írja be a rejtett hálózat nevét, és válassza ki,
    milyen biztonságot használ.
key-network-key = Hálózati k&ulcs:
key-confirm = Hálózati kulcs ú&jra:
key-ssid = Hálózat &neve (SSID):
key-security = &Biztonság:
key-security-open = Nyílt
key-security-psk = WPA-PSK
key-security-sae = WPA3-SAE
key-security-enterprise = Vállalati (802.1X)
key-next = &Tovább >
key-remember = Kulcs &megjegyzése

## Enterprise network login dialog
eap-title = Bejelentkezés vállalati hálózatba
eap-intro = „{ $ssid }” 802.1X-bejelentkezést kér. Írja be a hálózati rendszergazdától kapott adatokat, majd kattintson a Kapcsolódás gombra.
eap-asked = { $secret ->
        [key] A kulcs jelszavát kapcsolódás közben kell megadni.
       *[password] A jelszót kapcsolódás közben kell megadni.
    }
eap-no-ca-warning = Hitelesítésszolgáltatói (CA) tanúsítvány nélkül a számítógép nem biztonságos, hamis Wi-Fi-hálózathoz is kapcsolódhat.
eap-domain-needed = Tartomány is kell, hogy a hálózat kiszolgálója megkülönböztethető legyen a CA által hitelesített többi kiszolgálótól.
eap-domain-partial = A kiszolgáló teljes tartománynevét adja meg, például: radius.example.org
eap-method = &Hitelesítés:
eap-anonymous = &Névtelen azonosító:
eap-ca = &CA-tanúsítvány:
eap-system-ca = A &rendszer CA-tanúsítványai
eap-no-ca = Nem ke&ll CA-tanúsítvány
eap-domain = T&artomány:
eap-inner = &Belső hitelesítés:
eap-user = &Felhasználónév:
eap-password = &Jelszó:
eap-cert = Saját tanúsít&vány:
eap-pkey = &Titkos kulcs:
eap-pkey-password = Titkos kulcs j&elszava:
eap-show = Karakterek me&gjelenítése
eap-remember = Jelszó &megjegyzése
eap-browse = Tallózás...
# In the empty field of a certificate or key file that the saved login holds without a path.
eap-keep-cue = Üresen a mentett marad
# What a screen reader calls a Browse... button here or on the OpenVPN sheet, by the field it fills.
browse-name = { $field ->
        [ca] CA-tanúsítvány tallózása
        [cert] Saját tanúsítvány tallózása
        [key] Titkos kulcs tallózása
        [static] Statikus kulcs fájljának tallózása
       *[other] Fájl tallózása
    }

## OpenVPN connection sheet
ovpn-auth-tls = Tanúsítványok (TLS)
ovpn-auth-password = Jelszó
ovpn-auth-password-tls = Jelszó és tanúsítványok (TLS)
ovpn-auth-static-key = Statikus kulcs
ovpn-need-name = Írja be a kapcsolat nevét.
ovpn-need-gateway = Írja be az átjáró címét.
ovpn-need-user = Írja be a felhasználónevet.
ovpn-need-ca = Válassza ki a CA-tanúsítvány fájlját.
ovpn-need-cert = Válassza ki a saját tanúsítvány fájlját.
ovpn-need-key = Válassza ki a titkos kulcs fájlját.
ovpn-need-static-key = Válassza ki a statikus kulcs fájlját.

## VPN sheets
vpn-tab-wireguard = WireGuard
vpn-tab-peers = Partnerek
vpn-tab-authentication = Hitelesítés
vpn-keep-key-cue = Üresen hagyva a mentett kulcs marad
vpn-asked-cue = Kapcsolódáskor kell megadni
vpn-keep-password-cue = Üresen hagyva a mentett jelszó marad
vpn-connection-name = Kapcsolat &neve:
vpn-wg-title-new = Új WireGuard-kapcsolat

## WireGuard sheet
wg-interface = &Interfész:
wg-private-key = &Titkos kulcs:
wg-generate = &Létrehozás
wg-public-key = Nyilvános &kulcs:
wg-addresses = &Címek:
wg-dns = &DNS-kiszolgálók:
wg-listen-port = &Figyelt port:
wg-port-hint = Üresen hagyva szabad portot kap.
wg-note =
    Több címet vagy kiszolgálót vesszővel válasszon el.
    A DNS-kiszolgálók közé keresési tartomány is írható.
wg-peer-new = (új partner)
wg-peer-line = { $number }. partner: { $what }
wg-add = &Hozzáadás
wg-peer-group = Partner
wg-peer-public-key = N&yilvános kulcs:
wg-peer-preshared = Közö&s kulcs:
wg-peer-endpoint = &Végpont:
wg-peer-allowed = Engedélyezett &IP-k:
wg-peer-keepalive = Életbe&n tartás:
wg-keepalive-hint = másodperc; üresen nincs

## Plugin VPN sheet
plugin-type = Típus:
plugin-settings = &Beállítások, soronként egy kulcs = érték:
plugin-note = A jelszavak és a kulcsok változatlanok maradnak.

## OpenVPN sheet
ovpn-gateway = Átjá&ró:
ovpn-type = &Típus:
ovpn-user = &Felhasználónév:
ovpn-password = &Jelszó:
ovpn-note =
    Több átjárót vesszővel válasszon el.
    Az itt nem látható beállítások változatlanok maradnak.
ovpn-ca = &CA-tanúsítvány:
ovpn-cert = Saját tanúsít&vány:
ovpn-key = Titkos &kulcs:
ovpn-key-password = Kulcs &jelszava:
ovpn-static-group = Statikus kulcs
ovpn-static-file = Kulcs&fájl:
ovpn-direction = &Irány:
ovpn-direction-none = Nincs
ovpn-local-ip = &Helyi IP:
ovpn-remote-ip = &Távoli IP:

## WireGuard file import and checks
wg-parse-line = { $number }. sor: { $what }
wg-parse-section = { $line } nem WireGuard-szakasz.
wg-parse-expected = a várt alak: Kulcs = Érték.
wg-parse-number = { $what } értéke csak szám lehet.
wg-parse-port = a ListenPort értéke csak portszám lehet.
wg-parse-keepalive = a PersistentKeepalive értéke túl nagy.
wg-parse-peer-setting = { $key } nem partnerbeállítás.
wg-parse-before-interface = beállítás áll az [Interface] előtt.
wg-parse-interface-setting = { $key } nem interfészbeállítás.
wg-parse-no-interface = A fájlban nincs [Interface] szakasz.
wg-check-iface = Az interfész neve 1-15 karakterből állhat, és nem lehet benne szóköz, / vagy : jel.
wg-check-port = A figyelt port 1 és 65535 közötti szám lehet, vagy üres.
wg-check-keepalive = Az életben tartás 0 és 65535 közötti számú másodperc lehet, vagy üres ({ $number }. partner).
wg-check-private-key = A titkos kulcs csak 44 karakteres WireGuard-kulcs lehet. Újat a Létrehozás gombbal kaphat.
wg-check-address = Ez a cím hibás: { $address }. Egy helyes példa: 10.0.0.2/24
wg-check-dns = { $dns } nem névkiszolgáló.
# $family is IPv4 or IPv6.
wg-check-dns-family = Ehhez a névkiszolgálóhoz a kapcsolatnak ilyen címre is szüksége van ({ $family }): { $dns }. Adjon meg egyet, vagy törölje a névkiszolgálót.
wg-check-kept-key = Mentett kulcs csak akkor marad meg, ha egyik kulcs sem változik. Írja be újra ezt a kulcsot is, vagy ürítse ki azokat, amelyeket módosított.
wg-check-peer-public-key = A nyilvános kulcs csak 44 karakteres WireGuard-kulcs lehet ({ $number }. partner).
wg-check-peer-preshared = A közös kulcs csak 44 karakteres WireGuard-kulcs lehet, vagy üres ({ $number }. partner).
wg-check-peer-endpoint = A végpont alakja csak kiszolgáló:port lehet, például vpn.example.org:51820 ({ $number }. partner).
wg-check-allowed = Ez a hálózat hibás: { $network }. Egy helyes példa: 0.0.0.0/0

## Saved Network Keys
savedkeys-title = Mentett hálózati kulcsok
savedkeys-intro = A kulcstartó őrzi az alábbi hálózatok kulcsát, így kapcsolódáskor nem kell megadni. Ha eltávolítja egy hálózat kulcsát, a következő kapcsolódáskor újra meg kell adni.
savedkeys-list = Hálózatok
savedkeys-remove = &Eltávolítás
savedkeys-reading = A kulcstartó beolvasása...
savedkeys-removing = A hálózat kulcsainak eltávolítása...
savedkeys-none = A kulcstartóban nincs hálózati kulcs.
savedkeys-locked = A kulcstartó zárolva van, ezért a kulcsai nem jeleníthetők meg. A feloldásához egy kis idő múlva nyissa meg újra a Mentett hálózati kulcsok ablakot.
savedkeys-partly-locked = Néhány kulcs egy zárolva maradt kulcstartóban van, ezért nem szerepel a listán.
# "Forget this network" is chooser-forget.
savedkeys-no-keyring = Nem fut kulcstartó, ezért a kulcsokat a hálózatok beállításai őrzik. A vezeték nélküli hálózatok listájában a Hálózat elfelejtése mindkettőt eltávolítja.
savedkeys-failed = A kulcstartót nem sikerült beolvasni: { $why }
savedkeys-not-removed = Ennek a hálózatnak néhány kulcsa a kulcstartóban maradt.
# The name of a row whose connection was deleted while its key stayed in the keyring.
savedkeys-gone = Eltávolított kapcsolat
savedkeys-type = { $kind ->
    [wireless] Vezeték nélküli
    [wired] Vezetékes
    [vpn] VPN
    [wireguard] WireGuard
    [mobile] Mobil széles sáv
    [dsl] DSL
    [bluetooth] Bluetooth
   *[other] Egyéb
}
# A connection other users share, whose settings Remove leaves alone; $type is savedkeys-type.
savedkeys-type-shared = { $type }, megosztott
savedkeys-remove-title = Mentett kulcs eltávolítása
# $private is "yes" when a WireGuard private key goes, which is perhaps kept nowhere else.
savedkeys-remove-ask = { $private ->
    [yes] Eltávolítja ennek a kapcsolatnak a mentett titkos WireGuard-kulcsát: { $name }? Ha nincs róla másolata, a kapcsolat addig nem jön létre, amíg új kulcsot nem kap.
   *[no] Eltávolítja ennek a hálózatnak a mentett kulcsát: { $name }? Ezután minden kapcsolódáskor meg kell adni.
}
savedkeys-remove-ask-shared = { $private ->
    [yes] Eltávolítja a saját mentett példányát ennek a kapcsolatnak a titkos WireGuard-kulcsából: { $name }? Ha nincs róla másik példánya, a kapcsolat addig nem jön létre, amíg új kulcsot nem kap.
   *[no] Eltávolítja a saját mentett példányát ennek a hálózatnak a kulcsából: { $name }? A kapcsolatot más felhasználók is használják, ezért a beállításai megmaradnak, a kulcsot pedig a következő kapcsolódáskor meg kell adni.
}
# The question for a row whose connection was deleted while its key stayed in the keyring.
savedkeys-remove-ask-gone = { $private ->
    [yes] Eltávolítja egy már nem létező kapcsolat mentett titkos WireGuard-kulcsát? Ha nincs róla másolata, a kulcs végleg elvész.
   *[no] Eltávolítja egy már nem létező kapcsolat mentett kulcsát?
}

## Devices and secret agents
device-wired = Helyi kapcsolat
device-wifi = Vezeték nélküli kapcsolat
device-numbered = { $name } { $number }
hotspot-line = Hotspot: { $summary }
hotspot-no-devices = { $ssid } (nincs eszköz)
hotspot-clients = { $ssid } ({ $count } eszköz)
# $secret is "password" for an 802.1X login, else "key".
wifi-secret-unasked = { $secret ->
    [password] Ez a hálózat minden kapcsolódáskor jelszót kér, de ebben a munkamenetben a Reprise nem tudja bekérni.
   *[key] Ez a hálózat minden kapcsolódáskor kulcsot kér, de ebben a munkamenetben a Reprise nem tudja bekérni.
}
wireguard-key-unasked = Ez a kapcsolat kapcsolódáskor kulcsokat kér, de ebben a munkamenetben a Reprise nem tudja bekérni őket.
wireguard-too-many-keys = Ez a kapcsolat minden kapcsolódáskor { $count } kulcsot kér, de a Reprise egyszerre legfeljebb { $max } kulcsot tud bekérni.
vpn-secret-unasked = Ez a kapcsolat jelszót vagy kulcsot kér, de ebben a munkamenetben a Reprise nem tudja bekérni.

## Failures reported by the NetworkManager side
nm-no-login = A kapcsolat mentése nem sikerült: a bejelentkezési szolgáltatás nem ad meg felhasználót ehhez a munkamenethez, pedig az itt létrehozott kapcsolat azé, aki létrehozza.
nm-import-not-own = A kapcsolat importálása nem sikerült: nem lehetett csak a sajátjává tenni, pedig az itt importált kapcsolat azé, aki importálja.
nm-import-shared = A kapcsolat importálása kész, de a számítógép minden felhasználója használhatja, mert nem lehetett csak a sajátjává tenni.
nm-import-failed = A fájlt nem sikerült importálni.
nm-nmcli-failed = Az nmcli nem indult el: { $why }.
nm-not-active = Ez a kapcsolat nem aktív.
nm-key-not-kept = A kulcs nem változott: a kulcstartó zárolva van, vagy nem fut jelszókezelő ügynök, és ennek a hálózatnak a kulcsát csak a kulcstartó őrizheti.
nm-vpn-secret-not-kept = A kapcsolat mentése nem sikerült: a kulcstartó zárolva van, vagy nem fut jelszókezelő ügynök, és a beírt jelszót vagy kulcsot csak a kulcstartó őrizheti.
nm-key-in-keyfile = A kulcstartó zárolva van, vagy nem fut jelszókezelő ügynök, ezért a kulcs a hálózat beállításfájljába került, az /etc/NetworkManager mappába, amelyet csak rendszergazdák olvashatnak.
nm-vpn-secrets-unread = A kapcsolat mentése nem sikerült: egyik jelszókezelő ügynök sem adta meg a már mentett jelszavakat, és nélkülük a mentés törölhetne egyet. Jelentkezzen ki, majd be, és írja be újra a jelszót.
nm-save-no-bus = A beállítások mentése nem sikerült: a NetworkManager nem fut.
nm-connection-gone = Ez a kapcsolat már nem létezik: egy másik program vagy felhasználó törölte. Ha még szüksége van rá, hozza létre újra.
nm-not-written = A NetworkManager nem tudta menteni a kapcsolatot, ezért semmi sem változott. Ellenőrizze, hogy a lemez nem telt-e meg, és nem írásvédett-e, majd próbálja újra. A NetworkManager üzenete: { $why }
nm-settings-changed = A hálózat beállításai közben megváltoztak. Próbálja újra.
nm-key-not-forgotten = A megjegyzés beállítása nem változott: nem fut jelszókezelő ügynök, amely eltávolítaná a kulcsot a kulcstartóból.
nm-remember-shared = A kapcsolódás nem történt meg: a hálózat beállításait a számítógép más felhasználói is használják, ezért a megjegyzés itt nem kapcsolható ki.
nm-remember-shared-kept = A megjegyzés beállítása nem változott: a hálózat beállításait a számítógép más felhasználói is használják.
nm-wifi-held = A Wi-Fi-t a számítógép egyik kapcsolója tartja kikapcsolva. Kapcsolja be ott.
nm-hotspot-not-running = A hotspot nem fut.
nm-hotspot-not-shared = A hotspot nem indult el ({ $name }): a számítógép nem tudta megosztani a kapcsolatát. Ehhez dnsmasq kell, és lehet, hogy nincs telepítve.
nm-hotspot-no-password = A hotspot nem indult el ({ $name }): nem érkezett meg a mentett jelszava. Írjon be egy jelszót a Hotspot létrehozása ablakban.
nm-hotspot-failed = A hotspot nem indult el ({ $name }). Lehet, hogy a hálózati kártya nem tud hotspotot indítani a kiválasztott sávban: próbáljon ki egy másikat a Hotspot létrehozása ablakban.
nm-no-vpn-plugin = A NetworkManagerhez egyetlen VPN-bővítmény sincs telepítve.
nm-network-profile = { $ssid } ({ $profile })
nm-key-rejected = { $name } nem fogadta el a kulcsot.
nm-wpa3-gone = A hálózat a mentése óta WPA3-ról WPA2-re váltott: { $name }. Ha erre számított, felejtse el a hálózatot, majd kapcsolódjon újra.
nm-key-not-given = A kapcsolódás nem történt meg ({ $name }): nincs megadva kulcs.
nm-secret-not-given = A kapcsolódás nem történt meg ({ $name }): nincs megadva jelszó vagy kulcs.
nm-no-saved-secret = { $name } jelszót vagy kulcsot kért, de nincs ilyen mentve.
nm-login-rejected = A hálózat kiszolgálója nem fogadta el a bejelentkezést: { $name }
nm-not-found = Nem található: { $name }
nm-no-address = { $name } nem adott címet ennek a számítógépnek.
nm-could-not-connect = A Reprise nem tudott kapcsolódni ide: { $name }
nm-no-secret = Ehhez a kapcsolathoz jelszó kell, de nincs megadva.
# $command is for a shell. It holds the word NAME, which is not translated.
nm-vpn-not-private =
    Ez a VPN csak olyan kapcsolattal működik, amelyet a számítógép minden felhasználója használhat. Futtassa ezt egy terminálban, a NAME helyére írja a kapcsolat nevét, majd kapcsolódjon újra:
    { $command }
nm-not-ready = A hálózati kártya nem áll készen. Ellenőrizze, hogy be van-e kapcsolva, és nincs-e letiltva, majd próbálja újra.

wifiprops-title = { $name } tulajdonságai
wifiprops-name = Hálózat neve:
wifiprops-security = Biztonság:
wifiprops-security-wep = WEP
wifiprops-security-owe = Enhanced Open
wifiprops-login = &Belépés...
wifiprops-auto = &Automatikus kapcsolódás, ha a hálózat elérhető
