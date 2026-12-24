# Software Updates: the update list, the tray tips and balloons, install and check messages.

## Update kinds, groups and origins
update-kind-security = Security update
update-kind-important = Important update
update-kind-bugfix = Bug fix
update-kind-normal = Update
update-kind-enhancement = Enhancement
update-kind-low = Optional update
update-group-packages = System packages
# The heading where the system packages install all or none, so one check box sets them all.
update-group-packages-together = System packages are updated together
update-group-flatpak = Flatpak
update-group-snap = Snaps
update-group-firmware = Firmware
update-install-system = system
update-install-user = user
update-origin-app = Application ({ $install })
update-origin-runtime = Runtime ({ $install })
update-count =
    { $count ->
        [one] 1 update
       *[other] { NUMBER($count, useGrouping: "false") } updates
    }

## Window headline
headline-unchecked = Reprise has not checked for updates yet.
headline-checking = Checking for updates...
headline-up-to-date = Your computer is up to date.
headline-none-found = No updates were found.
headline-none-selected = 0 of { $updates } selected. Check the updates you want to install.
headline-some-selected = { NUMBER($picked, useGrouping: "false") } of { $updates } selected. Click Install to download and install { $picked ->
        [one] it
       *[other] them
    }.
headline-available = { $updates } { $count ->
        [one] is
       *[other] are
    } available for your computer. Click Install to download and install { $count ->
        [one] it
       *[other] them
    }.
headline-installing = Installing updates. You can close this window; the updates keep installing.
headline-restart-picked = Your computer needs a restart to finish updating. { $updates } selected: click Install to install { $picked ->
        [one] it
       *[other] them
    }, or Restart Now.
headline-installed-restart = The updates were installed. Restart your computer to finish installing them.
headline-installed-logoff = The updates were installed. Log off and back on to finish installing them.
headline-installed = The updates were installed.
headline-due-system = The system was updated. Some devices may not work until you restart your computer.
headline-due-reprise = Reprise was updated. Log off and back on, or restart your computer, to use the new version.
headline-needs = What you picked needs { $count ->
        [one] 1 more update
       *[other] { NUMBER($count, useGrouping: "false") } more updates
    }, now checked in the list. Click Install again to go ahead.
# $count counts the updates, $apps the programs.
headline-needs-access = { $count ->
        [0] {""}
        [one] 1 more update is needed, now checked.{" "}
       *[other] { NUMBER($count, useGrouping: "false") } more updates are needed, now checked.{" "}
    }{ $apps ->
        [one] 1 program gets wide access: read its line under the list, then click Install again.
       *[other] { NUMBER($apps, useGrouping: "false") } programs get wide access: read their lines under the list, then click Install again.
    }
needs-name-branch = { $name } ({ $branch })
needs-name-branch-install = { $name } ({ $branch }, { $install })
progress-line = { $doing } ({ $percent }%)
check-skipped-metered = Reprise skips scheduled checks on a metered connection. Click Check Now to check.
check-skipped-packages = System packages are not checked because PackageKit is not installed.
headline-available-admin = { $updates } { $count ->
        [one] is
       *[other] are
    } available for your computer. An administrator of this computer can install { $count ->
        [one] it
       *[other] them
    }.

## Tray tips
tip-installing-percent = Installing updates ({ $percent }%)
tip-installing = Installing updates
tip-restart = Restart your computer to finish installing updates
tip-due-system = Restart to finish updating
tip-due-reprise = Log off or restart to finish updating Reprise
tip-logoff = Log off to finish installing updates
tip-up-to-date = Your computer is up to date
tip-none-found = No updates were found
tip-available = { $updates } { $count ->
        [one] is
       *[other] are
    } available

## Balloons
balloon-news-security = Security updates are ready for your computer
balloon-news = Updates are ready for your computer
balloon-news-body = { $updates } { $count ->
        [one] is
       *[other] are
    } available. Click here to review and install { $count ->
        [one] it
       *[other] them
    }.
