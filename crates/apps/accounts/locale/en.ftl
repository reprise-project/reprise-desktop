# User Accounts: the list, the property sheet and the dialogs.

add-account-intro =
    Type the person's name. The user name is what they
    log on with; it cannot be changed later.
add-account-user-name = &User name:
add-account-password = &Password:
add-account-confirm = C&onfirm:
add-account-at-login = As&k for a new password at the first log on
add-account-create = Create
add-account-type-name = Type a user name.
add-account-name-too-long = The user name is longer than 32 characters.
add-account-name-rules = Use small letters, digits, - and _, starting with a letter.
add-account-name-taken = That user name is taken.
add-account-type-password = Type a password for the account.
add-account-passwords-differ = The passwords do not match.

## Properties sheet
props-tab-general = General
props-tab-picture = Picture
props-tab-password = Password
props-tab-fingerprints = Fingerprints
props-title = { $name } Properties
props-no-password = This account has no password. Type a new one for it.
props-may-have-no-password = This account already has to pick a new password at its next log on, and may have none until then. Type a new one for it.
props-full-name = &Full name:
props-user-name = User name:
props-account-type = Account type
props-standard = &Standard user
props-standard-desc = Can use programs and change their own settings.
props-admin = Ad&ministrator
props-admin-desc = Can change any setting and manage other accounts.
props-remote = Can &log on to this computer from another one
props-remote-session = Clearing this does not end a session that is open.
props-remote-stopped = This works while Reprise's login manager runs, and it isn't running.
props-remote-missing = This needs Reprise's login manager, which is not installed.
# Under the check box for an account whose membership User Accounts cannot change, such as one
# from a directory server. The box still shows whether the account can log on.
props-remote-fixed = User Accounts can't change this for this account.
props-remote-unread = Reprise could not read who can log on from another computer.
props-remote-other-group = The login manager asks for the group { $group } instead, which User Accounts does not change.
# On the Password tab while props-remote is clear for your account. $check is its label, $tab its tab's.
props-remote-unticked = You can't set a Remote Desktop password until an administrator ticks "{ $check }" on the { $tab } tab.
# Under the account type of another person's account. While it is ticked nobody can log on with
# the account, by any way; its files stay.
props-off = S&witch this account off, so that nobody can log on with it
# The same box while the account's password is locked and nothing more is known: a key may still open
# the account. Clearing it unlocks the password.
props-locked = This account's pass&word is locked (a key may still open it)
props-password-intro-locked =
    This account's password is locked. Setting a new one
    also unlocks it.
props-password-intro-off =
    This account is switched off. Setting a new password
    for it also switches it on again.
props-picture-intro =
    Pick a picture for the account, or browse for one of your
    own. A picture that is not square is cut to its middle.
props-password-intro-none =
    Your account has no password. To set one, type the
    new password twice.
props-password-intro-change =
    To change your password, type the one you use now,
    then the new one twice.
props-current-password = &Current password:
props-new-password = &New password:
props-confirm-new-password = C&onfirm new password:
props-password-intro-other =
    Set a new password for this account. Anything its old
    password unlocked, such as saved keyring passwords,
    stays locked until it is unlocked with the old one.
props-at-next-login = As&k for a new password at the next log on
props-need-current = Type your current password first.
props-need-new = Type a new password.
props-new-differ = The new passwords do not match. Type them again.
props-new-same = The new password is the same as the current one.
props-name-chars = A full name cannot hold a colon or a comma.

## Account list
accounts-your-account = Your account
accounts-other-accounts = Other accounts
accounts-intro = Pick an account to change, or add one for someone new.
accounts-add = &Add...
accounts-remove = &Remove
accounts-properties = &Properties
# The window as a settings page: its heading and the task links in its side pane.
accounts-heading = Make changes to user accounts
accounts-task-add = Add an account
accounts-task-properties = Change the account
accounts-task-remove = Remove the account
accounts-reading = Reading the accounts...
accounts-deleting = Deleting the account...
# A row's second line; $on is "yes" while the account has a session open, "off" when it is
# switched off, "locked" when its password is known to be locked and nothing more (a key may still
# open it) and "none" when it opens without a password.
accounts-caption =
    { $on ->
        [off] { $kind } - { $login } - Switched off
        [none] { $kind } - { $login } - No password
        [locked] { $kind } - { $login } - Password locked
        [yes] { $kind } - { $login } - Logged on
       *[no] { $kind } - { $login }
    }

## Remote Desktop password dialog
rdpassword-wrong-password = The password is incorrect.
rdpassword-too-short = Use { $min } or more characters.
rdpassword-differ = The two new passwords do not match.
rdpassword-same-as-login = Use a password other than your login password.
rdpassword-too-common = That password is too common. Use another.
rdpassword-not-remote-user = Your account is not allowed to log on remotely.
rdpassword-failed = The password could not be changed.
rdpassword-login-password = &Your login password:
rdpassword-new-password = &New Remote Desktop password:
rdpassword-confirm = &Confirm:
rdpassword-title-create = Create Remote Desktop Password
rdpassword-title-change = Change Remote Desktop Password
rdpassword-title-remove = Remove Remote Desktop Password

