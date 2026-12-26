# About Reprise.

title = About Reprise

## Save Report's file. The lines of its log are not translated.
# date is digits, like 2026-12-26 14.03, and stands in a file name.
report-file = Reprise report { $date }.txt
report-head =
    Reprise report

    Save Report in About Reprise wrote this file on this computer. Reprise sent it to nobody.
    It holds what About Reprise shows, without the name of the computer and of the person who uses it, and the places in Reprise's code that a warning, an error or a crash came from. It leaves out what those messages said, as they can name files, networks and windows.
    Read it before you give it to anybody.
# percent is the text size of the Accessibility page.
report-text-size = Text size: { $percent }%
report-log = Warnings, errors and crashes, the newest last:
report-log-empty = None in the system log.
report-log-unread = The system log could not be read, so this report lists none of them.

## After Save Report
# folder is Documents, or a path.
report-saved =
    The report is in { $folder }, in the file { $name }.

    Reprise sent it to nobody. Read it before you give it to anybody.
# why is a sentence.
report-failed = The report could not be saved. { $why }
