# Drives: the Safely Remove Hardware icon and its balloons.

# The tray icon's tooltip and the program's title.
tip = Safely Remove Hardware
# A volume or drive with no name of its own.
removable-disk = Removable Disk

## The Safely Remove Hardware menu
safely-remove = Safely remove { $device }
# $drive is a drive's name or a disk image's file name; $volumes are its mounted volumes, comma separated.
safely-remove-drive = Safely remove { $drive } - { $volumes }
nothing-to-remove = No drive or device to remove

## A new drive
# A volume without a label: its size, such as "7.45 GB", and its drive's name.
arrival-name = { $size } { $drive }
new-drive = New drive: { $name }
locked-body = This drive is locked. Unlock it to use the files on it.
unlock-and-open = Unlock and Open
unlock = Unlock
mount-body = Mount it to use the files on it.
mount-and-open = Mount and Open
mount = Mount
mounted-body = Mounted at { $path }. Click here to open it.
mount-failed = Could not mount { $name }

## A new phone or camera
new-device = New device: { $name }
open-device-body = Click here to open it.
open-device-failed = Could not open { $disk }
open-problem-failed = Reprise could not open '{ $disk }'.

## Removing a drive
safe-title = Safe To Remove Hardware
# The balloon after a disk image came off; its title is the image's file name.
image-body = The disk image is no longer mounted.
safe-body = The '{ $disk }' device can now be safely removed from the system.
eject-failed = Problem Ejecting { $disk }
busy-body = '{ $volumes }' could not be removed. It may be in use. Close any program or window using it and try again. Removing it anyway stops anything still being copied to or from it.
remove-anyway = Remove Anyway
# Why a phone or camera did not eject or open; $disk is its name.
device-problem-no-gio = gio is not installed.
device-problem-no-answer = '{ $disk }' did not answer.
eject-problem-failed = Reprise could not eject '{ $disk }'.
# $detail is the file system's own error text
device-problem-other = Something went wrong with '{ $disk }' ({ $detail }).

## Low disk space
low-space-title = Low Disk Space
# $free and $total are sizes such as "812 MB".
low-space-body = The disk of { $mount } has only { $free } free of { $total }.
low-space-open = Open
low-space-clean-up = Clean Up...
empty-bin = Empty Recycle Bin

## Thunderbolt devices
authorize-title = Authorize { $device }?
authorize-body = This Thunderbolt device does nothing until you authorize it, and can then reach this computer's memory. Authorize it only if you trust it.
authorize-once = Authorize Once
authorize-always = Always Authorize
authorize-ignore = Ignore
authorize-failed = Could not authorize { $device }
change-not-started = Reprise could not start the change: { $error }
