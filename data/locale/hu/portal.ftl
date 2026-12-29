# The portal's prompts. An & marks the next letter as the access key; the Access prompts
# that take their button labels from the frontend's convention use an underscore instead.

## Buttons and boxes the prompts share
allow = &Engedélyezés
deny = El&utasítás
remember-choice = A &válasz megjegyzése

## Permission prompts (RemoteDesktop, Screenshot, InputCapture, GlobalShortcuts, Background, Wallpaper)
permit-unknown-app = Egy program
permit-preview-loading = A kép betöltése...
permit-preview-cannot-show = Ez a kép nem jeleníthető meg, ezért nem is állítható be.
# $devices is keyboard, pointer or both.
permit-remote-title = Távvezérlés
permit-remote-prompt =
    { $devices ->
        [keyboard] { $who } vezérelni szeretné a billentyűzetet.
        [pointer] { $who } vezérelni szeretné az egeret.
       *[both] { $who } vezérelni szeretné a billentyűzetet és az egeret.
    }
permit-remote-note-keyboard = Ugyanúgy gépelhet majd, mint aki a gép előtt ül.
permit-remote-note-pointer = Ugyanúgy kattinthat majd, mint aki a gép előtt ül.
permit-remote-note-both = Ugyanúgy gépelhet és kattinthat majd, mint aki a gép előtt ül.
# A check box under the note, off until ticked.
permit-share-clipboard = Vá&gólap megosztása
# A check box under "Share the clipboard", off until ticked, with the line under it that says what
# it risks. "It" is the program that asks for remote control.
permit-answer-prompts = Engedélykérésekre is vála&szolhat
permit-answer-prompts-note = Így például más programoknak is engedélyezheti a képernyő megosztását.
permit-screenshot-title = Képernyőkép
permit-screenshot-prompt = { $who } képet szeretne készíteni a képernyőről.
permit-screenshot-note = Mindenről másolatot kap, ami a képernyőn látszik.
permit-capture-title = Bevitel átvétele
permit-capture-prompt =
    { $devices ->
        [keyboard] { $who } át szeretné venni a billentyűzetet.
        [pointer] { $who } át szeretné venni az egeret.
       *[both] { $who } át szeretné venni a billentyűzetet és az egeret.
    }
permit-capture-note-both = A képernyő szélén mindkettőt átveszi. Vége: { $keys }
permit-capture-note-one = A képernyő szélén veszi át. Vége: { $keys }
permit-shortcuts-title = Gyorsbillentyűk
permit-shortcuts-prompt = { $who } minden programban működő gyorsbillentyűket kér.
permit-shortcuts-note = Az elutasítás megmarad. A Beállításokban módosítható.
# For shortcuts a program outside the sandbox bound under the same app ID: a Deny is not kept.
permit-shortcuts-note-host = A billentyűk módosítása: Beállítások > Gyorsbillentyűk
permit-background-title = Futás a háttérben
permit-background-prompt = { $who } a háttérben fut.
permit-background-note = Nincs nyitott ablaka. Az Elutasítás bezárja.
permit-wallpaper-title = Asztali háttér
permit-wallpaper-prompt = { $who } le szeretné cserélni az asztali hátteret.
permit-wallpaper-note = A kép az asztal ikonjai mögé kerül.
permit-usb-title = USB-eszköz
permit-usb-prompt = { $who } használni szeretné ezt az USB-hardvert:
permit-usb-note = Közvetlenül a hardverrel fog kommunikálni.
# A listed device: its name, then its vendor and product numbers (such as 0781:5567).
permit-usb-device = { $name } ({ $ids })
# A listed device the program may only read, $device its line as above. The access comes first,
# as a long line is cut at its end.
permit-usb-device-read = Csak olvasás: { $device }
permit-usb-unnamed = Névtelen USB-eszköz

## Screen and window picker (ScreenCast, Screenshot)
picker-share-title = Képernyő megosztása
picker-share-prompt = { $who } látni szeretné a képernyőt vagy egy ablakot.
# The box lists only screens.
picker-share-screen-prompt = { $who } látni szeretné a képernyőt.
# The box lists only windows.
picker-share-window-prompt = { $who } látni szeretné az egyik ablakot.
picker-share-note = Válassza ki, mit oszt meg. A program mindent lát majd, ami ott megjelenik.
picker-share = &Megosztás
picker-screenshot-prompt = { $who } képet kér egy képernyőről vagy egy ablakról.
picker-screenshot-note = Válasszon egyet. A program mindenről másolatot kap, ami ott látszik.
picker-take = &Készítés
picker-sources = Források
picker-screens = Képernyők:
picker-windows = Ablakok:
# A screen: its number in Settings > Display, the screen's name (model, make or connector) and its
# size in pixels.
picker-screen = { $number }. { $name } ({ $width }x{ $height })
picker-delay = Idő&zítő:
picker-delay-units = másodperc
picker-delay-name = Időzítő
picker-frame = Az ablak ke&retével együtt

## Account (GetUserInformation)
account-title = Fiókadatok
account-prompt-name = { $who } ezeket a fiókadatokat kéri: teljes név és felhasználónév.
account-prompt-picture = { $who } ezeket a fiókadatokat kéri: teljes név, felhasználónév és fiókkép.
account-reason = Az indoklása: { $reason }
account-share = _Megosztás

## DynamicLauncher
launcher-webapp-title = Webalkalmazás telepítése
launcher-webapp-prompt = { $who } webalkalmazást szeretne hozzáadni a Start menühöz.
launcher-title = Hozzáadás a Start menühöz
launcher-prompt = { $who } indítóikont szeretne hozzáadni a Start menühöz.
launcher-opens = Ezt nyitja meg: { $address }
launcher-name = &Név:
launcher-uninstall = Eltávolítani a Minden program listában, jobb kattintással lehet.
launcher-install = _Telepítés

