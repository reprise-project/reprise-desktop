# Software Updates: the update list, the tray tips and balloons, install and check messages.

## Update kinds, groups and origins
update-kind-security = Biztonsági frissítés
update-kind-important = Fontos frissítés
update-kind-bugfix = Hibajavítás
update-kind-normal = Frissítés
update-kind-enhancement = Továbbfejlesztés
update-kind-low = Választható frissítés
update-group-packages = Rendszercsomagok
# The heading where the system packages install all or none, so one check box sets them all.
update-group-packages-together = A rendszercsomagok csak együtt frissíthetők
update-group-flatpak = Flatpak
update-group-snap = Snap-csomagok
update-group-firmware = Firmware
update-install-system = rendszer
update-install-user = saját
update-origin-app = Program ({ $install })
update-origin-runtime = Futtatókörnyezet ({ $install })
update-count = { $count } frissítés

## Window headline
headline-unchecked = A Reprise még nem keresett frissítéseket.
headline-checking = Frissítések keresése...
headline-up-to-date = A számítógép naprakész.
headline-packages-unchecked = A rendszercsomagok frissítéseinek keresése elmaradt. Ellenőrizze, hogy a packagekit csomag telepítve van-e, majd kattintson a Keresés most gombra.
headline-none-selected = Bejelölve: 0 / { $updates }. Jelölje be a telepítendő frissítéseket.
headline-some-selected = Bejelölve: { $picked } / { $updates }. A letöltéshez és a telepítéshez kattintson a Telepítés gombra.
headline-available = { $updates } érhető el a számítógéphez. A letöltéshez és a telepítéshez kattintson a Telepítés gombra.
headline-installing = Frissítések telepítése. Ez az ablak bezárható, a telepítés folytatódik.
headline-restart-picked = A frissítés befejezéséhez újra kell indítani a számítógépet. Bejelölve: { $updates }. A { $picked ->
        [one] telepítéséhez
       *[other] telepítésükhöz
    } kattintson a Telepítés gombra, vagy válassza az Újraindítás most gombot.
headline-installed-restart = A frissítések telepítve vannak. A befejezéshez indítsa újra a számítógépet.
headline-installed-logoff = A frissítések telepítve vannak. A befejezéshez jelentkezzen ki, majd be újra.
headline-installed = A frissítések telepítve vannak.
headline-due-system = A rendszer frissült. Lehet, hogy a számítógép újraindításáig néhány eszköz nem működik.
headline-due-reprise = A Reprise frissült. Az új verzió használatához jelentkezzen ki, majd be újra, vagy indítsa újra a számítógépet.
headline-needs = A bejelölt elemekhez további { $count } frissítés kell, { $count ->
        [one] már ez is be van jelölve
       *[other] már ezek is be vannak jelölve
    } a listában. A folytatáshoz kattintson újra a Telepítés gombra.
# $count counts the updates, $apps the programs.
headline-needs-access = { $count ->
        [0] {""}
        [one] További 1 frissítés kell, már be van jelölve.{" "}
       *[other] További { $count } frissítés kell, már be vannak jelölve.{" "}
    }{ $apps ->
        [one] 1 program széles körű hozzáférést kap: olvassa el a róla szóló sort a lista alatt, majd kattintson újra a Telepítés gombra.
       *[other] { $apps } program széles körű hozzáférést kap: olvassa el a róluk szóló sorokat a lista alatt, majd kattintson újra a Telepítés gombra.
    }
needs-name-branch = { $name } ({ $branch })
needs-name-branch-install = { $name } ({ $branch }, { $install })
progress-line = { $doing } ({ $percent }%)
check-skipped-metered = Forgalmi díjas kapcsolaton a Reprise kihagyja az ütemezett keresést. A kereséshez kattintson a Keresés most gombra.
check-skipped-packages = A rendszercsomagok kimaradnak: a PackageKit nincs telepítve, vagy nem indult el.
headline-available-admin = { $updates } érhető el a számítógéphez. { $count ->
        [one] Ezt
       *[other] Ezeket
    } a számítógép egyik rendszergazdája telepítheti.

