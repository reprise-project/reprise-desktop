# Font Viewer.

title = Betűtípus-nézegető
# Why a font was not installed.
no-home = Nincs saját mappa
## The box Remove asks in when it would take more than the font shown
# The files are listed under it.
remove-ask =
    { $count ->
        [one] A Lomtárba helyezi ezt a betűtípusfájlt?
       *[other] A Lomtárba helyez { $count } betűtípusfájlt?
    }
# $count is the number of files; the other fonts in them are listed under it.
remove-others =
    { $count ->
        [one] A fájlban lévő többi betűtípus is odakerül:
       *[other] A fájlokban lévő többi betűtípus is odakerül:
    }
# The last line of a long list.
remove-more = és még { $count }