check-failed = Reprise could not check for updates. { $why }
install-failed = The updates could not be installed. { $why }
install-some-failed = Some updates could not be installed. { $why }
install-late = The updates were installed. { $why }
# $access is a sentence for each access (the "access-" messages). Programs... is open-programs.
install-late-access = { $name } can do more now than Reprise could tell before. { $access } If you do not want that, click Programs... and uninstall it.
balloon-installed-title = Updates installed
balloon-installed-restart = Restart your computer to finish installing them.
balloon-installed-logoff = Log off and back on to finish installing them.
balloon-installed-none = Your computer is up to date.
balloon-installed-none-found = No other updates were found.
balloon-due-system-title = Restart to finish updating
balloon-due-system = The system was updated. Some devices may not work until you restart.
balloon-due-reprise-title = Reprise was updated
balloon-due-reprise = Log off and back on, or restart, to use the new version.
balloon-request-now = Firmware update needs you
balloon-request-later = Finish the firmware update

## Window and tray
updates-title = Software Updates
# The spoken name of the update list.
list = Updates
column-name = Name
column-version = Version
column-type = Type
# The Version cell of a Flatpak update built again under the version installed.
version-new-build = { $version } (new build)
check-now = &Check Now
# Opens the list of installed programs, where they can be uninstalled.
open-programs = &Programs...
install = &Install
restart-now = &Restart Now
tray-review = &Review Updates
tray-check = &Check for Updates
balloon-restart-now = Restart Now
balloon-later = Later
install-preparing = Preparing to install
install-failed-title = Updates were not installed
install-some-failed-title = Not all updates were installed
install-late-title = An update brought wide access
install-needs-title = More updates are needed
install-updating = Updating { $name }
install-no-bus = There is no system bus.
install-no-packagekit = PackageKit is not installed.
install-no-fwupd = fwupd is not installed.

## Install guard
# A list of package names grown by one: $list holds the names before $name.
package-list-next = { $list }, { $name }
guard-more = { $list } and { NUMBER($count, useGrouping: "false") } more
guard-group = { $list } ({ $reason })
guard-reason-system = needed by the system
guard-reason-reprise = part of Reprise
guard-both = { $first } and { $second }
guard-refusal =
    { $verb ->
        [install] Installing it would remove { $parts }.
       *[uninstall] Uninstalling it would remove { $parts }.
    }

## Install sheet
installer-no-packagekit =
    { $verb ->
        [install] Reprise installs this kind of package through PackageKit, which is not installed.
       *[uninstall] Reprise uninstalls the system's packages through PackageKit, which is not installed.
    }
installer-no-flatpak = Installing a Flatpak needs Flatpak, which is not installed.
installer-bad-app-id = This program's Flatpak app ID is not valid, so Reprise cannot uninstall it.
installer-unknown = Unknown
installer-size-later = Known once the download starts
installer-size-up-to = Up to { $size } to download
installer-launcher-note = Only the launcher is removed. The program that installed it keeps its own files.
installer-more = { $list } and { NUMBER($count, useGrouping: "false") } more
installer-also-uninstall =
    Uninstalling it also removes { $count ->
        [one] 1 package that needs
       *[other] { NUMBER($count, useGrouping: "false") } packages that need
    } it: { $list }.
# The same on the last page, once they are gone.
installer-also-uninstalled =
    Uninstalling it also removed { $count ->
        [one] 1 package that needed
       *[other] { NUMBER($count, useGrouping: "false") } packages that needed
    } it: { $list }.
installer-also-install =
    Installing it also installs or updates { $count ->
        [one] 1 package
       *[other] { NUMBER($count, useGrouping: "false") } packages
    }: { $list }.
installer-note-removes =
    Installing it removes { $count ->
        [one] 1 package
       *[other] { NUMBER($count, useGrouping: "false") } packages
    }: { $list }.
# { $removes } is installer-note-removes.
installer-note-removes-also =
    { $removes } It also installs or updates { $count ->
        [one] 1 package
       *[other] { NUMBER($count, useGrouping: "false") } packages
    }: { $list }.
installer-conflicts =
    It conflicts with { $count ->
        [one] 1 installed package
       *[other] { NUMBER($count, useGrouping: "false") } installed packages
    }: { $list }. Uninstall { $count ->
        [one] it
       *[other] them
    } first.