## Tray tips
tip-installing-percent = Frissítések telepítése ({ $percent }%)
tip-installing = Frissítések telepítése
tip-restart = A frissítések befejezéséhez indítsa újra a számítógépet
tip-due-system = A frissítés befejezéséhez indítsa újra a számítógépet
tip-due-reprise = A Reprise frissítésének befejezéséhez jelentkezzen ki, vagy indítsa újra a számítógépet
tip-logoff = A frissítések befejezéséhez jelentkezzen ki
tip-up-to-date = A számítógép naprakész
tip-packages-unchecked = A rendszercsomagok frissítéseinek keresése elmaradt
tip-available = { $updates } érhető el

## Balloons
balloon-news-security = Biztonsági frissítések érhetők el a számítógéphez
balloon-news = Frissítések érhetők el a számítógéphez
balloon-news-body = { $updates } érhető el. Az áttekintéshez és a telepítéshez kattintson ide.
check-failed = A frissítések keresése nem sikerült. { $why }
install-failed = A frissítések telepítése nem sikerült. { $why }
install-some-failed = Néhány frissítés telepítése nem sikerült. { $why }
install-late = A frissítések telepítve vannak. { $why }
# $access is a sentence for each access (the "access-" messages). Programs... is open-programs.
install-late-access = { $name } többre képes, mint amit a Reprise korábban meg tudott állapítani. { $access } Ha ezt nem szeretné, kattintson a Programok... gombra, és távolítsa el.
balloon-installed-title = Frissítések telepítve
balloon-installed-restart = A befejezéshez indítsa újra a számítógépet.
balloon-installed-logoff = A befejezéshez jelentkezzen ki, majd be újra.
balloon-installed-packages-unchecked = A rendszercsomagok frissítéseinek keresése elmaradt.
balloon-due-system = A rendszer frissült. Lehet, hogy az újraindításig néhány eszköz nem működik.
balloon-due-reprise-title = A Reprise frissült
balloon-due-reprise = Az új verzió használatához jelentkezzen ki, majd be újra, vagy indítsa újra a számítógépet.
balloon-request-now = A firmware-frissítés beavatkozásra vár
balloon-request-later = Fejezze be a firmware-frissítést

## Window and tray
updates-title = Szoftverfrissítések
# The spoken name of the update list.
list = Frissítések
column-name = Név
column-version = Verzió
column-type = Típus
# The Version cell of a Flatpak update built again under the version installed.
version-new-build = { $version } (új build)
check-now = &Keresés most
# Opens the list of installed programs, where they can be uninstalled.
open-programs = &Programok...
install = &Telepítés
restart-now = Ú&jraindítás most
tray-review = Frissítések á&ttekintése
tray-check = Frissítések &keresése
balloon-restart-now = Újraindítás most
balloon-later = Később
install-preparing = Telepítés előkészítése
install-failed-title = A frissítések telepítése nem sikerült
install-some-failed-title = Nem minden frissítés települt
install-late-title = Egy frissítés széles körű hozzáférést kapott
install-needs-title = További frissítések kellenek
install-updating = { $name } frissítése
install-no-bus = A rendszerbusz nem érhető el.
install-no-packagekit = A PackageKit nincs telepítve, vagy nem indult el.
install-no-fwupd = Az fwupd nincs telepítve, vagy nem indult el.

