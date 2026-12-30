## Dates. long-date is a strftime pattern written in the LC_TIME locale's day and month names;
## $order is the order its short date puts day, month and year in (dmy, mdy, ymd). A ymd locale
## with a long date of its own in reprisefs::locale is not asked for here.
long-date =
    { $order ->
        [dmy] %A %-d %B %Y
        [ymd] %x, %A
       *[mdy] %A, %B %-d, %Y
    }
## A file's date in Properties, in place of the weekday when the Formats locale speaks this
## language.
date-today = ma
date-yesterday = tegnap

## A picture pasted as a file: each ends "Cannot save the pasted picture: ...".
paste-picture-unreadable = a vágólapon lévő kép nem olvasható
paste-picture-too-large = a vágólapon lévő kép túl nagy

## Why a picture could not be saved as a JPEG XL, after "Paint cannot save photo.jxl: ".
still-memory = A kódolásához több mint { $megabytes } MB memória kellett volna.
still-late = A kódolása { $minutes } percnél tovább tartott.
still-no-library = A JPEG XL programkönyvtár nem töltődött be. Frissítés után jelentkezzen ki, majd be.
still-killed = A kódolót leállították.

# A folder of Start's Programs menu.
program-folder =
    { $folder ->
        [accessories] Kellékek
        [education] Oktatás
        [games] Játékok
        [graphics] Grafika
        [internet] Internet
        [office] Iroda
        [programming] Programozás
        [science] Tudomány
        [settings] Beállítások
        [sound-video] Hang és videó
        [system] Rendszereszközök
       *[other] Egyéb
    }

## Running a program or script from a file view
script-run = &Futtatás
script-run-in-terminal = Futtatás a terminá&lban
# In a terminal once what it ran has ended.
terminal-script-ended = A parancsfájl futása véget ért, állapotkód: { $status }.
terminal-program-ended = A program futása véget ért, állapotkód: { $status }.
# R is the key itself: keep the letter R.
terminal-ask = Bezárás: Enter. Újrafuttatás: R.
open-file-title = Fájl megnyitása
run-failed = { $name } futtatása nem sikerült: { $why }
run-failed-not-found = A futtatásához szükséges program nem található.
# The file's first line ends in CR LF, which no script runs with.
run-failed-line-ends = A sorai CR LF jelekkel végződnek, mint más rendszerek szövegfájljaiban. Mentse egy szövegszerkesztőben LF sorvégekkel, majd futtassa újra.
run-failed-denied = A hozzáférés megtagadva.
run-failed-not-a-program = Ez a számítógép nem tud ilyen programot futtatni.
run-failed-changed = A fájl megváltozott, miután a Reprise rákérdezett. Nyissa meg újra.
run-failed-timed-out = Nem indult el időben.

## Why a program that Reprise ran for a job gave nothing
subprocess-late = Nem fejeződött be időben
subprocess-too-much = Túl sok kimenetet adott

## Opening many items at once
open-many-title = Megnyitás
# $count is more than ten.
open-many = { $count } elem nyílna meg egyszerre, mindegyik külön programban, lapon vagy ablakban.

    Megnyitja mindet?

## Mounting a disk image
mount-image-title = Lemezkép csatolása
mount-image-mount = &Csatolás
mount-image-text =
    „{ $name }” egy lemezkép. Csatoláskor ez a számítógép beolvassa a benne lévő fájlrendszert. Ha a lemezkép nem megbízható helyről származik, ezzel kárt okozhat. A csatolt lemezkép írásvédett lesz.

    Csatolja?

## Compressing and extracting
compress-failed-title = Hiba a fájl tömörítésekor
# $name is an item that cannot be read.
compress-failed = „{ $name }” tömörítése nem sikerült: { $why }.
# $name is the compressed folder.
compress-not-made = „{ $name }” létrehozása nem sikerült: { $why }.
# The reason when bsdtar, the program that packs, fails and says nothing.
compress-stopped = a bsdtar leállt.
# The same of the folder $name, when $item, an item in it, cannot be read.
compress-failed-inside = „{ $name }” tömörítése nem sikerült. Az egész mappa kimarad, mert a benne lévő „{ $item }” nem olvasható: { $why }.
# $entry is the item's path in the zip.
zip-backslash = { $entry } nevében \ jel van, és ezt a zip mappaként értelmezi.
# $why is appimage-odd-path, appimage-no-time or the system's reason.
start-menu-failed-title = Start menü
start-menu-failed = { $name } Start menübeli bejegyzését nem sikerült módosítani: { $why }
appimage-odd-path = az elérési útjában olyan karakterek vannak, amelyek menübejegyzésben nem használhatók.
appimage-no-time = túl sokáig tartott beolvasni. Próbálja újra később.
# Opening the Start menu entry of an AppImage whose file is gone.
appimage-gone-text =
    „{ $name }” nem futtatható, mert a fájl nincs a helyén. Áthelyezték, átnevezték vagy törölték, vagy nincs csatlakoztatva a meghajtója.

    Eltávolítja a Start menüből?
appimage-gone-remove = &Eltávolítás
extract-failed-title = Hiba a fájl kibontásakor
extract-failed = { $name } kibontása nem sikerült: { $why }
# The line over the names of the $count archives that failed for one reason. $count is two or more in
# every -many line over names, so one form is enough in English; other languages select on it.
extract-failed-many = { $count } elem kibontása nem sikerült: { $why }
extract-cancelled = a művelet megszakítva.
extract-too-many = { $entries } elem van benne, de itt egyszerre legfeljebb { $most } bontható ki.
extract-no-room = kibontva { $size } helyet foglal, de itt csak { $room } szabad.
extract-lone-no-room = kibontva több mint { $room } helyet foglal, és itt nincs ennyi szabad.
extract-climbs = a benne lévő { $entry } a mappán kívülre kerülne.
extract-link-out = a benne lévő { $entry } a mappán kívülre mutató hivatkozás.
extract-path-too-long = van benne egy elérési út, amely itt túl hosszú a kibontáshoz.
extract-not-a-folder = a benne lévő { $folder } mappa helyén itt nem mappa van.
# $why is why the merge stopped, a sentence of its own.
extract-kept = { $why } Az elemek egy része a helyére került, a többi itt van: { $folder }
extract-no-output = a bsdtar nem adott kimenetet
# $package is the system package with bsdtar ("libarchive").
extract-no-bsdtar = a bsdtar ({ $package } csomag) nem indult el: { $why }
# $tool is the command that unpacks the file ("gzip").
extract-no-tool = { $tool } nincs telepítve.
extract-tool-failed = { $tool } nem tudta beolvasni.
# $why is the first entry's reason; $others counts the entries that failed after it.
extract-and-others = { $why }, és még { $others } elemet nem sikerült kibontani
archive-unread = a bsdtar nem tudta beolvasni.
archive-unknown = nem olyan archívum, amelyet itt meg lehet nyitni, vagy sérült.
archive-cut-off = csonka, egy része hiányzik. Másolja át vagy töltse le újra.
archive-too-many = több mint { $most } elem van benne.
archive-no-room = { $size } helyet foglal, és itt nincs ennyi szabad.
# Files pasted or dropped into a compressed folder; $folder is Reprise's private one.
archive-no-room-first = amit egy elkülönített környezetben futó program átad, az először ide másolódik: { $folder }. Ehhez { $size } kell, és ott nincs ennyi szabad hely.
# What came off an encrypted drive goes into memory; $most is how much still goes there.
archive-no-room-in-memory = { $size } helyet foglal. Ami egy titkosított meghajtón lévő tömörített mappából kerül ki, azt a Reprise a memóriában tartja, ahol { $most } fér el. Használja inkább a Másolás mappába... vagy az Összes kibontása... parancsot.
archive-more-than-listed = több van benne, mint amennyit a tartalomjegyzéke felsorol.
archive-other-size = kevesebb van benne, mint amennyit a tartalomjegyzéke felsorol.
archive-drag-too-large = a kijelölt elemek mérete { $size }, de húzással egy tömörített mappából legfeljebb { $most } másolható ki. Használja inkább a Másolás mappába... vagy az Összes kibontása... parancsot.
archive-too-long = túl sokáig tartott beolvasni. A benne lévő fájlokhoz bontsa ki.
archive-missing = a fájl nem található vagy nem olvasható.
# A file put into a compressed folder; $name is its path there, $why a sentence of its own.
archive-item-unread = „{ $name }” nem olvasható: { $why }
archive-no-cache = nincs gyorsítótármappa, ahová át lehetne másolni.
archive-no-runtime = titkosított meghajtón van, és nincs futásidejű mappa, ahová át lehetne másolni.
background-no-data-dir = nincs adatmappa, amelyben a képet tárolni lehetne.
background-no-name = a képnek nincs fájlneve.
background-encrypted = Előbb másolja ki a képet a tömörített mappából, mert az titkosított meghajtón van.
archive-locked = jelszóval védett.
archive-wrong-key = a megadott jelszóval nem nyitható meg.
archive-not-held = { $name } már nincs benne.
archive-path-too-long = van benne egy elérési út, amely túl hosszú a kimásoláshoz.
archive-line-too-long = a bsdtar listájában egy név túl hosszú.
# After items copied out of the compressed folder $name.
archive-links-left = Az elemek közül { $links } hivatkozás kimaradt a másolásból. Az Összes kibontása paranccsal { $name } teljes tartalma kibontható.
archive-names-too-long = a benne lévő nevek együtt több mint { $most } helyet foglalnak.
archive-update-failed = { $name } módosítása nem sikerült: { $why }
archive-update-read-only = írásvédett.
job-no-thread = A művelet nem indult el: { $why }
archive-update-not-zip = csak zip formátumú tömörített mappába lehet írni.
archive-update-not-own = hivatkozás, vagy más a tulajdonosa.
archive-update-too-large = a mérete { $size }, menteni pedig legfeljebb { $most } méretűbe lehet.
archive-update-too-long = túl sokáig tartott újraírni.
archive-update-mismatch = az újraírt másolat tartalma nem egyezett a várttal, ezért az eredeti maradt meg.
archive-update-changed = az újraírás közben megváltozott, ezért a Reprise nem nyúlt hozzá.
# $name is a path in the zip.
archive-update-unasked = { $doing ->
    [delete] „{ $name }” csak a művelet indítása után került bele vagy változott meg, ezért semmi sem törlődött. Próbálja újra, és a Reprise erre is rákérdez.
   *[add] „{ $name }” csak a művelet indítása után került bele vagy változott meg, ezért semmi sem került bele. Próbálja újra, és a Reprise erre is rákérdez.
}
archive-update-kept = az újraírás közben módosult. A változtatás már benne van, a közben a helyére tett fájl pedig { $kept } néven maradt meg.
archive-key-failed = { $doing ->
    [remove] { $name } jelszavának eltávolítása nem sikerült: { $why }
    [change] { $name } jelszavának módosítása nem sikerült: { $why }
   *[add] { $name } nem kapott jelszót: { $why }
}
archive-key-has-one = már van jelszava.
archive-key-has-none = nincs jelszava.
archive-key-no-files = nincs benne olyan nem üres fájl, amelyet jelszó védhetne.
archive-key-linked = { $doing ->
    [add] más hivatkozások is mutatnak rá, és azokon át jelszó nélkül maradna meg.
   *[other] más hivatkozások is mutatnak rá, és azokon át a régi jelszóval maradna meg.
}
archive-key-links = { $doing ->
    [remove] hivatkozások vagy különleges fájlok vannak benne, és ezek jelszava nem távolítható el.
   *[other] hivatkozások vagy különleges fájlok vannak benne, és ezeket jelszó nem védheti.
}
archive-key-unchecked = egyik nem üres fájljának sincs jelszava, amelyet ellenőrizni lehetne.
archive-key-unread = nem olvasható a lista arról, hogy mi van benne.
archive-key-outside = egyes benne lévő elemek neve a mappáján kívülre mutat, ezért változatlan maradt.
archive-key-mixed = csak néhány fájljának van jelszava. Távolítsa el, majd állítson be egy újat.
archive-key-undecrypted = ezzel a jelszóval nem minden fájlja fejthető vissza hibátlanul, ezért változatlan maradt.
archive-undo-changed =
    { $roots ->
        [one] „{ $name }” megváltozott azóta, hogy bekerült ebbe: { $zip }.
       *[other] ami vele együtt { $zip } tartalmába került, azóta megváltozott.
    }
