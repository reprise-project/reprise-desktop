# User Accounts: the list, the property sheet and the dialogs.

add-account-intro =
    Írja be az új felhasználó nevét. A felhasználónévvel lehet
    bejelentkezni, és az később nem módosítható.
add-account-user-name = &Felhasználónév:
add-account-password = &Jelszó:
add-account-confirm = Jelszó &ismét:
add-account-at-login = Az &első bejelentkezéskor kérjen új jelszót
add-account-create = Létrehozás
add-account-type-name = Írjon be egy felhasználónevet.
add-account-name-too-long = A felhasználónév hosszabb 32 karakternél.
add-account-name-rules = Ékezet nélküli kisbetű, számjegy, - és _ lehet, az elején betű.
add-account-name-taken = Ez a felhasználónév már foglalt.
add-account-type-password = Írjon be egy jelszót a fióknak.
add-account-passwords-differ = A két jelszó nem egyezik.

## Properties sheet
props-tab-general = Általános
props-tab-picture = Kép
props-tab-password = Jelszó
props-tab-fingerprints = Ujjlenyomatok
props-title = { $name } tulajdonságai
props-no-password = Ennek a fióknak nincs jelszava. Írjon be neki egyet.
props-may-have-no-password = Ennek a fióknak a következő bejelentkezéskor amúgy is új jelszót kell választania, és lehet, hogy addig nincs jelszava. Írjon be neki egyet.
props-full-name = &Teljes név:
props-user-name = Felhasználónév:
props-account-type = Fiók típusa
props-standard = &Normál felhasználó
props-standard-desc = Programokat használhat, és a saját beállításait módosíthatja.
props-admin = &Rendszergazda
props-admin-desc = Bármely beállítást módosíthat, és más fiókokat is kezelhet.
props-remote = Másik számítógépről is &bejelentkezhet
props-remote-session = A kikapcsolása nem zárja be a már megnyitott munkamenetet.
props-remote-stopped = Ehhez futnia kell a Reprise bejelentkezéskezelőjének, de most nem fut.
props-remote-missing = Ehhez a Reprise bejelentkezéskezelője kell, de nincs telepítve.
# Under the check box for an account whose membership User Accounts cannot change, such as one
# from a directory server. The box still shows whether the account can log on.
props-remote-fixed = Ennél a fióknál ez itt nem módosítható.
props-remote-unread = Nem sikerült lekérdezni, ki jelentkezhet be másik számítógépről.
props-remote-other-group = A bejelentkezéskezelő most ennek a csoportnak a tagjait engedi be: { $group }. Ez itt nem módosítható.
# On the Password tab while props-remote is clear for your account. $check is its label, $tab its tab's.
props-remote-unticked = Távoli asztali jelszó csak akkor állítható be, ha egy rendszergazda bejelöli ezt: „{ $check }” ({ $tab } lap).
# Under the account type of another person's account. While it is ticked nobody can log on with
# the account, by any way; its files stay.
props-off = A fiók &kikapcsolása (senki sem jelentkezhet be vele)
# The same box while the account's password is locked and nothing more is known: a key may still open
# the account. Clearing it unlocks the password.
props-locked = A fiók jel&szava zárolva van (kulccsal talán még használható)
props-password-intro-locked =
    A fiók jelszava zárolva van. Az új jelszó beállítása
    a zárolást is feloldja.
props-password-intro-off =
    Ez a fiók ki van kapcsolva. Az új jelszó beállítása
    újra bekapcsolja.
props-picture-intro =
    Válasszon képet a fióknak, vagy tallózzon egy sajátot.
    A nem négyzet alakú képből a közepe látszik.
props-password-intro-none =
    A fióknak nincs jelszava. A beállításához írja be
    kétszer az új jelszót.
props-password-intro-change =
    A jelszó módosításához írja be a jelenlegi jelszót,
    majd kétszer az újat.
