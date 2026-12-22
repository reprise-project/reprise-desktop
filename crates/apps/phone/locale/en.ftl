# Phone: the KDE Connect tray icon.

## Window
title = Phone

## Tray menu
status-charging = { $name }: { $charge }%, charging
status = { $name }: { $charge }%
tooltip-none = KDE Connect: no devices connected
menu-no-devices = No devices
menu-ring = &Ring phone
menu-send = &Send files...
menu-settings = &Open KDE Connect settings

## Send files
send-title = Send Files to { $name }
send-accept = Send
# The balloon once KDE Connect has taken the files, and the one when it did not.
sending-title = Sending to { $name }
send-failed-title = Could not send to { $name }
# $file is the name of the only file, or of the first.
send-files = { $count ->
        [one] { $file }
       *[other] { $count } files
    }
