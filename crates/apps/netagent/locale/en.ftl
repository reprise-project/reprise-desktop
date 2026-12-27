# The network secret agent: the box that asks for a network's key.

## Window
netagent-title = Network Passwords

## Wi-Fi box
netagent-wifi-title = Connect to { $network }
netagent-wifi-intro = The network '{ $network }' needs a network key (also called a WPA key or passphrase).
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
netagent-again = '{ $network }' did not accept it. Type it again.
netagent-eap-again = Logging on to '{ $network }' failed. Type the password again. If it was right, click Cancel and check the user name and the domain in the connection's properties.
netagent-wps = You can also press the WPS button on the router.
netagent-key = Network &key:
netagent-password = &Password:
netagent-pin = &PIN:
netagent-key-password = Private key pass&word:
netagent-card-pin = Smart card &PIN:
# $card is the smart card's name, when a box asks the PINs of several cards.
netagent-card-pin-named = PIN for { $card }:
netagent-cak = &Key (CAK):
netagent-show = &Show characters
netagent-remember = &Remember
netagent-shared = This connection isn't yours alone, so its settings decide whether this is kept.
netagent-no-keyring = No keyring is running, so this can't be remembered.
netagent-no-sim = This connection isn't tied to one SIM card, so its PIN can't be remembered.
netagent-pin-rule = A PIN is 4 to 8 digits.
netagent-cak-rule = A MACsec key is 32 hexadecimal digits.
# "Half a minute" is the agent's repeat window, counted from the answer (answered::REPEAT_WITHIN).
netagent-macsec-note = A wrong key still connects, but passes no traffic. To type it again, connect again within half a minute.
netagent-connect = &Connect

## WireGuard box
netagent-wg-intro = The WireGuard connection '{ $network }' needs the keys below.
netagent-wg-private = &Private key:
# $peer is the start of the peer's public key.
netagent-wg-preshared = Preshared key for peer { $peer }…:
netagent-wg-rule = A WireGuard key is 44 characters of base64 ending in "=".

## VPN box
netagent-vpn-title = Connect to { $network }
netagent-vpn-intro = Type the password for the VPN connection '{ $network }'.
netagent-vpn-again = The password for the VPN connection '{ $network }' was not accepted. Type it again.

## Balloons
netagent-timed-out = The request for { $network } timed out.
# $secret is "pin" for a SIM card's or smart card's PIN, "key" for a Wi-Fi network key or a MACsec
# key, else "password".
netagent-balloon = { $secret ->
    [pin] { $network } needs a PIN to connect.
    [key] { $network } needs a network key to connect.
   *[password] { $network } needs a password to connect.
}
netagent-balloon-action = Connect...
netagent-balloon-failed = Reprise could not connect to { $network }. Open Network Connections to try again.

## Keyring item names, as a keyring manager lists them
netagent-item = Network secret for { $id }/{ $setting }/{ $key }
netagent-vpn-item = VPN { $key } secret for { $id }/{ $service }/{ $setting }
