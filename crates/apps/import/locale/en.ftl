# Import from Another Desktop.

title = Import from Another Desktop
# In place of what was found, until the search for other desktops' settings ends.
looking = Looking for settings...
# $desktop is the desktop the settings came from, such as GNOME.
imported =
    { $count ->
        [one] Imported { $count } { $desktop } setting.
       *[other] Imported { $count } { $desktop } settings.
    }
# $error is the system's own message.
import-failed = Reprise couldn't import the settings: { $error }
# $package is the system package that installs the dconf program, such as dconf-cli.
no-dconf = Reprise needs the dconf program to read this account's GNOME settings. Install the { $package } package, then open Import from Another Desktop again.
