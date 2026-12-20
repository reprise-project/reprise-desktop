# Task Manager: the six pages, the Performance panes and their dialogs.

## Window
title = Task Manager
warning-title = Task Manager Warning
# $list is applications, processes, services or networking: the page whose list the box picks
# for.
select-columns-title =
    { $list ->
        [applications] Select Columns: Applications
        [services] Select Columns: Services
        [networking] Select Columns: Networking
       *[processes] Select Columns: Processes
    }

## Tabs and columns
tab-applications = Applications
tab-processes = Processes
tab-performance = Performance
tab-services = Services
# What a screen reader calls the list on each page, and the devices down Performance's side.
list-applications = Applications
list-processes = Processes
list-services = Services
list-users = Users
list-networking = Connections
list-devices = Devices
list-sensors = Sensors
column-status = Status
task-untitled = Untitled window
program-not-responding = { $name } (Not Responding)
# A process name and the title of its window: "reprise-notepad: notes.txt - Notepad".
with-window-title = { $name }: { $title }
# A process's name and what it is for: one of the role- messages below, or a word from its command line.
process-role = { $name }: { $role }
role-renderer = renderer
role-extension = extension
role-gpu = GPU process
role-zygote = zygote
role-crash-reporter = crash reporter
role-utility = utility
role-network = network service
role-storage = storage service
role-audio = audio service
role-video-capture = video capture service
section-applications = Applications
section-background = Background
section-reprise = Reprise processes
section-processes = Processes
apps-summary = { $programs ->
        [one] { $programs } program
       *[other] { $programs } programs
    } and { $processes ->
        [one] { $processes } process
       *[other] { $processes } processes
    } running

## Menus
menu-file = &File
menu-options = &Options
menu-view = &View
menu-new-task = &New Task (Run...)
menu-all-details = Show &details for all processes
menu-exit = E&xit Task Manager
menu-always-on-top = &Always On Top
menu-refresh = &Refresh Now
menu-update-speed = &Update Speed
menu-cpu-history = &CPU History
menu-select-columns = &Select Columns...
menu-about = &About Task Manager
title-about = About Task Manager
speed-high = &High
speed-normal = &Normal
speed-low = &Low
speed-paused = &Paused
history-one-graph = &One Graph, All CPUs
history-per-cpu = One Graph &Per CPU

## Page buttons and status bar
end-task = &End Task
switch-to = &Switch To
new-task = &New Task...
all-users = &Show processes from all users
end-process = &End Process
apps-end-process = End &Process
# The Processes page's rows: the user's own, or every user's once Show processes from all users is ticked.
status-processes =
    { $shown ->
        [own] Your processes: { $count }
       *[all] All processes: { $count }
    }
status-cpu = CPU Usage: { $percent }%
status-memory = Memory: { $percent }%

## Applications menu
menu-end-process-tree = End Process &Tree
menu-minimize = Mi&nimize
menu-maximize = Ma&ximize
menu-go-to-process = &Go To Process

## Process menu
menu-open-location = Open File &Location
menu-end-process = &End Process
menu-details = &Details...
menu-properties = P&roperties

## Details sheet
details-title = { $ended ->
        [yes] { $name } ({ NUMBER($pid, useGrouping: "false") }) Details (Ended)
       *[no] { $name } ({ NUMBER($pid, useGrouping: "false") }) Details
    }
details-tab-general = General
details-tab-performance = Performance
details-name = Name:
details-pid = PID:
details-parent-label = Parent:
# The parent process's link: its name and PID.
details-parent = { $name } ({ NUMBER($pid, useGrouping: "false") })
# A parent no longer listed, shown by its PID alone.
details-parent-pid = { NUMBER($pid, useGrouping: "false") }
# A process with no parent: the first process, or one whose parent is outside its namespace.
details-parent-none = None
details-user = User:
details-started = Started:
details-run-time = Run time:
details-state-label = State:
details-priority = Priority:
details-program-file = Program file:
details-working-folder = Working folder:
details-command-line = Command line:
details-unit = Unit:
details-sandbox-label = Sandbox:
details-state = { $state ->
        [running] Running
        [sleeping] Sleeping
        [disk] Waiting on the disk
        [stopped] Stopped
        [traced] Stopped by a debugger
        [zombie] Ended, waiting for its parent
        [idle] Idle
       *[other] Unknown
    }
