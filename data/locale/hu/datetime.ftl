# Date and Time. An & marks the next letter as the access key.

title = Dátum és idő tulajdonságai
tab-date = Dátum és idő
tab-zone = Időzóna

## The Date & Time tab
group-date = Dátum
group-time = Idő
# What a screen reader calls the month and year fields over the calendar.
month = Hónap
year = Év
ntp = Automatikus &szinkronizálás internetes időkiszolgálóval
# $locale names the LC_TIME locale dates are written in, in its own language ("magyar (Magyarország)"); $example is the short date of the day the sheet shows, in it.
regional-format = Regionális formátum: { $locale }, { $example }
# $locale in regional-format for the C locale (C, C.UTF-8, POSIX), which names no language.
locale-c = C

## The Time Zone tab
auto-zone = &Időzóna automatikus beállítása
dst = Az óra automatikus átállítása a nyári időszámításhoz
# Under the zone's city and region: $time is the time there now, $offset its offset from UTC ("+05:30").
zone-time = { $time } (UTC{ $offset })
# A row of the time zone list: $zone is the zone's name ("America/New York"), $offset its offset from UTC ("-04:00").
zone-row = { $zone } (UTC{ $offset })
# Under "Set time zone automatically" while it cannot be turned on.
# $package is the system package of the location service ("geoclue").
blocked-no-geoclue = Előbb telepítse a helymeghatározó szolgáltatást: { $package }
blocked-location-off = Előbb engedélyezze a tartózkodási hely lekérdezését a Beállítások > Adatvédelem oldalon.
blocked-not-allowed = Az időzóna módosítását egy rendszergazda engedélyezheti.

## Message boxes
# $error is the system's own message.
change-failed = Az órát nem sikerült átállítani: { $error }
