# Network Connections: the connection list, status, key and VPN dialogs, the hotspot and the tray.

# The connection list, as a screen reader calls it
folder-list = Connections

## Create Hotspot
hotspot-title = Create Hotspot
hotspot-intro = Share this computer's connection with other devices over Wi-Fi.
hotspot-ssid = Network &name:
hotspot-password = &Password:
hotspot-security = Se&curity:
hotspot-security-wpa2 = WPA2 Personal
hotspot-security-wpa3 = WPA3 Personal
hotspot-band = &Band:
hotspot-band-automatic = Automatic
hotspot-band-24 = 2.4 GHz
hotspot-band-5 = 5 GHz
hotspot-hint = The password takes 8 to 63 characters.
hotspot-start = &Start
hotspot-warning = Starting the hotspot disconnects this computer from { $joined }. It stays off that network until the hotspot stops.

## Window and dialogs
network-title = Network Connections
network-status-title = Status
network-delete-title = Confirm Connection Delete
network-rename-refused = Could not rename { $name }
network-delete-text = Are you sure you want to delete the connection '{ $name }'?
network-import-title = Import
network-choose-file-title = Choose File
network-open = Open
network-filter-vpn = VPN Files (*.conf;*.ovpn;*.pcf)
network-filter-keys = Certificates and Keys (*.crt;*.pem;*.key)
network-filter-all = All Files (*.*)
network-import-commands = NetworkManager cannot run these lines of the file: { $lines }. A firewall rule or kill switch in them is not set up.
network-import-too-big = { $path } is too large for a connection file.
network-import-unreadable = { $path } could not be read: { $why }.

## Import plan
# $kind is the plugin's name ("openvpn"), $package the system package that installs it ("network-manager-openvpn").
import-plugin-missing =
    { $kind ->
        [openvpn] This is an { $label } file, and NetworkManager's { $label } plugin is not installed. Install { $package }, then import the file again.
       *[other] This is a { $label } file, and NetworkManager's { $label } plugin is not installed. Install { $package }, then import the file again.
    }
# $package is the system package of NetworkManager's OpenVPN plugin.
import-no-plugin = No VPN plugin for NetworkManager is installed. Install the plugin for your VPN ({ $package }, for one), then import the file again.

## Wireless network chooser
chooser-hidden-network = Connect to a hidden network...
chooser-intro =
    Click an item in the list below to connect to a wireless network in range
    or to get more information.
chooser-heading = Choose a wireless network
# The network list, as a screen reader calls it
chooser-list = Wireless networks
chooser-connecting = Connecting
chooser-connected = Connected
chooser-automatic = Automatic
chooser-manual = Manual
chooser-security-open = Unsecured wireless network
chooser-security-owe = Security-enabled wireless network (Enhanced Open)
chooser-security-wpa2 = Security-enabled wireless network (WPA2)
chooser-security-wpa3 = Security-enabled wireless network (WPA3)
chooser-security-enterprise = Security-enabled wireless network (802.1X)
chooser-security-configure = This network requires configuration
chooser-security-wep-saved = Security-enabled wireless network (WEP)
chooser-connect = &Connect
chooser-disconnect = &Disconnect
chooser-forget = &Forget this network
chooser-properties = &Properties
chooser-forget-title = Forget Network
# $name is the network, $profiles how many saved profiles it has, $shared "yes" when every user of the computer shares one, $secret what it signs in with: "key", "password" (802.1X) or "none" (an open network).
chooser-forget-ask =
    { $shared ->
        [yes]
            { $secret ->
                [password]
                    { $profiles ->
                        [one] Forget { $name }? Its saved password and settings are deleted for every user of this computer.
                       *[other] Forget { $name }? Its { $profiles } saved profiles, with their passwords and settings, are deleted for every user of this computer.
                    }
                [none]
                    { $profiles ->
                        [one] Forget { $name }? Its saved settings are deleted for every user of this computer.
                       *[other] Forget { $name }? Its { $profiles } saved profiles are deleted for every user of this computer.
                    }
               *[key]
                    { $profiles ->
                        [one] Forget { $name }? Its saved key and settings are deleted for every user of this computer.
                       *[other] Forget { $name }? Its { $profiles } saved profiles, with their keys and settings, are deleted for every user of this computer.
                    }
            }
       *[no]
            { $secret ->
                [password]
                    { $profiles ->
                        [one] Forget { $name }? Its saved password and settings are deleted.
                       *[other] Forget { $name }? Its { $profiles } saved profiles, with their passwords and settings, are deleted.
                    }
                [none]
                    { $profiles ->
                        [one] Forget { $name }? Its saved settings are deleted.
                       *[other] Forget { $name }? Its { $profiles } saved profiles are deleted.
                    }
               *[key]
                    { $profiles ->
                        [one] Forget { $name }? Its saved key and settings are deleted.
                       *[other] Forget { $name }? Its { $profiles } saved profiles, with their keys and settings, are deleted.
                    }
            }
    }
