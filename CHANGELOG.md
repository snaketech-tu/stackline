# Changelog

Release notes for each version. The section of a version becomes the text of
its GitHub release, and Stackline shows it in the update dialog.

## Unreleased

### Fixed
- The update manifest of a release always lists every platform. 0.9.0's first manifest lacked Windows and Linux, so the desktop app on those systems could not update until it was replaced
- The window no longer scrolls past the app into an empty area below the status bar. Hidden table header labels on long pages made the page taller than the window

## 0.9.0

### Security
- **SSH connections on Windows no longer open a port.** Each request to the server's Docker runs `docker system dial-stdio` over your `ssh` and talks to it through ssh's input and output, so no other program on the computer can reach the server's Docker. A server without the Docker CLI still gets a local port, and the connection says so
- **ssh ends with Stackline.** On Windows every `ssh` Stackline starts belongs to a job that the system ends with Stackline, also after a crash or a kill from the Task Manager
- **Other pages cannot use your session.** Requests that change something must come from Stackline's own page. Before, a page served from another port of your computer could clear the stored logs. Saving a log export is now a request that only the page can send
- **Connection settings cannot run commands.** Hosts, jump hosts, key files and socket paths are checked by the part of Stackline that starts `ssh`, so a hand-edited settings file gets the same checks as the form. Every hop of a jump list is checked, socket paths may only contain path characters, and the target always follows `--`. A local `tcp://` address of another machine now shows a warning that plain TCP is unencrypted
- Every page and API answer carries a Content-Security-Policy and may not be shown in a frame
- Updates signed before the running version was built are refused, so an older release cannot be offered as an update
- Updated `serde_json`, `url`, `cookie` and the desktop updater (and with it `zip`) past known advisories

### Changed
- **The log stream starts higher.** Search, levels, Live and Download share one bar, the volume chart is smaller and can be hidden (it starts hidden on a phone), log rows are denser, and error groups sit beside the stream from 1100px
- **A connection that cannot be reached says why and what to try**, with buttons to retry, switch to a working connection or check the settings, instead of an empty page and a raw error. The Connections page shows the state of every connection, not only the active one
- **Lists start with the cursor on the first row**, so Enter and the action keys work at once
- **Single-key shortcuts can be switched off** in Preferences, for speech input or when they get in the way. Ctrl K, the arrow keys and Esc keep working
- Light mode text and status colours meet the WCAG AA contrast ratio, and buttons are at least 32px (44px on touch screens)
- One type scale and spacing scale across the app

### Fixed
- The services list and the inspector beside it no longer scroll sideways: long images and ports are cut with the whole value on hover, and the inspector's image and service ID have a copy button
- On a phone the log timestamp no longer runs into the level

### Internal
- Connections are made by providers (`local`, `ssh`) behind one typed interface in the server and one registry in the UI, so another way to reach Docker can be added in one place. Saved connections are unchanged
- CI builds the desktop app on Windows and macOS, runs smoke tests of the built app on Windows, unit tests for the UI logic, and `cargo audit` and `npm audit`
- Error hints such as "Is Docker running?" now also appear when Windows describes the error in another language
- Settings refuse a log store larger than 1 TB
- A development build on Windows is recognised as one and does not offer to update itself

## 0.8.0

A calmer interface: the same pages and the same colors, with less decoration in the way of your logs.

### Changed
- **Labels read like text.** Sidebar groups, table headers, inspector sections and menu headings are in sentence case instead of small spaced capitals, and headings use lighter weights
- **Overview stat cards show their numbers.** The rings and the small error curve are gone: they repeated the figure beside them and the chart below. In Needs attention, a colored dot marks how serious an item is
- **Less shine.** No glow behind the page, no frosted top bar, no colored shadows or gradients on buttons, meters and the error card. In dark mode panels are set apart by their surfaces and edges instead of shadows
- Even spacing and one corner size for buttons, inputs and filters; level filters and filter chips are no longer round pills

## 0.7.1