installer-password-dismissed = The password prompt was dismissed.
installer-fact-app-id = App ID:
installer-fact-version = Version:
installer-fact-size = Size:
installer-fact-source = Source:
installer-fact-installed-by = Installed by:
installer-fact-package = Package:
installer-fact-branch = Branch:
installer-fact-file = File:
installer-fact-packager = Packager:
installer-source-flatpak-install = { $origin } (Flatpak, { $install } installation)
installer-source-packages = { $os } packages
installer-source-flatpak = { $source } (Flatpak)
installer-source-bundle = Flatpak bundle file
installer-source-snap = Snap
installer-source-snap-by = { $publisher } (Snap)
installer-note-snap-files = Its settings and files are removed too: snap/{ $name } in every user's home folder, and /var/snap/{ $name }. snapd keeps a copy for 31 days, unless that is turned off.
installer-note-kept-files = Its settings and files in your home folder are kept.
# $folder is a folder in the home folder, as in ".var/app/org.example.App".
installer-settings-stay = Its settings and files in your home folder are kept, in { $folder }.
installer-settings-open = Its settings and files in your home folder are kept, in { $folder }. Close it first to remove them too.
installer-settings-go = Its settings and files in your home folder, { $folder }, go to the Recycle Bin, and its keyboard shortcuts are forgotten.
installer-settings-gone = Its settings and files are in the Recycle Bin.
installer-settings-failed = Its settings and files stay in { $folder } in your home folder: { $why }
# Shown under the progress bar.
installer-doing-settings = Moving its settings to the Recycle Bin
installer-note-no-details = Flatpak could not read its version, size and source.
# $size is how much disk space they take.
installer-left-runtimes = { $size } of Flatpak runtimes that no program uses now stay. Clean Up in Disk Usage removes them.
# $command is typed as it is, and also removes $before packages that nothing needed before the uninstall.
installer-left-packages =
    { $count ->
        [one] 1 package that nothing needs now stays. To remove it
       *[other] { NUMBER($count, useGrouping: "false") } packages that nothing needs now stay. To remove them
    }{ $before ->
        [0] {""}
       *[other] { " " }and { NUMBER($before, useGrouping: "false") } left earlier
    }, run "{ $command }" in a terminal.
installer-note-commands =
    { $count ->
        [one] The command { $list } stops
       *[other] The commands { $list } stop
    } working in a terminal and in scripts.