chooser-tasks = Network Tasks
chooser-refresh = Refresh network list
chooser-set-up = Set up a wireless network for a home or small office
chooser-related = Related Tasks
chooser-learn = Learn about wireless networking
chooser-order = Change the order of preferred networks
chooser-advanced = Change advanced settings

## Network Connections folder
folder-type-lan = LAN or High-Speed Internet
folder-type-vpn = Virtual Private Network
folder-starting-hotspot = Starting hotspot
folder-connected = Connected
folder-connecting = Connecting
folder-disconnected = Disconnected
folder-disable = &Disable
folder-enable = &Enable
folder-status = Stat&us
folder-repair = &Repair
folder-view-wireless = &View Available Wireless Networks
folder-stop-hotspot = Stop &Hotspot
folder-create-hotspot = Create &Hotspot...
folder-disconnect = &Disconnect
folder-connect = &Connect
folder-delete = &Delete
folder-rename = Rena&me
folder-properties = &Properties
folder-saved-keys = Saved Network &Keys...
folder-task-wireguard = Create a WireGuard connection
folder-task-import = Import a VPN connection
folder-task-hotspot = Create a hotspot
folder-task-keys = Manage saved network keys
folder-task-disable = Disable this network device
folder-task-enable = Enable this network device
folder-task-repair = Repair this connection
folder-task-wireless = View available wireless networks
folder-task-rename = Rename this connection
folder-task-status = View status of this connection
folder-task-properties = Change settings of this connection
folder-task-connect = Connect this VPN
folder-task-disconnect = Disconnect this VPN
folder-task-delete = Delete this connection
folder-tasks = Network Tasks
folder-other-places = Other Places
folder-control-panel = Control Panel
folder-documents = Documents
folder-computer = Computer
folder-details = Details
folder-nm-not-running = NetworkManager is not running
folder-name = Network Connections
folder-system-folder = System Folder
folder-column-name = Name
folder-column-type = Type
folder-column-status = Status
folder-column-device = Device Name

## Network Connections under Glass: the command bar, then the details pane's facts
folder-cmd-organize = &Organize
folder-cmd-disable = Disa&ble this network device
folder-cmd-enable = &Enable this network device
folder-cmd-connect = &Connect this VPN
folder-cmd-disconnect = Dis&connect this VPN
folder-cmd-status = View &status of this connection
folder-cmd-repair = &Repair this connection
folder-cmd-wireless = View available &wireless networks
folder-cmd-create-hotspot = Create a &hotspot
folder-cmd-stop-hotspot = Stop the &hotspot
folder-cmd-wireguard = Create a Wire&Guard connection
folder-cmd-import = &Import a VPN connection
folder-fact-status = Status:
folder-fact-device = Device:
folder-fact-type = Type:
# count is how many connections the list shows.
folder-items =
    { $count ->
        [one] 1 item
       *[other] { $count } items
    }

## Connection status
status-tab-general = General
status-tab-support = Support
status-title = { $name } Status
status-elapsed-days =
    { $days ->
        [one] { NUMBER($days, useGrouping: "false") } day { $time }
       *[other] { NUMBER($days, useGrouping: "false") } days { $time }
    }