### Fixed
- **From and To times in the time range menu can be set again.** While the menu was open, every refresh of the page (every few seconds) put both fields, and the typed range, back to the range on screen, so a time being entered was wiped before it could be shown. The fields now keep what you type until you show the range or close the menu
- **From and To are plain text fields with a calendar button.** The browser's date fields split a time into small parts that are hard to type into (the year takes more than four digits, so the time never got focus). Type `2026-11-10 08:15`, `10.11. 8:15`, `yesterday 14:00` or `14:00`, or pick from the calendar; the line under each field says how it was read. Enter shows the range, the up and down arrows move a minute (with Shift an hour)

## 0.7.0

### Added
- **Query any time range on the Logs page.** Next to the range buttons, the clock button (or `t`) opens a menu where you can type a range (`90m`, `yesterday`, `14:00-15:30`, `since 8:00`, `9.11. 8:00 - 12:00`, `14:05 ± 5m`, `now-6h to now-2h`), pick a quick one (5m to 3d, today, yesterday, this week), set exact From and To times, or reuse a recent range. Ctrl K understands the same text and opens the Logs page on that range
- **Step through time.** The arrows beside the range (or `[` and `]`) show the range of the same length before or after; **Zoom out** (or `-`) doubles it. Reaching now turns it back into a range that follows the clock
- **Ranges that run until now**, such as `today` or `since 14:00`, keep following new lines like the presets do, Live included, and their link keeps the start

### Changed
- The Logs page names the range in words (`last 90 minutes`, `yesterday 22:00 – 02:00`) instead of bare clock times, and the download menu does the same

### Fixed
- **Pages open at the top.** Every page scrolls in the same area, so a page opened where the last one was scrolled to: Preferences, opened from the Logs page, started at its bottom. Each page, and each connection you switch to, now starts at the top

## 0.6.0

Stackline now works like Kubri: lists you can drive with the keyboard, an inspector beside the list, and a log workspace that keeps running while you look around. Read-only is now a switch per connection, and with it off Stackline can restart, stop, start and scale services.

### Security
- **SSH connections no longer open a port on this computer.** Stackline reached a server's Docker through a local TCP port that any program on the computer could also use, and a web page could try to. Whoever reaches that port controls the server's Docker. On macOS and Linux the connection now goes through a socket file in a folder only you can open, removed when Stackline stops. Windows still uses a local port for now

### Changed
- **New layout.** The sidebar groups the pages (Overview; Workloads: Stacks, Services, Tasks; Cluster: Nodes; Logs) and lists your pinned services, with a box that finds a page or service by name. The top bar has Back and Forward, the connection, a **stack picker** that narrows every list to one stack, **Search or run a command**, the theme and the read-only switch. A status bar at the bottom shows whether the connection is live and the keys of the page
- **Stacks, Services, Tasks and Nodes are lists of their own**, each with a filter (`/`), tabs (All, Needs attention, Pinned or Running), sortable columns and an action bar that names the row it acts on. Move with `j`/`k` or the arrow keys; **Enter opens what is inside**: a stack's services, a service's tasks, a node's tasks. Back returns to the list as you left it, filter and cursor included. Filter and tab are kept after a restart
- **The service panel is now an inspector docked beside the list.** Click a row or press `d`. Moving the cursor takes the inspector along. Its tabs are Overview (with the likely problem of a failing service), Events (deploys, stops and crashes), Config (command, health check, networks, mounts, environment, labels), Logs and Errors. The expand button lets it use the whole page. Nodes get an inspector too
- **The Tasks page** (Containers on a host without swarm) lists every task with its node, state, exit code, failed attempts, CPU, memory and Docker's message
- **A connection that reaches another server no longer deletes its logs by itself.** When the server behind a connection changes (its address was edited, an SSH alias points elsewhere, the swarm was set up again), Stackline stops collecting and asks: keep the old logs, or delete them. Before, they were deleted without asking
- **At the size limit, a busy server no longer pushes out the logs of a quiet one.** Each connection gets an equal share of the space, and only connections above their share lose their oldest lines

