# Scheduled Tasks. An & marks the next letter as the access key.

name = Ütemezett feladatok

# The spoken name of the task list.
list = Feladatok

## The column headers
column-name = Név
column-schedule = Ütemezés
column-next = Következő futás
column-last = Utolsó futás
column-status = Állapot

## The buttons
new-task = Ú&j feladat...

## A task's shortcut menu
menu-run = Futtatás &most
menu-stop = &Leállítás
menu-enable = &Engedélyezés
menu-disable = Let&iltás
menu-output = &Kimenet
menu-edit = Módo&sítás...
menu-delete = &Törlés
menu-properties = T&ulajdonságok
# Dim after the greyed menu-edit and menu-delete, and the tip of their buttons, for a task that came
# with a program.
menu-only-new-task = Csak az Új feladat gombbal készített feladatokhoz

## The line over the list
status-count = { $count } feladat
status-none = Nincs ütemezett feladat.
# $why is the error the session bus or the service manager gave.
status-unanswered = A szolgáltatáskezelő nem adta meg a feladatok listáját: { $why }

## A task's status
status-ready = Kész
status-running = Fut
# Just after a log on, until the desktop is up and a missed run can start.
status-waiting = Várakozik
status-disabled = Letiltva
status-failed = Sikertelen
status-stopped = Leállítva
# A one-time task whose date has passed. The service manager forgets its run at log off, so the
# word must not say whether it ran.
status-ended = Lejárt

## A schedule in words; $time is a clock time, $days weekday names
schedule-daily = Naponta, { $time }
# Monday to Friday.
schedule-weekdays = Hétköznapokon, { $time }
schedule-days = Hetente: { $days }, { $time }
schedule-monthly = Minden hónap { $day }. napján, { $time }
schedule-month-end = Minden hónap utolsó napján, { $time }
# $date is a weekday and date in the locale's long form.
schedule-once = Egyszer: { $date }, { $time }
schedule-hourly = Óránként
schedule-hourly-at = Minden óra { $minute }. percében
schedule-minutely = Percenként
schedule-minutes = { $n ->
    [one] Percenként
   *[other] { $n } percenként
}
days-range = { $first }-{ $last }
# "15 min after startup". $days, $hours, $minutes and $seconds add up to the time between, and one
# that is not told is "none". $from is what the time counts from; "once" is logging on, for a task
# that runs once per startup.
after =
    { $from ->
        [once] Rendszerindításonként egyszer,{ " " }
       *[other] {""}
    }{ $days ->
        [none] {""}
       *[other] { $days } { $hours ->
            [none] { $minutes ->
                [none] { $seconds ->
                    [none] nappal
                   *[other] nap
                }
               *[other] nap
            }
           *[other] nap
        }{ " " }
    }{ $hours ->
        [none] {""}
       *[other] { $hours } { $minutes ->
            [none] { $seconds ->
                [none] órával
               *[other] óra
            }
           *[other] óra
        }{ " " }
    }{ $minutes ->
        [none] {""}
       *[other] { $minutes } { $seconds ->
            [none] perccel
           *[other] perc
        }{ " " }
    }{ $seconds ->
        [none] {""}
       *[other] { $seconds } másodperccel{ " " }
    }{ $from ->
        [boot] a rendszerindítás után
        [start] az időzítő indulása után
        [finish] minden futás vége után
       *[login] a bejelentkezés után
    }