props-current-password = Jele&nlegi jelszó:
props-new-password = Ú&j jelszó:
props-confirm-new-password = Új jelszó &ismét:
props-password-intro-other =
    Állítson be új jelszót ennek a fióknak. Amit a régi jelszó
    nyitott, például a kulcstartóban tárolt jelszavak, zárolva
    marad, amíg a régi jelszóval fel nem oldják.
props-at-next-login = A &következő bejelentkezéskor kérjen új jelszót
props-need-current = Előbb írja be a jelenlegi jelszót.
props-need-new = Írjon be egy új jelszót.
props-new-differ = A két új jelszó nem egyezik. Írja be őket újra.
props-new-same = Az új jelszó megegyezik a jelenlegivel.
props-name-chars = A teljes névben nem lehet kettőspont vagy vessző.

## Account list
accounts-your-account = Saját fiók
accounts-other-accounts = Más fiókok
accounts-intro = Válassza ki a módosítandó fiókot, vagy adjon hozzá újat.
accounts-add = &Hozzáadás...
accounts-remove = &Eltávolítás
accounts-properties = T&ulajdonságok
# The window as a settings page: its heading and the task links in its side pane.
accounts-heading = Felhasználói fiókok módosítása
accounts-task-add = Fiók hozzáadása
accounts-task-properties = Fiók módosítása
accounts-task-remove = Fiók eltávolítása
accounts-reading = A fiókok beolvasása...
accounts-deleting = A fiók törlése...
# A row's second line; $on is "yes" while the account has a session open, "off" when it is
# switched off, "locked" when its password is known to be locked and nothing more (a key may still
# open it) and "none" when it opens without a password.
accounts-caption =
    { $on ->
        [off] { $kind } - { $login } - Kikapcsolva
        [none] { $kind } - { $login } - Nincs jelszava
        [locked] { $kind } - { $login } - Zárolt jelszó
        [yes] { $kind } - { $login } - Bejelentkezve
       *[no] { $kind } - { $login }
    }

## Remote Desktop password dialog
rdpassword-wrong-password = Helytelen jelszó.
rdpassword-too-short = Legalább { $min } karakter legyen.
rdpassword-differ = A két új jelszó nem egyezik.
rdpassword-same-as-login = Ne a bejelentkezési jelszót használja.
rdpassword-too-common = Ez a jelszó túl gyakori. Válasszon másikat.
rdpassword-not-remote-user = Ezzel a fiókkal nem lehet távolról bejelentkezni.
rdpassword-failed = A jelszót nem sikerült módosítani.
rdpassword-login-password = &Bejelentkezési jelszó:
rdpassword-new-password = Új &távoli asztali jelszó:
rdpassword-confirm = Új jelszó &ismét:
rdpassword-title-create = Távoli asztali jelszó létrehozása
rdpassword-title-change = Távoli asztali jelszó módosítása
rdpassword-title-remove = Távoli asztali jelszó eltávolítása

## Password change through passwd
passwd-not-set = A jelszót nem sikerült beállítani, mert a rendszer jelszóprogramjai nem indultak el. Indítsa újra a számítógépet, majd próbálja újra.
passwd-cannot-change = Itt nem lehet módosítani a jelszót.
passwd-current-incorrect = A jelenlegi jelszó helytelen.
passwd-not-changed = A jelszó nem változott meg.
passwd-stopped = A passwd már nem válaszol.

## Window and dialogs
accounts-title = Felhasználói fiókok
# What a screen reader calls the list of accounts.
accounts-list = Felhasználói fiókok
accounts-busy = Egy másik módosítás még folyamatban van. Próbálja újra, ha befejeződött.
accounts-unreadable = A Felhasználói fiókok ablakhoz az AccountsService kell. Telepítse az accountsservice csomagot, majd nyissa meg újra ezt az ablakot.
accounts-unread = A fiókokat nem sikerült beolvasni. Zárja be ezt az ablakot, és nyissa meg újra.
accounts-account-failed =
    Fiók: { $name }

    { $why }
