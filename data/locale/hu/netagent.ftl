# The network secret agent: the box that asks for a network's key.

## Window
netagent-title = Hálózati jelszavak

## Wi-Fi box
netagent-wifi-title = Kapcsolódás ide: { $network }
netagent-wifi-intro = „{ $network }” hálózati kulcsot kér (más néven WPA-kulcsot vagy jelszót).
netagent-eap-intro = „{ $network }” jelszót kér a bejelentkezéshez.
netagent-eap-intro-as = „{ $network }” a bejelentkezéshez ennek a felhasználónak a jelszavát kéri: „{ $identity }”
netagent-key-password-intro = „{ $network }” a titkos kulcs jelszavát kéri a bejelentkezéshez.
netagent-card-intro = „{ $network }” az intelligens kártya PIN-kódját kéri a bejelentkezéshez. Helyezze be a kártyát, és írja be a PIN-kódot.
netagent-tls-intro = „{ $network }” a titkos kulcs jelszavát és az intelligens kártya PIN-kódját kéri a bejelentkezéshez.
netagent-tls-again = „{ $network }” nem fogadta el a titkos kulcs jelszavát vagy a PIN-kódot. Írja be őket újra.
netagent-dsl-intro = Ehhez a PPPoE-kapcsolathoz jelszó kell: „{ $network }”
netagent-adsl-intro = Ehhez a DSL-kapcsolathoz jelszó kell: „{ $network }”
netagent-mobile-intro = Ehhez a mobil széles sávú kapcsolathoz jelszó kell: „{ $network }”
netagent-pin-intro = „{ $network }” SIM-kártyája zárolva van. A feloldásához írja be a PIN-kódját.
netagent-macsec-intro = Ehhez a MACsec-kapcsolathoz a közös kulcs (CAK) kell: „{ $network }”
# $ckn is the key's name, up to 64 hexadecimal digits.
netagent-macsec-ckn = A kulcs neve (CKN): { $ckn }
netagent-again = „{ $network }” nem fogadta el. Írja be újra.
netagent-eap-again = Nem sikerült bejelentkezni ide: „{ $network }”. Írja be újra a jelszót. Ha jó volt, kattintson a Mégse gombra, és ellenőrizze a felhasználónevet és a tartományt a kapcsolat tulajdonságai között.
netagent-wps = A router WPS gombját is megnyomhatja helyette.
netagent-key = Hálózati k&ulcs:
netagent-password = &Jelszó:
netagent-pin = &PIN-kód:
netagent-key-password = Titkos kulcs j&elszava:
netagent-card-pin = A kártya &PIN-kódja:
# $card is the smart card's name, when a box asks the PINs of several cards.
netagent-card-pin-named = PIN-kód ({ $card }):
netagent-cak = K&ulcs (CAK):
netagent-show = Karakterek me&gjelenítése
netagent-remember = &Megjegyzés legközelebbre
netagent-shared = Ezt a kapcsolatot mások is használják, ezért a beállításai döntik el, hogy ez megmarad-e.
netagent-no-keyring = Nem fut kulcstartó, ezért ez nem jegyezhető meg.
netagent-no-sim = Ez a kapcsolat nem egyetlen SIM-kártyához tartozik, ezért a PIN-kód nem jegyezhető meg.
netagent-pin-rule = A PIN-kód 4-8 számjegyből áll.
netagent-cak-rule = A MACsec-kulcs 32 hexadecimális számjegyből áll.
# "Half a minute" is the agent's repeat window, counted from the answer (answered::REPEAT_WITHIN).
netagent-macsec-note = Hibás kulccsal is létrejön a kapcsolat, de nem megy át rajta adat. Ha újra szeretné megadni, kapcsolódjon újra fél percen belül.
netagent-connect = &Kapcsolódás

## WireGuard box
netagent-wg-intro = Ehhez a WireGuard-kapcsolathoz az alábbi kulcsok kellenek: „{ $network }”
netagent-wg-private = &Titkos kulcs:
# $peer is the start of the peer's public key.
netagent-wg-preshared = Közös kulcs ({ $peer }… partner):
netagent-wg-rule = A WireGuard-kulcs 44 base64 karakterből áll, és „=” jelre végződik.

## VPN box
netagent-vpn-title = Kapcsolódás ide: { $network }
netagent-vpn-intro = Írja be ennek a VPN-kapcsolatnak a jelszavát: „{ $network }”
netagent-vpn-again = „{ $network }” nem fogadta el a VPN-jelszót. Írja be újra.

## Balloons
netagent-timed-out = Lejárt a kérés ideje: { $network }
# $secret is "pin" for a SIM card's or smart card's PIN, "key" for a Wi-Fi network key or a MACsec
# key, else "password".
netagent-balloon = { $secret ->
    [pin] { $network } PIN-kódot kér a kapcsolódáshoz.
    [key] { $network } hálózati kulcsot kér a kapcsolódáshoz.
   *[password] { $network } jelszót kér a kapcsolódáshoz.
}
netagent-balloon-action = Kapcsolódás...
netagent-balloon-failed = A Reprise nem tudott kapcsolódni ide: { $network }. A Hálózati kapcsolatok ablakban próbálhatja újra.

## Keyring item names, as a keyring manager lists them
netagent-item = Hálózati jelszó: { $id }/{ $setting }/{ $key }
netagent-vpn-item = VPN-jelszó ({ $key }): { $id }/{ $service }/{ $setting }