### Added
- **Read-only is a switch per connection.** Every connection starts read-only, as before: only reads reach Docker. Click **Read-only** in the top bar (or run "Allow changes" from the palette) and confirm to allow changes there; the badge turns amber and says **Changes allowed**. Click it again to lock the connection. The server checks this on every change, and `stackline serve --read-only` (or `STACKLINE_READ_ONLY=1`) keeps every connection locked. Changing a connection's host or kind locks it again, and the switch holds only for the server it was switched on: when the connection reaches another server, changes are refused until you allow them there
- **Restart, stop, start and scale.** With changes allowed, the Services and Containers lists and the inspector offer them: `r` restarts a service (on swarm, like `docker service update --force`), `x` stops and `u` starts its containers (Compose and lone containers, also one container from the Containers list), `c` scales a replicated swarm service. Each one asks first and shows the `docker` command it amounts to, and only that command runs: if the service changed in between (a container was replaced), Stackline refuses and asks again. Nothing is ever created or removed. Every change is marked on the time graphs and listed in the service's events, with how it went
- **Log workspace.** Press `l` on a service, stack, task or node (or **Tail below** in the inspector) to follow its lines in a tab at the bottom of the window. The tabs keep following while you use the rest of the app, can be resized, shrunk with `w`, and are remembered per connection
- **Keys everywhere.** `:` or Ctrl K opens the command palette, which also runs commands (narrow the lists to a stack, close the workspace, show the keys). `?` lists every key. `g` then a letter goes to a page (`g s` Services, `g t` Tasks, `g k` Stacks, `g l` Logs…); Alt ← and Alt → go back and forward

### Fixed
- **"Clear stored logs" during a read could leave part of that read behind**, and those lines then kept the cleared range from filling again
- **A replica read for the first time held up all the others.** Reading hours of a busy replica can take minutes; other replicas and container events now go on being read meanwhile
- **Deploys could go missing from the Overview** when a service crashed thousands of times after them
- **`--host 0.0.0.0` answered nobody.** Other machines were turned away because they address Stackline by an IP address it did not know. Any IP address of the machine now works; names are still refused, which keeps DNS rebinding out. Stackline also warns that the link travels unencrypted
- **A settings file that could not be read kept Stackline from starting.** It is now set aside as `config.broken.json`, Stackline starts with the default settings and says so
- **A log line could run as a formula** when a CSV download was opened in a spreadsheet app. Cells that start with `=`, `+`, `-` or `@` now start with `'`
- **A Docker that accepted a request and then never answered stopped log collection for good.** Requests now give up after 30 seconds without an answer and are tried again on the next poll

## 0.5.1

Logs no longer end without warning: the stream pages through every stored line, and long lines are stored whole.

### Fixed
- **The stream stopped at 5,000 lines with no way on.** "Show more" raised a single limit up to 5,000 lines and then disappeared, so the stream just ended. Now the stream loads older lines page by page as you scroll to its end (or with **Show 500 older lines**), each page starting exactly after the last line shown, up to 20,000 lines. Past that it says so and points to the time graph and the download
- **"Show more" missing although more lines existed.** The button compared the line counts of the time graph with the lines shown. Whether more lines exist is now asked of the lines themselves, so the button is there whenever older lines are
- **The end of the stream says why it ends**: more to load, the most the stream shows, the start of the picked range, or the oldest stored line, with how long Stackline keeps logs
- **Lines longer than 16 KB came back with timestamps in their middle.** Docker stores such a line as several 16 KB records and puts a timestamp in front of each. Stackline now joins them, so a big JSON body or SQL statement is one whole line again
- **A read cut off by its time limit stored its last line cut off**, and that line was never read again. Now an unfinished line is left for the next poll, which reads it whole
- **A read that broke off could store lines twice, or lose the entry it was building.** The stored position now stops before an entry that is not finished, so after a failed read or a restart its lines are read again
- **The newest lines were missing when the host's clock runs ahead.** A range that ends now also shows lines stamped a little later, by a host whose clock is ahead of this computer's
- **A collapsed row cut at 400 characters looked complete.** It now ends with "…" and says how many characters are left; click it to read the whole line. The "+N chars" and "N lines" badges of a long line used to be pushed off the row; they now always show
- **The logs tab of a service panel showed only the last 24 hours**, without saying so. It now pages through every stored line of the service too