installer-note-not-there = It is not installed any more.
# $why is what Flatpak or snapd said.
installer-note-not-known = Reprise could not find out whether it is still installed. { $why }
installer-note-not-listed = It is part of the system, or something installed or a setting of the system uses it, so Reprise does not uninstall it.
# $places are files or folders, as in "/etc/fstab, /etc/greetd".
installer-note-unchecked = Reprise could not check { $places }, which may start it.
# $places are files, as in "/etc/profile.d/browser.sh".
installer-note-called = Settings of the system use it: { $places }.
installer-note-by-itself = Its parts that run in the background or at startup go too.
installer-source-appimage = AppImage
installer-note-appimage = The file { $file } goes to the Recycle Bin and its entry leaves Start. Its settings are kept.
installer-note-appimage-gone = The file { $file } is not there. Its entry leaves Start.
installer-note-appimage-away = The file { $file } cannot be reached now. Connect its drive first.
installer-done-appimage = Its settings and files in your home folder are kept.
installer-note-wine = The program's own uninstaller opens and may ask more questions.
installer-doing-wine = Its own uninstaller is open and stays open after Close
installer-doing-wine-stays = Still installed: its uninstaller is open or was closed
wine-none = Wine is not installed.
wine-no-answer = Wine did not say whether it is still installed.
installer-note-no-owner = No installed package holds this program.
installer-note-no-remover = This program did not come from a package or a Flatpak, so Reprise cannot uninstall it.
# In the notes with $who, "me" is an install for this user alone, else it is for every user.
installer-note-ref-same-source = { $who ->
    [me] It is installed only for you, with the runtime it needs from the same source, which stays added for later installs and updates.
   *[other] It is installed for every user of this computer, with the runtime it needs from the same source, which stays added for later installs and updates.
}
# The file does not say where its runtime comes from, and Flatpak does not look in the file's source.
installer-note-ref-runtime-unnamed = { $who ->
    [me] It is installed only for you, with the runtime it needs from a source that is already added. Its own source stays added for updates.
   *[other] It is installed for every user of this computer, with the runtime it needs from a source that is already added. Its own source stays added for updates.
}
installer-note-ref-runtime = { $who ->
    [me] It is installed only for you, with its runtime from { $runtime }. Both sources stay added.
   *[other] It is installed for every user of this computer, with its runtime from { $runtime }. Both sources stay added.
}
installer-note-ref-new-source = { $who ->
    [me] Its runtime comes from { $runtime }, a source this file does not name. Choose Install again to add it for you. It stays added.
   *[other] Its runtime comes from { $runtime }, a source this file does not name. Choose Install again to add it for every user. It stays added.
}
# $access is a sentence for each access that opens the sandbox wide (the "access-" messages).
installer-note-access = { $access } Click Install again to install it.
# The program was just installed. $access is as in installer-note-access.
installer-note-access-late = It can do more than Reprise could tell before the install. { $access } Click Uninstall if you do not want that.
installer-plan-unread = Flatpak did not say in a way Reprise can read what the install changes, so Reprise stopped it.
access-outside = It can run programs outside its sandbox.
access-files = It can read and change all your files.
access-files-read = It can read all your files.
access-devices = It can use every device of this computer.
access-session-bus = It can control the programs in your session.
access-system-bus = It can reach every service of the system.
access-windows = It can read and control the windows of X11 programs.
access-unread = Reprise could not read what it may do, so it may do anything.
installer-note-ref-is-runtime = This file does not install a program but a part that other Flatpak programs load, so Reprise does not install it.
installer-note-ref-address = This file names a source whose address is not a plain https:// one, so Reprise does not install from it.
installer-note-ref-long = The address of a source is too long to show whole, so Reprise does not install from it.
installer-note-ref-unsigned = This file has no key to check the program's signature with, so Reprise does not install it.
installer-source-unnamed = The runtime it needs comes from a source this computer does not have, and the file cannot be installed without it.
installer-asked-other = Flatpak asked something Reprise has no answer for.
installer-runtime-source-bad = The file that names the runtime's source has no plain https:// address or no key to check signatures with.
# $host is where the file comes from.
installer-runtime-source-foreign = The file that names Flathub as the runtime's source comes from { $host }, not from Flathub.
installer-runtime-source-unread = The file that names the runtime's source could not be read: { $why }.
installer-packager-checked = { $name } (signature checked when it installs)
installer-packager-unverified = (unverified) { $name }
installer-note-bad-kind = Reprise cannot install this kind of file.
installer-note-not-flatpak = This file does not name a Flatpak app.
installer-note-bundle = { $who ->
    [me] It is installed only for you.
   *[other] It is installed for every user of this computer.
}
installer-note-other-packages = This system's packages are of another kind.
installer-nothing-to-do = There is nothing to do.
installer-launcher-failed = The launcher could not be removed: { $why }.
installer-doing-install = Installing { $id }
installer-doing-uninstall = Uninstalling { $id }
installer-cancelled-install = The install was cancelled.
installer-cancelled-uninstall = The uninstall was cancelled.
# $list holds the hosts of the software sources; $why is a whole sentence.
installer-sources-stay =
    { $count ->
        [one] The source it added stays
       *[other] The sources it added stay
    }: { $list }. { $why }
# With $who "me" the sources were added for this user alone, else for every user. $list holds their hosts.
installer-sources-left =
    An earlier try added { $count ->
        [one] a source
       *[other] sources
    } { $who ->
        [me] only for you
       *[other] for every user of this computer
    }, which { $count ->
        [one] stays
       *[other] stay
    }: { $list }.
# $folders holds the folders of Start's Programs menu: "Internet, Office".
installer-in-start = { $count ->
    [one] { $name } is in Start under { $folders }.
   *[other] Its programs are in Start under { $folders }.
}
installer-run-gone = { $name } did not start because it is no longer installed.
installer-waiting-flatpak = Waiting for Flatpak to stop
installer-undoing = Removing what it installed before the cancel
installer-no-bus = There is no system bus.
installer-file-unreadable = Reprise could not read the file: { $why }.
installer-stopped-install = The install stopped unexpectedly.
installer-stopped-uninstall = The uninstall stopped unexpectedly.
installer-preparing = Preparing

