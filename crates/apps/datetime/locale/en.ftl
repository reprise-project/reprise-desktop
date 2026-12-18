# Date and Time. An & marks the next letter as the access key.

title = Date and Time Properties
tab-date = Date & Time
tab-zone = Time Zone

## The Date & Time tab
group-date = Date
group-time = Time
# What a screen reader calls the month and year fields over the calendar.
month = Month
year = Year
ntp = Automatically &synchronize with an Internet time server
# $locale names the LC_TIME locale dates are written in, in its own language ("magyar (Magyarország)"); $example is the short date of the day the sheet shows, in it.
regional-format = Regional format: { $locale }, { $example }
# $locale in regional-format for the C locale (C, C.UTF-8, POSIX), which names no language.
locale-c = C

## The Time Zone tab
auto-zone = Set time &zone automatically
dst = Automatically adjust clock for daylight saving changes
# Under the zone's city and region: $time is the time there now, $offset its offset from UTC ("+05:30").
zone-time = { $time } (UTC{ $offset })
# A row of the time zone list: $zone is the zone's name ("America/New York"), $offset its offset from UTC ("-04:00").
zone-row = { $zone } (UTC{ $offset })
# Under "Set time zone automatically" while it cannot be turned on.
# $package is the system package of the location service ("geoclue").
blocked-no-geoclue = Install { $package }, the location service, first.
blocked-location-off = Turn on Location in Settings > Privacy first.
blocked-not-allowed = Ask an administrator to allow time zone changes.

## Message boxes
# $error is the system's own message.
change-failed = The clock could not be changed: { $error }
