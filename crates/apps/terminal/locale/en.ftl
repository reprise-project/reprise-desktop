# Terminal: the toolbar, menus, the Options sheet and its question boxes.

## Window
title = Terminal
options-title = Terminal Options
profile-title = Profile
tab-name = Terminal
# What a screen reader calls the part of the window that shows the shell and the programs in it.
output = Output

## Toolbar and menus
new-tab = New Tab
copy = Copy
paste = Paste
find = Find
settings = Settings
login-shell = Login Shell
link-open = &Open Link
link-copy = Copy &Link Address
menu-copy = &Copy
menu-paste = &Paste
menu-select-all = Select &All
menu-find = &Find...
menu-new-tab = New &Tab
menu-settings = &Settings...

## Boxes
close = &Close
close-tab-text =
    A program is still running in this tab.
    Close the tab anyway?
# $count is how many of the window's tabs run a program.
close-window-text =
    { $count ->
        [one] A program is still running in this window.
       *[other] Programs are still running in this window.
    }
    Close the window anyway?
# Why a terminal holds off a log off, beside its window's title in the list of programs that must close.
logout-running = A program is still running
paste-yes = &Paste
paste-question =
    The text you are pasting holds line ends, so the program may run each line as it arrives:

    { $lines }

    Paste it anyway?

# Why a tab did not open. $program is what was to run in it, as its path or its name.
start-missing = { $program } is not installed, or its name is wrong.
# $why is one of io-why's reasons, such as "Access is denied".
start-failed = { $program } did not start: { $why }.
# After one of the two above, when the shell set in Terminal Options did not start.
start-login-shell = Your login shell runs instead.
start-shell-setting = To change the shell, click Settings and open the General tab.

# At the start, about the settings file. $file is its path, $keys the names of the lines it could not use.
settings-dropped =
    { $count ->
        [one] The value of { $keys } in { $file } cannot be read, so Terminal uses the default for it.
       *[other] The values of { $keys } in { $file } cannot be read, so Terminal uses the defaults for them.
    }
# $line is the number of the line where the file stops making sense.
settings-broken = { $file } has a mistake on line { NUMBER($line, useGrouping: "false") }, so Terminal uses its default settings.
# $why is one of io-why's reasons, such as "Access is denied".
settings-unread = { $file } cannot be read, so Terminal uses its default settings: { $why }.
# After the one above.
settings-unread-then = Terminal leaves the file as it is, and takes the settings from it once it can be read.
# After settings-dropped or settings-broken. .bad is the end of the copy's name: keep it as it is.
settings-kept = Correct the file and open Terminal again, or change a setting: the file is then replaced, and a copy of it is kept with .bad after its name.
# After OK or Apply on the Options sheet.
settings-not-saved = Terminal cannot save the settings in { $file }: { $why }. They hold until Terminal closes.

## Options sheet
tab-general = General
tab-appearance = Appearance
tab-profiles = Profiles
shell-label = &Shell (empty runs your login shell):
# The box over the sheet after OK or Apply. $program is what the shell field holds.
shell-refused =
    { $program } is not installed, or its name is wrong.

    Type the shell's name or path without options, or empty the field for your login shell.
cursor-group = Cursor
cursor-block = &Block
cursor-bar = Ba&r
cursor-underline = &Underline
blink = Blin&king cursor
confirm-paste = Confirm &multi-line pastes
scrollback = S&crollback lines:
tabs-position = &Tabs (new windows):
tabs-below = Below the toolbar
tabs-caption = In the title bar
font-label = Font:
# The terminal's font beside the Font... button: its family and its size in points.
font-current = { $family }, { NUMBER($size, useGrouping: "false") } pt
font-button = &Font...
scheme-label = Color &scheme:
scheme-reprise = Reprise
scheme-light = Light
scheme-dark = Dark
background-group = Background
see-through = S&ee-through under Glass
opacity = &Opacity:
# The opacity beside its slider, read as the slider's value.
opacity-percent = { NUMBER($percent, useGrouping: "false") }%
profiles-intro = Each profile adds a New Tab menu entry for its command.
profile-add = &Add...
profile-edit = &Edit...
profile-remove = &Remove
profile-name = &Name:
profile-command = &Command:
