# Sounds and Audio Devices: the Properties sheet and the tray item.

## Window
title = Sounds and Audio Devices Properties
error-title = Sounds and Audio Devices

## Tabs
tab-audio = Audio
tab-apps = Applications

## Audio tab
group-playback = Sound playback
group-recording = Sound recording
# What a screen reader calls the device lists and the program list.
playback-devices = Playback devices
recording-devices = Recording devices
programs-list = Programs
mixer-playback = V&olume...
mixer-recording = Vol&ume...
no-playback-devices = No Playback Devices
no-recording-devices = No Recording Devices
# A device row's state, on the line under its name.
state-default = Default Device
state-ready = Ready
state-disabled = Disabled
# A playback device's monitor, picked as the default recording device: what it plays is recorded.
monitor-of = Monitor of { $device }
set-default = &Set Default
disable = &Disable
enable = &Enable
connect-label = When an audio device &connects:
connect-playback = Use it for playback
connect-both = Use it for playback and recording
connect-keep = Keep my defaults

## Applications tab
apps-empty = No programs are playing sound
apps-default = Default
apps-apart = Several outputs
# A program playing a named thing: "Firefox: Song title". Both names come from the program.
apps-stream = { $program }: { $media }
program-volume = Program volume
output-label = &Output:
volume-label = &Volume:
mute = &Mute
muted = Muted
# A volume beside its slider and in the program list, read as the slider's value.
volume-percent = { NUMBER($percent, useGrouping: "false") }%

## Tray menu
tray-title = Volume
menu-volume-control = &Open Volume Control
menu-properties = &Adjust Audio Properties
menu-mute = &Mute
menu-exit = E&xit
tip-muted = Volume: Muted
tip-no-device = Volume: No audio device
tip-volume = Volume: { $percent }%

## Errors
write-failed = { $program } could not be run, so nothing was changed.
save-failed = The setting could not be saved: { $error }
