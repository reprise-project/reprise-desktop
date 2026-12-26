# Font Viewer.

title = Font Viewer
# Why a font was not installed.
no-home = There is no home folder
## The box Remove asks in when it would take more than the font shown
# The files are listed under it.
remove-ask =
    { $count ->
        [one] Do you want to move this font file to the Recycle Bin?
       *[other] Do you want to move these { $count } font files to the Recycle Bin?
    }
# $count is the number of files; the other fonts in them are listed under it.
remove-others =
    { $count ->
        [one] These other fonts in it go too:
       *[other] These other fonts in them go too:
    }
# The last line of a long list.
remove-more = and { $count } more