details-state-ended = Ended
details-priority-value = { $priority } (nice { $nice })
# A value /proc does not show for another user's process.
details-denied = Access denied
details-percent = { $percent }%
details-date-time = { $date } { $time }
details-sandbox = { $kind ->
        [flatpak] Flatpak
        [flatpak-app] Flatpak ({ $app })
        [snap] Snap
        [snap-app] Snap ({ $app })
        [container] Container
        [namespace] Own process namespace
       *[none] None
    }
details-group-cpu = CPU
details-cpu-usage = Usage:
details-user-time = User time:
details-system-time = System time:
details-group-memory = Memory
details-resident = Resident:
details-private = Private:
details-proportional = Proportional:
details-shared = Shared:
details-swap = Swap:
details-peak = Peak resident:
details-group-activity = Activity
details-faults = Page faults:
details-faults-value = { NUMBER($minor) } minor, { NUMBER($major) } major
details-disk-read = Disk read:
details-disk-write = Disk written:
# A disk total and its rate now: "1,024 K (12 KB/s)".
details-io-value = { $total } ({ $rate })
details-gpu = GPU:
details-gpu-memory = GPU memory:
details-oom = OOM score:
details-tab-threads = Threads
details-tab-files = Files and network
details-col-name = Name
details-col-tid = TID
details-col-cpu = CPU
details-col-state = State
details-col-fd = FD
details-col-kind = Kind
details-col-path = Path
# What an open file descriptor refers to; "other" is a kernel object such as an event or timer.
details-fd-kind = { $kind ->
        [file] File
        [folder] Folder
        [device] Device
        [pipe] Pipe
        [socket] Socket
       *[other] Other
    }
# A socket on the Files and network tab: its protocol, local address and port, the address and
# port it is connected to, and its state (a net-state word).
details-socket-tcp = TCP { $local }->{ $remote } ({ $state })
# A TCP socket connected to no peer, such as a listener.
details-socket-tcp-unconnected = TCP { $local } ({ $state })
details-socket-udp = UDP { $local }->{ $remote }
details-socket-udp-unconnected = UDP { $local }
# A socket that is not a TCP or UDP socket Task Manager can list (a local socket, one in another
# network namespace, or one that closed meanwhile), by its inode number.
details-socket-other = Socket { NUMBER($inode, useGrouping: "false") }

## Processes columns
col-name = Image Name
col-pid = PID
col-user = User Name
col-cpu = CPU
col-memory = Mem Usage
col-threads = Threads
col-disk = Disk
col-disk-read = Disk Read/s
col-disk-write = Disk Write/s
col-disk-read-total = Disk Read Total
col-disk-write-total = Disk Write Total
col-gpu = GPU
col-cmdline = Command Line
col-program-name = Name
col-program-memory = Memory
col-swap = Swap
col-gpu-memory = GPU Mem
col-connections = Connections
col-tcp-in = TCP In
col-tcp-out = TCP Out
column-total = { $percent }%
# A CPU or GPU cell as a screen reader reads it; the cell draws the figure as two digits.
cell-percent = { NUMBER($n, useGrouping: "false") }%
value-unreadable = -

## Select Columns dialog
# $list as in select-columns-title.
intro =
    { $list ->
        [applications] Pick the columns the Applications page shows.
        [services] Pick the columns the Services page shows.
        [networking] Pick the columns the Networking page shows.
       *[processes] Pick the columns the Processes page shows.
    }
pick-name = Image Name
pick-pid = PID (Process Identifier)
pick-user = User Name
pick-cpu = CPU Usage
pick-memory = Memory Usage
pick-threads = Thread Count
pick-disk = Disk Read and Write
pick-disk-read = Disk Reads per Second
pick-disk-write = Disk Writes per Second
pick-disk-read-total = Disk Read Total
pick-disk-write-total = Disk Write Total
pick-gpu = GPU Usage
pick-gpu-memory = GPU Memory
pick-connections = Connections
pick-tcp-in = TCP Received per Second
pick-tcp-out = TCP Sent per Second
pick-cmdline = Command Line

## End Process and End Program boxes
end-process-text =
    Ending { $name } (PID { $pid }) can lose the data it holds, and a program that needs it may stop working.

    Are you sure you want to end this process?
end-tree-text =
    { $under ->
        [0] Ending { $name } (PID { $pid }) can lose the data it holds, and a program that needs it may stop working.
        [one] Ending { $name } (PID { $pid }) and the process under it can lose the data they hold, and a program that needs them may stop working.
       *[other] Ending { $name } (PID { $pid }) and the { $under } processes under it can lose the data they hold, and a program that needs them may stop working.
    }

    Are you sure you want to end { $under ->
        [0] this process
       *[other] these processes
    }?
end-now-title = End Program - { $name }
end-now-asked =
    { $name } is not responding to the request to end.

    To end it now, click End Now. Anything it has not saved is lost.
end-now-hung =
    { $name } is not responding.

    To end it now, click End Now. Anything it has not saved is lost.
end-now = &End Now

## Performance device list
device-cpu = CPU
device-memory = Memory
device-disk = Disk { $index } ({ $name })
device-net = { $kind } ({ $name })
device-gpu = GPU { $index }
device-sensors = Sensors
gpu-asleep = Asleep
gpu-no-data = No usage data
sensors-none = None
kind-ethernet = Ethernet
kind-wifi = Wi-Fi
kind-bridge = Bridge
kind-tunnel = Tunnel
kind-other = Network
net-unavailable = Unavailable
tile-send = Send: { $rate }
tile-receive = Receive: { $rate }
# A device row as a screen reader describes it: its model, then its reading.
tile-description = { $detail }, { $figure }
gpu-named = { $driver } GPU
cpu-fallback = CPU

## Performance panes
installed = { $size } installed
# The memory installed and its type: "16.0 GB DDR5".
installed-kind = { $size } { $kind }
adapter-heading = { $kind } adapter { $name }
scaled-title = { $title } (scale { $scale })
gpu-note-asleep = The GPU is asleep; it is not read, so it stays asleep.
gpu-note-no-data = No usage data.
gpu-note-own-processes = Usage counts only your own processes.
sensor = Sensor
sensor-value = Value
sensors-asleep = Not read while the device sleeps
sensors-heading-none = This computer reports no sensors.
# The scrolling column of a pane's figures, as a screen reader names it.
figures-column = Figures
sensors-heading =
    { $count ->
        [one] { $count } sensor chip
       *[other] { $count } sensor chips
    }

## Pane figures
# Every process on the system, whoever runs it.
figure-procs = All processes
figure-threads = Threads
figure-programs = Programs
figure-uptime = Up time
figure-cpu-speed = Speed
figure-cpu-base = Base speed
figure-sockets = Sockets
figure-cores = Cores
figure-logical = Logical CPUs
figure-virt = Virtualization
figure-guest = Virtual machine
figure-cpu-temp = Temperature
figure-cpu-fan = Fan
figure-cpu-watts = Power
figure-cpu-driver = Driver
figure-cpu-governor = Governor
figure-cpu-epp = Energy preference
figure-l1 = L1 cache
figure-l2 = L2 cache
figure-l3 = L3 cache
figure-mem-used = In use
figure-mem-avail = Available
figure-mem-committed = Committed
figure-mem-cached = Cached
figure-mem-total = Total
figure-mem-speed = Speed
figure-mem-slots = Slots used
figure-mem-form = Form factor
figure-mem-type = Type
figure-swap-total = Total
figure-swap-used = In use
figure-swap-free = Available
figure-disk-active = Active time
figure-disk-response = Response time
figure-disk-read = Read speed
figure-disk-write = Write speed
figure-disk-size = Capacity
figure-disk-formatted = Formatted
figure-disk-system = System disk
figure-disk-type = Type
figure-disk-link = Link
figure-disk-temp = Temperature
figure-disk-serial = Serial number
figure-disk-wwn = WWN
figure-disk-read-total = Read
figure-disk-written = Written
figure-net-down = Receive
figure-net-up = Send
figure-net-name = Interface
figure-net-kind = Type
figure-net-status = Status
figure-net-speed = Link speed
figure-net-mac = MAC address
figure-net-v4 = IPv4 address
figure-net-v6 = IPv6 address
figure-net-rx = Received
figure-net-tx = Sent
figure-gpu-busy = Usage
figure-gpu-core = Core clock
figure-gpu-mem-clock = Memory clock
figure-gpu-watts = Power
figure-gpu-video = Video engine
figure-gpu-temp = Temperature
figure-gpu-fan = Fan
figure-vram-dedicated = Dedicated
figure-vram-shared = Shared
figure-gpu-driver = Driver
figure-gpu-bus = Bus address
figure-gpu-link = PCIe link

