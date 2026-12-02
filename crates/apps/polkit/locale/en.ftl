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
