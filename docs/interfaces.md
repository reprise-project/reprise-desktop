# Interfaces

Pick an interface in Settings > Appearance, or set `[appearance] interface` to `"classic"` (default), `"blue"` or `"glass"`. Window frames, the taskbar, menus and open programs switch at once.

## Dark mode

`[appearance] mode` (Settings > Appearance > Mode) is one switch for every interface: `"light"` (default), `"dark"`, `"night"` (dark from sunset to sunrise, or between night light's fixed times) or `"hours"` (dark from `dark_from` to `dark_to`).

- Classic wears `dark_color_scheme` while dark (default One Dark), unless `color_scheme` is a High Contrast one. Each Blue scheme has a dark twin, and Glass turns to dark glass. `[colors]` overrides stay in force.
- GTK programs, Qt programs and browsers follow. A dark Classic `color_scheme` counts as dark in light mode too.
- A Qt program that is open keeps its light or dark until it restarts, unless `[toolkits] qt_platform_theme` is `"reprise"`.

## Reprise Classic

Grey bevelled frames, a gradient title bar, a 28 px grey taskbar and a cascading Start menu.

![Reprise Classic with the Start menu, Explorer, Image Viewer and Date and Time open](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/classic.webp)

![Reprise Classic in the Tokyo Night scheme, with Explorer, Document Viewer and Terminal](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/classic-dark.webp)

Choose a palette with `[appearance] color_scheme`:

- Default: Reprise Standard (warm grey, navy-to-sky caption) and Reprise Classic (cooler grey).
- Period: Brick, Desert, Eggplant, Lilac, Maple, Marine, Plum, Pumpkin, Rainy Day, "Red, White, and Blue", Rose, Slate, Spruce, Storm, Teal and Wheat.
- High contrast: High Contrast #1, High Contrast #2, High Contrast Black and High Contrast White. Apps are told to raise their contrast too.
- Dark: Ayu Dark, Catppuccin Mocha, Dracula, GitHub Dark, Gruvbox Dark, Monokai, Night Owl, Nord, One Dark and Tokyo Night.

`[colors]` overrides single colours and `[metrics]` sizes, in every interface and in Reprise's programs.

## Reprise Blue

Glossy frames with a 26 px caption and bold white titles, and a 30 px gradient taskbar with a rounded "start" button.

![Reprise Blue with the Start menu, Explorer, Image Viewer and Calculator open](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/blue.webp)

The two-column Start menu has pinned and frequent programs and All Programs on the left, folders and system items on the right, and Log Off and Turn Off Computer at the bottom. Type a letter to jump to a row. The first pinned program is the default web browser until you unpin it, in Glass too.

Blue has ten schemes: Blue (default), Olive Green, Silver, Slate, Sapphire, Obsidian, Ember, Cobalt, Carbon and Steel.

![Reprise Blue in dark mode, with sticky notes and the calendar](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/blue-dark.webp)

Titles use Trebuchet MS and the Start button Franklin Gothic Medium, where they are installed ([assets.md](assets.md#fonts)).

## Reprise Glass

Translucent frames over a live blur, rounded corners, reflection streaks and soft shadows. The 40 px taskbar has a Start orb, icon-only task buttons that glow in their icon's colour, a two-line clock and a Show desktop strip.

![Reprise Glass in Sky, with the Start menu open](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/glass.webp)

### Colour and material

Glass takes its colour from `[glass]` in place of a colour scheme. Most of it is on Settings > Appearance, the Start button's glow (`orb_glow`) on Taskbar and `notification_style` on Notifications. `blur_rate` is in the [config file](configuration.md) alone.

- **Transparency** off makes frames, the taskbar and the glass in Reprise's programs opaque.
- **Material** is Frosted, Smoked (darker, white titles) or Molten (less blur, stronger colour, bent edges).
- **Frame** is Rounded, or Square with centred titles and flat caption buttons.
- **High contrast palette** (`[appearance] color_scheme`) draws everything opaque and flat in the colours of High Contrast #1, #2, Black or White. Glass colour, material, transparency and Glass's own wallpaper wait until it is None again. The lock screen shows the scheme's desktop colour in place of a picture.
- **Style: Glass: Onyx** (`[glass] style = "onyx"`) has a near-black 30 px taskbar with one labelled button per window, the Quick Launch toolbar, no Show desktop strip and [a Start menu of its own](#the-start-menu).
- `opaque_when_maximized` (on under Onyx) makes a maximized window's frame opaque, and the taskbar of a screen that shows a maximized or full-screen window.

![Reprise Glass in dark mode, Violet and Frosted, with the calendar open](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/glass-dark.webp)

Titles use Segoe UI, else Selawik, Noto Sans or DejaVu Sans. Explorer's folder windows have no title on the caption, as the address names the folder. Alt+Space or a right click on the caption opens the window menu.

### The Start menu

The left column has pinned and frequent programs, All Programs and a search box (apps, settings, files, maths, unit conversions), the right one folders and system places. Hover a program or click its arrow for its jump list.

The Shut down arrow lists Log off, Lock, Restart, Restart into (if logind provides boot entries), Sleep and Hibernate (if the computer [can](features.md#lock-power-and-session)), with Switch user first under `reprise-login`. A remote session has [Disconnect](remote-desktop.md#disconnecting) first and no Sleep or Hibernate. Offline updates that are ready stand at the top.

Onyx's Start menu ends its right column in a power button (`startmenu_power`), a lock button and an arrow with the rest. Rest the pointer on a place for half a second and your picture turns into that place's. Programs have no jump lists here. `[glass] onyx_menu = "light"` or `"dark"` holds the menu in one mode; left out, it follows the mode.

### Glass only

`Super+Tab` opens the 3D switcher on the active window's screen. Tab or the mouse wheel rolls it, letting go of Super or a click switches, and Esc cancels. With `[switcher] flip = false`, `Super+Tab` works like `Alt+Tab`.

![The 3D switcher with five windows and the desktop](https://github.com/reprise-project/reprise-desktop/releases/download/screenshots/flip.webp)

`[taskbar] small_icons` shrinks the taskbar to 30 px. `[workspaces] pager = "light"` or `"tile"` marks the active desktop.

## Defaults by interface

A key that you leave out follows the active interface, and under Glass its style.

| Key | Classic and Blue | Glass |
| --- | --- | --- |
| `[taskbar] buttons` | `when_full` | `combine` (`never` in Onyx) |
| `[taskbar] pinned`, `show_desktop_button` | off | on (off in Onyx) |
| `[taskbar] peek` | off | on |
| `[taskbar] small_icons` | off | off (on in Onyx) |
| `startmenu_style` | `classic` / `blue` | `glass` |
| `[switcher] style` | `icons` | `thumbnails` |
| `[switcher] desktop`, `peek`, `flip` | off | on |
| `[effects] window_animation`, `hover_fade`, `taskbar_slide` | off | on |
| `[windows] shake` | off | on |
| `[wallpaper] image` | none / `reprise:tarn/blue` | `reprise:flow/glass` |

You can set any of them under any interface: `startmenu_style = "classic"` works in Glass too.
