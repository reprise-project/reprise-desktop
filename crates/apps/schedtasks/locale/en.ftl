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
new-task = &New Task...

## A task's shortcut menu
menu-run = &Run Now
menu-stop = &Stop
menu-enable = &Enable
menu-disable = &Disable
menu-output = View &Output
menu-edit = Ed&it...
menu-delete = De&lete
menu-properties = &Properties
# Dim after the greyed menu-edit and menu-delete, and the tip of their buttons, for a task that came
# with a program.
menu-only-new-task = Only for tasks made with New Task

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
# "15 min after startup". $days, $hours, $minutes and $seconds add up to the time between, and one
# that is not told is "none". $from is what the time counts from; "once" is logging on, for a task
# that runs once per startup.
after =
    { $from ->
        [once] Once per startup,{ " " }
       *[other] {""}
    }{ $days ->
        [none] {""}
        [one] 1 day{ " " }
       *[other] { $days } days{ " " }
    }{ $hours ->
        [none] {""}
       *[other] { $hours } h{ " " }
    }{ $minutes ->
        [none] {""}
       *[other] { $minutes } min{ " " }
    }{ $seconds ->
        [none] {""}
       *[other] { $seconds } s{ " " }
    }{ $from ->
        [boot] after startup
        [start] after the timer starts
        [finish] after each run finishes
       *[login] after logging on
    }
# "Every 1 day 2 h", with the time as in after.
every =
    Every{ $days ->
        [none] {""}
        [one] { " " }1 day
       *[other] { " " }{ $days } days
    }{ $hours ->
        [none] {""}
       *[other] { " " }{ $hours } h
    }{ $minutes ->
        [none] {""}
       *[other] { " " }{ $minutes } min
    }{ $seconds ->
        [none] {""}
       *[other] { " " }{ $seconds } s
    }

## Runs
when-never = Never
# The last run of a task made elsewhere: the service manager forgets it at log off.
when-unknown = Unknown
# The next run of such a task: it starts as soon as the desktop is up if its last date was missed.
when-missed = Shortly if missed
result-not-run = Not run yet
result-running = Not finished yet
result-success = Succeeded
result-exit = Exited with status { $status }
result-signal = Ended by a signal
result-timeout = Timed out
# This and the next two say what failed-no-memory, failed-resources and failed-too-often say.
result-no-memory = Ran out of memory
result-resources = Could not be started
result-too-often = Started too often
result-skipped = Skipped, as it already ran since startup
result-not-started = Failed before the program started
# The run has a start and no end, or the service manager has forgotten both.
result-unknown = No result was recorded

## What the service manager refused; $name is the task's name, $why its message
refused-run = '{ $name }' did not start: { $why }
refused-stop = '{ $name }' did not stop: { $why }
refused-create = The task was not made: { $why }
refused-edit = '{ $name }' was not changed: { $why }
# The next five are the $why of a refusal above.
# In refused-edit, with the edit box still open. Edit is menu-edit, Cancel reprisekit's cancel.
edit-changed = Its files were changed since Edit opened them. To change the task as it is now, choose Cancel, then Edit again.
not-ours = Scheduled Tasks did not make this task.
no-unit-folder = The service manager lists no folder for your own tasks.
# $why is what the service manager said, $left why the files in $folder could not go again.
create-left = { $why } ({ $unit } and its service are still in { $folder }: { $left })
# The files hold the change. $why is what the service manager said.
edit-unloaded = '{ $name }' was changed, but the service manager has not taken the change: { $why }
# The next two are the $why of refused-edit, where the task keeps its old settings.
edit-held = The service manager still holds the old schedule.
# $why is edit-held, why the files could not be written, or what the service manager said. Disabled is
# status-disabled and Enable menu-enable.
edit-left-off = { $why } (If the list shows the task as Disabled now, choose Enable.)
refused-delete = '{ $name }' was not deleted: { $why }
refused-enable = '{ $name }' was not enabled: { $why }
refused-disable = '{ $name }' was not disabled: { $why }
# $why in refused-disable: the timer is stopped, and the link that was its file is gone.
disable-link-lost = Its file { $file } was a link to { $target }, which could not be put back: { $why }
# Not refused: the task $name is stopped now, and something the person cannot change here starts it again.
disable-returns = { $name } is stopped until you log on again. A setting outside Scheduled Tasks turns it on at every log on.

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

