# The network secret agent: the box that asks for a network's key.

## Window
netagent-title = Network Passwords

## Wi-Fi box
netagent-wifi-title = Connect to { $network }
netagent-wifi-intro = The network '{ $network }' needs a network key (also called a WPA key or passphrase).
netagent-wep-intro = The network '{ $network }' needs a WEP key.
netagent-eap-intro = '{ $network }' needs your password to log on.
netagent-eap-intro-as = '{ $network }' needs the password for '{ $identity }' to log on.
netagent-key-password-intro = '{ $network }' needs the password of your private key to log on.
netagent-card-intro = '{ $network }' needs your smart card's PIN to log on. Insert the card and type the PIN.
netagent-tls-intro = '{ $network }' needs the password of your private key and your smart card's PIN to log on.
netagent-tls-again = The private key password or the PIN for '{ $network }' was not accepted. Type them again.
netagent-dsl-intro = The PPPoE connection '{ $network }' needs your password.
netagent-adsl-intro = The DSL connection '{ $network }' needs your password.
netagent-mobile-intro = The mobile broadband connection '{ $network }' needs your password.
netagent-pin-intro = The SIM card for '{ $network }' is locked. Type its PIN to unlock it.
netagent-macsec-intro = The MACsec connection '{ $network }' needs its pre-shared key (CAK).
# $ckn is the key's name, up to 64 hexadecimal digits.
netagent-macsec-ckn = Key name (CKN): { $ckn }
# $secret is "password" for a password, "pin" for a SIM card's or smart card's PIN, else "key".
netagent-wifi-again = { $secret ->
    [password] The password for '{ $network }' was not accepted. Type it again.
    [pin] The PIN for '{ $network }' was not accepted. Type it again.
   *[key] The key for '{ $network }' was not accepted. Type it again.
}
netagent-wps = You can also press the WPS button on the router.
netagent-key = Network &key:
netagent-wep-key = &WEP key:
netagent-password = &Password:
netagent-pin = &PIN:
netagent-key-password = Private key pass&word:
netagent-card-pin = Smart card &PIN:
# $card is the smart card's name, when a box asks the PINs of several cards.
netagent-card-pin-named = PIN for { $card }:
netagent-cak = &Key (CAK):
netagent-show = &Show characters
# $what is "key" for a Wi-Fi network key, "pin" for a SIM card's or smart card's PIN, "password"
# for any other password, "keys" in a WireGuard box asking several; the same in netagent-shared and
# netagent-no-keyring.
netagent-remember = { $what ->
    [key] &Remember this key
    [keys] &Remember these keys
    [pin] &Remember this PIN
   *[password] &Remember this password
}
netagent-shared = { $what ->
    [key] This connection isn't yours alone, so its settings decide whether the key is kept.
    [keys] This connection isn't yours alone, so its settings decide whether the keys are kept.
    [pin] This connection isn't yours alone, so its settings decide whether the PIN is kept.
   *[password] This connection isn't yours alone, so its settings decide whether the password is kept.
}
netagent-no-keyring = { $what ->
    [key] No keyring is running, so this key can't be remembered.
    [keys] No keyring is running, so these keys can't be remembered.
    [pin] No keyring is running, so this PIN can't be remembered.
   *[password] No keyring is running, so this password can't be remembered.
}
netagent-no-sim = This connection isn't tied to one SIM card, so its PIN can't be remembered.
netagent-caps = Caps Lock is on.
# Enter came after keys typed before the box was ready; $what as in netagent-remember,
# "passwords" in a VPN box asking several, or "typed" in an 802.1X box asking several.
netagent-retype = { $what ->
    [key] Keys came too early, so the key was cleared.
    [keys] Keys came too early, so the keys were cleared.
    [pin] Keys came too early, so the PIN was cleared.
    [passwords] Keys came too early, so the passwords were cleared.
    [typed] Keys came too early, so what you typed was cleared.
   *[password] Keys came too early, so the password was cleared.
}
netagent-psk-rule = A WPA key is 8 to 63 characters, or 64 hexadecimal digits.
netagent-pin-rule = A PIN is 4 to 8 digits.
netagent-cak-rule = A MACsec key is 32 hexadecimal digits.
# "Half a minute" is the agent's repeat window, counted from the answer (answered::REPEAT_WITHIN).
netagent-macsec-note = A wrong key still connects, but passes no traffic. To type it again, connect again within half a minute.
netagent-connect = &Connect

## WireGuard box
# $what is "private" when only the private key is asked, "preshared" when only one peer's
# preshared key is, else "keys"; the same in netagent-wg-again.
netagent-wg-intro = { $what ->
    [private] The WireGuard connection '{ $network }' needs its private key.
    [preshared] The WireGuard connection '{ $network }' needs the preshared key below.
   *[keys] The WireGuard connection '{ $network }' needs the keys below.
}
netagent-wg-again = { $what ->
    [private] The private key for the WireGuard connection '{ $network }' was not accepted. Type it again.
    [preshared] The preshared key for the WireGuard connection '{ $network }' was not accepted. Type it again.
   *[keys] The keys for the WireGuard connection '{ $network }' were not accepted. Type them again.
}
netagent-wg-private = &Private key:
# $peer is the start of the peer's public key.
netagent-wg-preshared = Preshared key for peer { $peer }…:
netagent-wg-rule = A WireGuard key is 44 characters of base64 ending in "=".

## VPN box
netagent-vpn-title = Connect to { $network }
netagent-vpn-intro = Type the password for the VPN connection '{ $network }'.
netagent-vpn-again = The password for the VPN connection '{ $network }' was not accepted. Type it again.

## Balloons
# $secret is "pin" after a box asking a SIM card's or smart card's PIN, "key" for a Wi-Fi network
# key or a MACsec key, else "password".
netagent-timed-out = { $secret ->
    [pin] The request for the PIN of { $network } timed out.
    [key] The request for the network key of { $network } timed out.
   *[password] The request for the password of { $network } timed out.
}
# $secret is "pin" for a SIM card's or smart card's PIN, "key" for a Wi-Fi network key or a MACsec
# key, else "password".
netagent-balloon = { $secret ->
    [pin] { $network } needs a PIN to connect.
    [key] { $network } needs a network key to connect.
   *[password] { $network } needs a password to connect.
}
netagent-balloon-action = Connect...

## Keyring item names, as a keyring manager lists them
netagent-item = Network secret for { $id }/{ $setting }/{ $key }
netagent-vpn-item = VPN { $key } secret for { $id }/{ $service }/{ $setting }