archive-undo-renamed = „{ $name }” megváltozott az átnevezése óta.
archive-undo-taken = „{ $name }” nem kerülhet vissza, mert már van ott ilyen nevű elem.
archive-undo-copy-changed = „{ $name }” visszavonáshoz megőrzött másolata eltűnt vagy megváltozott.
archive-undo-other-zip = ez nem az a tömörített mappa, amelyből „{ $name }” törlődött: azóta egy másik fájl került a helyére.
# An Undo of a Delete inside a compressed folder that failed but may land later: why, then where its copy stays.
archive-undo-kept = { $why } A visszavonás újra megpróbálható. A törölt elemek addig itt maradnak, de legfeljebb a kijelentkezésig: { $copy }
# An Undo of a Delete inside a compressed folder that can never land: why, then where its copy was moved.
archive-undo-set-out = { $why } A törölt elemek most itt vannak: { $copy }
# A Delete inside a compressed folder that the Undo history could not record.
archive-delete-unrecorded = { $kept ->
    [out] Ez a törlés nem került fel a visszavonási listára, ezért a törölt elemek itt vannak: { $copy }
   *[cache] Ez a törlés nem került fel a visszavonási listára, ezért a törölt elemek a kijelentkezésig itt maradnak: { $copy }
}
archive-copy-no-folder = nincs mappa, amelyben meg lehetne őrizni.
archive-copy-mismatch = a másolat tartalma nem egyezett a várttal.
archive-copy-full = a korábbi törlésekhez megőrzött másolatok már { $size } helyet foglalnak.
archive-delete-linked = más hivatkozások is mutatnak rá, és azokon át megmaradna, ami törlődik.
archive-gone = „{ $name }” már nincs benne.
archive-entry-links = „{ $name }” hivatkozásokat vagy különleges fájlokat tartalmaz, és ezek egy tömörített mappában nem módosíthatók.
# Two names in a zip that differ only in how they write an accent. Extract All gives both.
archive-names-join = két benne lévő elemnek is „{ $name }” lenne a neve. Bontsa ki őket, és előbb nevezze át az egyiket.
# The same, in a zip that shows and extracts them under one name.
archive-names-twice = két benne lévő elemnek is „{ $name }” a neve. Az elsőhöz másolja ezt az elemet egy másik mappába, az utolsóhoz használja az Összes kibontása parancsot.
archive-rename-taken = már van benne ott „{ $name }” nevű elem.
archive-rename-bad = a név nem tartalmazhat perjelet, és nem lehet . vagy .. önmagában.
archive-rename-backslash = a név nem tartalmazhat \ jelet, mert a zip ezt mappaként értelmezi.
extract-list-too-long = túl sokáig tartott beolvasni.
extract-too-long = túl sokáig tartott kibontani.
# Why an item of an archive was left out, or several were, in left-out-failed: no full stop.
extract-same-name = több azonos nevű elem közül csak az utolsó van kibontva

## Copy, move and shortcut errors
move-failed-title = Hiba a fájl vagy mappa áthelyezésekor
copy-failed-title = Hiba a fájl vagy mappa másolásakor
shortcut-failed-title = Hiba a parancsikon létrehozásakor
# $name is the item, or the path of one inside it; $why one of the reasons below, without its full stop.
move-failed = „{ $name }” áthelyezése nem sikerült: { $why }.
copy-failed = „{ $name }” másolása nem sikerült: { $why }.
shortcut-failed = „{ $name }” parancsikonjának létrehozása nem sikerült: { $why }.
# The same of the folder $name, no part of which is moved or copied because of $item, the path of one item in it.
move-failed-whole = „{ $name }” áthelyezése nem sikerült. Az egész mappa a helyén marad a benne lévő „{ $item }” miatt: { $why }.
copy-failed-whole = „{ $name }” másolása nem sikerült. Az egész mappa kimarad a benne lévő „{ $item }” miatt: { $why }.
# Each is the line over the names of the $count items that failed for one reason.
move-failed-many = { $count } elem áthelyezése nem sikerült: { $why }
copy-failed-many = { $count } elem másolása nem sikerült: { $why }
shortcut-failed-many = { $count } elem parancsikonjának létrehozása nem sikerült: { $why }
restore-failed-many = { $count } elem visszaállítása nem sikerült: { $why }
# A flush of the written data failed after the items landed; $why is the error.
put-unflushed = Lehet, hogy egyes elemek nem íródtak ki teljesen: { $why }
copy-cancelled = A másolás megszakítva.
# This and the reasons below follow "Cannot copy NAME: " or "Cannot copy 3 items: ".
# $kind is what has the name there already, file or folder.
put-occupied = { $kind ->
    [folder] Ezen a helyen már van ilyen nevű mappa.
   *[file] Ezen a helyen már van ilyen nevű fájl.
}
put-subfolder = A célmappa a forrásmappa almappája.
put-same-folder = A forrás és a cél fájlneve megegyezik.
put-same-file = A forrás és a cél ugyanaz a fájl.
# A link on its way to a FAT disk, a phone or a camera.
copy-no-links = A célként megadott meghajtó vagy eszköz nem tud hivatkozásokat tárolni.
# A link where a sandboxed program put or can change it.
copy-lent-link = Ha egy mappát elkülönített környezetben futó program is módosíthat, a benne lévő hivatkozások nem másolhatók és nem helyezhetők át.
# The copy being made was renamed, or its name taken by another item, before it was finished.
copy-moved = A másolatot áthelyezték vagy lecserélték, mielőtt elkészült.
# It became another item between being found and being read.
copy-entry-changed = A fájl vagy mappa másolás közben megváltozott.
# After "Cannot rename NAME: " or "Cannot move NAME: ". Another program saved a file under the old
# $name just then, which could not get that name back: $why, with no full stop.
move-other-hidden = A fájl megkapta az új nevét. Ugyanabban a pillanatban azonban egy másik program is mentett egy fájlt „{ $name }” néven, és az most „{ $hidden }” néven, rejtve van a mappában: { $why }.
# Such as "Makefile" beside "makefile" on a FAT disk.
copy-twin-name = A mappájában már van olyan név, amelyet ez a meghajtó azonosnak tekint.
# On a drive that is about full and does not tell what it could not write.
copy-not-sure = Az új fájlt egy másik program használja, ezért a Reprise nem tudta ellenőrizni, hogy teljesen kiíródott-e.
# The next three end "Cannot copy ~/Documents/plan.txt: " in a copy that brings a folder up to date.
# A file, a folder or a link where the copy is to hold another of the three.
copy-in-the-way = Ezen a néven már más van ott
copy-mounted-there = Másik meghajtó van oda csatolva
copy-into-itself = Ez az a mappa, amelybe a másolat kerül
# A name a FAT, exFAT or NTFS drive refuses; it also follows "Cannot rename NAME: ". $char is the
# character, or "control", "space", "dot", or "several" for more than one, which $chars lists,
# each as copy-unfit-char.
copy-unfit-name = { $char ->
    [control] Ez a meghajtó nem tud olyan nevet tárolni, amelyben sortörés vagy más vezérlőkarakter van.
    [space] Ez a meghajtó nem tud olyan nevet tárolni, amely szóközzel végződik.
    [dot] Ez a meghajtó nem tud olyan nevet tárolni, amely ponttal végződik.
    [several] Ez a meghajtó nem tud olyan nevet tárolni, amelyben ezek a karakterek vannak: { $chars }.
   *[other] Ez a meghajtó nem tud olyan nevet tárolni, amelyben „{ $char }” karakter van.
}
copy-unfit-char = „{ $char }”
# In place of copy-unfit-name for a name whose bytes are no Unicode text, such as one in Latin-1.
copy-unread-name = Ez a meghajtó nem tudja tárolni ezt a nevet, mert egyes betűi olyan régi kódolásúak, amelyet a meghajtó nem ismer. Előbb nevezze át.
# The folder on a drive that items go into takes nothing from this person. $kind is root, person (the
# full name is $name) or unknown.
copy-folder-theirs = { $kind ->
    [root] Ezen a meghajtón a célmappa tulajdonosa a root, a rendszer saját fiókja, ezért semmi sem tehető bele. Egy rendszergazda átállíthatja a mappa tulajdonosát.
    [unknown] Ezen a meghajtón a célmappa tulajdonosa olyan fiók, amely nincs meg ezen a számítógépen (felhasználóazonosító: { NUMBER($uid, useGrouping: "false") }), ezért semmi sem tehető bele. Egy rendszergazda átállíthatja a mappa tulajdonosát.
   *[person] Ezen a meghajtón a célmappa tulajdonosa { $name }, ezért semmi sem tehető bele.
}
# The same for a copy that brings a folder up to date, with the path of the folder there. $kind can
# also be other, when no more is known.
copy-folder-shut = { $kind ->
    [root] { $folder } tulajdonosa a root, a rendszer saját fiókja, ezért semmi sem tehető bele. Egy rendszergazda átállíthatja a mappa tulajdonosát.
    [unknown] { $folder } tulajdonosa olyan fiók, amely nincs meg ezen a számítógépen (felhasználóazonosító: { NUMBER($uid, useGrouping: "false") }), ezért semmi sem tehető bele. Egy rendszergazda átállíthatja a mappa tulajdonosát.
    [person] { $folder } tulajdonosa { $name }, ezért semmi sem tehető bele.
   *[other] { $folder } nem módosítható, ezért semmi sem tehető bele.
}
# A file or folder that this person may not read. The same $kind, $name and $uid; no full stop.
copy-theirs = { $kind ->
    [root] A hozzáférés megtagadva, mert a tulajdonosa a root, a rendszer saját fiókja
    [unknown] A hozzáférés megtagadva, mert a tulajdonosa olyan fiók, amely nincs meg ezen a számítógépen (felhasználóazonosító: { NUMBER($uid, useGrouping: "false") })
   *[person] A hozzáférés megtagadva, mert a tulajdonosa { $name }
}
# An item reported as not responding whose drive answered later, after it had landed. $name is
# the name it landed under; $op is move, copy or link.
landed-late-title =
    { $op ->
        [move] Áthelyezés kész
        [link] Parancsikon létrehozva
       *[copy] Másolás kész
    }