## 0.5.0

swarmdash is now Stackline. New: a debug report per service, a warning when a service goes quiet, Podman hosts, more log formats, and deploys on the time graphs with the errors that started after them.

### Added
- **Debug report.** A service's panel has a **Debug report** button that copies a Markdown report for a ticket or a chat: image and configuration, replicas, log counts of the last 24 hours, the most frequent errors with a sample, stops and crashes, and the lines printed just before the last crash. Environment values are left out, since they often hold secrets
- **Went quiet.** The Overview says when a running service that logged in most minutes of the last two hours has printed nothing for 10 minutes. A process that hangs often looks exactly like that
- **Podman.** Stackline reads Podman hosts like Docker ones, locally or over SSH, with or without root. The connection form offers the Podman socket paths, and **This computer** finds Podman's socket when there is no Docker
- **More log formats.** Go and Rust panics with their goroutines or backtrace are one entry, PHP errors with their stack trace and Ruby exceptions with their `from` lines too. The levels of Redis, MongoDB (old text and the JSON logs of 4.4 and later), Traefik's console logs, PHP-FPM and Rails loggers are recognised, Traefik's JSON access logs read as `POST /api/cart 502 3ms (router)`, and an access log line with a 5xx status (nginx, Apache, Traefik, Caddy) counts as an error
- **Deploys on the time graphs.** Stackline notices when a service is deployed (a new swarm service update, or new containers of a Compose service) and says what changed: the image, replicas, ports, mounts, limits, or which environment variables changed (never their values). Deploys are marked on the time graphs, listed with stops and crashes in the service panel with the lines logged right after, and part of the debug report
- **New since deploy.** Errors that only started after a deploy are marked as such in Logs and in the service panel, and the Overview lists them with the deploy that likely caused them. This needs at least 30 minutes of stored logs before the deploy, so errors that were simply never seen before are not blamed on it
- **Collect every connection from the start.** Stackline now connects to all saved connections when it starts and collects their logs, so they are stored when something breaks on a host you did not have open. Switch it off in Preferences to collect only the connections you open

### Changed
- **swarmdash is now called Stackline.** Another project already uses the name swarmdash, and the app is about more than swarms. Updating keeps your connections, pins, settings and stored logs: Stackline moves the swarmdash folders over the first time it starts. The single binary is now called `stackline`, its environment variables start with `STACKLINE_` (the `SWARMDASH_` ones still work), and on Windows the installer removes the old swarmdash entry from the app list

## 0.4.1

Lighter defaults for new installs: 2 days of logs in at most 1 GB, and a first read of 6 hours, so big stacks start fast and use less disk.

### Changed
- New installs keep logs for 2 days, in at most 1 GB, instead of 7 days and 5 GB. Debugging is mostly about the last hours, and a week of every service of a big stack costs a lot of disk and a long first read. Existing installs keep their settings. Preferences now also offer 1 and 2 days and 512 MB.
- A replica swarmdash sees for the first time is read 6 hours back, not the whole retention, so opening a big stack no longer starts with a long read. Lines from then on are kept for the full retention, and "Clear stored logs" still reads the whole retention again.

## 0.4.0

See when and why containers crashed: crashes and restarts on the time graphs with the log lines just before, links to any Logs view, and many small debugging fixes.

