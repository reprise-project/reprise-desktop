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
# Above the user name: several users to pick from, or the only one who can allow it.
run-as-following-user = The following user:
run-as-only-user = Type the password of this user:
run-as-user-name = &User name:
run-as-password = &Password:
# The first line of the box, above what the password is for. $program is the name of the program
# that asks, such as GParted or Terminal.
polkit-asked-by = Asked by: { $program }
# $app is the ID of a sandboxed app, such as org.gnome.Boxes.
polkit-asked-by-flatpak = Asked by: { $app } (Flatpak)
# The program lies outside the system's folders, such as in the home folder, and its file can have
# any name. $path is that file with its folders.
polkit-asked-by-own = Asked by a program that no administrator installed: { $path }
polkit-asked-by-unknown = Reprise cannot tell which program asks for this.
# In the line under the password while the box does not have the keyboard.
polkit-finger-waits = Click this box to use the fingerprint reader.
# In the same line, once the password is sent while the fingerprint reader still waits for a finger.
polkit-password-waits = Your password is checked once the reader stops (up to 30 s).
# Enter or OK came after keys the box dropped while it was not yet taking input; the field was cleared.

## Helper status
polkit-helper-unreachable = Cannot reach the polkit helper
polkit-helper-not-started = The polkit helper could not be started.
# polkit is older than 125, or its socket unit is off.
polkit-helper-no-socket = This box needs polkit 125 or later, with polkit-agent-helper.socket started.

## Task Manager's requests
# End Process on another user's process. $name is the process's name, $user the account it runs
# as; $signal is kill when it is killed at once, end otherwise.
polkit-end-process =
    { $signal ->
        [kill] Kill { $name } (PID { NUMBER($pid, useGrouping: "false") }, running as { $user })?
       *[end] End { $name } (PID { NUMBER($pid, useGrouping: "false") }, running as { $user })?
    }
# End Process on processes of other users, each on a row of its own below (polkit-end-process-row
# and the rows after it). $count is how many; $signal is kill when they are killed at once, end
# otherwise.
polkit-end-processes =
    { $signal ->
        [kill]
            { $count ->
                [one] Kill this process?
               *[other] Kill these { $count } processes?
            }
       *[end]
            { $count ->
                [one] End this process?
               *[other] End these { $count } processes?
            }
    }
# One process in the list under polkit-end-processes. $name is the process's name, $user the
# account it runs as.
polkit-end-process-row = { $name } (PID { NUMBER($pid, useGrouping: "false") }, running as { $user })
# A listed kernel thread or thread of another process, which End Process does not end. $name is
# its name.
polkit-end-process-refused = { $name } (PID { NUMBER($pid, useGrouping: "false") }, cannot be ended)
# A listed process Reprise could not check, such as one that ended or is hidden from the user.
polkit-end-process-unchecked = PID { NUMBER($pid, useGrouping: "false") } (could not be checked)
# Above the list, or under polkit's message, when Reprise cannot tell which processes an End
# Process request ends. $count is how many it lists, 0 when the request could not be read.
polkit-process-unchecked =
    { $count ->
        [one] Reprise could not check which process this ends.
       *[other] Reprise could not check which processes this ends.
    }
polkit-inspect = Show details for every user's processes?

## Drives
# Opening a disk image (.iso, .img). $own is yes when the user's own password is asked, no when it is
# an administrator's.
polkit-disk-image =
    { $own ->
        [yes] Opening a disk image needs your password.
       *[no] Opening a disk image needs an administrator's password.
    }

## User Accounts' requests
# An account that is switched off for a while, or on again. $on is yes, no or new-password.
polkit-switch =
    { $on ->
        [yes] Switch the account of { $account } on again?
        [new-password] Switch the account of { $account } on again, with a new password?
       *[no] Switch the account of { $account } off, so that nobody can log on with it?
    }
# An account keeps its password and has to pick a new one when it logs on next.
polkit-expire = Ask { $account } for a new password at the next log on?
# A change to who can log on over Remote Desktop. $account names whose; $on is yes when it
# is to be let in, no when it no longer is.
polkit-remote-log-on =
    { $on ->
        [yes] Let { $account } log on to this computer from another one?
       *[no] Stop letting { $account } log on to this computer from another one?
    }
# Several of these changes at once, or a new password alone. $password is "new" for a new password,
# "once" for one that has to be changed at the next log on, "old" when the one it has must be.
# $remote is as $on above, or "keep" when nothing changes about it.
polkit-change =
    Change the account of { $account }?{ $password ->
        [new] {" "}It gets a new password.
        [once] {" "}It gets a new password, which has to be changed at the next log on.
       *[old] {" "}Its password has to be changed at the next log on.
    }{ $remote ->
        [yes] {" "}It can log on to this computer from another one.
        [no] {" "}It can no longer log on to this computer from another one.
       *[keep] {""}
    }
# A new account. $account is its user name; $name the full name of whose it is, when $named is
# yes; $kind is admin or standard.
polkit-add =
    { $named ->
        [yes] Add the { $kind ->
            [admin] Administrator
           *[standard] Standard user
        } account { $account } for { $name }?
       *[no] Add the { $kind ->
            [admin] Administrator
           *[standard] Standard user
        } account { $account }?
    }
# Deletes an account. $files is what becomes of the files in its folder $home: "remove" deletes them,
# "give" makes $to their owner, "keep" root, "left" nobody. "none" and "mail" have no such folder.
polkit-delete =
    { $files ->
        [remove] Delete the account { $account }, all files in { $home } and its mail?
        [give] Delete the account { $account } and give its files in { $home } to { $to }?
        [left] Delete the account { $account } and leave its files in { $home } as they are?
        [mail] Delete the account { $account }, which has no folder of its own, and its mail?
        [none] Delete the account { $account }, which has no folder of its own?
       *[keep] Delete the account { $account } and make root the owner of its files in { $home }?
    } Its scheduled jobs and fingerprints go too, and its background programs end. Files it left in shared folders like /tmp get root as their owner.
