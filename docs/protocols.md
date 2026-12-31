# Protocols and portals

Reprise is built on Smithay and renders with OpenGL ES. It follows freedesktop conventions for the tray, notifications, screen saver inhibition, autostart, trash and `.desktop` files, and serves standard `wlr` and `ext` Wayland protocols.

A window without decorations of its own, or one that asks for them from the server, gets Reprise's frame. A program that draws its own title bar and shadow (GTK4, libadwaita) keeps them. Hidden and minimized windows get the xdg-shell `suspended` state, unless a live preview shows them.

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

Sandboxed apps (`security-context-v1` or Flatpak) do not see layer-shell, session lock, idle notifications, foreign-toplevel, workspaces, output management, gamma, screen capture, data control, virtual input and input methods. [security.md](security.md) says what each protocol allows, [flatpak-clipboard.md](flatpak-clipboard.md) how to give a Flatpak the clipboard.

Virtual keys act like hardware keys, key binds and menus included, except at the lock screen or during input capture.

## Wayland globals

- **Core and shell.** `wl_compositor`, `wl_subcompositor`, `wl_shm`, `wl_seat`, `wl_output`, `zxdg_output_manager_v1`, `wl_data_device_manager`, `wl_fixes`, `zwp_linux_dmabuf_v1` (if the GPU draws in 3D), `xdg_wm_base`, `zxdg_decoration_manager_v1`, `org_kde_kwin_server_decoration_manager`, `xdg_activation_v1`, `xdg_wm_dialog_v1`, `xdg_toplevel_tag_manager_v1`, `xdg_toplevel_icon_manager_v1`, `zxdg_exporter_v1`/`zxdg_importer_v1`, `zxdg_exporter_v2`/`zxdg_importer_v2`, `xdg_toplevel_drag_manager_v1`, `xwayland_shell_v1`, `xdg_system_bell_v1`.
  - Toplevel tags that Reprise knows: `file-dialog` (its size and place are kept for each app), `tool-window` (opens beside its owner), `ribbon-tool-window` (the same, clear of the owner's ribbon) and `device-prompt` ([security.md](security.md#focus)).
- **Selection.** `zwp_primary_selection_device_manager_v1`, `ext_data_control_manager_v1`, `zwlr_data_control_manager_v1`.
- **Surfaces.** `wp_viewporter`, `wp_fractional_scale_manager_v1`, `wp_single_pixel_buffer_manager_v1`, `wp_content_type_manager_v1`, `wp_alpha_modifier_v1`, `wp_presentation`, `wp_linux_drm_syncobj_manager_v1` (if the GPU supports it), `wp_fifo_manager_v1`, `wp_commit_timing_manager_v1`, `ext_background_effect_manager_v1` (blur, offered under Glass with `[glass] transparency` on).
- **Input.** `zwp_pointer_constraints_v1`, `zwp_relative_pointer_manager_v1`, `zwp_pointer_gestures_v1`, `wp_cursor_shape_manager_v1`, `zwp_tablet_manager_v2`, `zwp_keyboard_shortcuts_inhibit_manager_v1`, `zwp_xwayland_keyboard_grab_manager_v1` (Xwayland only), `zwp_text_input_manager_v3`, `zwp_input_method_manager_v2`, `zwp_virtual_keyboard_manager_v1`, `zwlr_virtual_pointer_manager_v1`, `wp_pointer_warp_v1`.
- **Desktop tools.** `zwlr_layer_shell_v1`, `ext_session_lock_manager_v1`, `ext_foreign_toplevel_list_v1`, `zwlr_foreign_toplevel_manager_v1`, `ext_workspace_manager_v1`, `zwlr_output_manager_v1`, `zwlr_output_power_manager_v1`, `zwlr_gamma_control_manager_v1`.
- **Idle.** `ext_idle_notifier_v1`, `zwp_idle_inhibit_manager_v1`.
- **Capture.** `zwlr_screencopy_manager_v1`, `ext_image_copy_capture_manager_v1`, `ext_output_image_capture_source_manager_v1`, `ext_foreign_toplevel_image_capture_source_manager_v1`.
- **Security.** `wp_security_context_manager_v1`.
- **Reprise protocols.** For unsandboxed programs only:
  - `reprise_tabs_v1` ([spec](../protocols/reprise-tabs-v1.xml)): tabs in the title bar.
  - `reprise_window_v1` ([spec](../protocols/reprise-window-v1.xml)): a window kept on top, a caption without icon and title, what a program starts again with, where a held finger opens its menu.
  - `reprise_focus_v1` ([spec](../protocols/reprise-focus-v1.xml)): the focused control, for the magnifier.
  - `reprise_output_trial_manager_v1` ([spec](../protocols/reprise-output-trial-v1.xml)): display settings on trial for 1 to 60 s, then reverted.
  - `reprise_input_v1`, for the installed `reprise-portal` alone: what the portals and Remote Desktop need.

## Portals and D-Bus services

`reprise-portal` implements these xdg-desktop-portal interfaces:

- **ScreenCast.** Screen or single window, zero-copy where supported, with optional Remember.
- **Screenshot.** The whole layout, or a box to pick Screen, Window, Area or Active Window, with or without the window frame. Files go to `$XDG_RUNTIME_DIR/reprise-portal/screenshots` for an hour, 256 MiB at most. `PickColor` opens the colour picker.
- **RemoteDesktop.** Keyboard and pointer control.
- **Clipboard.** Copy and paste for RemoteDesktop sessions granted it at Start ([security.md](security.md#the-portal)).
- **InputCapture.** Barrier-based pointer and keyboard capture (for Deskflow).
- **GlobalShortcuts.** App-registered global shortcuts.
- **Access.** Generic permission prompt.
- **FileChooser and AppChooser.** Reprise's Open, Save and Open With dialogs, which remember folder, view, sort order, size and position for each app.
- **Notification.** Desktop notifications.
- **Inhibit.** Idle, suspend and log off inhibition. A session end waits up to 1 s for a monitor's `QueryEndResponse`.
- **Background.** Background app status and permission prompts (xdg-desktop-portal writes Flatpak autostart entries).
- **Wallpaper.** Prompts with a preview, then saves to `~/.local/share/reprise/wallpapers` and sets `[wallpaper] image`. Requests for the lock screen alone are refused.
- **Email.** Opens an unsent message in the mail program of Default Programs. A web browser there takes no attachments, so such a message is refused with a notification.
- **Account.** Prompts to share your name, login and AccountsService picture (`file://` URI).
- **DynamicLauncher.** Prompts with icon, name and web address, then adds the launcher to `~/.local/share/xdg-desktop-portal/applications` with a link in `~/.local/share/applications`.
- **Usb.** Lists the USB devices a program asks to open, with Allow, Deny and Remember ([security.md](security.md#the-portal)).

The compositor serves **Settings**: light or dark, contrast, fonts, icons, and Reprise's own look as the key `look` of `org.reprise.appearance`. That key is one TOML value: the `[appearance]`, `[glass]`, `[fonts]`, `[colors]`, `[metrics]` and `[icons]` tables of `config.toml`, `[effects] reduce_motion` and `[accessibility] text_size`, with `mode` as in force. A program gets the same value at its start in `REPRISE_LOOK`. `reprise-portals.conf` gives **Secret** to `gnome-keyring`, or to `kwallet` without it, and **Print** to GTK. There is no **Lockdown** backend; `[privacy] location` controls location.

Reprise also hosts `org.freedesktop.Notifications`, `StatusNotifierWatcher`, `org.freedesktop.ScreenSaver`, `org.freedesktop.a11y.KeyboardMonitor` for Orca ([security.md](security.md#screen-reader-keys)) and the GeoClue2 agent. Explorer's `reprise-file-manager.service` hosts `org.freedesktop.FileManager1` (`ShowFolders`, `ShowItems`, `ShowItemProperties`). Reprise supports `com.canonical.Unity.LauncherEntry` (`progress`, `progress-visible`, `progress-paused`, `count`, `count-visible`, `urgent`) on matching task buttons.

## The session

Reprise exports its environment to the systemd user manager and to D-Bus and starts two targets, which it stops when it ends: `reprise-session.target`, which brings up `graphical-session.target`, and `reprise-log-on.target`. After a crash only the first starts again, so a unit that is to run once for each log on is wanted by and part of the second. `loginctl lock-session` locks the screen.

One user has one user manager, so two desktops of the same user share its variables (`WAYLAND_DISPLAY`, `DISPLAY`, `XDG_CURRENT_DESKTOP` and so on):

- The session that started last owns them, and programs that systemd or D-Bus starts open there.
- When another desktop logs out, Reprise publishes its variables again and brings `graphical-session.target` back.
- When Reprise ends beside another desktop, it puts back the values it found, and leaves those that the other desktop set since.
- A second Reprise session from a TTY leaves the user manager, the portals and the D-Bus names to the first one until that ends.

### Autostart and desktop entries

Autostart honours `OnlyShowIn`, `NotShowIn`, `Hidden`, `X-GNOME-Autostart-enabled=false` and `TryExec`, and skips an entry marked `X-systemd-skip=true` or `X-GNOME-HiddenUnderSystemd=true` when a systemd user unit runs the program. An entry that hands a file to `xdg-open` opens it only as a document ([security.md](security.md#programs-and-files)). The Start menu and Open With honour `OnlyShowIn`, `NotShowIn` and `TryExec` too.

`reprise-bluetooth`, `reprise-power` and `reprise-printers` start once the computer has a Bluetooth adapter, a battery or a printer. A print server named in `CUPS_SERVER` or `client.conf` counts as a printer. A copy of such an entry in `~/.config/autostart` always starts at login.

In `Exec=`, a backslash outside double quotes takes the next character as it is. Put the path of a Windows program in double quotes: `wine "C:\Games\a.exe"`.

The session puts `~/.local/bin` first on `PATH` when the folder exists, so programs installed for one user (pipx) start from the Start menu, Run and autostart.
