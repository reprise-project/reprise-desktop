# Drives: the Safely Remove Hardware icon and its balloons.

# The tray icon's tooltip and the program's title.
tip = Safely Remove Hardware
# A volume or drive with no name of its own.
removable-disk = Removable Disk

## The Safely Remove Hardware menu
safely-remove = Safely remove { $device }
# $drive is a drive's name or a disk image's file name; $volumes are its mounted volumes, comma separated.
safely-remove-drive = Safely remove { $drive } - { $volumes }
# The greyed row of a drive or device while it is being removed.
removing = Removing { $device }...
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
# Under the title "Could not mount BACKUP": an NTFS drive that Explorer can still open read-only.
opens-read-only = The drive was probably unplugged without being ejected first. You can open it read-only from Computer to copy your files off it.

## A new phone or camera
new-device = New device: { $name }
open-device-body = Click here to open it.
open-problem-failed = Reprise could not open '{ $disk }'.

## Removing a drive
eject-failed = Problem Ejecting { $disk }
busy-body = '{ $volumes }' could not be removed. It may be in use. Close any program or window using it and try again. Removing it anyway stops anything still being copied to or from it.
remove-anyway = Remove Anyway
# Why a phone or camera did not eject or open; $disk is its name.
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
