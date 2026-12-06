# The polkit authentication agent: the password box.

## Window
# $purpose: run-as when a program is to run as another user (pkexec), own when only the
# user's own password is asked, admin otherwise.
polkit-title =
    { $purpose ->
        [run-as] Run As
        [own] Your Password
       *[admin] Administrator Password
    }

## Password box
run-as-following-user = The following user:
run-as-user-name = &User name:
run-as-password = &Password:
run-as-failed = The user name or password is incorrect.
run-as-caps-lock = Caps Lock is on.
# Enter or OK came after keys the box dropped while it was not yet taking input; the field was cleared.
run-as-retype = Some keys were typed before this box was ready, so the password was cleared.

## Helper status
polkit-helper-unreachable = Cannot reach the polkit helper
polkit-helper-not-started = The polkit helper could not be started.

## Task Manager's requests
# End Process on another user's process. $name is the process's name, $user the account it runs
# as; $signal is kill when it is killed at once, end otherwise.
polkit-end-process =
    { $signal ->
        [kill] Kill { $name } (PID { NUMBER($pid, useGrouping: "false") }, running as { $user })?
       *[end] End { $name } (PID { NUMBER($pid, useGrouping: "false") }, running as { $user })?
    }
# Under polkit's message when the process an End Process request names is no longer running.
polkit-process-not-found = The process could not be found. It may have ended.
# Under polkit's message when the agent cannot tell which process an End Process request ends.
polkit-process-unchecked = Reprise could not check which process this ends.
# $program is the name of the program asking, such as Task Manager.
polkit-inspect = { $program } wants to show details for every user's processes.