landed-late =
    { $op ->
        [move] A hely újra válaszol, és { $name } áthelyezése mégis megtörtént.
        [link] A hely újra válaszol, és a parancsikon mégis létrejött: { $name }
       *[copy] A hely újra válaszol, és { $name } másolása mégis megtörtént.
    }
operation-cancelled = A művelet megszakítva.
folder-too-deep = A mappában több mint { $depth } szint van egymás alatt.

# Why a move to another drive is refused before it copies; each follows "Cannot move NAME: " or
# "Cannot move 3 items: ".
move-stuck-original = írásvédett mappában van, ezért a másolás után nem lehetne onnan eltávolítani. Inkább másolja.
move-read-only-folder = Ami írásvédett mappában van, azt a másolás után nem lehetne eltávolítani. Inkább másolja.
# The box when Undo waits for something in another window.
undo-held-undo = Egy másik visszavonás még folyamatban van.
undo-held-rotate = Fájlok átnevezése vagy forgatása még folyamatban van.
undo-held-room = A Lomtár még helyet szabadít fel a törölt fájloknak.
# An Undo of a move to another drive that put back what it could. $folder and $kept are paths;
# $items is one line per item under $kept, from the left-out-* messages below.
undo-move-part-title = Néhány elem nem került vissza
undo-move-part =
    Az áthelyezett elemek visszakerültek ide: { $folder }
    Ezek azonban itt maradtak: { $kept }

    { $items }
# $items is one line per item: its path, a colon and undo-rights-changed or another reason.
undo-rights-part =
    A visszavonás visszaállította a jogosultságokat, kivéve ezekét:

    { $items }
# After an item's name and a colon, or after "Cannot undo: ", so with no full stop.
undo-rights-changed = Azóta megváltozott
# In the place of undo-rights-changed, for an item moved, renamed or deleted since.
undo-rights-gone = Már nincs ott
# Why an Undo leaves a file that replaced another where it is.
undo-restore-held-gone = az általa lecserélt fájl már nincs a Lomtárban
# Why an Undo of a Restore's merge waits, after "Cannot undo: "; it can be tried again.
undo-restore-drive-away = a visszaállított mappa meghajtója nincs csatlakoztatva
undo-restore-bin-taken = a Lomtárban most egy másik elem viseli a visszaállított mappa nevét
# An Undo, or a Redo when $what is redo, that could not take back everything. $items is one line per
# item, from left-out-failed, undo-in-between or undo-binned-stays.
undo-part = { $what ->
    [redo] Az Újra parancs ezek kivételével mindent megismételt:
   *[undo] A visszavonás ezek kivételével mindent visszaállított:
}

    { $items }
# The end of the box about an Undo, or a Redo when $what is redo, that brought nothing back twice.
undo-gives-up = { $what ->
    [redo] Az Újra parancs kétszer sem sikerült, ezért ez a művelet lekerült a megismételhető műveletek listájáról.
   *[undo] A visszavonás kétszer sem sikerült, ezért ez a művelet lekerült a visszavonási listáról. A következő visszavonás az előtte lévő műveletre vonatkozik.
}
# A deleted or replaced file whose name another one holds.
undo-binned-stays = { $path } a Lomtárban marad: a helyén már van ilyen nevű elem
# A file that an Undo of a rename could not give its old name back. $path is its folder and the name
# it had before the Undo; $why says what kept it, with no full stop.
undo-in-between = { $path } neve most { $name }: { $why }
# Why an Undo failed, each ending a sentence after "Cannot undo: ".
undo-folder-not-empty = a mappa nem üres
undo-item-gone = „{ $name }” azóta máshová került, vagy törölték
undo-item-replaced = „{ $name }” néven most egy másik elem van ott
# The same, when the path of the folder leads to another folder than it did then.
undo-link-changed = „{ $name }” mappájának helyén azóta hivatkozás van, vagy a hivatkozás máshová vezet, ezért ott semmi sem változott. Tegye vissza a mappát a helyére
undo-drive-unplugged = a meghajtót ({ $drive }) azóta kihúzták

## What a copy left out, or a move left where it was
# $path changed between the Yes at the replace prompt and its turn, so it stays. $name is the name
# the item coming in got beside it.
not-replaced-title = Néhány elem cseréje elmaradt
not-replaced = { $path } a kérdés óta megváltozott, ezért a cseréje elmaradt. Az új elem mellette van, { $name } néven.
# Over the paths of the items.
not-replaced-many = { $count } elem a kérdés óta megváltozott, ezért a cseréjük elmaradt. Az új elemek mellettük vannak, más néven
# The file at $path was to be replaced, but the Recycle Bin did not take it or the operation was
# cancelled, and another file took its name meanwhile. $name is the name it has now.
old-beside-title = A meglévő fájl más néven maradt meg
old-beside = A meglévő { $path } még megvan, de a nevét most egy másik fájl viseli. A régi fájl mellette van, { $name } néven.
# Over the paths of the files.
old-beside-many = { $count } meglévő fájl még megvan, de a nevüket most más fájlok viselik. A régi fájlok mellettük vannak, más néven
# A photo or film with files that go with it (a raw file, edits, subtitles). $folder is the folder of
# the year or month it sorts into.
photo-stays = { $path } és a hozzá tartozó fájlok a helyükön maradnak, mert a célmappában ({ $folder }) már van olyan nevű fájl, mint az egyikük.
# Over the paths of the photos and films.
photo-stays-many =
    { $count ->
        [one] 1 fénykép vagy videó és a hozzá tartozó fájlok a helyükön maradnak, mert a célmappában már van olyan nevű fájl, mint az egyikük
       *[other] { $count } fénykép vagy videó és a hozzájuk tartozó fájlok a helyükön maradnak, mert a célmappákban már vannak ilyen nevű fájlok
    }
left-out-move-title = Néhány elem a helyén maradt
left-out-copy-title = Néhány elem másolása elmaradt
# $items is one line per item, from the left-out-* messages below, or a left-out-*-many line over
# the names of the items that share a reason.
left-out-move =
    { $count ->
        [one] { $name } egyik eleme a helyén maradt:
       *[other] { $name } egyes elemei a helyükön maradtak:
    }

    { $items }
left-out-copy =
    { $count ->
        [one] { $name } egyik elemének másolása elmaradt:
       *[other] { $name } egyes elemeinek másolása elmaradt:
    }

    { $items }
# The same of the archive $name, extracted into a folder that holds some of its names.
left-out-extract-title = Néhány elem kibontása elmaradt
left-out-extract =
    { $count ->
        [one] { $name } egyik elemének kibontása elmaradt:
       *[other] { $name } egyes elemeinek kibontása elmaradt:
    }

    { $items }
# The items a compression left out of the compressed folder it made, or of the one it did not make as
# nothing else was picked.
left-out-compress-title = Néhány elem tömörítése elmaradt
left-out-compress =
    { $count ->
        [one] Ennek az elemnek a tömörítése elmaradt:
       *[other] Ezeknek az elemeknek a tömörítése elmaradt:
    }

    { $items }
left-out-skipped = { $path }
# The same in a box that names other items with their reasons.
left-out-skipped-among = { $path } (kihagyva)
left-out-special = { $path } (nem fájl és nem mappa)
left-out-changed = { $path } (áthelyezés közben megváltozott, a másolat hiányos lehet)
left-out-stuck = { $path } (átmásolva, de az eredetit nem sikerült eltávolítani: { $why })
# $drive is the name of the drive that the item came from or went to.
left-out-unplugged = { $path } (az eredeti megmaradt, mert másolás közben kihúzták ezt a meghajtót, vagy nem sikerült rá egy másolás: { $drive }; mielőtt törli az eredetit, nézze meg a másolatot)
left-out-stopped = { $path } (a művelet leállt, mielőtt sorra került volna)
# A file of an archive, which Extract Here does not put over one there, or of a folder merged into
# one that got a file of that name after the replace prompt.
left-out-taken = { $path } (már van ott ilyen nevű elem)
# A file answered Yes at the replace prompt.
left-out-kept = { $path } (a meglévő elem a kérdés óta megváltozott, ezért a cseréje elmaradt)
# $path is the item's folder and name; $why says what kept it, with no full stop.
left-out-failed = { $path }: { $why }
left-out-linked = { $path } (áthelyezve, de az eredeti helyén is megmaradt)
# $why is why the drive did not let it go.
left-out-unfinished = { $path } (befejezetlen másolat maradt ott: { $why })
# The same for $count items. Their names follow, a line each, where the box has room for them.
left-out-skipped-many = { $count } elem kihagyva
left-out-special-many = { $count } elem (nem fájl és nem mappa)
left-out-changed-many = { $count } elem (áthelyezés közben megváltoztak, a másolatok hiányosak lehetnek)
left-out-stuck-many = { $count } elem (átmásolva, de az eredetiket nem sikerült eltávolítani: { $why })
# $fs is "ntfs" for an NTFS drive and "other" for any other one, here and below.
left-out-kept-original-many =
    { $count } elem eredetije megmaradt, mert másolás közben kihúzták a meghajtót ({ $drive }), vagy nem sikerült rá egy másolás. Mielőtt törli az eredetiket, nézze meg a másolatokat. { $fs ->
        [ntfs] Ha ez az üzenet újra megjelenik, előbb másolja át a szükséges fájlokat erről a meghajtóról egy másikra. Ezután futtasson rajta hibaellenőrzést egy olyan számítógépen, amely képes NTFS-meghajtókat ellenőrizni
       *[other] Ha ez az üzenet újra megjelenik, másolja át a szükséges fájlokat erről a meghajtóról egy másikra, majd formázza ezt: { $drive }
    }
left-out-stopped-many = { $count } elem (a művelet leállt, mielőtt sorra kerültek volna)
left-out-taken-many = { $count } elem (már vannak ott ilyen nevű elemek)
left-out-kept-many = { $count } elem (a meglévő elemek a kérdés óta megváltoztak, ezért a cseréjük elmaradt)
left-out-failed-many = { $count } elem: { $why }
left-out-linked-many = { $count } elem (áthelyezve, de az eredeti helyükön is megmaradtak)
left-out-unfinished-many = { $count } elem (befejezetlen másolatok maradtak ott: { $why })
# A copy, an extraction or a zip whose drive or server went away before what was written of it could
# be removed.
# $path is the item left there. $hidden is "no" for the folder that Extract All... made.
unfinished-copy-title = Befejezetlen másolat maradt hátra
half-copy =
    { $hidden ->
        [yes] { $path } befejezetlen másolat, amelyet nem sikerült eltávolítani. Rejtve van.
       *[no] { $path } befejezetlen mappa, amelyet nem sikerült eltávolítani.
    } { $fs ->
        [ntfs] Ha a meghajtót kihúzták, vagy elment az áram, ne törölje. Előbb másolja át a szükséges fájlokat a meghajtóról erre a számítógépre. Ezután futtasson hibaellenőrzést a meghajtón egy olyan számítógépen, amely képes NTFS-meghajtókat ellenőrizni. Addig új fájlokat csak másolással tegyen a meghajtóra, áthelyezéssel ne. Ha egyik sem történt, törölje.
       *[other] Ha a meghajtót kihúzták, vagy elment az áram, ne törölje, és ne futtasson hibaellenőrzést a meghajtón. Előbb másolja át a szükséges fájlokat a meghajtóról erre a számítógépre. Ezután formázza a meghajtót, ha az pendrive vagy memóriakártya. Addig új fájlokat csak másolással tegyen a meghajtóra, áthelyezéssel ne. Ha egyik sem történt, törölje. Ha kiszolgálón van, várja meg, amíg az újra válaszol.
    }
# The same for $count items. Their paths follow, a line each, where the box has room for them.
half-copy-many =
    { $hidden ->
        [yes] { $count } befejezetlen másolatot nem sikerült eltávolítani. Rejtve vannak.
       *[no] { $count } befejezetlen mappát nem sikerült eltávolítani.
    } { $fs ->
        [ntfs] Ha a meghajtót kihúzták, vagy elment az áram, ne törölje őket. Előbb másolja át a szükséges fájlokat a meghajtóról erre a számítógépre. Ezután futtasson hibaellenőrzést a meghajtón egy olyan számítógépen, amely képes NTFS-meghajtókat ellenőrizni. Addig új fájlokat csak másolással tegyen a meghajtóra, áthelyezéssel ne. Ha egyik sem történt, törölje őket.
       *[other] Ha a meghajtót kihúzták, vagy elment az áram, ne törölje őket, és ne futtasson hibaellenőrzést a meghajtón. Előbb másolja át a szükséges fájlokat a meghajtóról erre a számítógépre. Ezután formázza a meghajtót, ha az pendrive vagy memóriakártya. Addig új fájlokat csak másolással tegyen a meghajtóra, áthelyezéssel ne. Ha egyik sem történt, törölje őket. Ha kiszolgálón vannak, várja meg, amíg az újra válaszol.
    }
# What was written to a drive a while before it was unplugged. $path is the item there.
unsure-title = Néhány elem sérült lehet
pulled-copy =
    { $path } még a meghajtó kihúzása előtt íródott ki, ezért lehet, hogy hiányzik vagy sérült. Mielőtt törli az eredetit, nézze meg ezt a példányt. { $fs ->
        [ntfs] Ha sérült, ne törölje és ne cserélje le. Előbb másolja át a szükséges fájlokat a meghajtóról erre a számítógépre. Ezután futtasson hibaellenőrzést a meghajtón egy olyan számítógépen, amely képes NTFS-meghajtókat ellenőrizni.
       *[other] Ha sérült, ne törölje és ne cserélje le, és ne futtasson hibaellenőrzést a meghajtón, mert ez más fájlokat is megrongálhat rajta. Előbb másolja át a szükséges fájlokat a meghajtóról erre a számítógépre. Ezután formázza a meghajtót, ha az pendrive vagy memóriakártya.
    }
# The same for $count items. Their paths follow, a line each, where the box has room for them.
pulled-copy-many =
    { $count } elem még a meghajtó kihúzása előtt íródott ki, ezért lehet, hogy hiányzik vagy sérült. Mielőtt törli az eredetiket, nézze meg ezeket a példányokat. { $fs ->
        [ntfs] Ha valamelyik sérült, ne törölje és ne cserélje le. Előbb másolja át a szükséges fájlokat a meghajtóról erre a számítógépre. Ezután futtasson hibaellenőrzést a meghajtón egy olyan számítógépen, amely képes NTFS-meghajtókat ellenőrizni.
       *[other] Ha valamelyik sérült, ne törölje és ne cserélje le, és ne futtasson hibaellenőrzést a meghajtón, mert ez más fájlokat is megrongálhat rajta. Előbb másolja át a szükséges fájlokat a meghajtóról erre a számítógépre. Ezután formázza a meghajtót, ha az pendrive vagy memóriakártya.
    }
# Copies on a drive or server that takes files but no change of their dates, as some shares do for a
# guest. A move to another drive copies too.
undated-title = Néhány dátum nem maradt meg
undated = Egyes elemek a mai dátumot kapták, mert a meghajtó vagy a kiszolgáló nem engedte megtartani az eredetit.
# A move of one item whose source stayed whole.
left-out-kept-changed = { $name } áthelyezés közben megváltozott, ezért a helyén maradt. A másolat hiányos lehet. A lecseréléséhez helyezze át újra.
left-out-kept-stuck = { $name } másolata elkészült, de az eredeti a helyén maradt, mert nem lehet eltávolítani: { $why }
left-out-kept-original =
    „{ $name }” eredetije megmaradt, mert másolás közben kihúzták a meghajtót ({ $drive }), vagy nem sikerült rá egy másolás. Mielőtt törli az eredetit, nézze meg a másolatot. { $fs ->
        [ntfs] Ha ez az üzenet újra megjelenik, előbb másolja át a szükséges fájlokat erről a meghajtóról egy másikra. Ezután futtasson rajta hibaellenőrzést egy olyan számítógépen, amely képes NTFS-meghajtókat ellenőrizni.
       *[other] Ha ez az üzenet újra megjelenik, másolja át a szükséges fájlokat erről a meghajtóról egy másikra, majd formázza ezt: { $drive }
    }
left-out-kept-stopped = Az áthelyezés { $name } átmásolása után leállt, ezért most mindkét helyen megvan.
left-out-kept-linked = { $name } átkerült az új helyére, de az eredeti helyén is megmaradt. A kettő ugyanaz a fájl, ezért az egyik módosítása a másikban is látszik.

## Delete prompts
delete-file-title = Fájltörlés megerősítése
delete-folder-title = Mappatörlés megerősítése
delete-multiple-title = Több elem törlésének megerősítése
delete-file-recycle = Biztosan a Lomtárba helyezi ezt: „{ $name }”?
delete-file-erase = Biztosan törli ezt: „{ $name }”?
delete-folder-recycle = Biztosan a Lomtárba helyezi ezt a mappát a teljes tartalmával együtt: „{ $name }”?
delete-folder-erase = Biztosan törli ezt a mappát a teljes tartalmával együtt: „{ $name }”?
delete-multiple-recycle = Biztosan a Lomtárba helyez { $count } elemet?
delete-multiple-erase = Biztosan töröl { $count } elemet?
delete-no-bin-one = Ezen a meghajtón nincs Lomtár.
delete-no-bin-all = Ezek közül egyik elem sem kerülhet a Lomtárba.
delete-file-erase-for-good = Véglegesen törli ezt: „{ $name }”?
delete-folder-erase-for-good = Véglegesen törli ezt a mappát a teljes tartalmával együtt: „{ $name }”?
delete-multiple-erase-for-good = Véglegesen töröl { $count } elemet?
# Leads a Delete's box when some of the items are recycled and others deleted permanently, one sentence per group.
delete-no-bin-some = Ezek közül { $erased } elem nem kerülhet a Lomtárba, ezért véglegesen törlődik.
delete-in-bin-some = Ezek közül { $erased } elem már a Lomtárban van, ezért véglegesen törlődik.
delete-kept-some =
    { $kept ->
        [one] A másik elem a Lomtárba kerül.
       *[other] A többi { $kept } elem a Lomtárba kerül.
    }
# Two sentences of a lead, one after the other.
delete-lead-join = { $first } { $then }
# Leads a Delete's box, or stands in a box of its own, while [recycle_bin] in config.toml cannot be read. $why is a reason of io-why in reprisekit or one of the three below.
bin-settings-unread = A Lomtár beállításai nem olvashatók be a config.toml fájlból: { $why }. Amíg ez így van, a Reprise minden törlésnél rákérdez, és helyhiány miatt semmit sem töröl a Lomtárból.
bin-settings-empty = a fájl üres
bin-settings-bad-line = érvénytelen sor: { NUMBER($line, useGrouping: "false") }
bin-settings-bad-value = { $key } értéke érvénytelen
# Leads a Delete's box when it takes files of other people of this computer. $people is delete-others-people.
delete-others-file = Ez a fájl másé ({ $people }).
delete-others-folder = Ez a mappa másé ({ $people }).
delete-others-folders = Ezek között a mappák között van olyan, amelyik másé ({ $people }).
delete-others-in-folder = Ebben a mappában { $count } fájl másé ({ $people }).
delete-others-among = Ezek között az elemek között { $count } fájl másé ({ $people }).
# Folders of theirs deeper in what goes, with no file of theirs found. $many is yes for several items.
delete-others-inside = { $many ->
    [yes] Ezek között az elemek között { $count } mappa másé ({ $people }).
   *[no] Ebben a mappában { $count } mappa másé ({ $people }).
}
# A closed folder of another's, or too much to look at. It may follow one of the sentences above.
delete-others-unseen = { $many ->
    [yes] Ezekben az elemekben nem mindent lehetett megnézni, ezért mások fájljai is lehetnek bennük.
   *[no] Ebben a mappában nem mindent lehetett megnézni, ezért mások fájljai is lehetnek benne.
}
# One of the people, whose account this computer does not have.
delete-others-nameless = felhasználóazonosító: { NUMBER($uid, useGrouping: "false") }
# The people $first, $second and so on; $others is how many there are beside $first.
delete-others-people = { $others ->
    [0] { $first }
    [1] { $first } és { $second }
   *[other] { $first } és még { $others } felhasználó
}
# Leads the question of Empty Recycle Bin, which counts hidden items too, while hidden files are not shown.
delete-hidden-in-bin = A Lomtárban { $hidden } rejtett elem is van.
# Before the question of a Delete, of Empty Recycle Bin and of Clean Up, whose Yes can damage other
# files. No is the button that Enter presses.
# $drives is the name of the drive, or the names of several, and $count says how many.
delete-cut-off =
    { $count ->
        [one] A törlendő elemek között befejezetlen másolat van ezen a meghajtón: { $drives }. Ha a meghajtót kihúzták, vagy elment az áram, a törlés más fájlokat is megrongálhat vagy eltávolíthat a meghajtóról, azokat is, amelyeket később ment oda. Ebben az esetben kattintson a Nem gombra, másolja át az összes szükséges fájlt a meghajtóról egy másikra, majd egy lemezkezelő programmal formázza a meghajtót. Ha egyik sem történt, kattintson az Igen gombra.
       *[other] A törlendő elemek között befejezetlen másolat van ezeken a meghajtókon: { $drives }. Ha valamelyiket kihúzták, vagy elment az áram, a törlés más fájlokat is megrongálhat vagy eltávolíthat a meghajtókról, azokat is, amelyeket később ment oda. Ebben az esetben kattintson a Nem gombra, másolja át az összes szükséges fájlt a meghajtókról egy másikra, majd egy lemezkezelő programmal formázza a meghajtókat. Ha egyik sem történt, kattintson az Igen gombra.
    }
# Why an item stays where it was, or was not put into the Recycle Bin, after "Cannot delete NAME: "
# and the like.
cut-off-stays = befejezetlen másolat, vagy ilyen van benne. Ha a meghajtót kihúzták, vagy elment az áram, másolja át a szükséges fájlokat a meghajtóról egy másikra, majd formázza
# The lead sentence and the question, one after the other.
delete-prompt-lead = { $lead } { $question }
# Why a Delete of $count items inside a compressed folder cannot be undone.
delete-zip-no-undo = { $why ->
    [many] Ez nem vonható vissza, mert egyszerre több mint { $most } elemet érint.
    [copy] { $count ->
        [one] Ez nem vonható vissza, mert a visszavonáshoz nem sikerült másolatot megőrizni az elemről: { $reason }
       *[other] Ez nem vonható vissza, mert a visszavonáshoz nem sikerült másolatot megőrizni az elemekről: { $reason }
    }
   *[large] { $count ->
        [one] Ez nem vonható vissza, mert az elem nagyobb, mint { $size }.
       *[other] Ez nem vonható vissza, mert az elemek együtt nagyobbak, mint { $size }.
    }
}
too-big-text = „{ $name }” túl nagy a Lomtárhoz. Véglegesen törli?
undo-erase-many = A visszavonással eltávolított elemek nem kerülhetnek a Lomtárba. Véglegesen törli őket?
undo-erase-one = „{ $name }” olyan meghajtón van, amelyről a fájlok azonnal törlődnek. Véglegesen törli?
undo-erase-no-bin = „{ $name }” olyan meghajtón van, amelyen nincs Lomtár. Véglegesen törli?
# Why Undo or Redo leaves an item alone. $since is how it got there: copied, extracted, compressed (Compress to made it), restored (Undo put it back from the Recycle Bin), or bin-restored (a Restore from the Recycle Bin put it over the file that held its name).
undo-changed = { $since ->
    [extracted] „{ $name }” megváltozott a kibontása óta
    [compressed] „{ $name }” megváltozott a létrehozása óta
    [restored] „{ $name }” megváltozott, mióta a visszavonás visszatette
    [bin-restored] „{ $name }” megváltozott a visszaállítása óta
    [turned] „{ $name }” megváltozott az elforgatása óta
   *[copied] „{ $name }” megváltozott a másolása óta
}
undo-unread = { $since ->
    [restored] „{ $name }” nem volt olvasható, amikor a visszavonás visszatette, ezért lehet, hogy azóta megváltozott
    [bin-restored] „{ $name }” nem volt olvasható a visszaállításakor, ezért lehet, hogy azóta megváltozott
   *[copied] „{ $name }” nem volt olvasható a másolásakor, ezért lehet, hogy azóta megváltozott
}
delete-failed = „{ $name }” törlése nem sikerült: { $why }.
# Why a Delete for good left an item, after "Cannot delete NAME: ".
delete-item-replaced = a kérdés óta megváltozott vagy lecserélték, ezért nem törlődött. Ha a mostani állapotában is törölné, törölje újra
# Why a Delete, or a Restore when $what is restore, does not go on, after "Cannot delete NAME: ".
delete-unplugged = a meghajtót ({ $drive }) kihúzták. { $what ->
    [restore] Nézze meg, mi maradt rajta, és azt állítsa vissza újra
   *[delete] Nézze meg, mi maradt rajta, és azt törölje újra
}
# The line over the names of the $count items that failed for one reason.
delete-failed-many = { $count } elem törlése nem sikerült: { $why }

## Rotate on pictures
not-turned-title = Hiba a képek forgatásakor
# $items is one line per picture: its name, a colon and a not-turned-why, or the reason the system gave.
# Pictures that share a reason are named under a not-turned-many line.
not-turned =
    { $count } kép elforgatása nem sikerült:

    { $items }
# The line over the names of the $count pictures that share a reason, $why.
not-turned-many = { $count } kép: { $why }
# The same when no picture has another reason.
not-turned-all = { $count } kép elforgatása nem sikerült: { $why }
# After a file's name and a colon, or after "Cannot undo: ", so with no full stop.
not-turned-why =
    { $why ->
        [exif] Ennek a JPEG-nek az Exif-adatai nem olvashatók
        [exif-full] Ennek a JPEG-nek az Exif-adataiban nincs hely a tájolásnak
        [exif-conflict] Ebben a JPEG-ben egynél több Exif-blokk van
        [read-only] A fájl írásvédett
        [changed] Közben egy másik program módosította a fájlt
        [png] Ez a PNG nem olvasható
        [png-changes] Az újrakódolás megváltoztatná ennek a PNG-nek a képpontjait
        [too-large] A kép túl nagy ahhoz, hogy itt el lehessen forgatni
       *[type] A fájlban nincs JPEG- vagy PNG-kép
    }
# Where a not-turned-why stands: one thing that coding the PNG again would lose.
not-turned-loses =
    { $lost ->
        [deep] A forgatás ezt a PNG-t csatornánként 16 bitről 8 bitre csökkentené
        [profile] A forgatással elveszne ennek a PNG-nek a színprofilja
        [exif] A forgatással elvesznének ennek a PNG-nek az Exif-adatai
        [details] A forgatással elvesznének ennek a PNG-nek egyes adatai, például a benne tárolt szövegek
       *[animated] A forgatás után ennek a PNG-nek csak egy képkockája maradna meg
    }
# Two of these sentences on one line; $more has no full stop either.
not-turned-also = { $why }. { $more }

## Pinned folders and Favorites
# In a box on the desktop or over a file dialog; $error is a sentence of io-why in reprisekit.
pins-not-saved = A rögzített mappákat nem sikerült menteni: { $error }
# A server's folder or share, or the user signed in there, and the server: "public on nas".
share-on-host = { $name } ({ $host })

## File dialog and typed locations
folder-gone = Ez a mappa már nem érhető el.
not-in-recent = { $name } nincs itt: { $place }. Ha máshová menti vagy máshonnan nyitja meg, írja be a teljes elérési utat.
folder-missing = Ez a mappa nem létezik: { $path }
# address is a server's address such as smb://server/share.
server-not-connected = Nincs kapcsolat ezzel a kiszolgálóval: { $address }. Előbb nyissa meg az Intézőben, majd próbálja újra.
file-not-found = Nem található: { $path }. Ellenőrizze a fájlnevet, és próbálja újra.
file-name-too-long = A fájlnév túl hosszú. Írjon be rövidebbet.
path-not-responding = Nem válaszol: { $path }
folder-unreadable = { $path } nem olvasható: { $why }
not-a-folder = { $path } nem mappa. Egy mappa nevét írja be.
new-folder-failed = Az új mappa létrehozása nem sikerült: { $why }
shortcut-no-program = Nem található: „{ $program }”. Ellenőrizze, hogy jól írta-e be, és próbálja újra.
shortcut-no-location = Írja be egy elem helyét vagy egy parancsot.

## A location that stops answering
not-responding = A hely nem válaszol.
# Why a file operation failed, after a colon ("Cannot copy photo.png: ..."), so with no full stop.
server-silent = A kiszolgáló ({ $server }) már nem válaszol
# The same, when the share is no longer connected. Two sentences, no full stop at the end. $address is
# the share's address, such as sftp://ann@nas/, which Explorer's address bar connects to.
server-lost = Megszakadt a kapcsolat a kiszolgálóval ({ $server }). Nyissa meg ezt a címet egy új Intéző-ablakban: { $address }, majd próbálja újra
# Why a file could not be copied, after a colon ("Cannot copy photo.png: ..."). $size is a file size
# ("2.10 GB"). Two sentences, no full stop at the end.
drive-full-bin = A meghajtó megtelt. A Lomtárában lévő elemek mérete { $size }
# A save whose drive went away halfway. $why is why the drive failed ("The server nas no longer
# answers"), $file the name of a hidden file. No full stop at the end.
save-left-under =
    { $text ->
        [new] { $why }. Az új változat ugyanebben a mappában, egy rejtett fájlban van: { $file }
        [old] { $why }. A fájl megsérült. A régi változata ugyanebben a mappában, egy rejtett fájlban van: { $file }
       *[none] { $why }. A fájl megsérült. Mentse újra, vagy mentse másik mappába
    }
not-responding-unchanged = A hely nem válaszol. Semmi sem változott.
not-responding-may-change = A hely nem válaszol. Lehet, hogy a módosítás megtörténik, amint újra válaszol.

## Renaming
rename-slash = A fájlnév nem tartalmazhat perjelet (/).
rename-invalid = { $old } átnevezése nem sikerült: A megadott fájlnév érvénytelen vagy túl hosszú.
rename-taken = { $old } átnevezése nem sikerült: Már van ilyen nevű fájl. Adjon meg másik fájlnevet.
rename-failed = { $old } átnevezése nem sikerült: { $why }
# $name is the name typed, $ending the end of the old name with its dot: .jpg
rename-other-type = { $old } átnevezése nem sikerült: „{ $name }” kiterjesztése nem { $ending }, mint a régi névé. Lehet, hogy a fájl így nem a megfelelő programban nyílna meg, vagy egyikben sem.

    Ha mégis ez a név kell, zárja be a tulajdonságokat, kattintson jobb gombbal a fájlra, és válassza az Átnevezés parancsot.
# $name is the name typed, $ending the end of the old name with its dot: .jpg
rename-new-ending = „{ $name }” kiterjesztése nem { $ending }, mint a régi névé. Lehet, hogy a fájl így nem a megfelelő programban nyílik meg, vagy egyikben sem.

    Így is ezt a nevet használja?

## The question before running a script or program, or opening a launcher not allowed to launch yet
ask-run = &Futtatás
ask-run-in-terminal = Futtatás a &terminálban
ask-open-in-notepad = Megnyitás a &Jegyzettömbben
ask-script-text =
    „{ $name }” egy parancsfájl. Futtatásakor fájlokat módosíthat vagy törölhet.

    Futtatja, vagy előbb megnyitja a Jegyzettömbben, hogy elolvassa?
ask-program-text =
    „{ $name }” egy program. Futtatásakor fájlokat módosíthat vagy törölhet.

    Futtatja?
ask-allow-and-run = &Engedélyezés és futtatás
ask-allow-text =
    „{ $name }” olyan program, amelynek a futtatása még nincs engedélyezve. Futtatásakor fájlokat módosíthat vagy törölhet. Csak akkor engedélyezze, ha tudja, honnan származik.

    Engedélyezi a futtatását, és el is indítja most?
ask-cannot-run-text =
    „{ $name }” olyan program, amelynek a futtatása nincs engedélyezve, és { $why ->
        [noexec] a meghajtója úgy van beállítva, hogy ne futtasson programokat.
       *[other] a meghajtója nem tudja megőrizni a futtatási engedélyt.
    } A futtatásához előbb másolja a saját mappájába.
ask-zipped-text =
    „{ $name }” egy program, és a programok nem futnak tömörített mappából. A futtatásához előbb bontsa ki a mappát.

    Megnyitja a Jegyzettömbben, hogy elolvassa?
ask-link-target = Ez egy hivatkozás ide: { $target }
ask-allow-launching = &Indítás engedélyezése
ask-open-as-text = Megnyitás &szövegként
ask-launcher-changed = Ez a fájl megváltozott, miután a Reprise megmutatta. Olvassa el újra, mielőtt engedélyezi.
ask-launcher-intro = Ez a parancsikon még nem kapott engedélyt a programja elindítására. Az alábbi parancsot futtatja, és az fájlokat módosíthat vagy törölhet. Csak akkor engedélyezze, ha tudja, honnan származik, vagy előbb nyissa meg szövegként, és olvassa el.
# One line of the launcher box: a fixed label, then $value from the file.
ask-launcher-line =
    { $field ->
        [file] Fájl: { $value }
        [name] Név: { $value }
        [program] Program: { $value }
        [target] Hivatkozás ide: { $value }
        [command] Parancssor: { $value }
        [terminal] A terminálban: { $value }
        [folder] Indítás helye: { $value }
       *[action] Művelet: { $value }
    }
launcher-refused =
    A Reprise nem tudja engedélyezni ezt az indítófájlt: { $why }
    Szövegként megnyitható és elolvasható.
launcher-not-a-program = Már nincs benne program.
launcher-no-marker = Ez a meghajtó nem tudja megőrizni az indítást engedélyező jelölést, ezért a fájl változatlan maradt.
launcher-is-a-link = Ez egy másik fájlra mutató hivatkozás.

## Sizes and rates
# A count with its digits grouped: "13,207,024,435".
count = { NUMBER($n) }
# A size-short with the exact count of bytes: "1.23 KB (1,260 bytes)".
size-with-bytes = { $size } ({ NUMBER($bytes) } bájt)
# A rate in bytes per second: "999 B/s", "2.4 KB/s", "120 KB/s". $places is "tenths" or
# "whole"; $unit is b, kb, mb or gb.
rate =
    { $places ->
        [tenths] { NUMBER($n, minimumFractionDigits: 1, maximumFractionDigits: 1, useGrouping: "false") }
       *[whole] { NUMBER($n, maximumFractionDigits: 0, useGrouping: "false") }
    } { $unit ->
        [kb] KB/s
        [mb] MB/s
        [gb] GB/s
       *[b] B/s
    }

## Other errors
# Why an item could not go to the Recycle Bin, ending a sentence, when the session has none.
no-trash = a Lomtár nem található
# Why a restore failed ($why), ending a sentence, when the file that held the item's name ($name) went to the Recycle Bin first and could not go back.
restore-held-stays = { $why }. „{ $name }”, amely ezt a nevet viselte, a Lomtárban marad
# Why a restore failed, ending a sentence: another item took the restored item's name after the question about it, and was left where it was.
bin-holder-changed = a nevét viselő elem megváltozott, miközben a Lomtárba került
# Why a move, delete or merge refuses $path, ending a sentence.
mount-root = { $path } egy csatolt meghajtó gyökérmappája
# The same, for a folder $root with a drive mounted at $inner below it.
holds-mount = { $root } csatolt meghajtót tartalmaz ({ $inner })
# The same two for a folder made as a btrfs subvolume, which is on the drive like any other folder:
# it can be renamed and moved within the drive.
subvolume-root = { $path } btrfs-alkötet, amelyet az Intéző nem tud törölni, egyesíteni vagy másik meghajtóra áthelyezni
holds-subvolume = { $root } btrfs-alkötetet tartalmaz ({ $inner }), amelyet az Intéző nem tud törölni, egyesíteni vagy másik meghajtóra áthelyezni
# Why removing a folder failed, each ending a sentence after "Cannot delete NAME: " or the like.
erase-holds-mount = az egyik benne lévő mappa csatolt meghajtó
erase-folder-replaced = az egyik benne lévő mappát eltávolítás közben lecserélték
# Why a move failed at a device, pipe or socket inside the folder moved.
special-other-drive = Másik meghajtóra csak fájlok és mappák helyezhetők át.
# The same for a copy.
special-copy = Csak fájlok és mappák másolhatók.
# Why a shortcut could not be made, ending a sentence after "Cannot create a shortcut to NAME: ".
shortcut-unwritable-name = vezérlőkarakter vagy különleges szóköz van a nevében, és ilyen név nem kerülhet parancsikonba
# Why a restore failed, each ending a sentence after "Cannot restore NAME: ".
restore-folder-not-a-folder = az eredeti mappája vagy egy fölötte lévő mappa helyén most hivatkozás vagy fájl van. Vágja ki, és illessze be egy mappába
restore-folder-other-drive = az eredeti mappája másik meghajtón van
restore-record-outside-drive = a Lomtár feljegyzése szerint az eredeti helye a meghajtóján kívül van
restore-no-record = a Lomtárban nincs feljegyezve az eredeti helye. Vágja ki, és illessze be egy mappába
restore-record-unreadable = nem olvasható a Lomtár feljegyzése az eredeti helyéről. Vágja ki, és illessze be egy mappába
restore-changed-since-listed = megváltozott a Lomtár beolvasása óta
restore-not-in-bin = nem a Lomtár eleme
restore-no-original = nincs eredeti helye
# The same, when the folder it goes back into ($folder) refuses new entries.
restore-folder-denied = nincs jogosultsága fájlokat tenni ide: { $folder }
restore-folder-read-only = írásvédett meghajtón van: { $folder }
# Why a move, a copy, an Undo or a restore failed, ending a sentence after "Cannot move NAME: " or the like.
move-other-drive = másik meghajtón van
# The same, when the path of the folder it goes to leads to another folder than at the click.
put-link-changed = a mappája helyére közben hivatkozás került, vagy a hivatkozás megváltozott, ezért semmi sem került oda. Nyissa meg újra a mappát, hogy lássa, hová vezet, majd kezdje elölről
# The same; $path is the full path of the item already holding the name.
name-taken = { $path } már létezik
# Why a new item could not be made from a template, ending a sentence.
template-not-a-file = a sablon nem fájl
# Why an item cannot go to the Recycle Bin, each ending a sentence.
trash-no-bin = olyan meghajtón van, amelyen nincs Lomtár
trash-removes-immediately = a meghajtójáról a fájlok azonnal, Lomtár nélkül törlődnek
trash-too-big = túl nagy a Lomtárhoz
trash-in-bin = már a Lomtárban van
# Why an item was not moved, copied or restored over another, after "Cannot copy NAME: "; $why is one of the reasons above or of io-why in reprisekit.
replace-bin-refused = { $now ->
    [beside] a meglévő fájl nem kerülhetett a Lomtárba: { $why }
   *[there] a meglévő fájl nem kerülhetett a Lomtárba, és most is a helyén van: { $why }
}
drive-bin-unsafe = a meghajtó Lomtárának használata nem biztonságos
# Before the question of Empty Recycle Bin and under Clean Up's Recycle Bin, or alone in a box when there is nothing else to delete. $drives is the drives' names with commas between them, $count how many they are.
bin-left-out = { $count ->
    [one] A Lomtár itt nem olvasható: { $drives }. Az elemei megmaradnak.
   *[other] A Lomtár ezeken a helyeken nem olvasható: { $drives }. Az elemei megmaradnak.
}
# One of $drives above: the Recycle Bin that is on no drive of its own.
bin-of-home = saját mappa
# Why an item was not deleted, moved or copied, or why Undo stopped, after "Cannot delete NAME: " and the like. $drive is the drive's name.
bin-drive-away = a meghajtó ({ $drive }) nincs csatlakoztatva
# Why emptying the Recycle Bin stopped, after "Cannot empty the Recycle Bin: "; $error is the first failure.
empty-bin-not-deleted = { $failed } elem törlése nem sikerült: { $error }
exec-refused = „{ $name }” nem futtatható biztonságosan: { $why }
# Why Reprise won't run a launcher, ending a sentence; $value is the path, program or terminal named.
launch-refused-why =
    { $why ->
        [quoted] a parancssorában idézőjelek között mezőkód van.
        [coded] a programja helyén mezőkód van.
        [characters] a parancssorában tabulátor, sortörés vagy más vezérlőkarakter van.
        [dots] a programja vagy a mappája elérési útjában „.” vagy „..” van.
        [relative] a programja relatív elérési úttal van megadva, indítási mappa pedig nincs megadva.
        [folder] az indítási helye ({ $value }) nem egy létező mappa abszolút elérési útja.
        [link] a programja olyan hivatkozáson át érhető el, amelynek a megbízhatósága nem ellenőrizhető: { $value }
        [missing] a programja ({ $value }) nincs meg, vagy nem program.
        [terminal] terminálban fut, és a Reprise nem tudja, hogyan adhat át parancssort ennek a terminálnak: { $value }. Válasszon másikat a Beállítások > Alapértelmezett programok oldalon.
        [other-computer] egy másik számítógépen lévő fájlt nyit meg ({ $value }).
        [document] fájlt nyit meg, és nem nevez meg hozzá programot.
        [asks-first] AppImage, amely futtatás előtt kérdez, és ezt itt nem teheti meg. Nyissa meg inkább a fájlt a mappájából.
        [builtin] a Reprise egyik beépített műveletét nevezi meg.
        [equals] a programja elérési útjában „=” van, és ezt a terminál, amelyben fut, önmagában nem tudja átvenni.
        [unmarked] ennek a példánynak az indítása már nincs engedélyezve. Az engedélyezés óta áthelyezték, visszaállították vagy módosították: engedélyezze újra az eredetit, és adja hozzá ismét.
        [unchecked] még nem ellenőrizhető, hogy ennek a példánynak az indítása engedélyezve van-e. Próbálja újra később.
        [too-long] túl hosszú ahhoz, hogy teljes egészében meg lehessen mutatni.
       *[other] egy másik fájlra mutató hivatkozás, vagy a megnevezett program hiányzik, vagy nem jelenik meg ezen az asztalon.
    }
launcher-links-on = „{ $program }” hivatkozás ide: { $target }. Inkább ehhez az elérési úthoz készítsen parancsikont.
link-no-program = A Reprise nem találja ezt a programot: „{ $name }”
link-no-target = A Reprise nem találja ezt: „{ $name }”
no-executable-bit = Ez a fájlrendszer nem tud fájlokat futtathatónak jelölni.

## The home folder's name in places lists and titles: the user's, or plain Home without a user name
places-home-of = { $user } mappája
places-home = Saját mappa
# A folder of another person of this computer, under "Shared with Me".
places-folder-of = { $folder } ({ $user })

## The places lists' recently used files and the drives
places-recent = Legutóbbi elemek
places-computer = Számítógép

## The Open and Save dialogs' places bar tiles for the user directories
places-desktop = Asztal
places-documents = Dokumentumok
places-downloads = Letöltések

## What a drive or device is, named when it carries no label of its own
places-drive-local = Helyi lemez
places-drive-removable = Cserélhető lemez
places-drive-optical = CD-meghajtó
places-drive-network = Hálózati meghajtó
places-drive-server = Kiszolgáló
places-drive-phone = Mobiltelefon
places-drive-camera = Fényképezőgép
places-drive-player = Hordozható eszköz
places-drive-usb = USB-tárolóeszköz

## A drive's name in Computer and the places lists: its label or kind, then where it is mounted (for a plugged-in drive sharing its label with another, its mount folder)
places-drive-name = { $label } ({ $mount })

## The infotips of the shell folders
place-tip-documents = A dokumentumok, képek és más fájlok közös helye.
place-tip-computer = A számítógéphez csatlakozó meghajtók és eszközök.
place-tip-home = A saját fájlok és beállítások helye.
place-tip-recycle-bin = A törölt elemek helye a Lomtár ürítéséig.

## Opening a drive
# Unlock Drive's status line, one short line: the prompt is the administrator's, not the drive's.
unlock-late = A jelszókérés lejárt. A meghajtó zárolva maradt.
unlock-unsure = Nem jött válasz. Ellenőrizze a meghajtót.
# Why a drive ($what is drive) or a disk image ($what is image) did not open.
mount-late =
    { $what ->
        [image] A jelszókérés túl sokáig volt nyitva, ezért a lemezkép nem nyílt meg. Próbálja újra.
       *[drive] A jelszókérés túl sokáig volt nyitva, ezért a meghajtó nem nyílt meg. Próbálja újra.
    }
mount-unsure =
    { $what ->
        [image] Nem jött válasz, ezért lehet, hogy a lemezkép nem nyílt meg. Ellenőrizze, és próbálja újra.
       *[drive] Nem jött válasz, ezért lehet, hogy a meghajtó nem nyílt meg. Ellenőrizze, és próbálja újra.
    }
mount-denied =
    { $what ->
        [image] Nincs jogosultsága megnyitni ezt a lemezképet.
       *[drive] Nincs jogosultsága megnyitni ezt a meghajtót.
    }
mount-damaged =
    { $what ->
        [image] Ezen a lemezképen a fájlrendszer sérült, vagy olyan fajtájú, amelyet ez a számítógép nem tud olvasni.
        [ntfs] Ezen a meghajtón a fájlrendszer sérült, vagy olyan fajtájú, amelyet ez a számítógép nem tud olvasni. Ha a meghajtót kiadás nélkül húzták ki, olyan számítógépet használjon, amely képes NTFS-meghajtókat ellenőrizni. Előbb ott másolja le a meghajtóról a szükséges fájlokat, mert az ellenőrzés kárt tehet bennük. Ezután futtasson rajta hibaellenőrzést.
       *[drive] Ezen a meghajtón a fájlrendszer sérült, vagy olyan fajtájú, amelyet ez a számítógép nem tud olvasni.
    }
mount-failed =
    { $what ->
        [image] A lemezképet nem sikerült megnyitni.
       *[drive] A meghajtót nem sikerült megnyitni.
    }
# $why is the drive service's or the system's reason, without its last full stop.
mount-failed-why =
    { $what ->
        [image] A lemezképet nem sikerült megnyitni: { $why }.
       *[drive] A meghajtót nem sikerült megnyitni: { $why }.
    }
mount-image-empty = { $name } nem tartalmaz megnyitható fájlrendszert.
mount-image-locked = { $name } titkosítva van. Nyissa meg az Intézőben, és ott írja be a jelszavát.
udisks-missing = Nincs telepítve az UDisks2, amely a meghajtókat és a lemezképeket megnyitja. Telepítse az udisks2 csomagot, majd próbálja újra.
gio-missing = Nincs telepítve a gio, amely a telefonokat, a fényképezőgépeket és a hálózati helyeket megnyitja. Telepítse ezt a csomagot: { $package }, majd próbálja újra.
no-answer = Nem jött válasz, ezért lehet, hogy a módosítás nem történt meg. Ellenőrizze, és próbálja újra.

## Ejecting a drive
# The balloon while a drive that is being removed is still written to: its title and its text.
writing-title = Írás folyamatban: { $disk }
writing-body = Még ne húzza ki.
safe-title = A hardver biztonságosan eltávolítható
safe-body = Ezt az eszközt már biztonságosan ki lehet húzni: „{ $disk }”
# The balloon after a disk image came off; its title is the image's file name.
image-body = A lemezkép már nincs csatolva.
eject-not-removable = Ezt a meghajtót nem lehet biztonságosan eltávolítani.
eject-holds-system = Ezen a meghajtón a rendszer egy része van, ezért nem lehet biztonságosan eltávolítani.
eject-held = A meghajtó egy részét swapként, illetve LVM- vagy RAID-kötetként használja a rendszer, ezért nem lehet biztonságosan eltávolítani.
eject-not-stopped = A köteteit sikerült leválasztani, de a meghajtót nem sikerült leállítani, ezért lehet, hogy még használatban van.
eject-not-stopped-late = A köteteit sikerült leválasztani, de a meghajtó leállításához tartozó jelszókérés túl sokáig volt nyitva. Lehet, hogy a meghajtó még használatban van.
eject-not-stopped-unsure = A köteteit sikerült leválasztani, de a meghajtó leállítására nem jött válasz, ezért lehet, hogy a rendszer még ír rá. Ne húzza ki. Kis idő múlva adja ki újra.
# The drive was pulled out while its last data was still being written.
eject-cut-short = A meghajtót írás közben húzták ki. Lehet, hogy egyes fájlok hiányosak vagy sérültek rajta.
eject-late = A jelszókérés túl sokáig volt nyitva, ezért „{ $volume }” kiadása nem történt meg. Próbálja újra.
eject-unsure = Nem jött válasz, ezért lehet, hogy a rendszer még ír ide: „{ $volume }”. Ne húzza ki. Kis idő múlva adja ki újra.
# The same for a volume of a disk image, which is only read.
eject-image-unsure = Nem jött válasz, ezért lehet, hogy „{ $volume }” még használatban van. Ellenőrizze, és próbálja újra.
# $count is how many programs are named: $last, after $rest.
eject-busy =
    { $count ->
        [0] „{ $volume }” használatban van: egy program használja az egyik fájlját. Zárja be az összes programot és ablakot, amely használja, majd próbálja újra.
        [1] „{ $volume }” használatban van: { $last } használja az egyik fájlját. Zárja be az összes programot és ablakot, amely használja, majd próbálja újra.
       *[other] „{ $volume }” használatban van: { $rest } és { $last } használja a fájljait. Zárja be az összes programot és ablakot, amely használja, majd próbálja újra.
    }
eject-denied = Nincs jogosultsága ezt kiadni: „{ $volume }”.
eject-failed = „{ $volume }” kiadása nem sikerült.
already-unmounted-one = „{ $name }” már le van választva.
# One of the volumes in $rest of already-unmounted-many, where commas separate them.
already-unmounted-name = „{ $name }”
already-unmounted-many = { $rest } és „{ $last }” már le van választva.

## File search
# Rows of the Start menu and the launcher too, so about 50 characters. $fd is the name of fd's package.
search-no-tool = A fájlkereséshez plocate vagy { $fd } kell.
search-no-index = Fájlkereséshez futtassa terminálban: sudo updatedb
search-left-out = Az itteni fájlkereséshez { $fd } kell.

## The proxy form
proxy-no-server = Írja be legalább egy proxykiszolgáló címét.
proxy-bad-ignore = A kihagyott gépek nevében nem lehet idézőjel, $ vagy \ jel.
proxy-no-script = Írja be a konfigurációs parancsfájl címét.
proxy-bad-script = A konfigurációs parancsfájl címében nem lehet szóköz, idézőjel, $ vagy \ jel.
proxy-bare-script = A konfigurációs parancsfájl címe http://, https:// vagy file:// előtaggal kezdődik.
proxy-bad-address = A proxy címében ({ $label }) nem lehet szóköz, idézőjel, $ vagy \ jel.
proxy-bad-host = A proxynak ({ $label }) csak a címét írja be, például proxy.pelda.hu. A portja a Port mezőbe kerül.
proxy-bad-port = Írja be a proxy ({ $label }) portját, 1 és 65535 közötti számként.

## Properties sheet
# The changes a box asks to confirm, after "You have chosen to make the following attribute
# changes:". $on is yes for a box that was checked.
attr-change-read-only = { $on ->
    [yes] írásvédett: be
   *[no] írásvédett: ki
}
attr-change-hidden = { $on ->
    [yes] rejtett: be
   *[no] rejtett: ki
}
attr-change-backup = { $on ->
    [yes] archiválható: be
   *[no] archiválható: ki
}
attr-change-index = { $on ->
    [yes] indexelhető: be
   *[no] indexelhető: ki
}
# After "Cannot change Reports: ", when several items in the folder kept what they had, $count of them,
# and $path is the first. $own is yes when the folder itself is the first; $count leaves it out.
attr-items-unchanged = { $own ->
    [yes] a mappát és { $count } benne lévő elemet nem sikerült módosítani: { $why }
   *[no] { $count ->
        [one] a mappát és 1 benne lévő elemet
       *[other] { $count } benne lévő elemet
    } nem sikerült módosítani, az első: { $path } ({ $why })
}
# Why "hide" with everything in a folder left the items of one folder as they were.
hidden-too-many = a mappában túl sok elem van ahhoz, hogy egyenként el lehessen rejteni őket.
# After "Cannot change NAME: ". .hidden is the file that lists the folder's hidden items.
hidden-is-a-link = a mappa .hidden fájlja hivatkozás
# Several of them on one line: $line holds the ones before $next.
attr-changes = { $line }, { $next }
# $type is the shared type's name.
props-all-of-type = Mindegyik típusa: { $type }
props-multiple-types = Többféle típus
# $dir is the shared folder.
props-all-in = Mindegyik itt: { $dir }
props-various-folders = Több mappában
# $ext is the upper-case file extension.
props-generic-type = { $ext }-fájl
props-generic-file = Fájl
# A zip's type, wherever a type is named: listings, Properties, Send To.
compressed-folder = Tömörített (zip) mappa
# The Opens with line of a file whose type no program opens.
props-no-program = Nincs kiválasztva
# $files and $folders are ungrouped counts that pick the plural. $partial is "yes" when the folder was too big to count to the end.
props-contains =
    { $partial ->
        [yes] Legalább { $files } fájl, { $folders } mappa
       *[no] { $files } fájl, { $folders } mappa
    }
# A size line of a folder too big to count to the end: "At least 1.23 GB (1,320,000,000 bytes)".
props-size-at-least = Legalább { $size }

## A file's or folder's context menu, on the desktop and in Explorer
item-menu-open = &Megnyitás
item-menu-mount = Cs&atolás
item-menu-play = &Lejátszás
# Adds the picked songs or videos to the playlist of the player their type opens in.
item-menu-add-to-playlist = &Hozzáadás a lejátszási listához
# On a folder in Music, whose other rows hold the keys the two above have.
item-menu-play-songs = Szám&ok lejátszása
item-menu-add-songs-to-playlist = Számok hozzáadása a lejátszás&i listához
item-menu-open-in-new-tab = Megnyitás ú&j lapon
item-menu-open-in-new-window = Megn&yitás új ablakban
item-menu-explore = Megnyitás az Inté&zőben
item-menu-open-in-terminal = Megnyitás a terminá&lban
item-menu-pin-to-places = Rögzítés a &helyek között
item-menu-unpin-from-places = Eltávolítás a &helyek közül
item-menu-disk-usage = Lemezh&asználat
item-menu-sharing-and-security = Me&gosztás és biztonság...
item-menu-run-as = &Futtatás másként...
item-menu-print = Ny&omtatás
item-menu-edit = S&zerkesztés
# Opens a shortcut's own file in Notepad.
item-menu-edit-text = S&zerkesztés szövegként
item-menu-rotate-cw = Forgatás &jobbra
item-menu-rotate-ccw = &Forgatás balra
item-menu-sort-photos = Rendezés &dátum szerinti mappákba...
item-menu-set-as-background = Beállítás asztali &háttérként
item-menu-open-with = Me&gnyitás ezzel
item-menu-extract-all = Összes kib&ontása...
item-menu-extract-here = Kibontás i&de
# $folder is the folder an archive comes out into, "name/", or a word for several folders.
item-menu-extract-to = Kibontás &ide: { $folder }
item-menu-add-password = &Jelszó hozzáadása...
item-menu-remove-password = Je&lszó eltávolítása...
item-menu-change-password = &Jelszó módosítása...
item-menu-add-to-start = &Hozzáadás a Start menühöz
item-menu-remove-from-start = Eltávolítás a St&art menüből
item-menu-compress-to = Tömö&rítés ide: „{ $archive }”
item-menu-send-to = &Küldés
item-menu-eject = K&iadás
item-menu-disconnect = Kapcs&olat bontása
item-menu-cut = Ki&vágás
item-menu-copy = Má&solás
item-menu-paste = &Beillesztés
item-menu-copy-as-path = Másolás &elérési útként
item-menu-create-shortcut = &Parancsikon létrehozása
item-menu-delete = &Törlés
item-menu-rename = Át&nevezés
item-menu-properties = T&ulajdonságok

## The Send To menu's own rows, beside compressed-folder and places-documents
send-to-desktop = Asztal (parancsikon létrehozása)
send-to-mail = E-mail címzettje

## The buttons that Quick Launch starts with
quicklaunch-browser = Webböngésző indítása
quicklaunch-showdesktop = Asztal megjelenítése
quicklaunch-terminal = Terminál

## Files sent to a phone
# Who the balloon is from.
send-phone-app = Telefon
# The balloon once KDE Connect has taken the files, and the one when it did not.
send-phone-title = Küldés ide: { $name }
send-phone-failed-title = Nem sikerült elküldeni ide: { $name }
# $file is the name of the only file, or of the first.
send-phone-files = { $count ->
        [one] { $file }
       *[other] { $count } fájl
    }

## What Properties say of a hash pasted beside a file's own
# $algorithm is SHA-256 or MD5.
checksum-matches = Egyezik ({ $algorithm })
checksum-no-match = Nem egyezik
checksum-not-a-hash = Nem SHA-256 vagy MD5 összeg

## The Type a file view and Properties give an item
type-folder = Fájlmappa
type-shortcut = Parancsikon
# A link to a file or folder that is not there.
type-broken-shortcut = Hibás parancsikon
# The Target type of such a link in its Properties.
type-target-gone = Nem található
type-web-shortcut = Internetes parancsikon

## The owner and permissions in an item's Properties
# An account by its full name, with its user name behind it: "Grandpa Joe (joe)".
rights-account = { $name } ({ $login })
# Beside "Owner:", when the item is the reader's own. $name may be a rights-account.
rights-you = { $name } (saját fiók)
# In place of a value, for several items.
rights-differ = Elemenként eltérő
# One line each. $rights is one of the lower-case messages below. A $name too long for the line is
# cut at its end when it stands before $rights.
rights-owner = Tulajdonos: { $rights }
rights-group = { $name } csoport: { $rights }
rights-user = { $name } felhasználó: { $rights }
rights-everyone-else = Mindenki más: { $rights }
# After three entries of a longer list.
rights-more = és még { $count } bejegyzés
rights-none = nincs hozzáférés
rights-open = megnyitás
rights-open-change = megnyitás és módosítás
rights-open-run = megnyitás és futtatás
rights-open-change-run = megnyitás, módosítás és futtatás
rights-change = módosítás, megnyitás nélkül
rights-run = futtatás, megnyitás nélkül
rights-change-run = módosítás és futtatás, megnyitás nélkül
# For folders.
rights-folder-names = elemek nevének megtekintése
# Items of the folder, by a name the person has from elsewhere.
rights-folder-known = ismert nevű elemek megnyitása
rights-folder-all = elemek megnyitása, hozzáadása, törlése
# Each may delete the items they own.
rights-folder-all-own = megnyitás, hozzáadás, a sajátok törlése
rights-folder-unseen = hozzáadás és törlés, nevek nélkül
rights-folder-unseen-own = hozzáadás, a sajátok törlése, nevek nélkül
# The three rows of the group's choice and everyone else's. In a folder, "open" means list and enter,
# and "change" means add and delete items.
rights-choice-none = Nincs hozzáférés
rights-choice-open = Megnyitás
rights-choice-change = Megnyitás és módosítás
# In front of the choices. A $name too long for the line is cut at its end.
rights-choice-group = { $name } csoport:
# For several items of different groups.
rights-choice-groups = A csoportjaik:
rights-choice-others = Mindenki más:
# In place of the permissions, on a FAT drive or a share. Read-only can be set on most of them.
rights-not-told = Ez a meghajtó nem jelzi, kinek van hozzáférése.
# Why a change failed: the drive took it and kept what was there.
rights-drive = Ez a meghajtó nem tárol jogosultságokat.
# Under the greyed choices.
rights-fixed-owner = Ezt csak a tulajdonos módosíthatja.
rights-fixed-read-only = Ez a meghajtó írásvédett.
# A program or folder that acts with its group's rights.
rights-fixed-set-group = Ezt csak a csoport egy tagja módosíthatja.
# Only the group's choice is greyed: it would change what those people can do too. They are in the
# lines above it: "User anna: open".
rights-fixed-list = Egyes személyekre vagy csoportokra külön szabályai vannak.
# For several items, one of them a link.
rights-fixed-link = Van közöttük hivatkozás is, amelynek nincsenek saját jogosultságai.
# Under "Also for everything inside" of the home folder or of a folder above it. "Do" stands for "get
# new rights". Four lines at most, rights-home-opens with it.
rights-home = A közvetlenül a saját mappában lévő rejtett elemek nem kapnak új jogosultságot, csak a más mappákban lévők.
# After rights-home, once a choice that lets others open the folder is picked.
rights-home-opens = Mások így a Dokumentumokat, a Képeket és a rejtett elemeket is megnyithatják, ha eddig csak ez a mappa védte őket.
# After rights-home-opens, where new items would not get the choice by themselves. "The box" is "Also for
# everything inside". Six lines at most, all three together.
rights-home-new = Ha a négyzet be van jelölve, ugyanezt kapják a benne lévő mappákban később létrehozott elemek is.
# Under the choices of a folder, three lines at most: what becomes of the files and folders made in it
# later. "The same rights" are the two choices above.
rights-new-passed = A benne később létrehozott fájlok és mappák ugyanezt kapják. Az ide áthelyezettek és átmásoltak megtartják a sajátjukat.
# Once a choice is picked that takes rights back.
rights-new-end = A benne eddig létrehozott fájlok és mappák megtartják a jogosultságaikat, és a mappák tovább is adják. A fenti négyzet a saját elemeknél ennek véget vet.
# The folder was opened some other way, and new items in it do not follow.
rights-new-not-yet = A benne később létrehozott fájlok és mappák még nem ugyanezt kapják. A továbbadásához válassza ki újra a jogosultságot.
# The folder shows fewer rights than it passes on, as a folder copied into a shared one does.
rights-new-more = A benne később létrehozott fájlokat és mappákat mások is módosíthatják. Ennek megszüntetéséhez válassza ki újra a jogosultságot.
rights-new-drive = Ez a meghajtó nem tudja továbbadni a választást: lehet, hogy mások nem módosíthatják a benne később létrehozott fájlokat.
# Someone set the rights of new items with another program.
rights-new-own-rules = A mappának saját szabályai vannak az új fájlokra és mappákra. Az itteni választás ezeket nem módosítja.
# Under the choices, when a folder above the item, such as a home folder, is closed. $folder is its name.
rights-closed = A feljebb lévő „{ $folder }” mappa mást úgysem enged be.
# The same when that folder's group gets in, and it is not the item's group.
rights-closed-but-own = A feljebb lévő „{ $folder }” mappa csak a csoportját engedi be.
# The same when that folder's group gets in, and it is the item's group too.
rights-closed-others = A feljebb lévő „{ $folder }” mappa a többieket úgysem engedi be.
# The same when that folder lets everyone in but its group.
rights-closed-group = A feljebb lévő „{ $folder }” mappa nem engedi be ezt a csoportot.
# After "Cannot change NAME: ", with no full stop: NAME was replaced while its Properties were open.
rights-another = ezt a nevet most egy másik elem viseli

## The box after a change of who can open everything inside a folder
rights-kept-title = Néhány elem megtartja a jogosultságait
# $items is one line per item, its path, a colon and one of the reasons below, or a
# left-out-failed-many line over the names of those that share a reason.
rights-kept =
    { $count } elem nem, vagy csak részben módosult:

    { $items }
# The folder "snap" in the home folder.
rights-kept-programs = Programok tartják benne az adataikat
rights-kept-linked-at-home = A saját mappa egyik rejtett eleme ide mutató hivatkozás
rights-kept-owner = Csak a tulajdonosa módosíthatja
rights-kept-drive = Másik meghajtón van
rights-kept-list = Egyes személyekre vagy csoportokra külön szabályai vannak, és a csoport választása ezeket is módosítaná
rights-kept-linked = Egy másik mappában is megvan, és ide mások is tehetnek fájlokat
rights-kept-linked-maybe-hidden = Van egy másik neve is, amely a rejtett elemek között lehet
rights-kept-set-group = Nem tagja a csoportjának, ezért elveszne az elem setgid joga
rights-kept-new = Saját szabályai vannak a benne lévő új fájlokra és mappákra
rights-kept-moved = Közben áthelyezték
# The same box says this first, or this alone.
rights-spared = A közvetlenül a saját mappában lévő rejtett elemek változatlanok maradnak, csak a más mappákban lévők módosulnak.
