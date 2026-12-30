# Screen recorder: the reasons a recording failed or stopped, shown in the notice.

# What the sharing icon and other sound programs call it.
program-name = Screen Recorder

## Start
share-failed = The screen could not be shared: { $error }
no-portal = xdg-desktop-portal is not installed. Install the xdg-desktop-portal package, then try again.
portal-not-started = xdg-desktop-portal did not start. Try again in a moment.
portal-refused = xdg-desktop-portal refused it or did not answer. Log off and on, then try again.
screen-not-shared = The screen { $name } is not shared.
encoder-search-failed = Finding an encoder failed.
not-a-file = Descriptor { $fd } is not a file to write the recording into.
no-video-encoder = No { $codec } encoder works here.
no-audio-encoder = No { $codec } encoder works here.

## While recording
no-picture = No picture of the screen came. Try again. If that does not help, log off and on.
sound-stopped = The sound stopped: { $reason }
capture-ended = PipeWire ended the capture.
no-sound-output = No sound output was found.
sound-output-lost = The sound output went away.
no-microphone = No microphone was found.
microphone-lost = The microphone was disconnected; the rest of the recording has only what played.
microphone-stopped = The microphone stopped working; the rest of the recording has only what played.
screen-changed = The screen changed size or format.
screen-gone = The screen was disconnected or its picture ended.
encoder-exhausted = No { $codec } encoder could code the screen.
area-outside = The area is outside the screen.

## Writing the file
write-failed = Cannot write the recording: { $error }
finish-failed = Cannot finish the recording: { $error }