# "Every 1 day 2 h", with the time as in after.
every =
    { $days ->
        [none] {""}
       *[other] { $hours ->
            [none] { $minutes ->
                [none] { $seconds ->
                    [none] { $days ->
                        [one] naponta
                       *[other] { $days } naponként
                    }
                   *[other] { $days } nap{ " " }
                }
               *[other] { $days } nap{ " " }
            }
           *[other] { $days } nap{ " " }
        }
    }{ $hours ->
        [none] {""}
       *[other] { $minutes ->
            [none] { $seconds ->
                [none] { $hours ->
                    [one] { $days ->
                        [none] óránként
                       *[other] { $hours } óránként
                    }
                   *[other] { $hours } óránként
                }
               *[other] { $hours } óra{ " " }
            }
           *[other] { $hours } óra{ " " }
        }
    }{ $minutes ->
        [none] {""}
       *[other] { $seconds ->
            [none] { $minutes ->
                [one] { $hours ->
                    [none] { $days ->
                        [none] percenként
                       *[other] { $minutes } percenként
                    }
                   *[other] { $minutes } percenként
                }
               *[other] { $minutes } percenként
            }
           *[other] { $minutes } perc{ " " }
        }
    }{ $seconds ->
        [none] {""}
       *[other] { $seconds } másodpercenként
    }

## Runs
when-never = Soha
# The last run of a task made elsewhere: the service manager forgets it at log off.
when-unknown = Ismeretlen
# The next run of such a task: it starts as soon as the desktop is up if its last date was missed.
when-missed = Hamarosan, ha kimaradt
result-not-run = Még nem futott
result-running = Még nem fejeződött be
result-success = Sikerült
result-exit = Kilépett, állapotkód: { $status }
result-signal = Egy szignál leállította
result-timeout = Túllépte az időkorlátot
# This and the next two say what failed-no-memory, failed-resources and failed-too-often say.
result-no-memory = Elfogyott a memória
result-resources = Nem sikerült elindítani
result-too-often = Túl gyakran indult el
result-skipped = Kimaradt, mert a rendszerindítás óta már futott
result-not-started = Hiba a program indulása előtt
# The run has a start and no end, or the service manager has forgotten both.
result-unknown = Nincs rögzített eredmény

## What the service manager refused; $name is the task's name, $why its message
refused-run = „{ $name }” indítása nem sikerült: { $why }
refused-stop = „{ $name }” leállítása nem sikerült: { $why }
refused-create = A feladat nem jött létre: { $why }
refused-edit = „{ $name }” módosítása nem sikerült: { $why }
# The next five are the $why of a refusal above.
# In refused-edit, with the edit box still open. Edit is menu-edit, Cancel reprisekit's cancel.
edit-changed = A fájljai megváltoztak a Szerkesztés megnyitása óta. A feladat mostani változatának módosításához kattintson a Mégse gombra, majd válassza újra a Szerkesztés parancsot.
not-ours = Ez a feladat nem az Ütemezett feladatok programmal készült.
no-unit-folder = A szolgáltatáskezelő nem ad meg mappát a saját feladatoknak.
# $why is what the service manager said, $left why the files in $folder could not go again.
create-left = { $why } ({ $unit } és a szolgáltatása ebben a mappában maradt: { $folder }. Az ok: { $left })
# The files hold the change. $why is what the service manager said.
edit-unloaded = „{ $name }” módosult, de a szolgáltatáskezelő még nem vette át a módosítást: { $why }
# The next two are the $why of refused-edit, where the task keeps its old settings.
edit-held = A szolgáltatáskezelő még a régi ütemezést használja.
# $why is edit-held, why the files could not be written, or what the service manager said. Disabled is
# status-disabled and Enable menu-enable.
edit-left-off = { $why } (Ha a feladat a listában most Letiltva állapotú, válassza az Engedélyezés parancsot.)
refused-delete = „{ $name }” törlése nem sikerült: { $why }
refused-enable = „{ $name }” engedélyezése nem sikerült: { $why }
refused-disable = „{ $name }” letiltása nem sikerült: { $why }
# $why in refused-disable: the timer is stopped, and the link that was its file is gone.
disable-link-lost = A fájlja ({ $file }) egy hivatkozás volt erre: { $target }. Ezt nem sikerült visszaállítani: { $why }
# Not refused: the task $name is stopped now, and something the person cannot change here starts it again.
disable-returns = { $name } a következő bejelentkezésig leállt. Egy máshol megadott beállítás minden bejelentkezéskor újra bekapcsolja.

