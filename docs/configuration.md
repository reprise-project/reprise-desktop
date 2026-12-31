# Configuration

Reprise reads `~/.config/reprise/config.toml` and reads it again on every save. [`config.example.toml`](../config.example.toml) (installed at `/usr/share/doc/reprise/config.example.toml`) lists every key with its values and its default. A key that you leave out keeps its default.

[Reprise Settings](programs.md#reprise-settings) edits most keys in the same file and keeps your comments and their order. Some defaults depend on the interface ([interfaces.md](interfaces.md#defaults-by-interface)).

Run `reprise --config FILE` to use another file. Programs get its path in `REPRISE_CONFIG`.

## If the file has an error

- A value that is not valid keeps the one in force, and a notice names the key. A Start menu row with a mistake is left out.
- A file that is not valid TOML changes nothing. The notice gives the line and column; click it to open the file.
- If the file is broken when you log in, Reprise starts with the defaults. Until you repair it, Log Off ends no program that is left, and recent files, a clipboard history and thumbnails are not kept.

## Wallpaper

`[wallpaper] image` takes a picture file or a built-in name from `config.example.toml`. Reprise keeps a copy of your picture (up to 512 MB) in `$XDG_STATE_HOME/reprise/backgrounds` and shows it when the file is moved or deleted. A picture on an encrypted drive gets no copy, so the desktop colour shows until the drive is unlocked.

- **A picture for each desktop:** `desktops`.
- **A picture for one monitor:** `wallpaper` and `wallpaper_position` in its `[[outputs]]` entry, which win over the rest. Both are under Settings > Background > Use for.
- **The desktop colour alone:** `"none"` as the picture of a desktop or monitor.
- **A slideshow:** `slideshow` names a folder. Next Desktop Background in the desktop menu skips ahead.

`water` ripples the wallpaper after the pointer, clicks, icons and windows. The `ink`, `glow`, `sparks` and `neon` styles make it a fluid, which needs OpenGL ES 3 with half-float render targets:

- Drag on the empty desktop with the left button or fingers to stir. This takes the place of selecting icons by dragging.
- Tap for a burst, hold to pour, flick for a jet, twist two fingers for a whirlpool, and double-click or double-tap to clear.

## Monitors

An `[[outputs]]` entry sets up the connector `name`. With `monitor` it counts for that one monitor alone and wins over an entry without it, so each monitor that you plug in there can have its own. Monitors of one model that send no serial number count as one.

Settings and Set as Desktop Background add `monitor` to the entry that they change. To have that entry for every monitor on the connector, take the line out.

A touchscreen covers the monitor of its size. When it acts on another one, open Settings > Display, click its monitor and pick it under **Touch input**, or write a `[[touchscreens]]` entry with its `name` and `output`.

## Screen saver

`[screensaver] name` sets what `[idle] blank_after` starts: `blank` (default), `starfield`, `mystify`, `logo` or `photos`. `photos` shows the pictures in `folder` (default Pictures) and its subfolders.

A full-screen window holds the screen saver off, but lock, screen off and suspend go on unless the program inhibits idle. A game controller counts as no input: give such a game a window rule with `keep_awake = true`. A screen recording inhibits idle until it stops, or until two hours pass without input.

## Recording

`[recording]` sets codec, encoder, rate control and frame rate, `[screenshot]` the rest. Both are on Settings > Screen Capture. `reprise-record --probe` lists the encoders that work here.

A recording cut short by a full disk or a crash is kept, up to its last seconds.

## Remote Desktop

`[remote_desktop]` sets up the RDP server, which Settings > Remote Desktop turns on and off ([remote-desktop.md](remote-desktop.md)). Under `reprise-login`, `port` comes from the [login manager](#remote-logins).

## Login manager

`/etc/reprise/login.toml` configures `reprise-login` ([install.md](install.md#use-the-login-manager)). Settings > Login Manager edits it with an administrator's password and drops its comments. By hand, reload it with `sudo systemctl reload reprise-login`, or apply all of it with `sudo systemctl restart reprise-login`; open sessions stay. `journalctl -b -u reprise-login` shows its errors.

The `[login]` table:

| Key | Purpose | Default |
| --- | --- | --- |
| `interface` | `"classic"`, `"blue"` or `"glass"` ([features.md](features.md#login-screen)) | Last session's interface (`"classic"` first) |
| `show_users` | User tiles on Blue and Glass, and full names accepted on Classic. `false` names no one, the last user included, and asks for the user name | `true` |
| `autologin_user` | Log this user in when `reprise-login` starts and no session runs | unset |
| `greeter_socket` | A Wayland socket for tests. It lets any process of `reprise-greeter` capture and control the login screen | `false` |
| `animation` | Animate login and lock screen transitions | `true` |
| `color_scheme` | A colour scheme of that interface, as in `[appearance]`. A High Contrast one leaves out `background` | Interface default |
| `background` | `"reprise:design/variant"` or `"/var/lib/reprise-login/background"` | Interface default |

The login screen starts with Num Lock on if the last local session had `[keyboard] num_lock` on (Settings > Keyboard).

`Super+Alt+H` or the Ease of Access button on the login screen turns High Contrast on or off there. The choice stays until you switch it back or change `interface` or `color_scheme`, and changes no user's settings.

### Displays

The login screen uses the mode and scale of the last local session. To set them yourself, press Use My Display Settings on Settings > Login Manager, or add up to 16 `[[outputs]]` tables with `name`, `mode`, `scale` (1 to 4 in steps of 0.25), `transform`, `position` and `primary`. A table without `scale` means 1. With any such table, the outputs you do not name use their preferred mode. A scale that leaves the screen under 800x600 runs as 1.

A new account's first session starts with the login screen's layout.

### Who can log in

Accounts with a UID between `UID_MIN` and `UID_MAX` of `/etc/login.defs` (1000 to 60000) and a shell from `/etc/shells` other than `nologin` and `false`. The login screen lists up to 100 of them.

### Remote logins

`[remote_desktop]` in `/etc/reprise/login.toml` turns on RDP logins for the whole computer ([remote-desktop.md](remote-desktop.md#remote-logins), [security.md](security.md#remote-logins)). Each user's own `[remote_desktop]` keys still apply, but for `port`.

| Key | Purpose | Default |
| --- | --- | --- |
| `enabled` | Take remote logins | `false` |
| `port` | TCP port on all interfaces (1 to 65535) | `3389` |
| `group` | Group allowed to log in remotely (root never is) | `"reprise-remote"` |
| `max_sessions` | Most sessions at once, local ones included (1 to 50) | `8` |
| `end_disconnected_after` | Minutes until an idle background session ends (0 to 10080, 0 = never) | unset |
| `allow_256_bit_key_exchange` | Also offer X25519 and P-256, for old clients ([remote-desktop.md](remote-desktop.md#key-exchange)) | `false` |

A reload applies `enabled`, `port` and `end_disconnected_after` at once and the rest at the next login. `allow_256_bit_key_exchange` needs `sudo systemctl restart reprise-login-rdp`. Turning `enabled` off leaves open connections alone.

## Lock when away

`[lock] away_device` names a paired Bluetooth device by its address (`"AA:BB:CC:DD:EE:FF"`) or BlueZ object path; Settings > Screen Saver and Lock lists them. Once the device was connected, the session locks when it has been gone for `away_after_s` seconds (default 30, 0 at once).

The device must hold a connection while it is near, as a phone does for audio or KDE Connect: pairing alone does not. Turning Bluetooth off or unpairing locks too. Nothing here unlocks.

## Reduce motion

`[effects] reduce_motion = true` stops the animations of the desktop and of Reprise's programs, and tells other programs to stop theirs through the settings portal. What you move yourself, progress bars, screen savers, slideshows, water and `[idle] lock_fade` go on. The login screen has its own switch, `[login] animation`.

## Things to try

```toml
[appearance]
interface = "glass"
mode = "dark"

[glass]
color = "ruby"
material = "molten"

[taskbar]
position = "left"
auto_hide = true

[wallpaper]
water = "rain"
```

Save, and the changes apply at once.
