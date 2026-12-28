# Remote Desktop

Reprise has an RDP server, `reprise-rdp`, built on [IronRDP](https://github.com/Devolutions/IronRDP). Another computer can use your session, and your windows move between this screen and that one. Under `reprise-login`, several users can log in remotely at once. Nothing listens until you turn it on.

## Turn on Remote Desktop

> [!WARNING]
> Remote Desktop takes network logins and has had no formal security review. Keep it on your home network, or reach it over a VPN such as Tailscale or WireGuard. Do not open the port to the internet.

To share your session, open Settings > Remote Desktop and turn on Allow remote connections to this computer. The lines below show the address, the port (3389 by default), the video encoder and, if the server does not start, why.

Reprise opens no port in your firewall. If you run one, allow the port only from networks you trust, such as your LAN or `tailscale0`. With `ufw` and a LAN of 192.168.1.x:

    sudo ufw allow from 192.168.1.0/24 to any port 3389 proto tcp

Under `reprise-login`, the login manager takes the connections ([Remote logins](#remote-logins)).

## Connect from a client

`xfreerdp3`, Remmina and `mstsc` work with Reprise. On your first connection, compare the certificate fingerprint with the one on Settings > Remote Desktop before you accept it.

**FreeRDP 3**, from a terminal:

    xfreerdp3 /v:HOST /u:USER /sec:tls

`HOST` is the address from Settings, with `:PORT` after it when the port is not 3389.

- `/multimon` puts each screen on its own client monitor.
- `/dynamic-resolution` resizes the client's screen with its window in lock mode.
- `/sound:latency:20` lowers the sound delay from about 110 to about 65 ms.
- Versions before 3.32.2 on x86 can show dotted fringes on coloured edges. Upgrade, use a window width divisible by 32, or set the picture quality to Speed.

**Remmina:** add an RDP profile with the address, your login name and your password. Set Security protocol negotiation to TLS protocol security, and leave Colour depth at Automatic so that it uses H.264.

**`mstsc`** has two ways:

- With `reprise-login` and a [Remote Desktop password](#remote-desktop-password), its own dialog is enough. It shows a SHA-1 thumbprint: pick that in the certificate's list in Settings to compare.
- Without one, the dialog sends no password and the logon is refused. Use an `.rdp` file with `username:s:USER` and a `password 51:b:` line that holds your password encrypted for your account on the client (the hex string that `ConvertFrom-SecureString` makes from it as a secure string). A credential saved in `mstsc` or with `cmdkey` does not help.

Ctrl+Alt+End on a client opens the security page, as Ctrl+Alt+Delete usually stays with the client's own computer.

After a fourth failed login from an address, further tries wait longer ([security.md](security.md#remote-desktop)).

### Key exchange

The connection's keys come from the post-quantum X25519MLKEM768 hybrid or from P-384. A client with neither fails the TLS handshake. For such a client, set `[remote_desktop] allow_256_bit_key_exchange = true`, which also offers X25519 and P-256. Clients without the hybrid, `mstsc` included, then use X25519 instead of P-384. Under `reprise-login`, set it in `/etc/reprise/login.toml` and run `sudo systemctl restart reprise-login-rdp`.

## Which password to use

A client logs in with TLS or NLA (Network Level Authentication). With TLS it sends your password over the encrypted connection, and Reprise checks it as your login password. NLA proves that the client knows a password without sending it. That cannot work with your login password, so NLA needs a separate Remote Desktop password.

| Server | Client set to TLS | Client set to NLA |
|---|---|---|
| Your session (Settings > Remote Desktop) | Your login password | Refused |
| `reprise-login`, no Remote Desktop password | Your login password | Refused |
| `reprise-login`, with Remote Desktop password | Your login password | Your Remote Desktop password |

When a client offers both, Reprise picks NLA if you have a Remote Desktop password, else TLS. In `xfreerdp3`, `/sec:nla` and `/sec:tls` force one.

`mstsc` first sends only nine characters of the name you typed, `HOST\` included. If they fit another user who has a Remote Desktop password, you are offered NLA without having one. Leave out `HOST\`, or set a Remote Desktop password.

## What works on the client

### Screens and display

With several monitors (`xfreerdp3 /multimon`), each screen gets a monitor of its own. In a single window, or with fewer monitors than screens, all screens stand side by side. Plugging a monitor in or out here changes the client's picture without a new connection.

### When no monitor is connected

With Remote Desktop on, a standby screen keeps your desktop running without a monitor, as on a headless computer. It takes the last monitor's size, scale and position, else those of the first `[[outputs]]` entry (the primary one if set), else 1920x1080 at scale 1. A monitor that connects again takes its place.

### Keyboard and mouse

Keys go by position and use this computer's keyboard layout. Caps Lock and Num Lock follow the client. Five mouse buttons and both scroll directions work.

### Copy and paste

Text (up to 16 MiB as UTF-16) and pictures (up to 64 MiB) copy both ways. Files do not. Nothing crosses while the session is locked, and what a password manager marks as secret stays in the session.

### Sound

With Play sound on the remote computer (`sound`) on, sound plays on the clients instead of here, through a "Remote client" output that is the default while one is connected. In lock mode this computer stays silent either way.

## Choose a video encoder and quality

The server tries the H.264 encoders at start: VA-API (Intel and AMD), NVENC (NVIDIA), Vulkan, then x264 on the CPU. Automatic takes the first that works. Pick another under Video encoder (`encoder`) on Settings > Remote Desktop; one that does not work here is greyed. None (RemoteFX) sends bitmaps, as clients without H.264 always get.

Picture quality runs from Speed to Sharp. At Balanced and Sharp, VA-API, NVENC and x264 send full colour (AVC444), which keeps small coloured text sharp. Frame rate (`frame_rate`) is 30, 60, 120 or 144, at most the screen's refresh rate. Changes apply at once.

## What this screen shows while connected

While connected, this computer's screen (`laptop_screen`) on Settings > Remote Desktop has two choices. In both, a red dot in the tray marks the sharing, and Show a red border while a remote computer is connected (`capture_border`) adds a border. The computer does not sleep meanwhile, and closing a laptop's lid only darkens its panel.

### Lock mode

Locks and fits the remote window is the default. This computer locks, and your windows move to the client's screens: one for each client monitor, at its size and scale, or one that fits its window.

- The first client sets the screens, and others see them scaled to their windows. When it leaves, the next one takes over.
- The client's screens lock after `[idle] lock_after` without remote input, from Start > Lock or with the lock key ([security.md](security.md#lock-mode)).
- The lock screen here says since when and from which address the session is in use. Unlocking it ends every remote connection and brings your windows back.
- When the last client leaves, this computer stays locked.

With `[power] locker` set there is no lock mode, and Stays on applies.

### Show mode

With Stays on (`laptop_screen = "show"`), this computer's screen, keyboard and mouse keep working.

When the last client leaves, the session locks. Clear Lock this computer when the last one disconnects (`lock_on_leave`) to leave it unlocked. If the client was lost because a monitor changed, locking waits for Wait before locking on a screen change (`lock_grace_s`, 5 seconds).

When this computer switches to another login (Switch User or Ctrl+Alt+F2), its clients are disconnected. One that connects again gets screens of its own, as in lock mode.

## Disconnecting

- **Here:** Connected computers on Settings > Remote Desktop lists the clients, each with Disconnect. Turning Remote Desktop off ends them all, and locks the session unless `lock_on_leave` is off.
- **On the client:** Disconnect stands in place of Switch User on Log Off and the security page, in place of Stand By on Turn Off, and first in Glass's Shut down menu. It ends every client and leaves the session running and locked here.

Up to `max_viewers` computers (4 by default) can be connected at once. With `second_client = "replace"`, a new login ends the others.

## Remote logins

Under `reprise-login`, any user in `reprise-remote` can log in over RDP, logged in here or not ([install.md](install.md#turn-on-remote-logins) has the steps). The settings of the computer are on Settings > Login Manager and need an administrator's password.

Connect with your user name and the password from [Which password to use](#which-password-to-use). NLA accepts `user`, `.\user`, `HOST\user`, `user@host` and `user@`.

### Remote Desktop password

Open User Accounts, your account's Properties and the Password tab to create, change or remove your Remote Desktop password. User Accounts... on Settings > Remote Desktop opens that tab. Each user sets their own, and only a member of `reprise-remote` can, while remote logins are on.

It needs at least 12 characters, must differ from your login password and can't be a common one. Reprise can store it only as a weak hash, so pick a strong one ([security.md](security.md#remote-desktop-password)). Locking your login password does not clear it.

### Background and local sessions

- **You have a session,** here or in the background: the client joins it, with your settings.
- **You have none:** one starts in the background. This computer's screen stays with the login screen or whoever uses it.
- **You log in here later:** your background session comes to the monitor. Switch User sends it back to the background, locked, for a remote login to join.

Up to `max_sessions` sessions (8 by default) run at once, local ones included. With an expired password, log in here first.

### Leaving

A background session keeps running when you disconnect. End disconnected sessions after (`end_disconnected_after`) logs it off after that idle time, unsaved work included. The local session never ends this way.

## Check the logs

Settings > Remote Desktop names the last client that the server refused, with when and why. The journal has the rest. For your session's server:

    journalctl --user -b -u app-org.reprise.RemoteDesktop

For remote logins under `reprise-login`:

    journalctl -b -u reprise-login -u reprise-login-rdp -u reprise-login-rdp.socket
    journalctl --user -b -u reprise-rdp-handover

Common entries:

- `cannot listen on port N: ...`: another program holds the port. The server stays on its old port, or tries again every 10 seconds if it has none.
- `ADDRESS: refused USER: the client sent no password; ...`: the client uses TLS and sent the user name alone. See `mstsc` under [Connect from a client](#connect-from-a-client).
- `ADDRESS: refused: the client requires NLA or RDP security; choose TLS security in its settings`: switch the client to TLS.
- `ADDRESS: refused: the client left when offered TLS security, so it requires NLA, ...`: set a Remote Desktop password for that user, or switch the client to TLS.
- `ADDRESS: closed; IP has N s of back-off left after failed logins`: too many failed logins from that address.
- `a remote login from ADDRESS did not reach its session within 8s`: the session started too slowly, as the first one after a boot can. It goes on starting, so log in again to join it.
- `pam_unix(reprise-rdp:account): setuid failed: Operation not permitted`: harmless, at each accepted password.
- `the encoder probe ended without an answer` or `the encoder probe: it did not end in time`: a graphics driver crashed or hung. The server tests again after 1 s and 10 s; until one test succeeds, clients get bitmaps.
- `encoder NAME is unavailable here; using LABEL`, `LABEL failed, using LABEL instead` and `H.264 failed, sending bitmaps from now on`: the encoder needs a package from [install.md](install.md#optional).