status-disabled = Disabled
status-cable-unplugged = Network cable unplugged
status-connected = Connected
status-acquiring = Acquiring network address
status-limited = Limited or no connectivity
status-not-connected = Not connected
status-dhcp = Assigned by DHCP
status-manual = Manually Configured
status-note-ok =
    Reprise did not detect problems with this
    connection. If you cannot connect, click
    Repair.
status-note-repair = Click Repair to try this connection again.
status-connection = Connection
status-status = Status:
status-duration = Duration:
status-speed = Speed:
status-speed-unknown = Unknown
status-signal = Signal Strength:
status-hotspot = Hotspot:
status-activity = Activity
status-sent = Sent
status-received = Received
status-bytes = Bytes:
status-per-second = Per second:
status-properties = &Properties...
status-disable = Disa&ble
status-view-wireless = &View Wireless Networks
status-connection-status = Connection status
status-address-type = Address Type:
status-ip = IP Address:
status-mask = Subnet Mask:
status-gateway = Default Gateway:
status-details = &Details...
status-repair = &Repair

## The Status sheet's Details box
details-title = Network Connection Details
details-heading = Network connection details:
details-mac = Physical Address
details-dhcp = DHCP Enabled
details-ip = IPv4 Address
details-mask = Subnet Mask
details-lease-obtained = Lease Obtained
details-lease-expires = Lease Expires
details-gateway = Default Gateway
details-dhcp-server = DHCP Server
details-dns = DNS Servers
details-ip6 = IPv6 Address
details-ip6-link-local = Link-local IPv6 Address
details-yes = Yes
details-no = No
# A lease time: the short date, then the clock.
details-when = { $date } { $time }

## A wired connection's TCP/IP Properties, from its Status sheet
ipprops-title = Internet Protocol (TCP/IP) Properties
ipprops-intro =
    You can get IP settings assigned automatically if your
    network supports this. Otherwise, ask your network
    administrator for the IP settings to use.
ipprops-auto-ip = &Obtain an IP address automatically
ipprops-manual-ip = U&se the following IP address:
ipprops-address = &IP address:
ipprops-mask = S&ubnet mask:
ipprops-gateway = &Default gateway:
ipprops-auto-dns = O&btain DNS server address automatically
ipprops-manual-dns = Us&e the following DNS server addresses:
ipprops-dns1 = &Preferred DNS server:
ipprops-dns2 = &Alternate DNS server:

## Tray menu and tooltip
tray-disable = Disa&ble
tray-enable = Ena&ble
tray-status = &Status
tray-repair = Re&pair
tray-stop-hotspot = Stop &Hotspot
tray-create-hotspot = Create &Hotspot...
tray-view-wireless = &View Available Wireless Networks
tray-open-folder = &Open Network Connections
tray-exit = E&xit
tray-signal-excellent = Excellent
tray-signal-very-good = Very Good
tray-signal-good = Good
tray-signal-low = Low
tray-signal-very-low = Very Low
tray-speed-gbps = { NUMBER($value, minimumFractionDigits: 1, maximumFractionDigits: 1) } Gbps
tray-speed-mbps = { NUMBER($value, minimumFractionDigits: 1, maximumFractionDigits: 1) } Mbps
tray-airplane-on = Airplane mode is on
tray-sign-in = Sign in to the network
tray-limited = Limited or no connectivity
tray-nm-not-running = NetworkManager is not running
tray-no-adapters = No network adapters
tray-disabled = Disabled
tray-cable-unplugged = A network cable is unplugged.
tray-speed-line = Speed: { $speed }
tray-status-connected = Status: Connected
tray-wifi-name = { $name } ({ $ssid })
tray-signal-line = Signal Strength: { $word }
tray-not-connected = Not connected
tray-sign-in-body = This network asks you to sign in before it lets you on the internet. Click here to open its sign-in page.
tray-balloon-connected = Connected
tray-balloon-connected-to =
    Connected to: { $ssid }
    Signal Strength: { $word }
tray-balloon-now-connected = { $name } is now connected

