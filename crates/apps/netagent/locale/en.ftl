# The network secret agent: the box that asks for a network's key.

## Window
netagent-title = Network Passwords

## Wi-Fi box
netagent-wifi-title = Connect to { $network }
netagent-wifi-intro = The network "{ $network }" needs a network key (also called a WPA key or passphrase).
netagent-wep-intro = The network "{ $network }" needs a WEP key.
netagent-eap-intro = "{ $network }" needs your password to log on.
netagent-key-password-intro = "{ $network }" needs the password of your private key to log on.
# $secret is "password" for a password, else "key".
netagent-wifi-again = { $secret ->
    [password] The password for "{ $network }" was not accepted. Type it again.
   *[key] The key for "{ $network }" was not accepted. Type it again.
}
netagent-wps = You can also press the WPS button on the router.
netagent-key = Network &key:
netagent-wep-key = &WEP key:
netagent-password = &Password:
netagent-key-password = Private key pass&word:
netagent-show = &Show characters
netagent-remember = &Remember this password
netagent-shared = This connection isn't yours alone, so its settings decide whether the password is kept.
netagent-no-keyring = No keyring is running, so this password can't be remembered.
netagent-caps = Caps Lock is on.
netagent-psk-rule = A WPA key is 8 to 63 characters, or 64 hexadecimal digits.
netagent-connect = &Connect

## Balloon
netagent-timed-out = The request for the password of { $network } timed out.

## Keyring item names, as a keyring manager lists them
netagent-item = Network secret for { $id }/{ $setting }/{ $key }
netagent-vpn-item = VPN { $key } secret for { $id }/{ $service }/{ $setting }