accounts-add-title = Fiók hozzáadása
accounts-browse-title = Tallózás
accounts-not-a-picture = „{ $name }” nem olyan kép, amelyet a Reprise be tud olvasni.
accounts-own-unreadable = A saját fiókot nem sikerült beolvasni.
# In place of accounts-own-unreadable while the service is not installed.
accounts-picture-no-service = A képekhez az AccountsService kell. Telepítse az accountsservice csomagot, majd próbálja újra.
accounts-own-standard-title = Fióktípus módosítása
accounts-own-standard-text = Normál felhasználóvá alakítja a saját fiókját? Ezután nem módosíthatja a rendszer beállításait, és nem kezelhet más fiókokat. Csak egy másik rendszergazda teheti újra rendszergazdává.
accounts-own-standard = Át&alakítás
accounts-delete-title = Fiók törlése
accounts-delete-text =
    Törli ezt a fiókot: { $name }?
    A fájljai ({ $home }) törölhetők a fiókkal együtt, vagy ott maradhatnak egy rendszergazdának vagy egy másik fióknak.
# A line under accounts-delete-text: files of other people in that folder. $people is one or more names; $least is yes when there may be more than were counted.
accounts-delete-others = { $least ->
    [yes] Ebben a mappában legalább { $count } fájl másé ({ $people }).
   *[no] Ebben a mappában { $count } fájl másé ({ $people }).
}
# The same line when that folder, or a part of it, could not be looked at. Delete Files is accounts-delete-files.
accounts-delete-others-unseen = A Fájlok törlése gomb azokat a fájlokat is törli, amelyeket mások tettek ebbe a mappába.
# The last line under accounts-delete-text: folders of the account next to its home, such as one that Keep Files gave it. $folders is one or more paths. Nothing that is chosen here touches them. $uid is the account's user ID.
accounts-delete-beside = { $count ->
    [one] Ez a mappa is az övé: { $folders }. Megmarad, de utána egy olyan felhasználóazonosítóhoz ({ $uid }) tartozik, amely egyik fióké sem. Másnak úgy adható át, hogy egy rendszergazda a terminálban módosítja a tulajdonosát.
   *[other] Ezek a mappák is az övéi: { $folders }. Megmaradnak, de utána egy olyan felhasználóazonosítóhoz ({ $uid }) tartoznak, amely egyik fióké sem. Másnak úgy adhatók át, hogy egy rendszergazda a terminálban módosítja a tulajdonosukat.
}
accounts-delete-files = &Fájlok törlése
accounts-keep-files = Fájlok &megtartása...

## Keep Files: who gets a deleted account's files. The home folder's path stands under the intro.
keep-files-title = Fájlok megtartása
keep-files-intro =
    A fiók törlődik, a fájljai ebben a mappában maradnak:
keep-files-who = Ki &nyithatja meg őket ezután?
keep-files-root = Egy rendszergazda, rootként

## Window and dialogs, continued
# $on is "yes" when a person logged on, "no" when only services or scheduled jobs of the account run.
accounts-log-off-first =
    { $on ->
        [yes] { $name } be van jelentkezve. A fiók törléséhez előbb ki kell jelentkeztetni. Ez bezárja az összes itteni és távoli munkamenetét, és minden elvész, amit nem mentett.
       *[no] { $name } programjai (például szolgáltatások vagy ütemezett feladatok) még futnak. A fiók törléséhez előbb ki kell jelentkeztetni, ami le is állítja őket.
    }
accounts-log-off = &Kijelentkeztetés
accounts-delete-fingerprints-title = Összes ujjlenyomat törlése
accounts-delete-fingerprints-text = Törli az összes ujjlenyomatát? A feloldáshoz jelszó kell majd, amíg nem ad hozzá újat.
accounts-delete-all = Összes &törlése
addfinger-refused-add = Nem kapott engedélyt ujjlenyomat hozzáadására.
addfinger-refused-delete = Nem kapott engedélyt az ujjlenyomat törlésére.
addfinger-failed-add = Az ujjlenyomat-olvasó nem tudta hozzáadni az ujjlenyomatot.
addfinger-failed-delete = Az ujjlenyomat-olvasó nem tudta törölni az ujjlenyomatot.
addfinger-in-use = Az ujjlenyomat-olvasót egy másik program használja. Próbálja újra, ha az már végzett.
addfinger-timed-out = A jelszókérés túl sokáig volt nyitva. Ellenőrizze az ujjlenyomatokat, és próbálja újra.

## Account changes
account-administrator = Rendszergazda
account-standard = Normál felhasználó
account-only-admin = Ez az egyetlen rendszergazdai fiók. Előbb tegyen rendszergazdává egy másikat.
# $on is "yes" when a person logged on, "no" when only services or scheduled jobs of the account run.
account-logged-on =
    { $on ->
        [yes] { $name } be van jelentkezve. A fiók csak a kijelentkezése után törölhető.
       *[no] { $name } programjai még futnak. A fiók csak a leállásuk után törölhető.
    }
account-off-logged-on = { $name } be van jelentkezve. A fiók csak a kijelentkezése után kapcsolható ki.
account-switch-failed =
    { $on ->
        [yes] Ezt a fiókot nem sikerült bekapcsolni: { $login }{ $why }
       *[no] Ezt a fiókot nem sikerült kikapcsolni: { $login }{ $why }
    }
account-switch-no-password = Ennek a fióknak nincs jelszava, ezért nem kapcsolható be: { $login }. Írjon be neki új jelszót a Jelszó lapon, ez be is kapcsolja.
account-log-off-failed = A fiókot nem sikerült kijelentkeztetni. { $why }
account-name-unreadable = A fiók nem törlődött, mert a felhasználónevét nem sikerült beolvasni. { $why }
# After an Apply that set a new password, alone or among other changes.
account-password-set = Az új jelszó be van állítva.
# An Apply of several changes stopped at one of them, after it made some. $left is about those that
# were not made: "none" when only the one that failed is left, which is told after this; "password" or
# "password-unsure" when a new password is one of them; "expire" when the tick props-at-next-login is.
account-partly-changed =
    { $left ->
        [none] A fiók többi módosítása megtörtént.
        [password] A fiók egyes módosításai megtörténtek. A jelszó nem változott meg.
        [password-unsure] A fiók egyes módosításai megtörténtek. Lehet, hogy a jelszó nem változott meg.
        [expire] A fiók egyes módosításai megtörténtek, de a következő bejelentkezéskor nem kér majd új jelszót.
       *[some] A fiók egyes módosításai megtörténtek, de nem mindegyik.
    }
# The same when the new password is one of the changes made. $others is "some" when more of the others failed.
account-password-kept =
    { $others ->
        [made] Az új jelszó be van állítva, de a fiók a következő bejelentkezéskor nem kér majd újat.
       *[some] Az új jelszó be van állítva, de a fiók a következő bejelentkezéskor nem kér majd újat. A többi módosításból is kimaradt néhány.
    }
# Under the reason why an account could not be switched on, when a new password was typed for it.
account-switch-on-unsure = Lehet, hogy a fiók jelszava már megváltozott.
account-unreadable = A fiókokat nem sikerült beolvasni, ezért semmi sem változott.
account-passwd-stopped = A passwd váratlanul leállt
# These tell how far the delete of an account got. $why names what stopped it or was left, each on a
# line of its own, after a blank line.
account-not-deleted = Ez a fiók nem törlődött, és a fájljai sem változtak: { $login }. Hárítsa el az itt felsorolt akadályokat, majd törölje újra a fiókot.{ $why }
# $uid is the number that the account had. $home is a folder of its own.
account-home-open = A fiók törlődött: { $login }. A fájljai ({ $home }) viszont még a régi felhasználóazonosítójához ({ $uid }) tartoznak, amelyet a következő új fiók is megkaphat. Mielőtt új fiókot ad hozzá, rendszergazdaként, a terminálban tegye a rootot a mappa tulajdonosává, és zárja el a mappát mindenki más elől.{ $why }
account-home-roots = A fiók törlődött: { $login }. A fájljai közül viszont nem mindet sikerült úgy törölni vagy átadni, ahogy kérte. A maradék itt van: { $home }. A mappa most a rooté, és egy rendszergazda a terminálban nézheti át. Addig ne törölje, mert lehet, hogy egy másik meghajtó még csatolva van benne.{ $why }
account-partly-given = A fiók törlődött: { $login }. A mappája ({ $home }) új tulajdonoshoz került ({ $to }), de nem minden benne lévő fájllal együtt. Az itt felsoroltak nem változtak. A régi felhasználóazonosítóhoz ({ $uid }) tartozó fájlok tulajdonosát egy rendszergazda módosíthatja a terminálban.{ $why }
# $places lists the shared folders searched, such as "/tmp, /var/tmp".
account-outside-left = A fiók törlődött: { $login }. A saját mappájával nincs több teendő, de itt maradhattak fájljai: { $places }. Ezek még a régi felhasználóazonosítójához ({ $uid }) tartozhatnak, amelyet a következő új fiók is megkaphat. Mielőtt új fiókot ad hozzá, rendszergazdaként, a terminálban tegye a rootot ezeknek a fájloknak a tulajdonosává.{ $why }
# Nothing was changed in these three. The home of the account $other is in the folder $home too.
# "Keep Files" is accounts-keep-files.
account-home-shared = A fiók nem törlődött: { $login }. A fájljait ({ $home }) egy másik fiók is használja: { $other }. Kattintson a Fájlok megtartása gombra, és válassza ott ezt a másik fiókot, vagy előbb adjon neki másik saját mappát a terminálban.
# "An administrator, as root" is keep-files-root.
account-home-not-its-own = A fiók nem törlődött: { $login }. A mappája ({ $home }) nem adható át neki: { $to }. A mappa hivatkozás, nem ezé a fióké, vagy olyan mappában van, amelyet mások is módosíthatnak. Kattintson újra a Fájlok megtartása gombra, és válassza ezt: Egy rendszergazda, rootként.
# After Delete Files. Keep Files is accounts-keep-files.
account-files-not-its-own = A fiók nem törlődött: { $login }. A mappája ({ $home }) hivatkozás, másé, vagy olyan mappában van, amelyet mások is módosíthatnak, ezért a Fájlok törlése olyasmit is törölhetne, ami nem a fióké. A Fájlok megtartása gombbal csak a fiók törlődik.
account-remote-failed = Nem sikerült módosítani, hogy ez a fiók bejelentkezhet-e másik számítógépről: { $login }{ $why }
account-password-failed = Nem sikerült beállítani ennek a fióknak a jelszavát: { $login }{ $why }
account-expire-failed = Nem sikerült beállítani, hogy ez a fiók új jelszót kérjen: { $login }{ $why }
account-not-made = A fiók nem jött létre: { $login }{ $why }
# $why names the folder.
account-home-there = A fiók nem jött létre: { $login }. Már van olyan nevű mappa, amilyenbe a fájljai kerülnének, és lehet, hogy egy törölt fiók fájljai vannak benne. Válasszon másik felhasználónevet, vagy előbb nevezze át azt a mappát.{ $why }
account-made-password-unset = A fiók létrejött, de a jelszavát nem sikerült beállítani: { $login }. Állítson be egyet a Tulajdonságok ablak Jelszó lapján.{ $why }
account-made-no-home = A fiók létrejött, de a fájljainak szánt mappa hiányzik, vagy másé: { $login }. Törölje a fiókot, mielőtt bárki használná.{ $why }
account-made-not-expired = A fiók a jelszavával együtt létrejött, de az első bejelentkezéskor nem kér majd újat: { $login }. Jelölje be a Jelszó lapján ezt: A következő bejelentkezéskor kérjen új jelszót.{ $why }
account-made-standard = A fiók normál felhasználóként jött létre, mert nem sikerült rendszergazdává tenni: { $login }. A típusa a Tulajdonságok ablak Általános lapján módosítható.{ $why }