## Properties
props-title = { $name } tulajdonságai
props-general = Általános
props-schedule = Ütemezés:
props-settings = Időzítő:
props-next = Következő futás:
props-last = Utolsó futás:
props-result = Eredménye:
props-status = Állapot:
props-runs = Futtatja:
props-command = Parancs:
props-file = Egységfájl:

## View Output; $name is the task's name
output-title = { $name } kimenete
output-reading = Napló beolvasása...
output-none = A naplóban még nincs sor ehhez a feladathoz.
# $why is what journalctl said.
output-unread = A naplót nem sikerült beolvasni: { $why }
# The $why of output-unread when the journal gave no answer.
output-slow = { $seconds } mp alatt nem érkezett válasz
output-refresh = &Frissítés

## New Task
new-title = Új feladat
new-name = Né&v:
new-program = &Program:
new-browse = &Tallózás...
new-args = &Argumentum:
# The button under Arguments: two boxes pick a folder and where its copies go, and the fields are filled.
new-copy = &Mappa másolása...
# The name the task gets. $folder is the folder's name and $place that of the drive or folder it goes to.
new-copy-name = { $folder } másolása ide: { $place }
new-copy-hint = Az új és a módosult fájlokat másolja, a célhelyen semmit sem töröl.
new-copy-inside = Egy mappa nem másolható saját magába.
# ~/Letters/Old/Letters into ~, where ~/Letters would take its files.
new-copy-over = Egy mappa nem másolható annak a mappának a helyére, amelyben benne van.
new-kind = &Futtatás:
new-day = &Nap:
new-date = &Dátum:
# The button that opens the calendar box.
new-calendar = Naptá&r...
new-time = &Időpont:
# Under the time, and in Properties. Greyed for a task that runs at log on and for a one-time task
# whose time has passed. A ticked task runs once, soon after the next log on, when a time passed
# while the user was logged off.
run-missed = Kimaradt futás pótlása &később
# Tips of the greyed box above, saying why it is greyed.
missed-at-log-on = A bejelentkezéskor futó feladatok nem pótolhatók később.
missed-over = A feladat időpontja elmúlt, ezért nem fut le újra.
missed-not-ours = Csak az Új feladat gombbal készített és máshol nem módosított feladatok pótolhatók később.
# The Day list's row after 31, for monthly tasks.
new-last-day = Utolsó nap
new-create = &Létrehozás
kind-minutes = { $n } percenként
kind-hourly = Óránként
kind-daily = Naponta
# Monday to Friday.
kind-weekdays = Hétköznapokon
kind-weekly = Hetente
kind-monthly = Havonta
kind-once = Egyszer
kind-logon = Bejelentkezéskor
kind-startup = Rendszerindításonként egyszer, bejelentkezéskor
new-no-name = Írja be a feladat nevét.
new-name-taken = Már van ilyen nevű feladat.
new-no-program = Írja be a futtatandó programot, vagy keresse meg a Tallózás gombbal.
# $program is what was typed.
new-no-such-program = Ez a program nem található: { $program }
new-quote = Az egyik argumentumban nincs lezárva egy idézőjel, vagy \ áll a végén.
new-control = A név, a program és az argumentumok nem tartalmazhatnak vezérlőkaraktereket.
new-special = A program elérési útjában ezek nem szerepelhetnek: \ " ' * ? [
new-no-helper = A rendszerindításonként egyszer futó feladathoz a reprise-schedtasks programnak a PATH egyik mappájában kell lennie.
new-bad-date = A dátumot így írja be: 2026-12-31.
new-past = Ez az időpont már elmúlt.
# $day is 29, 30 or 31.
new-short-months = Azok a hónapok kimaradnak, amelyekben nincs { $day }. nap. Az Utolsó nap minden hónapban lefut.
browse-title = Tallózás
browse-all = Minden fájl (*.*)
copy-from-title = Másolandó mappa kiválasztása
copy-into-title = A másolat helyének kiválasztása