## Password change through passwd
passwd-not-set = The password could not be set, because the system's password tools did not start. Restart the computer, then try again.
passwd-cannot-change = The password cannot be changed here.
passwd-current-incorrect = The current password is not correct.
passwd-not-changed = The password was not changed.
passwd-stopped = passwd stopped answering.

## Window and dialogs
accounts-title = User Accounts
# What a screen reader calls the list of accounts.
accounts-list = User accounts
accounts-busy = Another change is still being made. Try again once it is done.
accounts-unreadable = User Accounts needs AccountsService. Install the accountsservice package, then open User Accounts again.
accounts-unread = The accounts could not be read. Close User Accounts and open it again.
accounts-account-failed =
    The account { $name }:

    { $why }
accounts-add-title = Add Account
accounts-browse-title = Browse
accounts-not-a-picture = '{ $name }' is not a picture Reprise can read.
accounts-own-unreadable = Your account could not be read.
# In place of accounts-own-unreadable while the service is not installed.
accounts-picture-no-service = Pictures need AccountsService. Install the accountsservice package, then try again.
accounts-own-standard-title = Change Account Type
accounts-own-standard-text = Make your own account a standard user? You can then no longer change system settings or manage other accounts, and only another administrator can make you an administrator again.
accounts-own-standard = &Make Standard
accounts-delete-title = Delete Account
accounts-delete-text =
    Delete the account { $name }?
    Their files in { $home } can go with the account, or stay there for an administrator or another account.
# A line under accounts-delete-text: files of other people in that folder. $people is one or more names; $least is yes when there may be more than were counted.
accounts-delete-others = { $least ->
    [yes] { $count ->
        [one] At least 1 file in it belongs to { $people }.
       *[other] At least { $count } files in it belong to { $people }.
    }
   *[no] { $count ->
        [one] 1 file in it belongs to { $people }.
       *[other] { $count } files in it belong to { $people }.
    }
}
# The same line when that folder, or a part of it, could not be looked at. Delete Files is accounts-delete-files.
accounts-delete-others-unseen = Delete Files also deletes files that other people put into this folder.
# The last line under accounts-delete-text: folders of the account next to its home, such as one that Keep Files gave it. $folders is one or more paths. Nothing that is chosen here touches them. $uid is the account's user ID.
accounts-delete-beside = { $count ->
    [one] { $folders } is theirs too. It stays, and then belongs to the user ID { $uid }, which no account has. To give it to somebody, an administrator changes its owner in a terminal.
   *[other] { $folders } are theirs too. They stay, and then belong to the user ID { $uid }, which no account has. To give them to somebody, an administrator changes their owner in a terminal.
}
accounts-delete-files = &Delete Files
accounts-keep-files = &Keep Files...

## Keep Files: who gets a deleted account's files. The home folder's path stands under the intro.
keep-files-title = Keep Files
keep-files-intro =
    The account goes, and its files stay in this folder:
keep-files-who = &Who can open them from now on?
keep-files-root = An administrator, as root

## Window and dialogs, continued
# $on is "yes" when a person logged on, "no" when only services or scheduled jobs of the account run.
accounts-log-off-first =
    { $on ->
        [yes] { $name } is logged on. To delete the account, log them off first. This ends every session they have open, here or remote, and anything they have not saved is lost.
       *[no] { $name } still has programs running, such as services or scheduled tasks. To delete the account, log them off first, which ends those programs.
    }
accounts-log-off = &Log Off
accounts-delete-fingerprints-title = Delete All Fingerprints
accounts-delete-fingerprints-text = Delete all your fingerprints? You unlock with your password until you add one again.
accounts-delete-all = &Delete All
addfinger-refused-add = You weren't allowed to add a fingerprint.
addfinger-refused-delete = You weren't allowed to delete the fingerprint.
addfinger-failed-add = The fingerprint reader couldn't add a fingerprint.
addfinger-failed-delete = The fingerprint reader couldn't delete the fingerprint.
addfinger-in-use = Another program is using the fingerprint reader. Try again once it is done.
addfinger-timed-out = The password prompt was open too long. Check the fingerprints and try again.

## Account changes
account-administrator = Administrator
account-standard = Standard user
account-only-admin = This is the only administrator account. Make another account an administrator first.
# $on is "yes" when a person logged on, "no" when only services or scheduled jobs of the account run.
account-logged-on =
    { $on ->
        [yes] { $name } is logged on. Delete the account once they have logged off.
       *[no] { $name } still has programs running. Delete the account once they have ended.
    }
