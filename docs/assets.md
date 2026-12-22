# Assets

Nearly everything on screen comes from code in this repository or software already installed on your system. System assets keep their own licenses.

## Built into this repository

These files share Reprise's GPL-3.0-or-later license:

- Controls and chrome drawn in code at output scale from shapes (`crates/reprisekit/src/shape/`), Blue's ten schemes (`crates/reprisekit/src/blue/scheme/`) and `[glass]` settings, plus generated GTK and Qt themes.
- Small icon PNGs in `crates/reprisekit/src/art/icons/` (loaded via `art::icons`) for tray status, Bluetooth devices, printer badges and Explorer overlays.
- Reprise logo, app icons (`data/icons/hicolor/`), masks (`crates/reprisekit/src/art/logo/`) and lockups (`docs/logo/`), built by `scripts/logo/build.py`. Lockups embed Adwaita Sans outlines under the SIL Open Font License.
- Screenshots in `docs/screenshots/`.
- Wayland protocol specs: `protocols/reprise-input-v1.xml`, `protocols/reprise-framed-source-v1.xml`, `protocols/reprise-tabs-v1.xml`, `protocols/reprise-on-top-v1.xml`, `protocols/reprise-reopen-v1.xml`, `protocols/reprise-caption-v1.xml`, `protocols/reprise-focus-v1.xml`, `protocols/reprise-tool-window-v1.xml` and `protocols/reprise-output-trial-v1.xml`.

## Fonts

Reprise resolves `[fonts] family` through fontconfig in order. Classic and Blue default to `["Tahoma", "DejaVu Sans"]` at 11 px, hinted monochrome; Glass to `["Segoe UI", "Selawik", "Noto Sans", "DejaVu Sans"]` at 12 px, antialiased, with Noto Sans and DejaVu Sans, which run wider, drawn at 11 px. Bundled programs follow family and `antialias` changes live at their interface's size, scaled by `[accessibility] text_size`.

`[fonts] subpixel` draws Reprise's smoothed text per subpixel on scale-1 screens, and `[fonts] contrast` (`off`, `mild` or `strong`) draws smoothed text in dark ink heavier: each pixel's coverage goes through a curve, steepest for the darkest ink, while light ink keeps its weight. Both do nothing while `antialias` is off, and the compositor and bundled programs follow them live. Reprise Settings sets them under Font Smoothing.

Wine's Tahoma carries bitmap strikes from 8 to 16 px, which GTK 4's GPU renderers draw with pieces of letters missing. The packages install a system-wide fontconfig rule, `/usr/share/fontconfig/conf.avail/20-reprise-tahoma.conf`, linked into `/etc/fonts/conf.d`: in every program, smoothed Tahoma draws from its outlines, and unsmoothed Tahoma keeps the strikes. Reprise's own text does not read the rule. A `<match target="font">` rule in `~/.config/fontconfig` that sets `embeddedbitmap` still wins; a `target="pattern"` rule does not, since font rules run after it. With `[toolkits] font_smoothing = "none"` GTK draws Tahoma unsmoothed, so from its strikes, and a GTK 4 program on a GPU renderer can lose pieces of letters again; `grayscale` and `subpixel` avoid it.

| Font | Used for | Fallback | License |
| --- | --- | --- | --- |
| DejaVu Sans | General fallback | None | Bitstream Vera / public domain (`ttf-dejavu`) |
| Tahoma | UI text | DejaVu Sans | Wine version: LGPL-2.1-or-later (`ttf-tahoma` on Arch, `fonts-wine` on Ubuntu) |
| `[fonts] shell_dlg` | Wide dialogs (e.g. Power Options, Volume Control) | `[fonts] family` | Proprietary |
| Trebuchet MS | Blue window titles | DejaVu Sans | Proprietary |
| Franklin Gothic Medium | Blue Start label and Log Off / Turn Off titles | Trebuchet MS, DejaVu Sans | Proprietary |
| Segoe UI | Glass text and window titles | Selawik, Noto Sans, DejaVu Sans | Proprietary |
| Selawik | Glass text without Segoe UI | Noto Sans, DejaVu Sans | SIL Open Font License |
| Noto Sans | Glass text without Segoe UI or Selawik | DejaVu Sans | SIL Open Font License (`noto-fonts`) |

Reprise does not ship or link to proprietary fonts. If you hold a license, copy the `.ttf` files into `~/.local/share/fonts`.

## Icons

Reprise loads application and desktop icons by freedesktop name from `[icons] theme` (default `hicolor`). Each icon theme keeps its own license.

Set `[icons] theme` to a directory name under `/usr/share/icons` or `~/.local/share/icons`, or choose it on the Fonts and Icons page. `hicolor` has very few icons, so install a complete theme. Early-2000s-style themes (32 px desktop, 16 px menu) match best, while Adwaita, Breeze and Papirus cover nearly every requested name. A name the theme lacks comes from Adwaita, and from Breeze when Adwaita lacks it too or is not installed.

The settings portal tells GTK programs to use `[icons] theme` when it is installed and is not `hicolor`. Otherwise they get Adwaita, or Breeze when only Breeze is installed, and `[icons] theme` when neither is.

Themes with an `icon-theme.cache` start faster. Run `gtk-update-icon-cache ~/.local/share/icons/<theme>` for manually installed themes. Reprise reloads icons automatically when files change. A missing icon falls back to a generic one, or to a picture Reprise draws itself.

## Colour schemes

The dark Classic schemes adapt palettes from [Ayu](https://github.com/ayu-theme/ayu-colors), [Catppuccin](https://catppuccin.com) (Mocha), [Dracula](https://draculatheme.com), [GitHub Dark](https://github.com/primer/github-vscode-theme), [Gruvbox](https://github.com/morhetz/gruvbox), Monokai (Wimer Hazenberg), [Night Owl](https://github.com/sdras/night-owl-vscode-theme), [Nord](https://www.nordtheme.com), [One Dark](https://github.com/atom/one-dark-syntax) and [Tokyo Night](https://github.com/enkia/tokyo-night-vscode-theme). `scripts/dark-schemes.py` maps them to Reprise system colours.

## Wallpapers and sounds

Built-in wallpapers (`tarn`, `ridges`, `terraces`, `caustic`, `reeded`, `panes`, `flow`, `fold`, `contour`) are generated in `crates/reprisekit/src/wallpapers/` under GPL-3.0-or-later. The Background page also lists images from `/usr/share/backgrounds`, `/usr/share/wallpapers` and your Pictures folder (excluding `Screenshots`), each three folders deep, with at most the Pictures folder's first 1000 pictures by name: the built-in ones and the system's under `Supplied pictures`, the rest under `Your pictures`. Browse... opens any `bmp`, `jpg`, `png`, `dib`, `jxl` or `avif` file.

Reprise ships no audio files. Desktop sounds play from your XDG sound theme (Settings > Sound).

## Data

`src/tzcity/cities.txt` is generated by `scripts/tzcities.py` from [GeoNames](https://www.geonames.org) `cities15000` under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), with the principal cities of tzdata's public-domain `zone.tab`.

## Contribute assets

New assets must have a GPL-3.0-compatible license and a source entry in this file. Do not contribute copied or traced artwork, sounds or fonts from other desktops or operating systems.