## What the ready folder copy prints, shown by View Output
copy-no-folder = { $folder } nincs a helyén. Ha másik meghajtón van, csatlakoztassa a meghajtót, és futtassa újra a feladatot.
# $path is a file or folder and $why ends without a full stop: Access is denied
copy-failed = { $path } másolása nem sikerült: { $why }.
# After the first ones of many with one $why.
copy-failed-more = Ugyanezért további { $more } elem másolása nem sikerült.
# $path is a socket or a device.
copy-no-file = { $path } kimaradt, mert nem tartalmaz másolható adatot.
# This and the next two that end in -more stand for the rest of many, whose first ones are named above.
copy-no-file-more = További { $more } elem kimaradt, mert nem tartalmaz másolható adatot.
# The drive is not mounted, or another one is in its place.
copy-other-drive = A másolás elmaradt, mert { $folder } nem azon a meghajtón van, amelyhez a feladat készült. Csatlakoztassa azt a meghajtót, és futtassa újra a feladatot. Ha inkább a most csatlakoztatott meghajtót használja, válassza a Szerkesztés parancsot, és adja meg újra a mappákat.
copy-no-place = A másolás elmaradt, mert { $folder } nem nyitható meg: { $why }.
# In place of $why.
copy-now-a-link = Most hivatkozás, a feladat készítésekor pedig mappa volt
copy-start = { $from } másolása ide: { $into }.
copy-newer = { $path } kimaradt, mert a célhelyen újabb van belőle.
copy-newer-more = További { $more } elem kimaradt, mert a célhelyen újabb van belőle.
copy-gone = { $path } még a másolás előtt eltűnt.
copy-gone-more = További { $more } elem még a másolás előtt eltűnt.
# Another program changed the copy meanwhile. $name is one of the two, such as "plan (2).txt".
copy-beside = { $path } másolata a célhelyen megváltozott, miközben a feladat lecserélte. Mindkettő megvan, az egyik ezen a néven: { $name }
# The paths of the first ones follow, each on a line of its own, and copy-links-more when there are more.
copy-links = { $links } hivatkozás kimaradt, mert a célmeghajtó nem tud hivatkozásokat tárolni:
copy-links-more = és még { $more } hivatkozás
copy-done = { $copied } fájl átmásolva.
# The files and folders that could not be copied; the lines above name them.
copy-failures = { $failed } fájl vagy mappa másolása nem sikerült.

## The calendar box for a one-time task's date; the first two are spoken names
date-month = Hónap
date-year = Év
date-title = Dátum

## Edit, in the New Task box
edit-title = Feladat szerkesztése
# $name is the task's name.
edit-unread = „{ $name }” fájljait az Ütemezett feladatok programon kívül módosították, ezért a feladat itt nem szerkeszthető.

## The notification of a failed run; $name is the task's name
failed-title = Egy ütemezett feladat nem sikerült
failed-exit = „{ $name }” kilépett, állapotkód: { $status }.
# $signal is the signal's name, KILL.
failed-signal = „{ $name }” futását egy szignál leállította: { $signal }.
failed-timeout = „{ $name }” túllépte az időkorlátot.
failed-no-memory = „{ $name }” futása közben elfogyott a memória.
# The service manager could not set up what the program runs in.
failed-resources = „{ $name }” indítása nem sikerült.
failed-too-often = „{ $name }” túl gyakran indult el.
failed-not-started = „{ $name }” futása nem sikerült, mert a program el sem indult.
# $result is how systemd says the run ended.
failed-other = „{ $name }” futása nem sikerült: { $result }.
# The button that opens what the task wrote.
failed-view = Kimenet megtekintése

## Delete; $name is the task's name, $unit its timer
delete-title = Feladat törlése
delete-text = Törli ezt a feladatot: „{ $name }”? Az időzítője és a szolgáltatása ({ $unit }) leáll, a fájljaik törlődnek.
delete-yes = &Törlés
