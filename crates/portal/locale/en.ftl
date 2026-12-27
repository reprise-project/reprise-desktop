# The portal's prompts. An & marks the next letter as the access key; the Access prompts
# that take their button labels from the frontend's convention use an underscore instead.

## Buttons and boxes the prompts share
allow = &Allow
deny = &Deny
remember-choice = &Remember this choice

## Permission prompts (RemoteDesktop, Screenshot, InputCapture, GlobalShortcuts, Background, Wallpaper)
permit-unknown-app = A program
permit-preview-loading = Loading the picture...
permit-preview-cannot-show = This picture cannot be shown, so it cannot be set.
# $devices is keyboard, pointer or both.
permit-remote-title = Remote control
permit-remote-prompt =
    { $devices ->
        [keyboard] { $who } wants to control your keyboard.
        [pointer] { $who } wants to control your mouse.
       *[both] { $who } wants to control your keyboard and mouse.
    }
permit-remote-note-keyboard = It will be able to type as if you did.
permit-remote-note-pointer = It will be able to click as if you did.
permit-remote-note-both = It will be able to type and click as if you did.
# A check box under the note, off until ticked.
permit-share-clipboard = Share the &clipboard
# A check box under "Share the clipboard", off until ticked, with the line under it that says what
# it risks. "It" is the program that asks for remote control.
permit-answer-prompts = Let it also answer &permission prompts
permit-answer-prompts-note = It can then allow other programs to share your screen, for example.
permit-screenshot-title = Screenshot
permit-screenshot-prompt = { $who } wants to take a picture of your screen.
permit-screenshot-note = It will get a copy of everything the screen shows.
permit-capture-title = Input capture
permit-capture-prompt =
    { $devices ->
        [keyboard] { $who } wants to capture your keyboard.
        [pointer] { $who } wants to capture your mouse.
       *[both] { $who } wants to capture your keyboard and mouse.
    }
permit-capture-note-both = At a screen edge it takes both. { $keys } ends it.
permit-capture-note-one = At a screen edge it takes it. { $keys } ends it.
permit-shortcuts-title = Keyboard shortcuts
permit-shortcuts-prompt = { $who } wants keyboard shortcuts in every program.
permit-shortcuts-note = Deny is kept. Change it on Settings' Shortcuts page.
# For shortcuts a program outside the sandbox bound under the same app ID: a Deny is not kept.
permit-shortcuts-note-host = Change the keys on Reprise Settings' Shortcuts page.
permit-background-title = Running in the background
permit-background-prompt = { $who } is running in the background.
permit-background-note = It has no open window. Deny closes it.
permit-wallpaper-title = Desktop background
permit-wallpaper-prompt = { $who } wants to change your desktop background.
permit-wallpaper-note = The picture goes behind the desktop icons.
permit-usb-title = USB device
permit-usb-prompt = { $who } wants to use this USB hardware:
permit-usb-note = It will talk to the hardware directly.
# A listed device: its name, then its vendor and product numbers (such as 0781:5567).
permit-usb-device = { $name } ({ $ids })
# A listed device the program may only read, $device its line as above. The access comes first,
# as a long line is cut at its end.
permit-usb-device-read = Reading only: { $device }
permit-usb-unnamed = Unnamed USB device

## Screen and window picker (ScreenCast, Screenshot)
picker-share-title = Share your screen
picker-share-prompt = { $who } wants to see your screen or a window.
# The box lists only screens.
picker-share-screen-prompt = { $who } wants to see your screen.
# The box lists only windows.
picker-share-window-prompt = { $who } wants to see one of your windows.
picker-share-note = Choose one to share. It will see everything shown on it.
picker-share = &Share
picker-screenshot-prompt = { $who } wants a picture of a screen or a window.
picker-screenshot-note = Choose one. It will get a copy of what it shows.
picker-take = &Take
picker-sources = Sources
picker-screens = Screens:
picker-windows = Windows:
# A screen: its number in Settings > Display, the screen's name (model, make or connector) and its
# size in pixels.
picker-screen = { $number }. { $name } ({ $width }x{ $height })
picker-delay = &Delay:
picker-delay-units = seconds
picker-delay-name = Delay
picker-frame = Include the window &frame

## Account (GetUserInformation)
account-title = Your account
account-prompt-name = { $who } wants your name and login name.
account-prompt-picture = { $who } wants your name, login name and picture.
account-reason = It says: { $reason }
account-share = _Share

## DynamicLauncher
launcher-webapp-title = Install web app
launcher-webapp-prompt = { $who } wants to add a web app to the Start menu.
launcher-title = Add to Start menu
launcher-prompt = { $who } wants to add a launcher to the Start menu.
launcher-opens = It opens { $address }.
launcher-name = &Name:
launcher-uninstall = You can uninstall it from its right-click menu in All Programs.
launcher-install = _Install