## Wireless network key dialog
key-title = Wireless Network Key
key-intro = The network '{ $ssid }' requires a network key (also called a WEP key or WPA key). A network key helps prevent unknown intruders from connecting to this network.
key-type-key = Type the key, and then click Connect.
key-retype = Keys came too early, so the key was cleared.
key-hidden-intro =
    Type the name of a network that does not broadcast it, and choose
    the security it uses.
key-network-key = Network &key:
key-confirm = C&onfirm network key:
key-ssid = Network &name (SSID):
key-security = &Security:
key-security-open = Open
key-security-psk = WPA-PSK
key-security-sae = WPA3-SAE
key-security-enterprise = Enterprise (802.1X)
key-next = &Next >
key-connect = &Connect
key-remember = &Remember this key
key-psk-rule = A WPA key is 8 to 63 characters, or 64 hexadecimal digits.
key-wep-rule = A WEP key is 5 or 13 characters, or 10 or 26 hexadecimal digits.
key-wep-passphrase-rule = A WEP passphrase is at most 64 characters.

## Enterprise network login dialog
eap-title = Enterprise Network Login
eap-intro = The network '{ $ssid }' asks for an 802.1X login. Type the details your network administrator gave you, and then click Connect.
eap-asked = { $secret ->
        [key] The key password is asked for as it connects.
       *[password] The password is asked for as it connects.
    }
eap-no-ca-warning = Not using a Certificate Authority (CA) certificate can result in connections to insecure, rogue Wi-Fi networks.
eap-domain-needed = A domain is needed so this network's server can be told apart from any other server the CA has certified.
eap-domain-partial = Enter the server's full domain, such as radius.example.org.
eap-method = &Authentication:
eap-anonymous = A&nonymous identity:
eap-ca = CA cer&tificate:
eap-system-ca = Use s&ystem CA certificates
eap-no-ca = No CA certificate is re&quired
eap-domain = &Domain:
eap-inner = &Inner authentication:
eap-user = &Username:
eap-password = &Password:
eap-cert = Us&er certificate:
eap-pkey = Private &key:
eap-pkey-password = Private key pass&word:
eap-show = &Show characters
eap-remember = &Remember this password
eap-retype = Keys came too early, so the password was cleared.
eap-connect = &Connect
eap-browse = Browse...
# What a screen reader calls a Browse... button here or on the OpenVPN sheet, by the field it fills.
browse-name = { $field ->
        [ca] Browse for the CA certificate
        [cert] Browse for the user certificate
        [key] Browse for the private key
        [static] Browse for the static key file
       *[other] Browse for a file
    }

## OpenVPN connection sheet
ovpn-auth-tls = Certificates (TLS)
ovpn-auth-password = Password
ovpn-auth-password-tls = Password with certificates (TLS)
ovpn-auth-static-key = Static key
ovpn-need-name = Type a name for the connection.
ovpn-need-gateway = Type the gateway's address.
ovpn-need-user = Type the user name.
ovpn-need-ca = Choose the CA certificate file.
ovpn-need-cert = Choose your certificate file.
ovpn-need-key = Choose your private key file.
ovpn-need-static-key = Choose the static key file.

## VPN sheets
vpn-tab-wireguard = WireGuard
vpn-tab-peers = Peers
vpn-tab-general = General
vpn-tab-authentication = Authentication
vpn-keep-key-cue = Leave empty to keep the saved key
vpn-asked-cue = Asked when it connects
vpn-keep-password-cue = Leave empty to keep the saved password
vpn-connection-name = Connection &name:
vpn-wg-title-new = New WireGuard Connection
vpn-wg-title = { $name } Properties
vpn-plugin-title = { $name } Properties
vpn-ovpn-title = { $name } Properties

## WireGuard sheet
wg-interface = &Interface:
wg-private-key = Private &key:
wg-generate = &Generate
wg-public-key = &Public key:
wg-addresses = &Addresses:
wg-dns = &DNS servers:
wg-listen-port = &Listen port:
wg-port-hint = Blank picks a free port.
wg-note =
    Separate several addresses or servers with commas.
    Search domains may go among the DNS servers.
