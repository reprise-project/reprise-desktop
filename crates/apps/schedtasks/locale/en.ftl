# Scheduled Tasks. An & marks the next letter as the access key.

name = Scheduled Tasks

# The spoken name of the task list.
list = Tasks

## The column headers
column-name = Name
column-schedule = Schedule
column-next = Next Run
column-last = Last Run
column-status = Status

## The buttons
run = &Run Now
stop = &Stop
enable = &Enable
disable = &Disable
properties = &Properties
view-output = View &Output
new-task = &New Task...
edit = Ed&it...
delete = De&lete

## A task's shortcut menu
menu-run = &Run Now
menu-stop = &Stop
menu-enable = &Enable
menu-disable = &Disable
menu-output = View &Output
menu-edit = Ed&it...
menu-delete = De&lete
menu-properties = &Properties

## The line over the list
status-count = { $count ->
    [one] 1 task
   *[other] { $count } tasks
}
status-none = No scheduled tasks.
# $why is the error the session bus or the service manager gave.
status-unanswered = The service manager did not list the tasks: { $why }

## A task's status
status-ready = Ready
status-running = Running
# Just after a log on, until the desktop is up and a missed run can start.
status-waiting = Waiting
status-disabled = Disabled
status-failed = Failed
status-stopped = Stopped
# A one-time task whose date has passed. The service manager forgets its run at log off, so the
# word must not say whether it ran.
status-ended = Ended

## A schedule in words; $time is a clock time, $days weekday names
schedule-daily = Every day at { $time }
# Monday to Friday.
schedule-weekdays = Weekdays at { $time }
schedule-days = Every { $days } at { $time }
schedule-monthly = Day { $day } of every month at { $time }
schedule-month-end = Last day of every month at { $time }
# $date is a weekday and date in the locale's long form.
schedule-once = Once, { $date } at { $time }
schedule-hourly = Every hour
schedule-hourly-at = Every hour at :{ $minute }
schedule-minutely = Every minute
schedule-minutes = { $n ->
    [one] Every minute
   *[other] Every { $n } minutes
}
days-range = { $first } to { $last }
after-boot = { $span } after startup
after-startup = { $span } after logging on
after-startup-once = Once per startup, { $span } after logging on
after-start = { $span } after the timer starts
every = Every { $span }
after-finish = { $span } after each run finishes

## Spans of time
span-days = { $n ->
    [one] 1 day
   *[other] { $n } days
}
span-hours = { $n } h
span-minutes = { $n } min
span-seconds = { $n } s

## Runs
when-never = Never
# The next run of such a task: it starts as soon as the desktop is up if its last date was missed.
when-missed = Shortly if missed
result-not-run = Not run yet
result-success = Succeeded
result-exit = Exited with status { $status }
result-signal = Ended by a signal
result-timeout = Timed out
result-skipped = Skipped, as it already ran since startup
result-not-started = Failed before the program started
# The run has a start and no end, as when the power went.
result-unknown = No result was recorded

## What the service manager refused; $unit is a unit name, $why its message
refused-run = { $unit } did not start: { $why }
refused-stop = { $unit } did not stop: { $why }
refused-create = The task was not made: { $why }
refused-edit = { $unit } was not changed: { $why }
# $why in refused-edit: another window has the same edit under way.
edit-busy = Another window is changing it.
# The files hold the change. $why is edit-held or what the service manager said.
edit-unloaded = { $unit } was changed, but the service manager has not taken the change: { $why }
edit-held = The service manager still holds the old schedule.
refused-delete = { $unit } was not deleted: { $why }
refused-enable = { $unit } was not enabled: { $why }
refused-disable = { $unit } was not disabled: { $why }

## Properties
props-title = { $name } Properties
props-general = General
props-schedule = Schedule:
props-settings = Timer:
props-next = Next run:
props-last = Last run:
props-result = Last result:
props-status = Status:
props-runs = Runs:
props-command = Command:
props-file = Unit file:

## View Output; $name is the task's name
output-title = { $name } Output
output-reading = Reading the journal...
output-none = The journal holds no lines for this task yet.
# $why is what journalctl said.
output-unread = The journal could not be read: { $why }
# The $why of output-unread when the journal gave no answer.
output-slow = no answer in { $seconds } s
output-refresh = Re&fresh
output-close = Close

## New Task
new-title = New Task
new-name = &Name:
new-program = &Program:
new-browse = &Browse...
new-args = &Arguments:
new-kind = &Run:
new-day = &Day:
new-date = Da&te:
# The button that opens the calendar box.
new-calendar = Ca&lendar...
new-time = T&ime:
# Under the time, and in Properties. Greyed for a task that runs once or at log on. A ticked task
# runs once, soon after the next log on, when a time passed while the user was logged off.
run-missed = Run it later when it was &missed
# Tips of the greyed box above, saying why it is greyed.
missed-not-repeating = Tasks that run once or at log on are not run later.
missed-not-ours = Only tasks made with New Task, and not changed elsewhere, can be run later.
new-setting = Schedule:
# The Day list's row after 31, for monthly tasks.
new-last-day = Last day
new-create = &Create
new-cancel = Cancel
kind-minutes = Every { $n } minutes
kind-hourly = Hourly
kind-daily = Daily
# Monday to Friday.
kind-weekdays = Weekdays
kind-weekly = Weekly
kind-monthly = Monthly
kind-once = Once
kind-logon = At log on
kind-startup = Once per startup, at log on
new-no-name = Type a name for the task.
new-name-taken = Another task already has this name.
new-no-program = Type the program to run, or Browse for it.
# $program is what was typed.
new-no-such-program = Cannot find the program { $program }.
new-quote = An argument opens a quote it never closes, or ends in \.
new-control = The name, program and arguments cannot hold control characters.
new-special = The program's path cannot hold \ " ' * ? or [.
new-no-helper = A task run once per startup needs reprise-schedtasks on PATH.
new-bad-date = Type the date as 2026-12-31.
new-past = That time has passed.
# $day is 29, 30 or 31.
new-short-months = Months with no day { $day } are skipped. Last day runs every month.
new-logon-now = The task also runs once now, when it is made.
browse-title = Browse
browse-open = Open
browse-all = All Files (*.*)

## The calendar box for a one-time task's date; the first two are spoken names
date-month = Month
date-year = Year
date-title = Date
date-ok = OK

## Edit, in the New Task box
edit-title = Edit Task
edit-ok = OK
# $name is the task's name.
edit-unread = The files of the task '{ $name }' were changed outside Scheduled Tasks, so it cannot be edited here.

## The notification of a failed run; $name is the task's name
failed-title = A scheduled task failed
failed-exit = '{ $name }' exited with status { $status }.
# $signal is the signal's name, KILL.
failed-signal = '{ $name }' was ended by signal { $signal }.
failed-timeout = '{ $name }' ran out of time.
failed-not-started = '{ $name }' failed before the program started.
# $result is how systemd says the run ended.
failed-other = '{ $name }' failed: { $result }.
# The button that opens what the task wrote.
failed-view = View Output

## Delete; $name is the task's name, $unit its timer
delete-title = Delete Task
delete-text = Delete the task '{ $name }'? Its timer and service ({ $unit }) are stopped and their files removed.
delete-yes = &Delete
delete-no = Cancel