### Added
- **Crashes and restarts on the time graphs.** swarmdash reads when containers start, stop, crash, run out of memory or fail their health check from Docker's events, and keeps them with the logs. The graphs on the Overview, the Logs page and a service's panel mark them with a line, and pointing at a bar lists what happened
- The Overview says when a service crashed in the last hour, and how often. **Lines before** opens what that replica printed in the 2 minutes before it stopped, which is usually where the reason is
- A service's panel lists its stops and crashes of the last 24 hours, each with **Lines before**. A container stopped with `docker stop` or by an update counts as stopped, not crashed
- On swarms, failed tasks on other nodes are taken from the swarm's task history
- Graphs of less than 10 minutes show seconds on the time axis
- **Links to a Logs view.** The address of the Logs page now holds its filters: connection, time range, sources, levels, search and error group. Reload it, bookmark it or open it in another tab and you get the same view
- **Copy link** on the Logs page copies that address with the time range fixed, so it shows the same lines tomorrow. Paste it into a browser, or into Ctrl K in the desktop app or someone else's swarmdash with a connection of the same name

### Fixed
- The top bar is see-through with a blur again in Chrome, Edge and the Windows desktop app. The CSS build kept only the Safari spelling of the blur
- An error group whose message is too long for its title now ends in "…" instead of stopping in the middle of a word. The full message is in the sample below it, as before
- A search typed on the Logs page is no longer lost when you switch to another page within a quarter of a second
- The clock button on a log line ("30 s around it") now shows what that container printed before and after, instead of every service of the host
- When a container stops, its last lines are read at once instead of up to a minute later. They usually say why it stopped
- Clicking an error alert shows the errors of the alert's own window (5, 10 or 15 minutes) from every service, instead of always the last 15 minutes of the services picked on the Logs page
- An alert names the service its most frequent error really came from
- "Services healthy" on the Overview counts a service whose health check fails as not healthy, like the Stacks page does
- The most frequent error named under "errors in the last hour" says which time range it is from
- Deleting a connection also forgets which of its services were collected, so a new connection with the same name starts collecting everything
- Log lines with a level such as `[Error]` or `[Warning]` in mixed case lose the level in the stream, like `[ERROR]` already did
- A browser tab no longer asks for alerts every 15 seconds while alerts are switched off

### Tests
- UI tests click through swarmdash in a browser against the demo Compose project on every pull request. They cover error messages cut off, menus drawn under cards, the store size not updating, clearing the store, and filters kept between pages, and fail if swarmdash sends Docker anything but a read
- A store test has a noisy service write several times the size limit and checks that the file on disk stays under it
- Tests for the HTTP API (sign-in, the address check, settings checks, deleting a connection) and for the log collector against a stand-in Docker (first read, newest lines only, a burst bigger than one read, reading again after a clear)

## 0.3.2

The local store shrinks again when lines are deleted, a smoother log stream, and stacks no longer show as failing because of services you stopped.

### Smoother log stream
- Log rows are much lighter: the hover buttons are only drawn for rows you point at, which cuts the page from about 91,000 to 33,000 elements at 5,000 lines. **Show more** is about twice as fast, and scrolling through 1,300 lines stays at full frame rate
- A very long single line is cut short in the collapsed row (the full text shows when you open it), and an open entry with hundreds of lines shows the first 200 with a **Show all** button
- The Logs tab of a service starts with 300 lines, like the Logs page, and says how many more **Show more** adds

### Fixed
- After **Clear stored logs**, swarmdash now loads the logs Docker still has again, for the whole retention. Before, it only collected lines written after the clear, so longer ranges such as 3h or 24h stayed empty in the graph and the stream
- Deleted log lines now give their space back to the disk. Before, the store file kept its size after deleting a service's lines, after clearing all stored logs and when old lines expired, so the size in Preferences never went down. A store that grew this way shrinks on its own within a minute of starting 0.3.2
- The size of the local store in Preferences now updates while the page is open
- A container stopped with `docker stop` or `docker compose stop`, or created but never started, counts as stopped instead of failing, so its stack no longer shows as failing. A container that crashed still does
- A container killed for running out of memory still counts as failing and says so, although it ends with the same exit code (137) as one that was stopped
- A stack with an unhealthy container shows as degraded on the Overview too, as it already did on the Stacks page, and the service shows "unhealthy"