## Access prompts that name no labels of their own
access-cancel = _Mégse

## Balloon for a RemoteDesktop session started from a remembered grant
remote-notice-unknown = Egy program vezérli ezt a számítógépet
remote-notice-named = { $name } vezérli ezt a számítógépet
remote-notice-body = Ezt korábban engedélyezte, és kérte a válasz megjegyzését.
remote-notice-body-prompts = Ezt korábban engedélyezte, és kérte a válasz megjegyzését. Engedélykérésekre is válaszolhat.
remote-notice-forget = Leállítás és elfelejtés

##

email-no-program = Nincs levelezőprogram
email-no-program-body = { $who } e-mailt szeretett volna írni. Válasszon levelezőprogramot a Beállítások > Alapértelmezett programok oldalon.
email-not-opened = Az e-mail nem nyílt meg
email-cannot-attach-body = { $who } fájlokat szeretett volna küldeni e-mailben, de az alapértelmezett levelezőprogram ({ $name }) webböngésző, és nem tud fájlokat csatolni. Válasszon levelezőprogramot a Beállítások > Alapértelmezett programok oldalon.
email-start-failed = { $name } nem indult el: { $error }.

## File chooser
chooser-select-folder = &Kiválasztás
chooser-title-open = Megnyitás
chooser-title-select-folder = Mappa kiválasztása
# $why says it whole: "you do not have permission to save in /srv.".
chooser-cannot-save = { $name } mentése nem sikerült: { $why }
chooser-cannot-save-here = Ezek a fájlok ide nem menthetők.
# Before "Do you want to try anyway?" or the question whether to replace the file. Some programs then
# ask for the administrator's password themselves.
chooser-no-permission = Nincs jogosultsága menteni ide: { $folder }
chooser-try-anyway = Így is megpróbálja?
chooser-one-name = Csak egy fájlnevet írjon be.
chooser-type-name = Írjon be egy fájlnevet.
chooser-all-files = Minden fájl
# A program's extra choice in the file dialog, a label before its list; $label is the program's text.
choice-label = { $label }:

## The box for a file or link no program opens
noprogram-title = Fájl megnyitása
noprogram-prompt = Egyik telepített program sem nyitja meg ezt: { $file }
# An AppImage, a program in one file, or a file Wine runs.
noprogram-runs = Ez maga is egy program. A futtatásához nyissa meg a mappáját, és ott kattintson rá duplán.
# An AppImage the box can run or add to the Start menu.
noprogram-appimage = Ez maga is egy program. Futtathatja, hozzáadhatja a Start menühöz, vagy megjelenítheti a mappájában.
noprogram-body = A fájlt megtalálja a mappájában. Ha programot szeretne választani hozzá, kattintson rá ott a jobb gombbal, és válassza a Megnyitás ezzel parancsot.
noprogram-link-title = Hivatkozás megnyitása
# $scheme is the link's kind, such as magnet or zoommtg.
noprogram-link-prompt = Egyik telepített program sem nyit meg ilyen hivatkozásokat: { $scheme }
noprogram-link-body =
    { $link }

    Telepítsen egy programot az ilyen hivatkozásokhoz, majd kattintson újra a hivatkozásra.
# $host is the website a web link leads to.
noprogram-web-link-body =
    { $link }
    Ide vezet: { $host }

    Telepítsen egy programot az ilyen hivatkozásokhoz, majd kattintson újra a hivatkozásra.
# An underscore comes before the access key. One box can show all four buttons, so the four keys
# must differ.
noprogram-show = _Megjelenítés a mappában
noprogram-close = _Bezárás
noprogram-run = _Futtatás
noprogram-add = _Hozzáadás a Start menühöz

## GlobalShortcuts, as listed in the permission prompt
# $what is what the shortcut does, in the asking program's words; $keys the keys, as in Ctrl+Alt+P.
shortcut-line = { $keys }: { $what }
# The same for keys most programs already use, $command saying for which menu command, or other.
shortcut-line-used =
    { $command ->
        [close] { $keys } (Bezárás helyett): { $what }
        [copy] { $keys } (Másolás helyett): { $what }
        [cut] { $keys } (Kivágás helyett): { $what }
        [find] { $keys } (Keresés helyett): { $what }
        [new] { $keys } (Új helyett): { $what }
        [open] { $keys } (Megnyitás helyett): { $what }
        [paste] { $keys } (Beillesztés helyett): { $what }
        [print] { $keys } (Nyomtatás helyett): { $what }
        [redo] { $keys } (Újra helyett): { $what }
        [save] { $keys } (Mentés helyett): { $what }
        [select-all] { $keys } (Összes kijelölése helyett): { $what }
        [undo] { $keys } (Visszavonás helyett): { $what }
       *[other] { $keys } (más programok is használják): { $what }
    }
shortcut-line-no-key = { $what } (nincs billentyű)

# A balloon's title and text. $who is the program, $why a sentence or two on what is wrong with
# config.toml, as in "config.toml could not be saved: The disk is full."
shortcuts-not-saved = A gyorsbillentyűket nem sikerült menteni
shortcuts-not-saved-body = { $who } nem kap új gyorsbillentyűket. { $why }
# The same after a Deny.
shortcuts-refusal-not-saved = A választ nem sikerült menteni
shortcuts-refusal-not-saved-body = { $who } most nem kap gyorsbillentyűket, de később újra kérni fogja őket. { $why }
# Stands for $why above. Its own $why is a sentence, as in "You do not have permission."
shortcuts-config-unread = A config.toml fájlt nem sikerült beolvasni: { $why }

##

wallpaper-default-name = Háttérkép
