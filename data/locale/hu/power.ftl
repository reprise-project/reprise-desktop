# Power Options: the tray item, notifications and the Properties sheet.

## Window
title = Energiagazdálkodás tulajdonságai

## Tabs
tab-schemes = Energiasémák
tab-alarms = Riasztások
tab-meter = Energiamérő
tab-advanced = Speciális

## Idle times
minutes-never = Soha
minutes-one = 1 perc után
minutes = { $count } perc után
hours-one = 1 óra után
hours = { $count } óra után

## Actions
action-nothing = Ne történjen semmi
action-ask = Rákérdezés a teendőre
action-screen-off = Képernyő kikapcsolása
action-lock = Számítógép zárolása
action-standby = Készenlét
action-hibernate = Hibernálás
action-turnoff = Leállítás

## Power Schemes tab
schemes-intro = Válassza ki az energiagazdálkodási beállításokat.
schemes-intro-batteries =
    A második oszlop akkor érvényes, amikor a számítógép
    akkumulátorról működik.
schemes-group = Energiasémák
settings-group = Beállítások
column-ac = Hálózati áramról
column-battery = Akkumulátorról
monitor-label = &Monitor kikapcsolása:
standby-label = &Készenlét:
# What a screen reader calls the scheme combo and each time combo, by row and column.
scheme-name = Energiaséma
monitor-ac-name = Monitor kikapcsolása hálózati áramról
monitor-battery-name = Monitor kikapcsolása akkumulátorról
standby-ac-name = Készenlét hálózati áramról
standby-battery-name = Készenlét akkumulátorról
keep-awake = Éb&ren tartás: nincs képernyőkímélő, zárolás vagy készenlét
schemes-note = A képernyőkímélő és a zárolás ideje a Reprise-beállításokban adható meg.
schemes-missing-note = Energiaséma választásához telepítse a power-profiles-daemon csomagot.
profile-power-saver = Energiatakarékos
profile-balanced = Kiegyensúlyozott
profile-performance = Nagy teljesítmény
# The side pane's heading over the pages, when the sheet is laid out as a settings page.
pane-heading = Energiagazdálkodás
plan-power-saver-note = Energiát takarít meg, de ahol lehet, lassabban működik.
plan-balanced-note = Egyensúlyt tart a sebesség és az energiafogyasztás között.
plan-performance-note = A lehető leggyorsabban működik, de több energiát fogyaszt.

## Alarms tab
low-group = Riasztás alacsony töltöttségnél
low-check = &Riasztás, ha a töltöttség erre a szintre csökken:
low-saver = &Váltás energiatakarékos profilra ezen a szinten
critical-group = Riasztás kritikus töltöttségnél
critical-check = Riasztás, ha a töltöttség erre a &szintre csökken:
# What a screen reader calls the alarm sliders.
low-level = Alacsony töltöttségi szint
critical-level = Kritikus töltöttségi szint
alarm-action = &Művelet:
critical-no-standby = Ez a számítógép nem tud készenlétbe lépni, ezért inkább leáll.
critical-no-hibernate = Ez a számítógép nem tud hibernálni, ezért inkább leáll.
saver-note = Energiatakarékos profilhoz telepítse a power-profiles-daemon csomagot.

## Power Meter tab
source-label = Jelenlegi áramforrás:
source-batteries = Akkumulátor
source-ac = Hálózati áram
battery-group = Akkumulátor
status-label = Állapot:
charge-label = Töltöttség:
remaining-label = Hátralévő idő:
status-no-battery = Nincs akkumulátor
status-charging = Töltés
status-discharging = Merülés
status-full = Teljesen feltöltve
unknown = Ismeretlen
remaining-to-full = { $time } a teljes feltöltésig
charge-limit = Töltés korlátozása az akkumulátor &védelmében
charge-limit-stops = Töltés korlátozása az akkumulátor &védelmében ({ $end }%-ig)

## Advanced tab
options-group = Beállítások
show-icon = Az &ikon mindig látható a tálcán
buttons-group = Gombok és fedél
lid-label = A hordozható számítógép fedelének lecsukásakor:
power-button-label = A számítógép bekapcsológombjának megnyomásakor:
sleep-button-label = A számítógép alvás gombjának megnyomásakor:

## Tray menu and tooltip
tray-title = Energia
menu-meter = &Energiamérő megnyitása
menu-properties = Energiagazdálkodás &beállítása
menu-keep-awake = Éb&ren tartás
tip-awake = Az ébren tartás be van kapcsolva
tip-ac = Hálózati áramról működik
tip-ac-percent = Hálózati áramról működik ({ $percent }%)
tip-full = Teljesen feltöltve ({ $percent }%)
tip-charging = Töltés ({ $percent }%)
tip-remaining = Töltöttség: { $percent }%
tip-remaining-time = Hátralévő idő: { $time } ({ $percent }%)
tip-held = { $state } ({ $percent }%)
limited = Korlátozott töltés
limited-to = Töltés korlátozva, legfeljebb { $end }%

## Notifications
low-battery-title = Alacsony töltöttség
low-battery-text = Az akkumulátor töltöttsége { $pct }%. Csatlakoztassa a töltőt.
low-battery-saver = Az akkumulátor töltöttsége { $pct }%. Csatlakoztassa a töltőt. Addig az energiatakarékos profil működik.
critical-battery-title = Kritikus töltöttség
critical-battery-text = { $action ->
    [standby] Az akkumulátor töltöttsége { $pct }%. A számítógép mindjárt készenlétbe lép.
    [hibernate] Az akkumulátor töltöttsége { $pct }%. A számítógép mindjárt hibernál.
    [turnoff] Az akkumulátor töltöttsége { $pct }%. A számítógép mindjárt leáll.
   *[other] Az akkumulátor töltöttsége { $pct }%. Csatlakoztassa most a töltőt, vagy mentse a munkáját, és kapcsolja ki a számítógépet.
}
saver-on-title = Energiatakarékos profil bekapcsolva
saver-on-text = Az akkumulátor töltöttsége alacsony, ezért a töltő csatlakoztatásáig az energiatakarékos profil működik.

## Errors
awake-no-bus = Az ébren tartás nem éri el a munkamenetbuszt. Jelentkezzen ki, majd be, és próbálja újra.
awake-failed = A Reprise nem tudta ébren tartani a számítógépet: { $error }
charge-failed =
    A töltés korlátozását nem sikerült módosítani.

    { $error }
profile-failed =
    Az energiasémát nem sikerült módosítani.

    { $error }
profile-no-answer = A power-profiles-daemon szolgáltatás nem válaszol. Próbálja újra, vagy indítsa újra a számítógépet.