## New Task
new-title = New Task
new-name = &Name:
new-program = &Program:
new-browse = &Browse...
new-args = &Arguments:
# The button under Arguments: two boxes pick a folder and where its copies go, and the fields are filled.
new-copy = Copy a &Folder To...
# The name the task gets. $folder is the folder's name and $place that of the drive or folder it goes to.
new-copy-name = Copy { $folder } to { $place }
new-copy-hint = Copies new and changed files, and deletes none there.
new-copy-inside = A folder cannot be copied into itself.
# ~/Letters/Old/Letters into ~, where ~/Letters would take its files.
new-copy-over = A folder cannot be copied over a folder it is in.
new-kind = &Run:
new-day = &Day:
new-date = Da&te:
# The button that opens the calendar box.
new-calendar = Ca&lendar...
new-time = T&ime:
# Under the time, and in Properties. Greyed for a task that runs at log on and for a one-time task
# whose time has passed. A ticked task runs once, soon after the next log on, when a time passed
# while the user was logged off.
run-missed = Run it later when it was &missed
# Tips of the greyed box above, saying why it is greyed.
missed-at-log-on = Tasks that run at log on are not run later.
missed-over = The time of this task has passed, so it does not run again.
missed-not-ours = Only tasks made with New Task, and not changed elsewhere, can be run later.
# The Day list's row after 31, for monthly tasks.
new-last-day = Last day
new-create = &Create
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
browse-title = Browse
browse-all = All Files (*.*)
copy-from-title = Choose the Folder to Copy
copy-into-title = Choose Where the Copy Goes

## What the ready folder copy prints, shown by View Output
copy-no-folder = { $folder } is not there. If it is on another drive, plug the drive in and run the task again.
# $path is a file or folder and $why ends without a full stop: Access is denied
copy-failed = Cannot copy { $path }: { $why }.
# After the first ones of many with one $why.
copy-failed-more = { $more ->
    [one] 1 more could not be copied for the same reason.
   *[other] { $more } more could not be copied for the same reason.
}
# $path is a socket or a device.
copy-no-file = { $path } was left out, as it holds no data to copy.
# This and the next two that end in -more stand for the rest of many, whose first ones are named above.
copy-no-file-more = { $more ->
    [one] 1 more was left out, as it holds no data to copy.
   *[other] { $more } more were left out, as they hold no data to copy.
}
# The drive is not mounted, or another one is in its place.
copy-other-drive = Nothing was copied, as { $folder } is not on the drive this task was made for. Connect that drive and run the task again. To use the drive that is there now, choose Edit and pick the folders again.
copy-no-place = Nothing was copied, as { $folder } cannot be opened: { $why }.
# In place of $why.
copy-now-a-link = It is a link now, and was a folder when the task was made
copy-start = Copying { $from } to { $into }.
copy-newer = { $path } was not copied, as the one there is newer.
copy-newer-more = { $more ->
    [one] 1 more was not copied, as the one there is newer.
   *[other] { $more } more were not copied, as the ones there are newer.
}
copy-gone = { $path } was gone before it could be copied.
copy-gone-more = { $more ->
    [one] 1 more was gone before it could be copied.
   *[other] { $more } more were gone before they could be copied.
}
# Another program changed the copy meanwhile. $name is one of the two, such as "plan (2).txt".
copy-beside = The copy of { $path } changed there while it was replaced. Both are there, one as { $name }.
# The paths of the first ones follow, each on a line of its own, and copy-links-more when there are more.
copy-links = { $links ->
    [one] 1 link was left out, as the drive there cannot hold links:
   *[other] { $links } links were left out, as the drive there cannot hold links:
}
copy-links-more = { $more ->
    [one] and 1 more link
   *[other] and { $more } more links
}
copy-done = { $copied ->
    [one] 1 file copied.
   *[other] { $copied } files copied.
}
# The files and folders that could not be copied; the lines above name them.
copy-failures = { $failed ->
    [one] 1 file or folder could not be copied.
   *[other] { $failed } files or folders could not be copied.
}

## The calendar box for a one-time task's date; the first two are spoken names
date-month = Month
date-year = Year
date-title = Date

## Edit, in the New Task box
edit-title = Edit Task
# $name is the task's name.
edit-unread = The files of the task '{ $name }' were changed outside Scheduled Tasks, so it cannot be edited here.

## The notification of a failed run; $name is the task's name
failed-title = A scheduled task failed
failed-exit = '{ $name }' exited with status { $status }.
# $signal is the signal's name, KILL.
failed-signal = '{ $name }' was ended by signal { $signal }.
failed-timeout = '{ $name }' ran out of time.
failed-no-memory = '{ $name }' ran out of memory.
# The service manager could not set up what the program runs in.
failed-resources = '{ $name }' could not be started.
failed-too-often = '{ $name }' was started too often.
failed-not-started = '{ $name }' failed before the program started.
# $result is how systemd says the run ended.
failed-other = '{ $name }' failed: { $result }.
# The button that opens what the task wrote.
failed-view = View Output

## Delete; $name is the task's name, $unit its timer
delete-title = Delete Task
delete-text = Delete the task '{ $name }'? Its timer and service ({ $unit }) are stopped and their files removed.
delete-yes = &Delete