## Install guard
# A list of package names grown by one: $list holds the names before $name.
package-list-next = { $list }, { $name }
guard-more = { $list } és még { $count }
# $whose says which packages would go: the system's, listed in $system, those of Reprise itself,
# listed in $reprise, or both. $system_more and $reprise_more count the ones that a list leaves out.
guard-refusal =
    { $verb ->
        [install] A telepítésével ezek törlődnének:
       *[uninstall] Az eltávolításával ezek is törlődnének:
    } { $whose ->
        [system] { $system }{ $system_more ->
            [0] {""}
           *[other] { " " }és még { $system_more }
        } (a rendszerhez kell)
        [reprise] { $reprise }{ $reprise_more ->
            [0] {""}
           *[other] { " " }és még { $reprise_more }
        } (a Reprise része)
       *[both] { $system }{ $system_more ->
            [0] {""}
           *[other] { " " }és még { $system_more }
        } (a rendszerhez kell) és { $reprise }{ $reprise_more ->
            [0] {""}
           *[other] { " " }és még { $reprise_more }
        } (a Reprise része)
    }.

## Install sheet
installer-no-packagekit =
    { $verb ->
        [install] Az ilyen csomagokat a Reprise a PackageKittel telepíti, de az nincs telepítve, vagy nem indult el.
       *[uninstall] A rendszer csomagjait a Reprise a PackageKittel távolítja el, de az nincs telepítve, vagy nem indult el.
    }
installer-no-flatpak = Ehhez a programhoz a Flatpak is kell, de az nincs telepítve.
installer-bad-app-id = A program Flatpak-azonosítója érvénytelen, ezért a Reprise nem tudja eltávolítani.
installer-unknown = Ismeretlen
installer-size-later = A letöltés kezdetekor derül ki
installer-size-up-to = Legfeljebb { $size } letöltés
# $file is the size of the file that is installed, $size what comes from the web besides.
installer-size-file = { $file }, és legfeljebb { $size } letöltés
installer-launcher-note = Csak az indító törlődik. A program, amely telepítette, megtartja a saját fájljait.
installer-also-uninstall = Vele együtt { $count } rá épülő csomag is törlődik: { $list }.
# The same on the last page, once they are gone.
installer-also-uninstalled = Vele együtt { $count } rá épülő csomag is törlődött: { $list }.
installer-also-install = Vele együtt { $count } csomag települ vagy frissül: { $list }.
installer-note-removes = A telepítésével { $count } csomag törlődik: { $list }.
# { $removes } is installer-note-removes.
installer-note-removes-also = { $removes } Emellett { $count } csomag települ vagy frissül: { $list }.
installer-conflicts =
    Ütközik { $count } telepített csomaggal: { $list }. Előbb { $count ->
        [one] ezt
       *[other] ezeket
    } távolítsa el.