## Performance units
unit-mb = { NUMBER($mb, useGrouping: "false") } MB
unit-gb = { NUMBER($gb, minimumFractionDigits: 1, maximumFractionDigits: 1, useGrouping: "false") } GB
unit-ghz = { NUMBER($ghz, minimumFractionDigits: 2, maximumFractionDigits: 2, useGrouping: "false") } GHz
unit-mhz = { NUMBER($mhz, useGrouping: "false") } MHz
unit-gbps = { NUMBER($gbps, maximumFractionDigits: 1, useGrouping: "false") } Gb/s
unit-mbps = { NUMBER($mbps, useGrouping: "false") } Mb/s
unit-mts = { NUMBER($mts, useGrouping: "false") } MT/s
unit-ms = { NUMBER($ms, minimumFractionDigits: 1, maximumFractionDigits: 1, useGrouping: "false") } ms
# A size in binary units: "512 MB", "1.5 GB". $places is "tenths" below 100 of a unit above
# bytes, else "whole"; $unit is b, kb, mb, gb or tb.
bytes =
    { $places ->
        [tenths] { NUMBER($n, minimumFractionDigits: 1, maximumFractionDigits: 1, useGrouping: "false") }
       *[whole] { NUMBER($n, maximumFractionDigits: 0, useGrouping: "false") }
    } { $unit ->
        [kb] KB
        [mb] MB
        [gb] GB
        [tb] TB
       *[b] B
    }
percent = { NUMBER($n, maximumFractionDigits: 0, useGrouping: "false") }%
# A process's memory in KB: "3,892 K".
size-kb = { NUMBER($kb) } K
# A process's disk rate: "2,048 KB/s".
rate-kbs = { NUMBER($kb) } KB/s
# A count of processes, threads or cores: "1,204".
count = { NUMBER($n) }
# A CPU or GPU meter's reading.
meter-percent = { NUMBER($n, maximumFractionDigits: 0, useGrouping: "false") } %
celsius = { NUMBER($n, maximumFractionDigits: 0, useGrouping: "false") } °C
# The Memory row of the device list: "826 MB (21%)".
memory-figure = { $used } ({ $percent })
sensor-celsius = { NUMBER($n, minimumFractionDigits: 1, maximumFractionDigits: 1, useGrouping: "false") } °C
sensor-rpm = { NUMBER($n, maximumFractionDigits: 0) } RPM
sensor-volts = { NUMBER($n, minimumFractionDigits: 2, maximumFractionDigits: 2, useGrouping: "false") } V
sensor-watts = { NUMBER($n, minimumFractionDigits: 1, maximumFractionDigits: 1, useGrouping: "false") } W
sensor-amps = { NUMBER($n, minimumFractionDigits: 2, maximumFractionDigits: 2, useGrouping: "false") } A
# Days, then hours, minutes and seconds as two digits each: "3:04:05:06".
uptime = { NUMBER($days, useGrouping: "false") }:{ $hours }:{ $minutes }:{ $seconds }

