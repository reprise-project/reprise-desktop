# About Reprise.

title = A Reprise névjegye

## Save Report's file. The lines of its log are not translated.
# date is digits, like 2026-12-26 14.03, and stands in a file name.
report-file = Reprise-jelentés { $date }.txt
report-head =
    Reprise-jelentés

    Ezt a fájlt a Reprise névjegyének Jelentés mentése gombja készítette ezen a számítógépen. A Reprise senkinek sem küldte el.
    Azt tartalmazza, ami a Reprise névjegyében látható, a számítógép és a felhasználó neve nélkül, valamint azokat a helyeket a Reprise kódjában, ahonnan figyelmeztetés, hiba vagy összeomlás származott. Az üzenetek szövege kimaradt, mert fájlok, hálózatok és ablakok neve is szerepelhet bennük.
    Mielőtt bárkinek odaadja, olvassa el.
# percent is the text size of the Accessibility page.
report-text-size = Betűméret: { $percent }%
report-log = Figyelmeztetések, hibák és összeomlások, a legújabb a végén:
report-log-empty = Nincs ilyen a rendszernaplóban.
report-log-unread = A rendszernaplót nem sikerült beolvasni, ezért ez a jelentés egyet sem sorol fel.

## After Save Report
# folder is Documents, or a path.
report-saved =
    A jelentés elkészült. Helye: { $folder }, a fájl neve: { $name }

    A Reprise senkinek sem küldte el. Mielőtt bárkinek odaadja, olvassa el.
# why is a sentence.
report-failed = A jelentést nem sikerült menteni. { $why }