wg-peer-new = (new peer)
wg-peer-line = Peer { $number }: { $what }
# The peer list, as a screen reader calls it
wg-peer-list = Peers
wg-add = A&dd
wg-remove = &Remove
wg-peer-group = Peer
wg-peer-public-key = P&ublic key:
wg-peer-preshared = Pre&shared key:
wg-peer-endpoint = &Endpoint:
wg-peer-allowed = Allowed &IPs:
wg-peer-keepalive = Keep&alive:
wg-keepalive-hint = seconds; blank for none

## Plugin VPN sheet
plugin-type = Type:
plugin-settings = &Settings, one key = value a line:
plugin-note = Passwords and keys are kept as they are.
plugin-need-name = Type a name for the connection.

## OpenVPN sheet
ovpn-gateway = &Gateway:
ovpn-type = &Type:
ovpn-user = &User name:
ovpn-password = &Password:
ovpn-note =
    Separate several gateways with commas.
    Settings not shown here are kept as they are.
ovpn-ca = &CA certificate:
ovpn-cert = &User certificate:
ovpn-key = Private &key:
ovpn-key-password = Key &password:
ovpn-static-group = Static key
ovpn-static-file = Key &file:
ovpn-direction = &Direction:
ovpn-direction-none = None
ovpn-local-ip = &Local IP:
ovpn-remote-ip = &Remote IP:
ovpn-browse = Browse...

## WireGuard file import and checks
wg-parse-line = Line { $number }: { $what }
wg-parse-section = { $line } is not a WireGuard section.
wg-parse-expected = expected Key = Variant.
wg-parse-number = { $what } must be a number.
wg-parse-port = ListenPort must be a port number.
wg-parse-keepalive = PersistentKeepalive is too large.
wg-parse-peer-setting = { $key } is not a peer setting.
wg-parse-before-interface = a setting before [Interface].
wg-parse-interface-setting = { $key } is not an interface setting.
wg-parse-no-interface = The file has no [Interface] section.
wg-check-name = Type a name for the connection.
wg-check-iface = The interface name must be 1 to 15 characters, with no spaces, / or :.
wg-check-port = The listen port must be a number from 1 to 65535, or empty.
wg-check-keepalive = Peer { $number }'s keepalive must be a number of seconds from 0 to 65535, or empty.
wg-check-private-key = The private key must be a 44-character WireGuard key. Click Generate for a new one.
wg-check-address = { $address } is not an address such as 10.0.0.2/24.
wg-check-dns = { $dns } is not a name server.
wg-check-kept-key = A saved key is kept only while every key is left as it is. Type this key again too, or clear the keys you changed.
wg-check-peer-public-key = Peer { $number }'s public key must be a 44-character WireGuard key.
wg-check-peer-preshared = Peer { $number }'s preshared key must be a 44-character WireGuard key, or empty.
wg-check-peer-endpoint = Peer { $number }'s endpoint must be host:port, such as vpn.example.org:51820.
wg-check-allowed = { $network } is not a network such as 0.0.0.0/0.