## Access prompts that name no labels of their own
access-cancel = _Cancel

## Balloon for a RemoteDesktop session started from a remembered grant
remote-notice-unknown = An application is controlling this computer
remote-notice-named = { $name } is controlling this computer
remote-notice-body = You allowed this before and ticked Remember this choice.
remote-notice-body-prompts = You allowed this before and ticked Remember this choice. It can also answer permission prompts.
remote-notice-forget = Stop and forget

##

email-no-program = No mail program
email-no-program-body = { $who } wanted to write an email. Choose a mail program on the Default Programs page of Reprise Settings.
email-not-opened = The email did not open
email-cannot-attach-body = { $who } wanted to send files by email, but the default mail program, { $name }, is a web browser, which cannot attach files. Choose a mail program on the Default Programs page of Reprise Settings.
email-start-failed = Reprise could not start { $name }: { $error }.

## File chooser
chooser-select-folder = &Select Folder
chooser-title-open = Open
chooser-title-select-folder = Select Folder
# $why says it whole: "you do not have permission to save in /srv.".
chooser-cannot-save = Cannot save { $name }: { $why }
chooser-cannot-save-here = These files cannot be saved here.
# Before "Do you want to try anyway?" or the question whether to replace the file. Some programs then
# ask for the administrator's password themselves.
chooser-no-permission = You do not have permission to save in { $folder }.
chooser-try-anyway = Do you want to try anyway?
chooser-one-name = Type one file name.
chooser-type-name = Type a file name.
chooser-all-files = All Files
# A program's extra choice in the file dialog, a label before its list; $label is the program's text.
choice-label = { $label }:

## The box for a file or link no program opens
noprogram-title = Open File
noprogram-prompt = No installed program opens { $file }.
# An AppImage, a program in one file, or a file Wine runs.
noprogram-runs = It is a program itself. To run it, open its folder and double-click it there.
# An AppImage the box can run or add to the Start menu.
noprogram-appimage = It is a program itself. You can run it, add it to the Start menu or show it in its folder.
noprogram-body = Its folder shows the file. To choose a program for it, right-click it there and pick Open With.
noprogram-link-title = Open Link
# $scheme is the link's kind, such as magnet or zoommtg.
noprogram-link-prompt = No installed program opens { $scheme } links.
noprogram-link-body =
    { $link }

    Install a program for this kind of link, then click the link again.
# $host is the website a web link leads to.
noprogram-web-link-body =
    { $link }
    Opens: { $host }

    Install a program for this kind of link, then click the link again.
# An underscore comes before the access key. One box can show all four buttons, so the four keys
# must differ.
noprogram-show = _Show in Folder
noprogram-close = _Close
noprogram-run = _Run
noprogram-add = _Add to Start Menu

## GlobalShortcuts, as listed in the permission prompt
# $what is what the shortcut does, in the asking program's words; $keys the keys, as in Ctrl+Alt+P.
shortcut-line = { $keys }: { $what }
# The same for keys most programs already use, $command saying for which menu command, or other.
shortcut-line-used =
    { $command ->
        [close] { $keys } (instead of Close): { $what }
        [copy] { $keys } (instead of Copy): { $what }
        [cut] { $keys } (instead of Cut): { $what }
        [find] { $keys } (instead of Find): { $what }
        [new] { $keys } (instead of New): { $what }
        [open] { $keys } (instead of Open): { $what }
        [paste] { $keys } (instead of Paste): { $what }
        [print] { $keys } (instead of Print): { $what }
        [redo] { $keys } (instead of Redo): { $what }
        [save] { $keys } (instead of Save): { $what }
        [select-all] { $keys } (instead of Select All): { $what }
        [undo] { $keys } (instead of Undo): { $what }
       *[other] { $keys } (programs use it too): { $what }
    }
shortcut-line-no-key = { $what } (no key)

# A balloon's title and text. $who is the program, $why a sentence or two on what is wrong with
# config.toml, as in "config.toml could not be saved: The disk is full."
shortcuts-not-saved = Keyboard shortcuts were not saved
shortcuts-not-saved-body = { $who } gets no new shortcuts. { $why }
# The same after a Deny.
shortcuts-refusal-not-saved = Your answer was not saved
shortcuts-refusal-not-saved-body = { $who } gets no shortcuts now, but it will ask again. { $why }
# Stands for $why above. Its own $why is a sentence, as in "You do not have permission."
shortcuts-config-unread = config.toml could not be read: { $why }

##

wallpaper-default-name = Wallpaper