## PackageKit, pacman and Flatpak
step-download = Downloading { $name }
step-install = Installing { $name }
step-remove = Removing { $name }
pk-timeout = PackageKit took too long and was stopped.
pk-stopped = PackageKit stopped.
pk-quiet = PackageKit went quiet.
pk-unfinished = PackageKit did not finish the request.
cancelled-uninstall = The uninstall was cancelled.
cancelled-install = The install was cancelled.
cancelled-update = The update was cancelled.
pkgfile-no-tool = { $program } is not installed, so Reprise cannot read this package.
pkgfile-unreadable = The package could not be read.
pkgfile-not-a-package = Not a package file.
pkgfile-no-name = The package does not name itself.
pkgfile-pkexec-failed = pkexec could not be started: { $why }.
pkgfile-pacman-failed = pacman did not install the package.
flatpak-start-failed = Flatpak could not be started: { $why }.
flatpak-failed = Flatpak failed.
flatpak-plan-unread = Flatpak did not say what installing them would change.
flatpak-plan-changed = What they change is different now. Click Install again to see it.
# The line of an app that its maker replaced by another one, $name.
update-replaced = Its maker replaced it by { $name }, so Install uninstalls it.
# The line of the other app.
update-replaces = It replaces { $name }.
update-from = from { $origin }
update-from-size = from { $origin }, { $size } to download

## snapd
snap-size = { $size } to download
snap-unreachable = snapd could not be reached: { $why }.
snap-unreadable = snapd sent a reply Reprise cannot read.
snap-failed = snapd reported an error and did not say what it was.
snap-stalled = snapd stopped reporting progress.
snap-asking = Waiting for permission to refresh the snaps
snap-remove-asking = Waiting for permission to remove the snap
snap-remove-unanswered = The password prompt went unanswered. If it is still open, answering it still removes the snap.
snap-prompt-unanswered = The password prompt went unanswered. If it is still open, typing the password while Software Updates runs refreshes the snaps.

## Firmware
fwupd-unfinished = fwupd stopped answering before the firmware install finished.
fwupd-curl-failed = curl could not be started: { $why }.
fwupd-download-failed = Could not download { $url }: { $why }
# { $why } is a whole reason with no full stop, as in fwupd-open-failed.
fwupd-no-cache = Reprise found no place for the firmware download: { $why }.
fwupd-open-failed = Could not open { $path }: { $why }.
fwupd-step-decompress = Preparing the firmware for { $name }
fwupd-step-write = Writing the firmware to { $name }
fwupd-step-verify = Verifying { $name }
fwupd-step-restart = Restarting { $name }
fwupd-step-schedule = Scheduling the update for { $name }
fwupd-step-auth = Waiting for authentication
fwupd-step-busy = Waiting for { $name }
fwupd-step-user = Waiting for you
fwupd-request-replug = Unplug { $name } and plug it back in to continue the update.
fwupd-request-remove-cable = Unplug the USB cable of { $name } to continue the update.
fwupd-request-insert-cable = Plug the USB cable of { $name } back in to continue the update.
fwupd-request-replug-power = Unplug the power cable of { $name } and plug it back in to continue the update.
fwupd-request-unlock = Press unlock on { $name } to continue the update.
fwupd-request-keep-power = Do not turn off your computer or unplug its power until { $name } has finished updating.
fwupd-request-restart-daemon = Restart the fwupd service to finish updating { $name }.
fwupd-request-waiting = { $name } is waiting for you to continue the update.
fwupd-no-newer = { $name } has no newer firmware.
fwupd-no-source = The firmware for { $name } has nowhere to download from.
fwupd-downloading = Downloading the firmware for { $name }

## programlist.rs
programs-head = Programs installed on this computer:
programs-list = Programs
programs-name = Name
programs-kind = Kind
programs-size = Size
programs-kind-program = Program
programs-kind-command = Command
programs-kind-flatpak = Flatpak
programs-kind-flatpak-user = Flatpak (only for you)
programs-kind-snap = Snap
programs-kind-appimage = AppImage
programs-kind-wine = Wine program
programs-uninstall = &Uninstall...
programs-reading = Looking for installed programs...
programs-none = No program here can be uninstalled.
# Two lines under the list.
programs-system = A command is a program without an entry in Start, listed only if you installed it.
programs-more = Parts of the system and commands that other programs may use are not listed.
# In place of the second line. { $sources } is one or more of the three below.
programs-unread = Missing here, because Reprise could not read them: { $sources }.
programs-unread-packages = packages
programs-unread-flatpaks = Flatpaks
programs-unread-snaps = snaps
