# The polkit authentication agent: the password box.

## Window
# $purpose: run-as when a program is to run as another user (pkexec), own when only the
# user's own password is asked, admin otherwise.
polkit-title =
    { $purpose ->
        [run-as] Futtatás másként
        [own] Saját jelszó
       *[admin] Rendszergazdai jelszó
    }

## Password box
# Above the user name: several users to pick from, or the only one who can allow it.
run-as-following-user = A következő felhasználó:
run-as-only-user = Írja be ennek a felhasználónak a jelszavát:
run-as-user-name = &Felhasználónév:
run-as-password = &Jelszó:
# The first line of the box, above what the password is for. $program is the name of the program
# that asks, such as GParted or Terminal.
polkit-asked-by = Kéri: { $program }
# $app is the ID of a sandboxed app, such as org.gnome.Boxes.
polkit-asked-by-flatpak = Kéri: { $app } (Flatpak)
# The program lies outside the system's folders, such as in the home folder, and its file can have
# any name. $path is that file with its folders.
polkit-asked-by-own = Olyan program kéri, amelyet nem rendszergazda telepített: { $path }
polkit-asked-by-unknown = Nem állapítható meg, hogy melyik program kéri.
# In the line under the password while the box does not have the keyboard.
polkit-finger-waits = Az ujjlenyomat-olvasó használatához kattintson erre az ablakra.
polkit-password-waits = A jelszó ellenőrzése az olvasó leállása után jön (legfeljebb 30 mp).
# Enter or OK came after keys the box dropped while it was not yet taking input; the field was cleared.

## Helper status
polkit-helper-unreachable = A polkit segédprogramja nem érhető el
polkit-helper-not-started = A polkit segédprogramját nem sikerült elindítani.
# polkit is older than 125, or its socket unit is off.
polkit-helper-no-socket = Ehhez az ablakhoz a polkit 125-ös vagy újabb verziója kell, és futnia kell a polkit-agent-helper.socket egységnek.

## Task Manager's requests
# End Process on another user's process. $name is the process's name, $user the account it runs
# as; $signal is kill when it is killed at once, end otherwise.
polkit-end-process =
    { $signal ->
        [kill] Azonnal, kényszerítve leállítja ezt a folyamatot: { $name } (PID { NUMBER($pid, useGrouping: "false") }, felhasználó: { $user })?
       *[end] Leállítja ezt a folyamatot: { $name } (PID { NUMBER($pid, useGrouping: "false") }, felhasználó: { $user })?
    }
# End Process on processes of other users, each on a row of its own below (polkit-end-process-row
# and the rows after it). $count is how many; $signal is kill when they are killed at once, end
# otherwise.
polkit-end-processes =
    { $signal ->
        [kill]
            { $count ->
                [one] Azonnal, kényszerítve leállítja ezt a folyamatot?
               *[other] Azonnal, kényszerítve leállítja ezeket a folyamatokat ({ $count })?
            }
       *[end]
            { $count ->
                [one] Leállítja ezt a folyamatot?
               *[other] Leállítja ezeket a folyamatokat ({ $count })?
            }
    }
# One process in the list under polkit-end-processes. $name is the process's name, $user the
# account it runs as.
polkit-end-process-row = { $name } (PID { NUMBER($pid, useGrouping: "false") }, felhasználó: { $user })
# A listed kernel thread or thread of another process, which End Process does not end. $name is
# its name.
polkit-end-process-refused = { $name } (PID { NUMBER($pid, useGrouping: "false") }, nem állítható le)
# A listed process Reprise could not check, such as one that ended or is hidden from the user.
polkit-end-process-unchecked = PID { NUMBER($pid, useGrouping: "false") } (nem sikerült ellenőrizni)
# Above the list, or under polkit's message, when Reprise cannot tell which processes an End
# Process request ends. $count is how many it lists, 0 when the request could not be read.
polkit-process-unchecked =
    { $count ->
        [one] A Reprise nem tudta ellenőrizni, hogy ez melyik folyamatot állítja le.
       *[other] A Reprise nem tudta ellenőrizni, hogy ez mely folyamatokat állítja le.
    }