installer-password-dismissed = A jelszó megadása elmaradt.
installer-fact-app-id = Azonosító:
installer-fact-version = Verzió:
installer-fact-size = Méret:
installer-fact-source = Forrás:
installer-fact-installed-by = Telepítette:
installer-fact-package = Csomag:
installer-fact-branch = Ág:
installer-fact-file = Fájl:
installer-fact-packager = Csomagkészítő:
# $who is me for a copy of this user alone, else all, as in every message here.
installer-source-flatpak-install = { $origin } (Flatpak, { $who ->
    [me] csak ebben a fiókban
   *[other] minden felhasználónak
})
installer-source-package = Rendszercsomag
installer-source-flatpak = { $source } (Flatpak)
installer-source-bundle = Flatpak-csomagfájl
installer-source-snap = Snap
installer-source-snap-by = { $publisher } (Snap)
installer-note-snap-files = A beállításai és a fájljai is törlődnek: snap/{ $name } minden felhasználó saját mappájában, és /var/snap/{ $name }. A snapd 31 napig megőriz egy másolatot, hacsak ez nincs kikapcsolva.
installer-note-kept-files = A beállításai és a fájljai megmaradnak a saját mappában.
# After an uninstall, when the program is installed a second time.
installer-copy-stays = { $who ->
    [me] Az ebben a fiókban telepített példány megmarad.
   *[other] A minden felhasználónak telepített példány megmarad.
}
# $folder is a folder in the home folder, as in ".var/app/org.example.App".
installer-settings-stay = A beállításai és a fájljai megmaradnak a saját mappában, itt: { $folder }.
installer-settings-open = A beállításai és a fájljai megmaradnak a saját mappában, itt: { $folder }. Ha ezeket is törölné, előbb zárja be a programot.
installer-settings-go = A beállításai és a fájljai a saját mappából ({ $folder }) a Lomtárba kerülnek, az engedélyei és a gyorsbillentyűi pedig törlődnek.
installer-settings-gone = A beállításai és a fájljai a Lomtárban vannak.
# $why is one or two sentences.
installer-settings-permissions-stay = A beállításai és a fájljai a Lomtárban vannak. Néhány engedélye megmaradt, ezek a Beállítások > Adatvédelem oldalon törölhetők. { $why }
installer-settings-failed = A beállításai és a fájljai a saját mappában maradnak ({ $folder }): { $why }
# Shown under the progress bar.
installer-doing-settings = Beállítások áthelyezése a Lomtárba
# $size is how much disk space they take.
installer-left-runtimes = Megmaradt { $size } Flatpak-futtatókörnyezet, amelyet már egyetlen program sem használ. A Lemezhasználat Takarítás parancsa eltávolítja.
# $command is typed as it is, and also removes $before packages that nothing needed before the uninstall.
installer-left-packages =
    Megmaradt { $count } csomag, amelyre már nincs szükség{ $before ->
        [0] {""}
       *[other] {" "}(és még { $before } korábbról)
    }. Az eltávolításhoz futtassa ezt egy terminálban: { $command }
installer-note-commands =
    { $count ->
        [one] Ez a parancs nem működik többé a terminálban és a parancsfájlokban
       *[other] Ezek a parancsok nem működnek többé a terminálban és a parancsfájlokban
    }: { $list }.
