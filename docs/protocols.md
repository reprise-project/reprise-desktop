# Protocols and portals

Reprise is built on Smithay and renders with OpenGL ES. It follows freedesktop conventions for the tray, notifications, screen saver inhibition, autostart, trash and `.desktop` files, and serves standard `wlr` and `ext` Wayland protocols.

Minimized windows and hidden tabs receive the xdg-shell `suspended` state unless shown in a live preview, and so does every window while all screens are off or another session is shown. Windows requesting server-side decorations (or drawing to buffer edges with no shadow) receive Reprise frames. Client-decorated windows with their own shadows (such as GTK4 or libadwaita header bars) keep their own title bars.

## Third-party tools that work

| Tool | Protocol |
| --- | --- |
| Panels and docks | `layer-shell`, `foreign-toplevel`, `ext-workspace` |
| Lockers (swaylock, hyprlock, gtklock) | `ext-session-lock` (set `[power] locker`) |
| Idle daemons (swayidle) | `ext-idle-notify` |
| Display tools (wlr-randr, kanshi) | `wlr-output-management` |
| Output power (wlopm) | `wlr-output-power-management` |
| Gamma tools (wlsunset, gammastep) | `wlr-gamma-control` (overrides night light) |
| Clipboard managers | `ext-data-control`, `wlr-data-control` |
| Screenshot tools (grim) | `wlr-screencopy`, `ext-image-copy-capture` |
| Virtual input (wtype, wlrctl) | `virtual-keyboard`, `wlr-virtual-pointer` |
| Input methods (fcitx5, ibus) | `input-method-v2`, `text-input-v3` |
| On-screen keyboard (squeekboard) | `input-method-v2`, `virtual-keyboard`, `layer-shell` |

Sandboxed apps (via `security-context-v1` or Flatpak) do not see privileged protocols: layer-shell, session lock, idle notifications, foreign-toplevel, workspaces, output management, gamma, screen capture, data control, virtual input and input methods. To grant clipboard protocols to a Flatpak, see [flatpak-clipboard.md](flatpak-clipboard.md). See [security.md](security.md) for what each protocol allows.

Virtual keyboard input acts like hardware keys, including key binds and menus, except at the lock screen or during input capture.

## Wayland globals