## Saved Network Keys
savedkeys-title = Saved Network Keys
savedkeys-intro = Your keyring keeps the key of each network below, so it connects without asking. Remove a network's key to have it asked for at the next connect.
savedkeys-list = Networks
savedkeys-remove = &Remove
savedkeys-reading = Reading your keyring...
savedkeys-removing = Removing the network's keys...
savedkeys-none = Your keyring keeps no network keys.
savedkeys-locked = Your keyring is locked, so the keys it keeps can't be shown. Open Saved Network Keys again in a moment to unlock it.
savedkeys-partly-locked = Some keys are in a keyring that stayed locked, so they aren't listed.
savedkeys-no-keyring = No keyring is running, so no network keys are kept in one.
savedkeys-failed = Your keyring could not be read: { $why }
savedkeys-not-removed = Some of this network's keys are still in your keyring.
# The name of a row whose connection was deleted while its key stayed in the keyring.
savedkeys-gone = Removed connection
# $shared is "yes" for a connection other users share, whose settings Remove leaves alone.
savedkeys-type = { $shared ->
    [yes] { $kind ->
        [wireless] Wireless, shared
        [wired] Wired, shared
        [vpn] VPN, shared
        [wireguard] WireGuard, shared
        [mobile] Mobile broadband, shared
        [dsl] DSL, shared
        [bluetooth] Bluetooth, shared
       *[other] Other, shared
    }
   *[no] { $kind ->
        [wireless] Wireless
        [wired] Wired
        [vpn] VPN
        [wireguard] WireGuard
        [mobile] Mobile broadband
        [dsl] DSL
        [bluetooth] Bluetooth
       *[other] Other
    }
}
savedkeys-remove-title = Remove Saved Key
# $what is "key", "password", "pin", "private-key" (a WireGuard private key, perhaps kept nowhere else) or "mixed" (several kinds).
savedkeys-remove-ask = { $what ->
    [password] Remove the saved password of { $name }? It is asked for at every connect from now on.
    [pin] Remove the saved PIN of { $name }? It is asked for at every connect from now on.
    [private-key] Remove the saved WireGuard private key of { $name }? Unless you have a copy of it, the connection can't be made until it gets a new key.
    [mixed] Remove the saved keys and passwords of { $name }? They are asked for at every connect from now on.
   *[key] Remove the saved key of { $name }? It is asked for at every connect from now on.
}
savedkeys-remove-ask-shared = { $what ->
    [password] Remove your saved copy of the password of { $name }? The connection is shared with other users, so its settings stay, and the next connect asks you for it.
    [pin] Remove your saved copy of the PIN of { $name }? The connection is shared with other users, so its settings stay, and the next connect asks you for it.
    [private-key] Remove your saved copy of the WireGuard private key of { $name }? Unless you have another copy of it, the connection can't be made until it gets a new key.
    [mixed] Remove your saved copies of the keys and passwords of { $name }? The connection is shared with other users, so its settings stay, and the next connect asks you for them.
   *[key] Remove your saved copy of the key of { $name }? The connection is shared with other users, so its settings stay, and the next connect asks you for it.
}
# The question for a row whose connection was deleted while its key stayed in the keyring.
savedkeys-remove-ask-gone = { $what ->
    [password] Remove the saved password of a connection that no longer exists?
    [pin] Remove the saved PIN of a connection that no longer exists?
    [private-key] Remove the saved WireGuard private key of a connection that no longer exists? Unless you have a copy of it, it is gone for good.
    [mixed] Remove the saved keys and passwords of a connection that no longer exists?
   *[key] Remove the saved key of a connection that no longer exists?
}

## Devices and secret agents
device-wired = Local Area Connection
device-wifi = Wireless Network Connection
device-numbered = { $name } { $number }
hotspot-line = Hotspot: { $summary }
hotspot-no-devices = { $ssid } (no devices)
hotspot-clients =
    { $ssid } ({ $count ->
        [one] 1 device
       *[other] { NUMBER($count, useGrouping: "false") } devices
    })
# $secret is "password" for an 802.1X login, else "key".
wifi-secret-unasked = { $secret ->
    [password] This network asks for its password each time it connects, and Reprise can't ask for it in this session.
   *[key] This network asks for its key each time it connects, and Reprise can't ask for it in this session.
}
wireguard-key-unasked = This connection asks for its keys when it connects, and Reprise can't ask for them in this session.
wireguard-too-many-keys = This connection asks for { NUMBER($count, useGrouping: "false") } keys each time it connects, and Reprise can ask for at most { NUMBER($max, useGrouping: "false") } at once.
vpn-secret-unasked = This connection asks for its password or key, and Reprise can't ask for it in this session.