installer-note-not-there = Már nincs telepítve.
installer-note-branches = Több verziója is telepítve van, és a Start menü nem jelzi, melyiket indítja. A megfelelőt a Szoftverfrissítések Programok... gombjával távolíthatja el.
# $why is what Flatpak or snapd said.
installer-note-not-known = A Reprise nem tudta megállapítani, hogy telepítve van-e még. { $why }
installer-note-not-listed = A rendszer része, vagy használja egy telepített elem vagy egy rendszerbeállítás, ezért a Reprise nem távolítja el.
# $places are files or folders, as in "/etc/fstab, /etc/greetd".
installer-note-unchecked = A Reprise nem tudta ellenőrizni ezeket, pedig lehet, hogy elindítják: { $places }.
# $places are files, as in "/etc/profile.d/browser.sh".
installer-note-called = Rendszerbeállítások használják: { $places }.
installer-note-by-itself = A háttérben vagy indításkor futó részei is törlődnek.
installer-source-appimage = AppImage
installer-note-appimage = Ez a fájl a Lomtárba kerül: { $file }. A program eltűnik a Start menüből, a beállításai megmaradnak.
installer-note-appimage-gone = Ez a fájl nincs a helyén, vagy a meghajtója nincs csatlakoztatva: { $file }. A program eltűnik a Start menüből.
installer-note-wine = Megnyílik a program saját eltávolítója, amely további kérdéseket tehet fel.
installer-doing-wine = Megnyílt a saját eltávolítója, és a Bezárás után is nyitva marad
installer-doing-wine-stays = Még telepítve van: az eltávolítója nyitva van, vagy bezárták
wine-none = A Wine nincs telepítve.
wine-no-answer = A Wine nem közölte, hogy telepítve van-e még.
installer-note-no-owner = Ez a program egyetlen telepített csomaghoz sem tartozik.
installer-note-no-remover = Ez a program nem csomagból vagy Flatpakból származik, ezért a Reprise nem tudja eltávolítani.
# These notes stand under the question whether to install it, then under the news that it was.
installer-note-ref-same-source = { $who ->
    [me] Csak ebben a fiókban, a szükséges futtatókörnyezettel együtt, ugyanabból a forrásból. A forrás megmarad a későbbi telepítésekhez és frissítésekhez.
   *[other] A számítógép minden felhasználójának, a szükséges futtatókörnyezettel együtt, ugyanabból a forrásból. A forrás megmarad a későbbi telepítésekhez és frissítésekhez.
}
# The file does not say where its runtime comes from, and Flatpak does not look in the file's source.
installer-note-ref-runtime-unnamed = { $who ->
    [me] Csak ebben a fiókban, a szükséges futtatókörnyezettel együtt, amely egy már felvett forrásból származik. A program saját forrása megmarad a frissítésekhez.
   *[other] A számítógép minden felhasználójának, a szükséges futtatókörnyezettel együtt, amely egy már felvett forrásból származik. A program saját forrása megmarad a frissítésekhez.
}
installer-note-ref-runtime = { $who ->
    [me] Csak ebben a fiókban. A futtatókörnyezete innen származik: { $runtime }. Mindkét forrás megmarad.
   *[other] A számítógép minden felhasználójának. A futtatókörnyezete innen származik: { $runtime }. Mindkét forrás megmarad.
}
installer-note-ref-new-source = { $who ->
    [me] A futtatókörnyezete innen származik: { $runtime }. Ezt a forrást a fájl nem nevezi meg. A forrás felvételéhez (csak ebben a fiókban) kattintson újra a Telepítés gombra. A forrás megmarad.
   *[other] A futtatókörnyezete innen származik: { $runtime }. Ezt a forrást a fájl nem nevezi meg. A forrás felvételéhez (minden felhasználónak) kattintson újra a Telepítés gombra. A forrás megmarad.
}
# $access is a sentence for each access that opens the sandbox wide (the "access-" messages).
installer-note-access = { $access } A telepítéshez kattintson újra a Telepítés gombra.
# The program was just installed. $access is as in installer-note-access.
installer-note-access-late = Többre képes, mint amit a Reprise a telepítés előtt meg tudott állapítani. { $access } Ha ezt nem szeretné, kattintson az Eltávolítás gombra.
installer-plan-unread = A Reprise nem tudta értelmezni, hogy a Flatpak szerint mit módosít a telepítés, ezért leállította.
access-outside = Az elkülönített környezetén kívül is futtathat programokat.
access-files = A felhasználó minden fájlját olvashatja és módosíthatja.
access-files-read = A felhasználó minden fájlját olvashatja.
access-devices = A számítógép minden eszközét használhatja.
access-session-bus = Vezérelheti a munkamenet programjait.
access-system-bus = A rendszer minden szolgáltatását elérheti.
access-windows = Olvashatja és vezérelheti az X11-programok ablakait.
access-unread = A Reprise nem tudta beolvasni, mihez fér hozzá, ezért lehet, hogy bármit megtehet.
installer-note-ref-is-runtime = Ez a fájl nem programot telepít, hanem más Flatpak-programok összetevőjét, ezért a Reprise nem telepíti.
installer-note-ref-address = Ez a fájl olyan forrást nevez meg, amelynek a címe nem egyszerű https:// cím, ezért a Reprise nem telepít belőle.
installer-note-ref-long = Az egyik forrás címe túl hosszú, nem fér ki teljesen, ezért a Reprise nem telepít belőle.
installer-note-ref-unsigned = A fájlban nincs kulcs a program aláírásának ellenőrzéséhez, ezért a Reprise nem telepíti.
installer-source-unnamed = A szükséges futtatókörnyezet forrása nincs felvéve ezen a számítógépen, enélkül pedig a fájl nem telepíthető.
installer-asked-other = A Flatpak olyat kérdezett, amire a Reprise nem tud válaszolni.
installer-runtime-source-bad = A futtatókörnyezet forrását megnevező fájlban nincs egyszerű https:// cím, vagy nincs kulcs az aláírások ellenőrzéséhez.
# $host is where the file comes from.
installer-runtime-source-foreign = A fájl, amely a Flathubot nevezi meg a futtatókörnyezet forrásaként, nem a Flathubról származik, hanem innen: { $host }.
installer-runtime-source-unread = A futtatókörnyezet forrását megnevező fájlt nem sikerült beolvasni: { $why }.
installer-packager-checked = { $name } (az aláírást a telepítés ellenőrzi)
installer-packager-unverified = (nem ellenőrzött) { $name }
installer-note-bad-kind = A Reprise nem tud ilyen fájlt telepíteni.
installer-note-not-flatpak = Ez a fájl nem nevez meg Flatpak-programot.
installer-note-bundle = { $who ->
    [me] Csak ebben a fiókban.
   *[other] A számítógép minden felhasználójának.
}
installer-note-other-packages = Ez a rendszer másféle csomagokat használ.
installer-nothing-to-do = Nincs teendő.
installer-launcher-failed = Az indítót nem sikerült eltávolítani: { $why }.
installer-doing-install = Telepítés: { $id }
installer-doing-uninstall = Eltávolítás: { $id }
# $list holds the hosts of the software sources; $why is a whole sentence.
installer-sources-stay =
    { $count ->
        [one] A felvett forrás megmarad
       *[other] A felvett források megmaradnak
    }: { $list }. { $why }