- **Core and shell.** `wl_compositor`, `wl_subcompositor`, `wl_shm`, `wl_seat`, `wl_output`, `zxdg_output_manager_v1`, `wl_data_device_manager`, `zwp_linux_dmabuf_v1`, `xdg_wm_base`, `zxdg_decoration_manager_v1`, `org_kde_kwin_server_decoration_manager`, `xdg_activation_v1`, `xdg_wm_dialog_v1`, `xdg_toplevel_tag_manager_v1` (remembers `file-dialog` size and position per app; see [security.md](security.md#focus) for `device-prompt`; opens a `tool-window` child beside its owner), `xdg_toplevel_icon_manager_v1`, `zxdg_exporter_v1`/`zxdg_importer_v1`, `zxdg_exporter_v2`/`zxdg_importer_v2`, `xdg_toplevel_drag_manager_v1`, `xwayland_shell_v1`, `xdg_system_bell_v1` (plays `[sounds] theme` bell unless `[sounds] bell` is off and flashes unfocused task buttons).
- **Selection.** `zwp_primary_selection_device_manager_v1`, `ext_data_control_manager_v1`, `zwlr_data_control_manager_v1`.
- **Surfaces.** `wp_viewporter`, `wp_fractional_scale_manager_v1`, `wp_single_pixel_buffer_manager_v1`, `wp_content_type_manager_v1`, `wp_alpha_modifier_v1`, `wp_presentation`, `wp_linux_drm_syncobj_manager_v1` (if GPU supports it), `wp_fifo_manager_v1` and `wp_commit_timing_manager_v1` (hidden windows commit at refresh rate or `[windows] hidden_frame_rate`), `ext_background_effect_manager_v1` (extends Glass blur into framed windows, and lays Glass under a layer surface's blur region with the look's corners, square along the output edges a bar or dock is anchored to, and along an edge a full-screen surface's region spans; blur is offered only under Glass with `[glass] transparency` on, and clients hear the change live).
- **Input.** `zwp_pointer_constraints_v1`, `zwp_relative_pointer_manager_v1`, `zwp_pointer_gestures_v1`, `wp_cursor_shape_manager_v1`, `zwp_tablet_manager_v2`, `zwp_keyboard_shortcuts_inhibit_manager_v1`, `zwp_xwayland_keyboard_grab_manager_v1` (Xwayland only), `zwp_text_input_manager_v3`, `zwp_input_method_manager_v2`, `zwp_virtual_keyboard_manager_v1`, `zwlr_virtual_pointer_manager_v1`, `wp_pointer_warp_v1`.
- **Desktop tools.** `zwlr_layer_shell_v1`, `ext_session_lock_manager_v1`, `ext_foreign_toplevel_list_v1`, `zwlr_foreign_toplevel_manager_v1`, `ext_workspace_manager_v1`, `zwlr_output_manager_v1`, `zwlr_output_power_manager_v1`, `zwlr_gamma_control_manager_v1`.
- **Idle.** `ext_idle_notifier_v1`, `zwp_idle_inhibit_manager_v1`.
- **Capture.** `zwlr_screencopy_manager_v1`, `ext_image_copy_capture_manager_v1`, `ext_output_image_capture_source_manager_v1`, `ext_foreign_toplevel_image_capture_source_manager_v1`.
- **Security.** `wp_security_context_manager_v1`.
- **Reprise protocols.** `reprise_input_v1` (installed `reprise-portal` only: libei, input capture, global shortcuts, RemoteDesktop input, colour picker, RDP capture, lock mode since v9, per-app sender/keys since v10, pointer keys since v12, Screenshot `pick_area`/`active_window` since v13, the clients' addresses for lock mode's unlock box since v16, a Stop sharing in the tray since v17, what a permission prompt asks, for which app, and which session may answer it since v18, a window's capture source with its frame for the Screenshot box since v19), `reprise_tabs_v1` ([spec](../protocols/reprise-tabs-v1.xml)), `reprise_window_v1` (unsandboxed only: a program's own window kept on top, its caption without the window icon and title, what it starts again with, where its tool windows sit, and that a picker gave its keyboard back, [spec](../protocols/reprise-window-v1.xml)), `reprise_focus_v1` (unsandboxed only: a program's focused control for the zoomed magnifier to hold, [spec](../protocols/reprise-focus-v1.xml)) and `reprise_output_trial_manager_v1` (unsandboxed only: 1 to 60 s display trial with automatic revert, [spec](../protocols/reprise-output-trial-v1.xml)).

## Portals and D-Bus services

`reprise-portal` implements these xdg-desktop-portal interfaces:

- **ScreenCast.** Screen or single window, zero-copy where supported, with optional Remember.
- **Screenshot.** Full layout, or interactive Screen, Window, Area (`Shift+PrtSc` style) and Active Window. A window picked in the Screenshot box comes back as its client area, or with "Include the window frame" ticked with its frame and title bar, round corners transparent and no shadow; the box keeps the choice for next time. Files save to `$XDG_RUNTIME_DIR/reprise-portal/screenshots` and expire after an hour, the oldest sooner once they hold more than 256 MiB. `PickColor` opens the colour picker.
- **RemoteDesktop.** Keyboard and pointer control.
- **Clipboard.** Copy and paste for RemoteDesktop sessions granted it at Start ([security.md](security.md#the-portal)).
- **InputCapture.** Barrier-based pointer and keyboard capture (for Deskflow).
- **GlobalShortcuts.** App-registered global shortcuts.
- **Access.** Generic permission prompt.
- **FileChooser and AppChooser.** Reprise Open, Save and Open With dialogs with thumbnail views and per-app folder, view, sort, size and position memory.
- **Notification.** Desktop notifications.
- **Inhibit.** Idle, suspend and log off inhibition. Monitors hear query-end when a log off, turn off or restart starts, and the session waits up to 1 s for their `QueryEndResponse` before it reads what holds it. A hold taken after the answer still counts if it arrives within the next 500 ms, since released xdg-desktop-portal versions answer an app's `Inhibit` before passing it to the backend. Reprise's own programs keep their hold up to date until then. Monitors hear ending once every window is asked to close, after the programs that are not Reprise's own have closed, and running again when the end is cancelled or goes ahead, or when the compositor leaves the bus.
- **Background.** Background app status and permission prompts (xdg-desktop-portal writes Flatpak autostart entries).
- **Wallpaper.** Prompts with a preview (unless previously allowed, see [security.md](security.md)) and saves to `~/.local/share/reprise/wallpapers` as `[wallpaper] image`. Lock-screen-only requests are refused.
- **Email.** Opens an unsent message in your Default Programs mail client (Thunderbird `-compose`, any other `mailto:` with `attach=`). A message with attachments is refused, with a notification saying why, when the default for mail is a web browser.
- **Account.** Prompts to share your name, login and AccountsService picture (`file://` URI).
- **DynamicLauncher.** Prompts with icon, editable name and web app URL, then writes to `~/.local/share/xdg-desktop-portal/applications` and links into `~/.local/share/applications`.
- **Usb.** Lists the USB devices a program asks to open, by name and vendor and product number, with Allow and Deny and Remember ([security.md](security.md#the-portal)).

The compositor serves **Settings** (light/dark, contrast, fonts, icons). Its `org.reprise.appearance` namespace has one key, `look`: what Reprise programs draw by, as one TOML value (`repriseconf::look`). It holds the `[appearance]`, `[glass]`, `[fonts]`, `[colors]`, `[metrics]` and `[icons]` tables of `config.toml`, `[effects] reduce_motion` and `[accessibility] text_size`. `mode` is `light` or `dark`, as in force, also under a schedule. A program gets the same value at its start in `REPRISE_LOOK`; without it, it starts in the look of `config.toml`. `reprise-portals.conf` delegates **Secret** to `gnome-keyring`, **Print** to GTK and sets no **Lockdown** backend (`[privacy] location` controls location).

Reprise also hosts `org.freedesktop.Notifications`, `StatusNotifierWatcher`, `org.freedesktop.ScreenSaver`, `org.freedesktop.a11y.KeyboardMonitor` for Orca ([security.md](security.md#screen-reader-keys)) and the GeoClue2 agent. Explorer's `reprise-file-manager.service` hosts `org.freedesktop.FileManager1` (`ShowFolders`, `ShowItems`, `ShowItemProperties`). Reprise supports `com.canonical.Unity.LauncherEntry` (`progress`, `progress-visible`, `progress-paused`, `count`, `count-visible`, `urgent`) on matching task buttons.

## The session

Reprise exports its environment to the systemd user manager and D-Bus activation environment, starts `reprise-session.target`, and cleans up on exit. The target wants `graphical-session.target`, and Reprise's own services are part of `reprise-session.target` alone: when another desktop of the same user logs out and stops `graphical-session.target`, they keep running. Once that desktop's stop jobs have ended, Reprise publishes its variables again, since the other desktop may have replaced them, and starts `reprise-graphical.target`, which binds `graphical-session.target` and brings it back with the units it wants. If the target stops again within 30 seconds, Reprise leaves it down. `loginctl lock-session` locks the screen.

At its start a session always stops the `reprise-session.target` a crashed session left behind, which ends that session's services. It also stops the crashed session's `graphical-session.target`, unless another desktop of the same user runs: its units bind the target, so it stays running. Another desktop is a Wayland or X11 session, local or remote, without Reprise in it. A compositor started from a text login counts once it sets its session's type, as libseat does. Text and SSH logins don't count.

At its end a session alone unsets the variables it published, takes its theme back from the GTK portal backend and stops its target, the portals and the accessibility registry. dbus-daemon cannot unset a variable, so there a published one becomes empty. The locale (`LANG` and `LC_*`) stays set in the user manager. Beside another desktop the session stops only `reprise-session.target`, its portal backend, and the portal frontend when that started with Reprise's display. If the other desktop already ran when Reprise started, each variable that still holds Reprise's value gets back the value it had before, or is unset when it had none. If the other desktop started later, Reprise unsets only the variables that name its session. These are `WAYLAND_DISPLAY`, `DISPLAY`, `XAUTHORITY`, `XDG_CURRENT_DESKTOP`, `XDG_SESSION_DESKTOP` and Reprise's own. In both cases a value the other desktop set since stays. If the user manager does not answer at the end, Reprise sets back every value it read at its start, or unsets only its own `REPRISE_*` variables when it read none. Two Reprise sessions beside one other desktop don't give that desktop's values back. The second session reads the first one's values at its start.

A login-manager session owns the shared user manager, portals and D-Bus names. If you start a second Reprise session from a TTY while another Reprise session runs, the second session leaves those shared services with the primary session until the primary session exits. Between two login-manager sessions, the one whose compositor started later owns the user manager's variables, and the older one stops publishing until the newer one ends.

XDG autostart honours `OnlyShowIn`, `NotShowIn`, `Hidden`, GNOME's `X-GNOME-Autostart-enabled=false` and `TryExec`, and skips entries marked `X-systemd-skip=true` or `X-GNOME-HiddenUnderSystemd=true` when a systemd user unit under `reprise-session.target` runs the program. `reprise-bluetooth`, `reprise-power` and `reprise-printers` start once the computer has a Bluetooth adapter, a battery or a printer (an entry of `/sys/class/bluetooth`, `/sys/class/power_supply` or `/etc/cups`; a print server on another computer, named in `CUPS_SERVER` or `client.conf`, counts as a printer, `[power] always_show_icon` as a battery), at login or later in the session, and then stay. A copy of such an entry in `~/.config/autostart` always starts at login. An entry that hands a file to `xdg-open` opens it only as a document ([security.md](security.md#programs-and-files)). The Start menu and Open With honour `OnlyShowIn`, `NotShowIn` and `TryExec` against `XDG_CURRENT_DESKTOP`.

In a desktop entry's `Exec=`, a backslash outside double quotes takes the next character as it is, as GLib reads it. A shortcut, Quick Launch button or startup entry that names a Windows program by an unquoted path with single backslashes (`wine C:\Games\a.exe` in its Target field) needs the path in double quotes to start it.

The session puts `~/.local/bin` first on `PATH` when the folder exists and `PATH` lacks it, so programs installed there for one user (pipx, a launcher's `Exec=`) start from the Start menu, Run and autostart.