## Failures reported by the NetworkManager side
nm-no-active-connection = NetworkManager answered with no active connection.
nm-no-login = The network was not saved: the login service names no user for this session, and a network joined here belongs to the user who joins it.
nm-no-login-profile = The connection was not saved: the login service names no user for this session, and a connection made here belongs to the user who makes it.
nm-import-not-own = The connection was not imported: it could not be made yours alone, and a connection imported here belongs to the user who imports it.
nm-import-unknown = The connection was imported, but Network Connections could not tell which connection the import added, so it was not made yours alone and every user of this computer may use it.
nm-import-no-uuid = The connection was imported, but nmcli did not say which connection it added, so it was not made yours alone and every user of this computer may use it.
nm-import-shared = { $name } was imported, but it could not be made yours alone, so every user of this computer may use it.
nm-import-failed = The file could not be imported.
nm-nmcli-failed = nmcli could not be started: { $why }
nm-not-active = That connection is not active.
nm-key-not-kept = The key was not changed: the keyring is locked or no secret agent is running, and only the keyring may keep this network's key.
nm-vpn-secret-not-kept = The connection was not saved: the keyring is locked or no secret agent is running, and only the keyring may keep the password or key typed for it.
nm-key-in-keyfile = The keyring is locked or no secret agent is running, so the key is kept in the network's settings file under /etc/NetworkManager, which only administrators can read.
nm-vpn-secrets-unread = The connection was not saved: no secret agent answered for the passwords it already has, and saving without them could remove one. Log off and on, then type the password again.
# $old, here and in the messages below, is "stays" when the keyring may still hold the password or key used before, else "gone".
nm-vpn-secret-unkept = { $old ->
    [stays] The connection was saved, but the keyring did not keep the password or key typed for it. It may still hold the old one, which the next connect would use. With the keyring unlocked, type the new one again.
   *[gone] The connection was saved, but the keyring did not keep the password or key typed for it. The next connect asks for it.
}
nm-private-key-unkept = The connection was saved, but the keyring did not keep its private key and may still hold the old one, which the next connect would use. Only the connection's Properties have the new key: with the keyring unlocked, press OK there again before you close them.
nm-wifi-key-unkept = { $old ->
    [stays] The settings were saved, but the keyring did not keep the key typed for this network. It may still hold the old one, which the next connect would use. With the keyring unlocked, type the new one again.
   *[gone] The settings were saved, but the keyring did not keep the key typed for this network. The next connect asks for it.
}
nm-key-unkept = { $old ->
    [stays] The key was not saved: the keyring did not keep it, and it could not be written to the network's settings file. The keyring may still hold the old key, which the network would use as it connects. With the keyring unlocked, type the new one again.
   *[gone] The key was not saved: the keyring did not keep it, and it could not be written to the network's settings file. The network asks for it as it connects.
}
nm-save-no-bus = The settings were not saved: NetworkManager is not running.
nm-settings-changed = The network's settings changed meanwhile. Try again.
nm-key-not-forgotten = Remember was not changed: no secret agent is running to remove the key from the keyring.
nm-remember-shared = The network was not connected: other users of this computer share its settings, so Remember can't be cleared for it.
nm-remember-shared-kept = Remember was not changed: other users of this computer share this network's settings.
nm-hotspot-not-running = The hotspot is not running.
nm-hotspot-not-shared = The hotspot { $name } did not start: this computer could not share its connection. Hotspots need dnsmasq, which may not be installed.
nm-hotspot-failed = The hotspot { $name } did not start. This adapter may not support a hotspot on the chosen band: try another band in Create Hotspot.
nm-no-vpn-plugin = No VPN plugin for NetworkManager is installed.
nm-network-profile = { $ssid } ({ $profile })
nm-key-rejected = The key for { $name } was not accepted.
nm-wpa3-gone = The security of { $name } changed from WPA3 to WPA2 since it was saved. If you expected that, forget the network and connect again.
nm-key-not-given = { $name } was not connected: no key was given.
nm-secret-not-given = { $name } was not connected: no password or key was given.
nm-no-saved-secret = { $name } asked for a password or key, and none is saved.
nm-login-rejected = The server for { $name } did not accept the login.
nm-not-found = { $name } could not be found.
nm-no-address = { $name } did not give this computer an address.
nm-could-not-connect = Reprise could not connect to { $name }.
nm-no-secret = This connection needs a password, and none was given.
nm-not-ready = The network adapter is not ready. Make sure it is turned on and enabled, then try again.

wifiprops-title = { $name } Properties
wifiprops-name = Network name:
wifiprops-security = Security:
wifiprops-security-wep = WEP
wifiprops-security-owe = Enhanced Open
wifiprops-keep-key-cue = Leave empty to keep the saved key
wifiprops-auto = Connect &automatically when this network is in range