## Figure values
value-yes = Yes
value-no = No
# Memory in use beside memory in all, or slots holding a module beside slots in all.
used-of-total = { $used } of { $total }
disk-nvme = NVMe
disk-ssd = SSD
disk-hdd = HDD
disk-removable = Removable
disk-sd = SD card
disk-emmc = eMMC
net-connected = Connected
net-disconnected = Disconnected
# A GPU's or disk's PCIe link: its generation, a version number written "4.0" (a local decimal
# separator is fine), and its lanes: "PCIe 4.0 x16".
pcie-link = PCIe { NUMBER($generation, minimumFractionDigits: 1) } x{ $width }
# A disk's PCIe link below the most the drive supports: "PCIe 3.0 x2 (supports 4.0 x4)".
disk-link-pcie-below = PCIe { NUMBER($generation, minimumFractionDigits: 1) } x{ $width } (supports { NUMBER($max_generation, minimumFractionDigits: 1) } x{ $max_width })
# A SATA port's rate or a USB device's speed: "SATA 6 Gb/s", "USB 480 Mb/s".
disk-link-sata = SATA { $speed }
disk-link-usb = USB { $speed }
# Under a disk's link, when its PCIe link trained to fewer lanes than both ends support.
disk-link-lanes = Running at x{ $now } of x{ $of }
# Under a disk's link, when its slot supports less than the drive.
disk-link-slot = Limited by the slot: PCIe { NUMBER($generation, minimumFractionDigits: 1) } x{ $width } (drive supports { NUMBER($drive_generation, minimumFractionDigits: 1) } x{ $drive_width })
# Under a disk's link, when a USB 3 drive runs at USB 2 speed.
disk-link-usb2 = USB 3 drive on a USB 2 port or cable
part-not-mounted = Not mounted
# A partition's first line as a screen reader reads it: its device and file system.
part-access-name = { $name } { $fs }
part-access-usage = { $used } of { $total } in use ({ $share })
# An unmounted partition's size as a screen reader reads it.
part-access-size = { $total }

## Pane meters and graphs
meter-cpu-meter = CPU Usage
graph-cpu-history = CPU Usage History
meter-mem-meter = Memory
graph-mem-history = Memory Usage History
graph-disk-active-history = Active Time
graph-disk-read-history = Read
graph-disk-write-history = Write
graph-net-down-history = Receive
graph-net-up-history = Send
meter-gpu-meter = GPU Usage
graph-gpu-history = GPU Usage History
meter-vram-meter = Memory
graph-vram-history = Video Memory History

## Pane groups
group-totals = Totals
group-processor = Processor
group-cpu-power = Power and Policy
group-cache = Cache
group-physical = Physical Memory
group-swap = Swap
group-modules = Modules
group-activity = Activity
group-disk-totals = Since Startup
group-disk-info = Disk
group-partitions = Partitions
group-throughput = Throughput
group-net-totals = Since Connected
group-net-adapter = Adapter
group-gpu = GPU
group-vram = Video Memory
group-gpu-device = Device

## Services page
col-svc-name = Name
col-svc-description = Description
col-svc-startup = Startup
col-svc-group = Group
svc-running = Running
svc-finished = Finished
svc-starting = Starting
svc-stopping = Stopping
svc-stopped = Stopped
svc-failed = Failed
startup-automatic = Automatic
startup-manual = Manual
startup-disabled = Disabled
startup-on-demand = On demand
group-user = User
group-system = System
system-services = Show s&ystem services
svc-filter = F&ilter:
svc-failed-only = Show only f&ailed
start = &Start
stop = S&top
restart = &Restart

## Service menu
menu-start = &Start
menu-stop = S&top
menu-restart = &Restart
menu-start-at-login = Start at &Login
menu-open-log = Open Lo&g

## Stop box and failures
stop-text =
    Stopping { $name } also stops the services that need it, and programs that use it may stop working.

    Are you sure you want to stop this service?
start-failed =
    { $name } could not be started.

    { $why }
stop-failed =
    { $name } could not be stopped.

    { $why }