### Smaller changes
- Stacks show how many of their services are stopped next to their status, on the Overview and the Stacks page
- CPU usage shows on the first refresh instead of the second
- If removing old lines fails (for example because the disk is full), the error is logged and Preferences warns that the store can grow past its limit

## 0.3.1

Much less work for your server, a faster Logs page and faster log deletion.

### Lighter on the server
- Reading new log lines no longer makes Docker read each container's whole log file on every poll. On a container with a 330 MB log one poll cost the server about 5 seconds of CPU, every 3 seconds; now it reads only the end of the file
- CPU and memory per container take about 10 ms to read instead of a full second each

### Faster Logs page
- The time graph and level counts come from per-minute totals instead of reading every line: on a store with 3 million lines a 7-day view takes about 0.2 s instead of 0.7 s
- Picking a service or stack is fast even when the service logs rarely (a quiet service over 7 days: 0.07 s instead of 1.5 s), which also speeds up the Logs tab of the service panel
- Searches, downloads and the views no longer wait for each other or for new lines being stored: a large download used to hold up everything else for as long as it ran
- Downloads are written out while they are read, instead of being built in memory first
- In Live mode with thousands of lines shown, refreshing no longer freezes the page for a moment, and the page uses less memory

### Faster log deletion
- **Clear stored logs** empties the store at once instead of removing the lines one by one
- Deleting the stored lines of one service runs in the background, so the app stays usable, and Preferences shows "Deleting…" until it is done
- Deleting one service no longer reads the whole store again for every batch of lines, which made large deletes much slower than they had to be
- When a connection reaches another host, its old lines are cleared the same faster way

### Fixed
- Lines of a stack trace written within the same microsecond could be dropped
- A service that keeps printing indented lines could grow a single log entry without end

### Good to know
- The first start after the update builds one more index in the background, which can take a minute on a large store; the views work meanwhile. CPU usage shows up after the second refresh

## 0.3.0

More room for logs, more about each service, alerts, and a store that keeps to its size limit.

### Logs
- The log stream now uses the full width, with the error groups above it. A layout button puts them back beside the stream, and the groups can be hidden
- The expand button (or `f`) fills the window with the stream; Esc goes back
- **Show more** loads older lines, up to 5,000

### Service details
- The details panel opens wide and can fill the window
- New sections: command and entrypoint, restart policy and restarts, limits and reservations, health check with its latest results, networks, mounts, environment variables, labels, and swarm update, placement, secrets and configs
- Values of environment variables that look like secrets (passwords, tokens, keys) are never shown, and passwords inside URLs are masked
- The Logs tab has its own search and shows up to 5,000 lines

### One host at a time
- Stored logs are tied to the host or swarm a connection reaches. If a connection is pointed at another host, its old lines are deleted instead of showing up next to the new ones
- Views start fresh when you switch connections, and the overview names the host its errors come from

### Faster
- The Logs page reads its time graph, level counts and error groups in one pass over two new indexes: on a store with 1.5 million lines a 7-day view takes about 0.4 s instead of 2 s
- Deleting old lines no longer blocks the app while it runs, and repeated error patterns are no longer rewritten on every new line
- The service panel stops refetching on every refresh, big log pages refresh every 15 s, and hidden tabs stop polling
- The first start after the update builds the new indexes once, which can take a moment on a large store

### Fixed
- The connection menu and other dropdowns are no longer drawn under the overview cards
- The Errors tab of a service shows long messages in full at a readable size, and large counts are no longer cut off

### Disk space and log collection
- The store size limit is enforced: swarmdash checks it every minute instead of every hour, deletes the oldest lines down to about 90% of the limit, and gives the space back to the disk. Before, deleted lines left the file at its largest size
- Stores made by earlier versions are rebuilt once on the first start, so they can shrink. On a large store this takes a while and needs free disk space about the size of the store
- The cleanup works in small steps, so searches and new lines are not held up while it runs
- Choose whose logs are collected: **Collect** switches per service and per stack on the Stacks page, and **Only chosen** to collect nothing but the services you switch on. A service switched on again starts from that moment
- Preferences → Local store shows the space each service takes, with a switch to stop collecting it and a button to delete its lines
- The service panel says when its logs are not collected