account-off-logged-on = { $name } is logged on. Switch the account off once they have logged off.
account-switch-failed =
    { $on ->
        [yes] The account { $login } could not be switched on.{ $why }
       *[no] The account { $login } could not be switched off.{ $why }
    }
account-switch-no-password = The account { $login } has no password, so it cannot be switched on. Type a new password for it on the Password tab, which switches it on too.
account-log-off-failed = The account could not be logged off. { $why }
account-name-unreadable = The account was not deleted, because its user name could not be read. { $why }
# After an Apply that set a new password, alone or among other changes.
account-password-set = The new password was set.
# An Apply of several changes stopped at one of them, after it made some. $left is about those that
# were not made: "none" when only the one that failed is left, which is told after this; "password" or
# "password-unsure" when a new password is one of them; "expire" when the tick props-at-next-login is.
account-partly-changed =
    { $left ->
        [none] The other changes to the account were made.
        [password] Some of the changes to the account were made. The password was not changed.
        [password-unsure] Some of the changes to the account were made. The password may not have been changed.
        [expire] Some of the changes to the account were made. The account was not set to ask for a new password at the next log on.
       *[some] Some of the changes to the account were made, but not all of them.
    }
# The same when the new password is one of the changes made. $others is "some" when more of the others failed.
account-password-kept =
    { $others ->
        [made] The new password was set, but the account will not be asked for a new one at the next log on.
       *[some] The new password was set, but the account will not be asked for a new one at the next log on. Some of the other changes to the account were not made.
    }
# Under the reason why an account could not be switched on, when a new password was typed for it.
account-switch-on-unsure = The password of the account may already have been changed.
account-unreadable = The accounts could not be read, so nothing was changed.
account-passwd-stopped = passwd stopped unexpectedly
# These tell how far the delete of an account got. $why names what stopped it or was left, each on a
# line of its own, after a blank line.
account-not-deleted = The account { $login } was not deleted, and its files are as they were. Put right what is named here, then delete the account again.{ $why }
# $uid is the number that the account had. $home is a folder of its own.
account-home-open = The account { $login } was deleted, but its files in { $home } still belong to its old user ID { $uid }, which the next account added may be given. Before you add an account, make root the owner of that folder and close it to everybody else, in a terminal, as an administrator.{ $why }
account-home-roots = The account { $login } was deleted, but its files were not all deleted or given away as you chose. What is left is in { $home }, which belongs to root now. An administrator can look through it in a terminal. Do not delete it before that, as another drive can still be mounted in it.{ $why }
account-partly-given = The account { $login } was deleted and its folder { $home } is { $to }'s now, but not all of the files in it. What is named here was left as it was. An administrator can change the owner of the files there that still belong to the old user ID { $uid }, in a terminal.{ $why }
# $places lists the shared folders searched, such as "/tmp, /var/tmp".
account-outside-left = The account { $login } was deleted, and its home folder needs nothing more. But files it left in { $places } may still belong to its old user ID { $uid }, which the next account added may be given. Before you add an account, make root the owner of those files in a terminal, as an administrator.{ $why }
# Nothing was changed in these three. The home of the account $other is in the folder $home too.
# "Keep Files" is accounts-keep-files.
account-home-shared = The account { $login } was not deleted, because the account { $other } uses the files in { $home } too. Choose Keep Files and pick { $other } there, or give { $other } another home folder first, in a terminal.
# "An administrator, as root" is keep-files-root.
account-home-not-its-own = The account { $login } was not deleted, because its files cannot go to { $to }: { $home } is a link, is no folder of that account, or is in a folder that others can change. Choose Keep Files again and pick An administrator, as root.
# After Delete Files. Keep Files is accounts-keep-files.
account-files-not-its-own = The account { $login } was not deleted: { $home } is a link, belongs to somebody else, or is in a folder that others can change, and Delete Files could delete what is not the account's. Choose Keep Files to delete the account alone.
account-remote-failed = Whether the account { $login } can log on from another computer could not be changed.{ $why }
account-password-failed = The password of the account { $login } could not be set.{ $why }
account-expire-failed = The account { $login } could not be set to ask for a new password.{ $why }
account-not-made = The account { $login } was not made.{ $why }
# $why names the folder.
account-home-there = The account { $login } was not made. The folder its files would go in is there already, and may hold the files of an account that was deleted. Pick another user name, or rename that folder first.{ $why }
account-made-password-unset = The account { $login } was made, but its password was not set. Set one on the Password tab of its Properties.{ $why }
account-made-no-home = The account { $login } was made, but the folder for its files is missing or belongs to somebody else. Delete the account again before anybody uses it.{ $why }
account-made-not-expired = The account { $login } was made with its password, but it will not ask for a new one at the first log on. On its Password tab, tick Ask for a new password at the next log on.{ $why }
account-made-standard = The account { $login } was made as a Standard user, because it could not be made an administrator. Change its type on the General tab of its Properties.{ $why }