polkit-inspect = Megjeleníti minden felhasználó folyamatainak részleteit?

## Drives
# Opening a disk image (.iso, .img). $own is yes when the user's own password is asked, no when it is
# an administrator's.
polkit-disk-image =
    { $own ->
        [yes] A lemezkép megnyitásához a saját jelszavát kell megadnia.
       *[no] A lemezkép megnyitásához rendszergazdai jelszó kell.
    }

## User Accounts' requests
# An account that is switched off for a while, or on again. $on is yes, no or new-password.
polkit-switch =
    { $on ->
        [yes] Visszakapcsolja ezt a fiókot: { $account }?
        [new-password] Visszakapcsolja ezt a fiókot új jelszóval: { $account }?
       *[no] Kikapcsolja ezt a fiókot, hogy senki se tudjon bejelentkezni vele: { $account }?
    }
# An account keeps its password and has to pick a new one when it logs on next.
polkit-expire = Új jelszót kérjen a rendszer a következő bejelentkezéskor ettől a felhasználótól: { $account }?
# A change to who can log on over Remote Desktop. $account names whose; $on is yes when it
# is to be let in, no when it no longer is.
polkit-remote-log-on =
    { $on ->
        [yes] Engedélyezi, hogy ez a felhasználó egy másik számítógépről is bejelentkezzen erre a számítógépre: { $account }?
       *[no] Megtiltja, hogy ez a felhasználó egy másik számítógépről jelentkezzen be erre a számítógépre: { $account }?
    }
# Several of these changes at once, or a new password alone. $password is "new" for a new password,
# "once" for one that has to be changed at the next log on, "old" when the one it has must be.
# $remote is as $on above, or "keep" when nothing changes about it.
polkit-change =
    Módosítja ezt a fiókot: { $account }?{ $password ->
        [new] {" "}Új jelszót kap.
        [once] {" "}Új jelszót kap, amelyet a következő bejelentkezéskor meg kell változtatni.
       *[old] {" "}A jelszavát a következő bejelentkezéskor meg kell változtatni.
    }{ $remote ->
        [yes] {" "}Másik számítógépről is bejelentkezhet erre a számítógépre.
        [no] {" "}Másik számítógépről többé nem jelentkezhet be erre a számítógépre.
       *[keep] {""}
    }
# A new account. $account is its user name; $name the full name of whose it is, when $named is
# yes; $kind is admin or standard.
polkit-add =
    { $named ->
        [yes] Létrehozza ezt a { $kind ->
            [admin] rendszergazdai
           *[standard] normál felhasználói
        } fiókot: { $account } ({ $name })?
       *[no] Létrehozza ezt a { $kind ->
            [admin] rendszergazdai
           *[standard] normál felhasználói
        } fiókot: { $account }?
    }
# Deletes an account. $files is what becomes of the files in its folder $home: "remove" deletes them,
# "give" makes $to their owner, "keep" root, "left" nobody. "none" and "mail" have no such folder.
polkit-delete =
    { $files ->
        [remove] Törli ezt a fiókot: { $account }? A mappájában ({ $home }) lévő összes fájl és a levelezése is törlődik.
        [give] Törli ezt a fiókot: { $account }? A mappájában ({ $home }) lévő fájlok új tulajdonosa ez a felhasználó lesz: { $to }.
        [left] Törli ezt a fiókot: { $account }? A mappájában ({ $home }) lévő fájlok változatlanul megmaradnak.
        [mail] Törli ezt a fiókot: { $account }? Saját mappája nincs, de a levelezése is törlődik.
        [none] Törli ezt a fiókot: { $account }? Saját mappája nincs.
       *[keep] Törli ezt a fiókot: { $account }? A mappájában ({ $home }) lévő fájlok új tulajdonosa a root lesz.
    } Az ütemezett feladatai és az ujjlenyomatai is törlődnek, a háttérben futó programjai leállnak. A közös mappákban, például a /tmp mappában hagyott fájljainak a root lesz a tulajdonosa.