### Filters stay put
- The services picked on the Logs page are kept per connection when you move around the app and after a restart. Opening the Logs page from the overview no longer clears them
- The Stacks page keeps its filter and search text

### Alerts
- Optional notification when a connection logs too many errors: pick 5, 10 or 15 minutes and a threshold under Preferences
- One notification per crossing; the overview shows a banner while the rate stays high
- Native notifications in the desktop app, browser notifications in `swarmdash serve`

## 0.2.1

- Apply the Stackline identity to the app header, browser favicon, and desktop icons.
- Add a vector logo with light and dark variants to the README.
- Include editable logo masters and a script for regenerating the branding assets.

## 0.2.0

Fewer clicks everywhere.

### Everywhere
- **Ctrl K** (or ⌘ K) jumps to any service, stack, error group, page or connection; Shift Enter opens its logs
- Switch connections from the top bar; the theme button cycles System, Light and Dark
- Keyboard: `g` then `o` `s` `l` `c` `p` to change page, `/` to search logs, `j` `k` to move through lines, `c` to copy one
- The Nodes page is hidden while you are connected to a single node

### Overview
- The tiles open what they count, and "Needs attention" says why: the newest log line of a failing service, how many tasks failed before, and error groups that are new in the last 15 minutes
- Logs and Details buttons right on each item

### Stacks and services
- One table for all stacks with the columns lined up, and All, Problems and Pinned filters
- Hover a row for its logs or errors; every stack has a Stack logs button

### Service details
- Overview, Logs and Errors tabs, so you no longer leave the details to read logs
- A failing service shows its newest line, exit code and earlier failures at the top
- Logs of a single replica from the tasks table; step to the previous or next service with `[` and `]`

### Logs
- Click a level to see only that level, Shift click to add one
- One Sources picker for stacks and services, with pinned services on top
- Click an error group to filter the stream to it, with chips to undo each filter
- Hover a line to filter by its service, see the 30 seconds around it, or copy it
- The time range starts as Auto: everything stored, or the last 3 hours on a fresh install
- Download is one click, with the format and "everything" options in its menu

### Connections and settings
- Connections are one list: click to open, edit inline, test and see each step
- Adding a connection takes a name and `user@host`; port, key, jump host and socket are under Advanced
- Settings are one row each with a switch or menu on the right, saved as you change them
- Fixed the oversized checkboxes in settings and stack traces that ran out of their box

## 0.1.0

First release.

### Dashboard
- Overview with host or node health, services, running tasks or containers and errors of the last hour
- Docker Swarm (single and multi node) and plain Docker with Compose projects
- Stacks and services with replicas, image, ports, CPU, memory and errors per service
- **Pin your favorite services** with the star; they stay on top of the lists and on the overview
- Details for every service and node, including why a task or container stopped

### Logs
- Logs are read per replica, so multi-line stack traces never get mixed between replicas
- Multi-line entries from Java, .NET, Python, Node.js, PostgreSQL and MariaDB are joined
- JSON logs (ECS, Logstash, Serilog, pino, zap and similar) are read field by field
- Similar errors are grouped, with a count, sparkline and the full trace
- Time graph by level with exceptions on top; drag across it to zoom
- Search with free text or `service:` `stack:` `level:` `node:` `replica:`
- Live tail, collapse repeats, and download as `.log`, `.jsonl` or `.csv`
- Kept on your computer for 7 days (configurable), so the server is only asked for new lines

### Connections
- This computer, or any server over SSH using your own keys, agent and `~/.ssh/config`
- Strictly read-only: only GET requests ever reach the Docker API

### App
- Desktop app for Windows, macOS and Linux, or `swarmdash serve` to use it in the browser
- Checks for a new version on startup, shows what changed, and installs it with one click after verifying its signature
- Light and dark theme, following the system by default