# $folders holds the folders of Start's Programs menu: "Internet, Office".
installer-in-start = { $count ->
    [one] { $name } itt van a Start menüben: { $folders }.
   *[other] A programjai itt vannak a Start menüben: { $folders }.
}
installer-run-gone = { $name } nem indult el, mert már nincs telepítve.
installer-waiting-flatpak = Várakozás a Flatpak leállására
installer-undoing = A megszakításig telepített elemek eltávolítása
installer-file-unreadable = A Reprise nem tudta beolvasni a fájlt: { $why }.
installer-stopped-install = A telepítés váratlanul leállt.
installer-stopped-uninstall = Az eltávolítás váratlanul leállt.
installer-preparing = Előkészítés

## PackageKit, pacman and Flatpak
step-download = { $name } letöltése
step-install = { $name } telepítése
step-remove = { $name } eltávolítása
pk-timeout = A PackageKit túl sokáig nem végzett, ezért a Reprise leállította.
pk-stopped = A PackageKit leállt.
pk-quiet = A PackageKit már nem válaszol.
pk-unfinished = A PackageKit nem hajtotta végre a teljes kérést.
cancelled-uninstall = Az eltávolítás megszakítva.
cancelled-install = A telepítés megszakítva.
cancelled-update = A frissítés megszakítva.
pkgfile-no-tool = { $program } nincs telepítve, ezért a Reprise nem tudja beolvasni ezt a csomagot.
pkgfile-unreadable = A csomagot nem sikerült beolvasni.
pkgfile-not-a-package = Ez nem csomagfájl.
pkgfile-no-name = A csomagban nincs megadva a csomag neve.
pkgfile-pkexec-failed = A pkexec elindítása nem sikerült: { $why }.
pkgfile-pacman-failed = A pacman nem telepítette a csomagot.
flatpak-start-failed = A Flatpak elindítása nem sikerült: { $why }.
flatpak-failed = A Flatpak hibát jelzett.
flatpak-timeout = A Flatpak túl sokáig nem végzett, ezért a Reprise leállította. Próbálja újra később.
flatpak-plan-unread = A Flatpak nem közölte, mit módosítana a telepítésük.
flatpak-plan-changed = Időközben megváltozott, hogy mit módosítanak. A megtekintéséhez kattintson újra a Telepítés gombra.
# The line of an app that its maker replaced by another one, $name.
update-replaced = A készítője ezzel váltotta fel: { $name }. A Telepítés gomb ezért eltávolítja.
# The line of the other app.
update-replaces = Ezt váltja fel: { $name }.
update-from = forrás: { $origin }
update-from-size = forrás: { $origin }, letöltés: { $size }

