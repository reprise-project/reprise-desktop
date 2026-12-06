# Paint. An & marks the next letter as the access key.

name = Paint
untitled = Untitled
window-title = { $name } - Paint

## The menu bar
menu-file = &File
menu-new = &New
menu-open = &Open...
menu-save = &Save
menu-save-as = Save &As...
menu-background = Set as &Desktop Background
menu-page-setup = Page Set&up...
menu-print-preview = Print Pre&view...
menu-print = &Print...
menu-exit = E&xit
menu-edit = &Edit
menu-undo = &Undo
menu-redo = &Redo
menu-cut = Cu&t
menu-copy = &Copy
menu-paste = &Paste
menu-clear-selection = C&lear Selection
menu-select-all = Select &All
menu-copy-to = C&opy To...
menu-paste-from = Paste &From...
menu-view = &View
menu-zoom-in = Zoom &In
menu-zoom-out = Zoom &Out
menu-actual-size = &Actual Size
menu-grid = Show &Grid
menu-text-toolbar = &Text Toolbar
menu-status-bar = &Status Bar
menu-image = &Image
menu-flip-rotate = &Flip/Rotate...
menu-stretch = &Resize/Skew...
menu-invert = &Invert Colors
menu-attributes = A&ttributes...
menu-clear-image = &Clear Image
menu-crop = Crop to &Selection
menu-grayscale = &Grayscale
menu-sepia = Se&pia
menu-brightness = &Brightness/Contrast...
menu-blur = Bl&ur...
menu-sharpen = Sh&arpen...
menu-hue = &Hue Shift...
menu-colors = &Colors
menu-edit-colors = &Edit Colors...
menu-help = &Help
menu-about = &About Paint

## The tool box: each tool's name, and its hint in the status bar.
tool-free-select = Free-Form Select
tool-select = Select
tool-eraser = Eraser
tool-fill = Fill With Color
tool-picker = Pick Color
tool-magnifier = Magnifier
tool-pencil = Pencil
tool-brush = Brush
tool-airbrush = Airbrush
tool-text = Text
tool-line = Line
tool-curve = Curve
tool-rect = Rectangle
tool-polygon = Polygon
tool-ellipse = Ellipse
tool-round-rect = Rounded Rectangle
hint-free-select = Outline any shape in the picture to move or copy it.
hint-select = Drag a box around part of the picture to move or copy it.
hint-eraser = Paints the second color over the picture; the right button only replaces the first color.
hint-fill = Floods a single-colored area with the color of the button pressed.
hint-picker = Takes a color from the picture: left button for the first color, right for the second.
hint-magnifier = Click the picture to look closer; click again to go back.
hint-pencil = Draws one pixel wide wherever the pointer goes.
hint-brush = Paints with the brush tip picked below.
hint-airbrush = Sprays dots while the button is held.
hint-text = Click or drag a box, then type; click outside the box to set the text.
hint-line = Drag to draw a straight line; hold { $shift } for level or 45° lines.
hint-curve = Drag a line, then drag once or twice to bend it.
hint-rect = Drag to draw a rectangle; hold { $shift } for a square.
hint-polygon = Click each corner; double-click to close the shape.
hint-ellipse = Drag to draw an ellipse; hold { $shift } for a circle.
hint-round-rect = Drag to draw a box with rounded corners; hold { $shift } for a square.

## Options well entries
option-width = { $n } pixel line
option-tip-round = Round, { $n } pixels
option-tip-square = Square, { $n } pixels
option-tip-slash = Slanted right, { $n } pixels
option-tip-backslash = Slanted left, { $n } pixels
option-eraser = Eraser, { $n } pixels
option-spray = Spray, { $n } pixels
option-outline = Outline
option-both = Outline with fill
option-fill = Fill
option-opaque = Opaque background
option-transparent = Transparent background
option-zoom = { $n }x

## The status bar
status-position = { $x },{ $y }
status-size = { $w }x{ $h }
status-saving = Saving the picture...
status-applying = Applying the effect...
status-resizing = Resizing the picture...

## Attributes
title-attributes = Attributes
attr-width = &Width:
attr-height = &Height:

## Resize and Skew
title-stretch = Resize and Skew
stretch-resize = Resize
stretch-skew = Skew
stretch-horizontal = &Horizontal:
stretch-vertical = &Vertical:
stretch-skew-horizontal = H&orizontal:
stretch-skew-vertical = V&ertical:
stretch-percent = %
stretch-pixels = pixels
stretch-by = By:
stretch-by-percentage = &Percentage
stretch-by-pixels = P&ixels
stretch-keep-ratio = &Maintain aspect ratio
stretch-degrees = Degrees
stretch-filter = &Filter:
filter-nearest = Nearest neighbor
filter-bilinear = Bilinear
filter-bicubic = Bicubic
filter-lanczos = Lanczos

## The effects that ask for settings
title-brightness = Brightness/Contrast
title-blur = Blur
title-sharpen = Sharpen
title-hue = Hue Shift
effect-brightness = &Brightness:
effect-contrast = &Contrast:
effect-radius = &Radius:
effect-amount = &Amount:
effect-hue = &Hue:
# Beside an effect's field: the values it takes, in its unit.
effect-range =
    { $unit ->
        [pixels] { NUMBER($lo, useGrouping: "false") } to { NUMBER($hi, useGrouping: "false") } pixels
        [degrees] { NUMBER($lo, useGrouping: "false") } to { NUMBER($hi, useGrouping: "false") } degrees
       *[percent] { NUMBER($lo, useGrouping: "false") } to { NUMBER($hi, useGrouping: "false") }%
    }
effect-preview = &Preview
# Beside the Preview check box when the picture is too large for a preview.
effect-preview-off = Too large to preview.
effect-too-large = The picture is too large for this effect.
effect-failed = The effect stopped before it was done.

## Flip and Rotate
title-flip = Flip and Rotate
flip-group = Flip or rotate
flip-horizontal = &Flip horizontal
flip-vertical = Flip &vertical
rotate-90 = Rotate &90°
rotate-180 = Rotate &180°
rotate-270 = Rotate &270°

## The text toolbar
title-fonts = Fonts
fonts-bold = &Bold
fonts-italic = &Italic
fonts-underline = &Underline

## Files
title-open = Open
title-save-as = Save As
title-copy-to = Copy To
title-paste-from = Paste From
open-button = &Open
save-button = &Save
filter-pictures = All Picture Files (*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.webp;*.jxl;*.avif)
filter-all = All Files (*.*)
# Why Paint holds off a log off, beside its window's title in the list of programs that must close.
logout-unsaved = The picture has unsaved changes
save-changes = Save changes to { $name }?
# Save changes for a picture out of a compressed folder: Yes writes the changes into it.
save-changes-archive = Save changes to { $name } in the compressed folder { $archive }?
# $name is the picture's name, or recovered-untitled. The counter's no-break spaces keep it on one line.
recovered =
    { $count ->
        [one] The unsaved picture { $name } was recovered.
       *[other] The unsaved picture { $name } was recovered ({ $index }{"\u00A0"}of{"\u00A0"}{ $count }).
    }
    Do you want to open it?
# An Untitled picture, with the date and time it was kept.
recovered-untitled = Untitled ({ $when })
# A declined recovery file's name in the Recycle Bin; $name is the picture's name, an Untitled one's with the date.
recycled-name = { $name } (recovered)
# No on the recovery question, and the Recycle Bin refused the file; $name as in recovered.
recycle-failed = The unsaved picture { $name } could not go to the Recycle Bin: { $error }. Paint keeps it and offers it again at the next start.
overwrite = { $path } already exists.
    Do you want to replace it?
open-failed = Paint cannot read this file.
    { $path }
    { $error }
# OK opens Save As on the file's name.
read-only =
    { $name } is read-only.
    Click OK to save your changes under another name or in another folder.
update-archive =
    { $name } came out of the compressed folder { $archive }.
    Do you want to update { $archive } with your changes?
save-failed = Paint cannot save { $path }.
    { $error }
background-failed = Paint cannot set the desktop background.
    { $error }
paste-failed = The clipboard holds no picture Paint can read.
unreadable = This is not a picture Paint reads.
picture-too-large = This picture is too large to open.
read-not-found = The file was not found.
read-denied = Access is denied.
read-not-a-file = It is not a file.
bad-size = Please enter a whole number from 1 to { $max }.
bad-number = Please enter a whole number from { $lo } to { $hi }.
too-large = The picture would be more than { $max } pixels wide or high.
resize-too-large = The picture is too large to resize with this filter.
resize-failed = The resize stopped before it was done.
draw-failed = Paint could not draw this window. { $error }
