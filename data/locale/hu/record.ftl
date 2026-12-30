# Screen recorder: the reasons a recording failed or stopped, shown in the notice.

# What the sharing icon and other sound programs call it.
program-name = Képernyőfelvevő

## Start
share-failed = A képernyőt nem sikerült megosztani: { $error }
no-portal = Az xdg-desktop-portal nincs telepítve. Telepítse az xdg-desktop-portal csomagot, majd próbálja újra.
portal-not-started = Az xdg-desktop-portal nem indult el. Kis idő múlva próbálja újra.
portal-refused = Az xdg-desktop-portal elutasította a kérést, vagy nem válaszolt. Jelentkezzen ki, majd be, és próbálja újra.
screen-not-shared = Ez a képernyő nincs megosztva: { $name }
encoder-search-failed = A kódoló keresése nem sikerült.
not-a-file = A felvétel nem írható ide, mert ez nem fájl: { $fd }. leíró
no-video-encoder = Ezen a számítógépen nem működik ilyen videokódoló: { $codec }
no-audio-encoder = Ezen a számítógépen nem működik ilyen hangkódoló: { $codec }

## While recording
no-picture = Nem érkezett kép a képernyőről. Próbálja újra. Ha ez nem segít, jelentkezzen ki, majd be.
sound-stopped = A hang leállt: { $reason }
capture-ended = A PipeWire befejezte a felvételt.
no-sound-output = Nem található hangkimenet.
sound-output-lost = A hangkimenet eltűnt.
no-microphone = Nem található mikrofon.
microphone-lost = A mikrofont kihúzták. A felvétel további részén csak a lejátszott hang hallható.
microphone-stopped = A mikrofon leállt. A felvétel további részén csak a lejátszott hang hallható.
screen-changed = A képernyő mérete vagy formátuma megváltozott.
screen-gone = A képernyőt leválasztották, vagy megszűnt a képe.
encoder-exhausted = Egyik ilyen kódoló sem tudta kódolni a képernyőt: { $codec }
area-outside = A terület a képernyőn kívül van.

## Writing the file
write-failed = A felvételt nem sikerült a fájlba írni: { $error }
finish-failed = A felvételt nem sikerült befejezni: { $error }