## snapd
snap-size = letöltés: { $size }
snap-unreachable = A snapd nem érhető el: { $why }.
snap-unreadable = A snapd olyan választ küldött, amelyet a Reprise nem tud értelmezni.
snap-failed = A snapd hibát jelzett, de nem közölte, mi az.
snap-stalled = A snapd nem jelzi többé, hol tart.
snap-asking = Engedély kérése a Snap-csomagok frissítéséhez
snap-remove-asking = Engedély kérése a Snap-csomag eltávolításához

## Firmware
fwupd-unfinished = Az fwupd már nem válaszol, pedig a firmware telepítése még nem fejeződött be.
fwupd-curl-failed = A curl elindítása nem sikerült: { $why }.
fwupd-download-failed = { $url } letöltése nem sikerült: { $why }
# { $why } is a whole reason with no full stop, as in fwupd-open-failed.
fwupd-no-cache = A Reprise nem talált helyet a firmware letöltéséhez: { $why }.
fwupd-open-failed = { $path } megnyitása nem sikerült: { $why }.
fwupd-step-decompress = Firmware előkészítése: { $name }
fwupd-step-write = Firmware írása: { $name }
fwupd-step-verify = Ellenőrzés: { $name }
fwupd-step-restart = Újraindítás: { $name }
fwupd-step-schedule = Frissítés ütemezése: { $name }
fwupd-step-auth = Várakozás a hitelesítésre
fwupd-step-busy = Várakozás erre: { $name }
fwupd-step-user = Beavatkozásra vár
fwupd-request-replug = A frissítés folytatásához húzza ki, majd csatlakoztassa újra ezt az eszközt: { $name }
fwupd-request-remove-cable = A frissítés folytatásához húzza ki ennek az eszköznek az USB-kábelét: { $name }
fwupd-request-insert-cable = A frissítés folytatásához csatlakoztassa újra ennek az eszköznek az USB-kábelét: { $name }
fwupd-request-replug-power = A frissítés folytatásához húzza ki, majd csatlakoztassa újra ennek az eszköznek a tápkábelét: { $name }
fwupd-request-unlock = A frissítés folytatásához nyomja meg a feloldás gombot ezen az eszközön: { $name }
fwupd-request-keep-power = Ne kapcsolja ki a számítógépet, és ne húzza ki a tápkábelét, amíg ez az eszköz frissül: { $name }
fwupd-request-restart-daemon = A frissítés befejezéséhez ({ $name }) indítsa újra az fwupd szolgáltatást.
fwupd-request-waiting = { $name } beavatkozásra vár a frissítés folytatásához.
fwupd-no-newer = Nincs újabb firmware ehhez az eszközhöz: { $name }
fwupd-no-source = Nincs honnan letölteni a firmware-t ehhez az eszközhöz: { $name }
fwupd-downloading = Firmware letöltése: { $name }

##

programs-head = A számítógépre telepített programok:
programs-title = Program eltávolítása
programs-list = Programok
programs-kind = Típus
programs-size = Méret
programs-kind-program = Program
programs-kind-command = Parancs
programs-kind-flatpak-user = Flatpak (saját)
programs-kind-wine = Wine-program
programs-uninstall = &Eltávolítás...
programs-reading = Telepített programok keresése...
programs-none = Itt nincs eltávolítható program.
# Two lines under the list.
programs-system = A parancsok nincsenek a Start menüben. Csak a külön telepítettek láthatók itt.
programs-more = A rendszer részei és a más programok által is használható parancsok nem láthatók itt.
# In place of the second line. { $sources } is one or more of the three below.
programs-unread = Hiányzik innen, mert a Reprise nem tudta beolvasni: { $sources }.
programs-unread-packages = csomagok
programs-unread-flatpaks = Flatpak-programok
programs-unread-snaps = Snap-csomagok
