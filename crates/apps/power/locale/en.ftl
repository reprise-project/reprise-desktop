# Power Options: the tray item, notifications and the Properties sheet.

## Window
title = Power Options Properties
error-title = Power Options

## Tabs
tab-schemes = Power Schemes
tab-alarms = Alarms
tab-meter = Power Meter
tab-advanced = Advanced

## Idle times
minutes-never = Never
minutes-one = After 1 min
minutes = After { $count } mins
hours-one = After 1 hour
hours = After { $count } hours

## Actions
action-nothing = Do nothing
action-ask = Ask me what to do
action-screen-off = Turn off the screen
action-lock = Lock computer
action-standby = Stand by
action-hibernate = Hibernate
action-turnoff = Shut down

## Power Schemes tab
schemes-intro-1 = Select the power-saving settings you want to use.
schemes-intro-2 = The second column applies while the computer runs
schemes-intro-3 = on its batteries.
schemes-group = Power schemes
settings-group = Settings
column-ac = Plugged in
column-battery = On batteries
monitor-label = Turn off &monitor:
standby-label = System &stand by:
# What a screen reader calls the scheme combo and each time combo, by row and column.
scheme-name = Power scheme
monitor-ac-name = Turn off monitor, plugged in
monitor-battery-name = Turn off monitor, on batteries
standby-ac-name = System stand by, plugged in
standby-battery-name = System stand by, on batteries
keep-awake = &Keep Awake: no screen saver, lock or stand by
schemes-note = Screen saver and lock times are in Reprise Settings.
schemes-missing-note = Install power-profiles-daemon to choose a power scheme.
profile-power-saver = Power saver
profile-balanced = Balanced
profile-performance = Performance
# The side pane's heading over the pages, when the sheet is laid out as a settings page.
pane-heading = Power Options
plan-power-saver-note = Saves energy, running slower where it can.
plan-balanced-note = Balances speed against the energy it uses.
plan-performance-note = Runs as fast as it can, using more energy.

## Alarms tab
low-group = Low battery alarm
low-check = Activate &low battery alarm when power level reaches:
low-saver = &Switch to the power saver profile at this level
critical-group = Critical battery alarm
critical-check = Activate &critical battery alarm when power level reaches:
# What a screen reader calls the alarm sliders.
low-level = Low battery level
critical-level = Critical battery level
# An alarm level beside its slider, read as the slider's value.
alarm-percent = { NUMBER($percent, useGrouping: "false") }%
alarm-action = &Action:
critical-no-standby = This computer cannot stand by, so it shuts down instead.
critical-no-hibernate = This computer cannot hibernate, so it shuts down instead.
saver-note = Install power-profiles-daemon to switch to power saver.

## Power Meter tab
source-label = Current power source:
source-batteries = Batteries
source-ac = AC power
battery-group = Battery
status-label = Status:
charge-label = Charge:
remaining-label = Remaining:
status-no-battery = No battery is present
status-charging = Charging
status-discharging = Discharging
status-full = Fully charged
unknown = Unknown
remaining-to-full = { $time } to full
charge-limit = Limit charging to protect the &battery
charge-limit-stops = Limit charging to protect the &battery (stops at { $end }%)

## Advanced tab
options-group = Options
show-icon = &Always show icon on the taskbar
buttons-group = Power buttons
lid-label = When I close the lid of my portable computer:
power-button-label = When I press the power button on my computer:
sleep-button-label = When I press the sleep button on my computer:

## Tray menu and tooltip
tray-title = Power
menu-meter = &Open Power Meter
menu-properties = &Adjust Power Properties
menu-keep-awake = &Keep Awake
menu-exit = E&xit
tip-awake = Keep Awake is on
tip-ac = On AC power
tip-ac-percent = On AC power ({ $percent }%)
tip-full = Fully charged ({ $percent }%)
tip-charging = Charging ({ $percent }%)
tip-remaining = { $percent }% remaining
tip-remaining-time = { $time } remaining ({ $percent }%)
tip-held = { $state } ({ $percent }%)
limited = Charging limited
limited-to = Charging limited to { $end }%

## Notifications
low-battery-title = Low battery
low-battery-text = { $pct }% of battery power remains. Plug the computer in.
low-battery-saver = { $pct }% of battery power remains. Plug the computer in. The power saver profile is on until then.
critical-battery-title = Critical battery
critical-battery-text = { $action ->
    [standby] { $pct }% of battery power remains. The computer is about to stand by.
    [hibernate] { $pct }% of battery power remains. The computer is about to hibernate.
    [turnoff] { $pct }% of battery power remains. The computer is about to shut down.
   *[other] { $pct }% of battery power remains. Plug the computer in now, or save your work and turn it off.
}
saver-on-title = Power saver on
saver-on-text = The battery is low, so the power saver profile is on until the computer is plugged in.

## Errors
write-failed = { $path } could not be written.
awake-no-bus = Keep Awake cannot reach the session bus: { $error }
awake-failed = Reprise could not keep the computer awake: { $error }
charge-failed =
    The charge limit could not be changed.

    { $error }
profile-failed =
    The power scheme could not be changed.

    { $error }
profile-no-answer = The service power-profiles-daemon does not answer. Try again, or restart the computer.