restart-failed =
    { $name } could not be restarted.

    { $why }
enable-failed =
    { $name } could not be set to start at login.

    { $why }
disable-failed =
    { $name } could not be kept from starting at login.

    { $why }
disable-unchanged =
    { $name } could not be kept from starting at login.

    It starts at login for every user of this computer, by a setting outside your own, so it can't be turned off here.
enable-unchanged =
    { $name } could not be set to start at login.

    systemd made no change for it.
job-not-sent = It is not a service Task Manager can change.

## Service log
log-title = { $name } - Log
log-refresh = &Refresh
log-close = Close
log-reading = Reading the journal...
log-none = The journal holds no lines for this service that you may read.
log-not-a-service = The journal could not be read: it is not a service's name.
log-not-started = The journal could not be read: journalctl did not start.
log-too-long = The journal could not be read: journalctl took too long and was stopped.
log-exited = The journal could not be read: journalctl ended with code { $code }.
log-killed = The journal could not be read: journalctl was stopped by a signal.
log-unwatched = The journal could not be read: journalctl's end could not be waited for, so it was stopped.

## Users page
tab-users = Users
col-user-login = User
col-user-full-name = Full Name
col-session-id = ID
col-session-client = Session
user-status =
    { $status ->
        [active] Active
        [locked] Locked
       *[disconnected] Disconnected
    }
# Where a session is used from: the computer's own screen (on virtual terminal $vt), or a remote client at $host.
user-session =
    { $kind ->
        [vt] Console (VT { $vt })
        [rdp] Remote Desktop
        [rdp-from] Remote Desktop from { $host }
        [remote] Remote
        [remote-from] Remote from { $host }
       *[console] Console
    }
users-disconnect = &Disconnect
users-log-off = &Log Off
log-off-own-text =
    Your programs are asked to close first, so you can save your work.

    Are you sure you want to log off?
# $whose is "mine" for another session of the user running Task Manager (session $session, over ssh for one), "theirs" for another user's.
log-off-text =
    { $whose ->
        [mine]
            Logging off your session { $session } ends its programs, and anything you have not saved in them is lost.

            Are you sure you want to log off this session?
       *[theirs]
            Logging off { $user } ends their programs, and anything they have not saved is lost.

            Are you sure you want to log off this user?
    }
log-off-failed =
    { $user } could not be logged off.

    { $why }
disconnect-failed =
    { $user } could not be disconnected.

    { $why }
# Why the session Task Manager runs in was not logged off ($verb "log-off") or disconnected.
own-session-refused =
    { $verb ->
        [log-off] The desktop is locked.
       *[disconnect] The desktop is locked, or there is no login screen to go to.
    }

## Networking page
tab-networking = Networking
col-net-process = Process
col-net-protocol = Protocol
col-net-local = Local Address
col-net-remote = Remote Address
col-net-remote-host = Remote Host
col-net-state = State
col-net-sent-rate = Sent/s
col-net-received-rate = Received/s
col-net-sent = Sent
col-net-received = Received
col-net-rtt = Round Trip
col-net-retransmits = Retransmits
col-net-send-queue = Send Queue
col-net-receive-queue = Receive Queue
# A connection's smoothed round-trip time.
net-rtt = { NUMBER($ms, minimumFractionDigits: 1, maximumFractionDigits: 1) } ms
net-unknown-process = Unknown
# The group heading of closed connections (TIME_WAIT) no process holds any more.
net-no-process = No process
net-group = { $name } (PID { NUMBER($pid, useGrouping: "false") })
net-protocol = { $protocol ->
        [tcp] TCP
       *[udp] UDP
    }
net-state = { $state ->
        [established] Established
        [syn-sent] Connecting
        [syn-received] Accepting
        [fin-wait] Closing
        [time-wait] Time wait
        [closed] Closed
        [close-wait] Close wait
        [last-ack] Last ack
        [listening] Listening
        [closing] Closing
       *[other] Other
    }
net-hide-listening = Hide &listening
net-hide-loopback = Hide loop&back
net-group-by-process = &Group by process
