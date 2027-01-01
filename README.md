# rxmltv

**English** · [Čeština](README.cs.md) · [Slovenčina](README.sk.md)

Generates an [XMLTV](https://wiki.xmltv.org/) programme guide (EPG) for Czech and Slovak TV channels, for use with
Kodi, Jellyfin, TVHeadend, Plex and similar. Downloaded files are cached on disk, so repeated runs only fetch what
is new.

## Install

Download the archive for your system from the [Releases](../../releases) page and unpack it:

| System  | CPU | File |
|---------|-----|------|
| Linux (static, any distribution) | x86-64 | `rxmltv-<version>-linux-x64.tar.gz` |
| | ARM64 | `rxmltv-<version>-linux-arm64.tar.gz` |
| | ARMv7 (32-bit, hard-float) | `rxmltv-<version>-linux-armv7.tar.gz` |
| | RISC-V 64 | `rxmltv-<version>-linux-riscv64.tar.gz` |
| | MIPS little-endian (mipsel, 32-bit) | `rxmltv-<version>-linux-mipsel.tar.gz` |
| FreeBSD (built on 14, runs on 14.x and newer) | x86-64 | `rxmltv-<version>-freebsd-x64.tar.gz` |
| | ARM64 | `rxmltv-<version>-freebsd-arm64.tar.gz` |
| Windows | x86-64 | `rxmltv-<version>-win-x64.zip` |
| | ARM64 | `rxmltv-<version>-win-arm64.zip` |
| macOS | Apple Silicon | `rxmltv-<version>-macos-arm64.tar.gz` |
| | Intel | `rxmltv-<version>-macos-x64.tar.gz` |

**Debian, Ubuntu and relatives** (`.deb`) and **Fedora, RHEL, openSUSE and relatives** (`.rpm`) packages are
published for x86-64, ARM64, ARMv7 (Debian `armhf`, RPM `armv7hl`), RISC-V 64 and mipsel as well:

```sh
sudo dpkg -i rxmltv_<version>_amd64.deb          # or: sudo apt install ./rxmltv_<version>_amd64.deb
sudo rpm -i rxmltv-<version>-1.x86_64.rpm        # or: sudo dnf install ./rxmltv-<version>-1.x86_64.rpm
```

They install `rxmltv` into `/usr/bin` and the README (in English, Czech and Slovak) into `/usr/share/doc/rxmltv`. The binary is the same static
build as the tar.gz, so the packages have no dependencies; `curl` is only recommended (it is used for uploads).
Settings and the cache stay per user, in `~/.rxmltv`.

**OpenWrt routers and Enigma2 receivers** get `.ipk` packages (opkg), `rxmltv-<version>-openwrt-<architecture>.ipk` and
`rxmltv-<version>-enigma2-<architecture>.ipk`, for the common architectures: pick the one `opkg print-architecture` lists.
They bring a ready service (init script and settings, not started by installing). OpenWrt 25.12 and newer use `apk` instead of opkg:
for them there are `rxmltv-<version>-openwrt-<architecture>.apk` files (`apk add --allow-untrusted <file>`; the architecture is in
`/etc/apk/arch`). Big-endian MIPS is not built. Instructions are in [docs/SERVICE.md](docs/SERVICE.md), section 7.

The mipsel build is experimental: Rust has no prebuilt standard library for it, so it is built with nightly Rust and
`-Zbuild-std`. If that build breaks, a release simply comes without the mipsel files. It is a static soft-float
binary, which runs on every little-endian MIPS32r2 Linux system, with or without an FPU (including most OpenWrt
routers). On 32-bit systems the counters in the end-of-run summary are 32-bit; nothing else differs.

There is no RISC-V build for Windows, macOS or FreeBSD: Windows and macOS don't exist for RISC-V, and FreeBSD's
RISC-V Rust target has no CI route yet.

On macOS, a downloaded binary is quarantined by Gatekeeper. Clear that once after unpacking:
`xattr -d com.apple.quarantine rxmltv`.

`SHA256SUMS.txt` is published with every release. There is nothing else to install.

## Usage

```
rxmltv [options]
```

| Option | Meaning |
|--------|---------|
| `--days <n>` | Days to download, starting today (default 7) |
| `--output <file>` | Output file (default `xmltv.xml`). A name ending in `.gz` is written gzip-compressed. A missing folder is created (the terminal UI asks first); if a file has the folder's name, the error says so |
| `--cache-dir <dir>` | Cache folder (default `~/.rxmltv/cache`; a leading `~` is the home folder) |
| `--lang <en\|cs\|sk>` | Language of the interface (default: from `LC_ALL` / `LANG`, else English) |
| `--service` | Run as a service, without the terminal UI: update at the times in `update_times`, send Apprise notifications, share over HTTP if `service_serve` is on (see below and `docs/SERVICE.md`) |
| `--import <source>` | Merge another XMLTV file into the guide; repeat it for several (see "Importing other XMLTV files") |
| `--combine <list>` | Write channels that share one station as one channel (see "Combining channels"); repeat it for more |
| `--no-server` | Do not download from the server: the guide is made from the `--import` sources only |
| `--keep-days <n>` | Keep the programmes of the last `n` days (0 to 60) from the previous output file (default 0) |
| `--download-images <off\|logos\|all>` | Right after the update download the channel logos, or the logos and the programme pictures, into the cache (default `off`) |
| `--no-picture-cache` | Do not keep programme pictures on disk (logos are always kept) |
| `--picture-cache-days <n>` | Delete cached programme pictures older than `n` days at an update (default 7) |
| `--serve` | After the update, share the output file over HTTP until stopped with Ctrl+C (see below) |
| `--no-update` | With `--serve`: do not update first, just share the existing file |
| `--port <n>` | The port of the HTTP server (default 8080) |
| `--bind <address>` | The address the HTTP server listens on (default `0.0.0.0`) |
| `--no-slovak-genres` | Do not add Slovak names after the genres in the XMLTV file |
| `--no-english-genres` | Do not add English names after the Czech genres in the XMLTV file (see below) |
| `--compress-cache` | Store cache files gzip-compressed, and compress the existing ones, to save disk space |
| `--purge-cache` | Delete every cached file first (also the channel list), then update |
| `--clean-cache` | Delete cached files older than today, expired "no data" markers and leftover temp files |
| `--concurrency <n>` | Parallel downloads, 1 to 64 (default 4) |
| `--groups <a,b,c>` | Only these channel groups, by name or code, e.g. `"České,Slovenské"` or `cz,sk`. Default: all groups |
| `--channels <a,b,c>` | Pick individual channels by XMLTV id, e.g. `cz-ct1-2,sk-markiza-7` (see `--list-channels`). `id=newid` writes the channel under a different XMLTV id, e.g. `cz-ct1-2=ct1.cz`. Combined with `--groups`, you get both selections |
| `--channels-file <file>` | Same, one entry per line; lines starting with `#` are ignored, and after the id anything except `=newid` is ignored, so you can paste lines from `--list-channels` as they are. Can be repeated |
| `--list-channels` | Print every channel (XMLTV id and name) so you know what to put in `--channels`, then exit |
| `--strip-hd-tv` | Remove the separate words `HD` and `TV` from channel names and from the XMLTV ids built from them: `Nova HD` becomes `Nova`, `TV Barrandov` becomes `Barrandov`. Words that are part of a longer word (`HDTV`) are left alone. Ids given to `--channels` must then be the stripped ones, so use the same flag with `--list-channels` |
| `--list-groups` | Print the groups the server offers with channel counts, then exit |
| `--keep-title-numbers` | Keep `(3)`, `(2/6)` and roman season numbers in the title. Default: removed and written as `<episode-num>` |
| `--keep-empty-channels` | Also write channels that have no programmes |
| `--no-images` | Don't write programme poster `<icon>` elements |
| `--config <file>` | Read the settings from a file first (written by `--tui`); options on the command line override it, `--channels` adds to the file's channels. A leading `~` is the home folder (also in `--config=~/...`). `--tui` and `--service` read `~/.rxmltv/rxmltv.conf` by themselves when it exists; a plain run only reads a file it is told to |
| `--tui` | Open the terminal UI (see below) |
| `--post-command <cmd>` | Run a shell command after a successful update; `{file}` is the output file |
| `--upload` | Upload the output file after the update (server settings come from `--config` / `--tui`; needs `curl`) |
| `--refresh-channels` | Download the channel list again instead of using the cached `channels.xml`, which is otherwise kept forever (`--clean-cache` does not touch it). If the download fails, the run stops; the old copy is already removed, so run it again |
| `--retry-missing` | Ask the server again for items it had no data for (otherwise skipped for 12 hours) |
| `-h`, `--help` | Show help |

`--option=value` works as well as `--option value`.

### Examples

```sh
# See which groups exist
rxmltv --list-groups

# Czech and Slovak channels, 7 days, compressed
rxmltv --groups cz,sk --output /var/www/epg/guide.xml.gz

# Tomorrow's guide only, tidy the cache first
rxmltv --days 2 --clean-cache
```

Choose individual channels by their XMLTV id (the `id` used in the output; ignoring case):

```sh
rxmltv --list-channels                       # prints "cz-ct1-2  ČT1" and so on
rxmltv --channels cz-ct1-2,cz-nova-5,sk-markiza-7
rxmltv --groups sk --channels cz-nova-5      # all Slovak channels plus Nova
rxmltv --channels-file my-channels.txt
```

`my-channels.txt` (pasting lines from `--list-channels` works, the name after the id is ignored):

```
# one XMLTV id per line
cz-ct1-2
cz-nova-5     Nova
sk-markiza-7
# "= newid" writes the channel under your own id (e.g. to match an existing EPG mapping)
cz-prima-4 = prima.cz
```

The new id is written verbatim to the output (`<channel id="prima.cz">` and `<programme channel="prima.cz">`).
It also works for channels that come in through `--groups`. Two channels must not end up with the same id;
the program stops with an error if they do.

Run it once or twice a day. For example with cron:

```
30 4 * * * /usr/local/bin/rxmltv --groups cz,sk --clean-cache --output /var/www/epg/guide.xml.gz
```

> **Note:** the first run can be slow. Every programme has its own detail file, so a full download of all channels
> means tens of thousands of requests, and the cache starts empty. Later runs only fetch what is new and are much
> faster, as long as you keep the same `--cache-dir`. To speed up the first run, limit it with `--groups` or
> `--channels`, use fewer `--days`, or raise `--concurrency` a little (be considerate to the server). It is safe to
> interrupt with Ctrl+C and start again: files already downloaded are kept.

### Terminal UI

```sh
rxmltv --tui                    # settings are read from and saved to ~/.rxmltv/rxmltv.conf
rxmltv --tui --config my.conf   # use another settings file
```

**Where files go:** everything rxmltv creates for its own use lives in the hidden folder `~/.rxmltv` (on Windows
`%USERPROFILE%\.rxmltv`): `rxmltv.conf` (settings), `rxmltv.favorites`, `rxmltv.order` and the `cache/` folder.
The generated guide (`--output`, default `xmltv.xml`) is written where you say. An `rxmltv.conf` left in the current
folder by an earlier version is still used when `~/.rxmltv/rxmltv.conf` does not exist. The old default cache
`data/cache/` is no longer used; delete it if it is still there.

| **Guide**, list layout: logos, details and the picture | **Guide**, grid layout | **Settings** |
|---|---|---|
| ![The Guide tab in list layout, with channel logos and the picture of the programme](docs/screenshot-guide.jpg) | ![The Guide tab in grid layout: one column per channel, details and picture below](docs/screenshot-grid.jpg) | ![The Settings tab: the options as a menu in groups](docs/screenshot-settings.jpg) |

Seven tabs (`1`-`7` or F1-F7; `?` shows all keys; `q` quits):

- **Guide**: browses the generated XMLTV file (`--output`, plain or `.gz`). Channels (with their upper-case country
  code) on the left, one day's programmes on the right, details below. `Tab` changes pane, `←`/`→` change day,
  `n` jumps to now (the list is scrolled so that a couple of programmes before it and what is on next are visible),
  `p` jumps to primetime, `/` searches programme titles in every channel, `f` filters the channel list, `r` reloads.
  - **Grid layout** (`v` switches, or Settings > Guide layout): one column per channel like a newspaper listing, with
    the day's programmes (time and title) listed down each column and the details tab below. `←`/`→` pick the
    channel, `↑`/`↓` the programme (the columns scroll together, so the same time stays level across channels),
    `[`/`]` change day. Columns are at least 28 characters wide; as many as fit are shown.
  - **Timeline layout** (`v` cycles list, grid, timeline, or Settings > Guide layout): one row per channel, the time across, like a TV
    guide on a screen. Programmes are blocks as wide as they are long (a window of 3 hours, 2 on a narrow terminal, that follows the
    selected programme), a ruler above shows the time. `↑`/`↓` pick the channel, `←`/`→` the programme, `[`/`]` change day. The
    notification and favorite dots, the primetime highlight and what is on now work as in the grid. The web page and the GUI have
    the same three layouts.
  - The programme list has columns: `>` for what is on now, a **notification dot** (colour in Settings), the time,
    a **favorite dot**, the title. The
    **genre dots** sit at the right border: one dot for every genre rule (Settings > Genre dot colours) that
    matches the programme, so a crime series can show several. The `HDTV`, `NEW` and `RERUN` tags after the
    title, and the country code before channel names, can be switched off in Settings.
  - **Primetime** (Settings > Primetime, default 20:00): the programme that is on at that time is highlighted in
    yellow in the list and the grid (switch off with Settings > Highlight primetime), and `p` jumps to it.
  - `*` adds or removes the selected show as a favorite (matched by title, ignoring case and diacritics).
  - `b` adds or removes a notification for the selected show (see Notifications below).
  - `K` / `J` (or Shift+Up / Shift+Down) move the selected channel up or down in the channel list. The order is
    remembered in `rxmltv.order` next to the settings file (delete it to go back to the file's order).
- **Favorites**: the favorite shows (kept in `rxmltv.favorites`) with their upcoming airings from the loaded guide.
  `Enter` shows the next airing in the Guide, `a` adds a title by hand, `d` removes one.
- **Notifications**: the list of programmes that notify you, with their options (see below).
- **Update**: runs the update (then the command and the upload, if set) with a progress bar, file counters and log;
  `x` cancels. The guide reloads when it finishes.
- **Upload**: sends the output file to the server now, with a progress bar and log; `x` cancels.
- **Share**: starts and stops the HTTP server that shares the output file (see below).
- **Settings**: the updater's options as a menu: days, output file, cache folder, parallel downloads, flags,
  a picker for channel groups and one for individual channels (with optional own XMLTV ids, like
  `--channels id=newid`; `R` fetches the channel list again), the display options (tags, favorite colour,
  an editor for the genre dot colours: keyword and colour, first match wins, and it lists the genres found in your
  guide), the command to run after an update, and the upload settings. `s` saves the settings. The panel below
  shows the same settings as a command line and as `rxmltv --config <file>`.

Run an update from cron with the saved settings, no terminal UI needed:

```
30 4 * * * /usr/local/bin/rxmltv --config /etc/rxmltv.conf
```

#### Sharing the guide over HTTP

rxmltv can serve the generated file itself, so a media server, a TV box or another computer can fetch it from a URL:

```sh
rxmltv --serve                      # update, then share http://<this computer>:8080/xmltv.xml
rxmltv --serve --no-update --port 9000   # just share the existing file, on port 9000
rxmltv --serve --bind 127.0.0.1     # only this computer may connect
```

It prints the addresses to use and logs each request; Ctrl+C stops it. In the terminal UI, Settings > Share over HTTP
(`tui_serve = true` in the settings file) shares the file while the UI is open; the **Share** tab (`6`) shows the
addresses, a request log, and `s` starts or stops it. A changed port or address restarts it at once.

- The server answers `GET` and `HEAD` for exactly one file, named after the output file (`/xmltv.xml`, `/epg.xml.gz`),
  and, at `/`, the web UI (below; with `--no-web-ui` a small index page instead). It cannot be asked for any other file. A `.gz`
  output is served as `application/gzip`.
- It understands `If-None-Match` and `If-Modified-Since`, so a client that polls only downloads a guide that changed.
  The file is read for every request, so an update that finishes while the server runs is shared at once.
- **No TLS.** The server speaks plain http. A **password** can be set (below), but it is sent unencrypted, so keep the
  server on a trusted network, or use `--bind 127.0.0.1` behind a reverse proxy (nginx, Caddy) for https. Without a password
  anyone who can reach the port can read the guide. Ports below 1024 usually need extra rights.
- `--serve` is deliberately not a settings-file option, so a `--config` file can never turn a cron job into a server
  that does not end. For a permanent service use a systemd unit, for example
  `ExecStart=/usr/bin/rxmltv --config /etc/rxmltv.conf --serve --no-update`, and update with cron or a timer.

#### Web UI

The server also serves a **web UI**, a guide browser for the PC and for the phone: open `http://<this computer>:8080/`.
It reads the same XMLTV file and the same favorites as the terminal UI.

- **Guide**: the channels (with logos, and a filter), a bar of days, the programmes of the day (what is on now is
  highlighted and scrolled to) and the details with the programme picture and the credits. On a PC the three panes are side by
  side; on a phone one pane is shown at a time, with a back button and the tabs at the bottom.
- **Now**: what is on now and next on the channels you starred (the star in the channel list; kept in the browser).
  **Favorites**: your favorite shows with their next airings. **Search**: by title.
- The pictures come through the server (so servers with old TLS work, and only addresses that are in the guide can be asked
  for) and are cached like in the terminal UI. The page follows the language setting (English, Czech, Slovak) and the
  light or dark mode of the device.
- **Login.** Settings > Web UI: user name and password (`web_user`, `web_password`; `--web-user`; the password may also
  come from `RXMLTV_WEB_PASSWORD`). With a password **everything** the server serves asks for it (HTTP Basic: the browser asks;
  a player can use `http://user:password@host:8080/xmltv.xml`), and favorites can be changed from the web UI. Without a
  password the web UI is read-only. The password is saved as plain text in the settings file (mode 600) and is sent
  unencrypted over http.
- **Notifications in the browser.** Open a programme and tap **Notify me**: once or every time, on this channel or on all, and, when
  it has already started, for the next airing only or all upcoming ones (the same choices as the `b` key in the terminal UI, the
  same notification list). The **Notifications** tab lists them (delete, minutes before, scope, notify again) and has the alert
  settings. While the page is open (also in a background tab) an **alert** appears in the page when a programme is about to
  start, with an optional sound, and as a **system notification** where the browser allows it: that needs **https** (or
  `http://localhost`), so put the server behind an https proxy (nginx, Caddy); on plain http only the in-page alerts work. For
  alerts while the browser is closed use Apprise (see Notifications). Changing notifications needs the web password;
  alerts are shown without one.
- **Everything the terminal UI does.** The web UI has the same tabs. **Guide**: list and grid layout, the quality/NEW/RERUN tags,
  country codes, genre dots, the primetime highlight and jump, and moving channels in the saved order. **Update**: start it, watch
  the progress and the log, cancel. **Upload**: start, progress, log. **Share**: the addresses. **Settings**: every setting of the terminal
  UI in the same groups, with the same help texts; the lists (individual channels, import sources, genre colours) are edited one
  entry per line, and an import source can be tested and its channels chosen. Settings are checked the way the settings file is
  and saved to it, all or none.
- **These need the web password**: Update, Upload, Share, Settings, and changing favorites, notifications or the channel order. Without a
  password the web UI is read-only and those tabs are hidden. A change takes effect for updates and uploads at once, and for the server itself
  (port, address, login, web UI, output file) when rxmltv is started again; the terminal UI reads the settings file again when it changes.
  A request that changes something has to come from the web UI itself (a header only that page sends, and the same origin), so another web
  page cannot make your browser change settings. Remember that `post_command` runs a shell command at every update: give the password only to
  people you trust.
- **The XMLTV file without a login.** With a password set, players and apps that cannot log in cannot fetch the guide. `--public-file`
  (`public_file = true`, Settings > XMLTV file without login) serves the file itself, and only it, without the login on the same port;
  the web UI, the API and everything else still ask for it.
- `--no-web-ui` (Settings > Web UI) shares only the file. The web UI is part of `--service` too (`service_serve`).
- Favorites changed on the web are in the file at once; the terminal UI reads them again when it starts.

#### Graphical client (desktop, web, Android)

`gui/` is a graphical client made with [egui](https://www.egui.rs/): a desktop app for Linux, macOS, Windows and FreeBSD, a web app
(WebAssembly) that the server serves at `/` when you put it in `~/.rxmltv/web` (or `--web-dir`; the built-in page stays at `/classic`), and an
Android app (not tested). It has the tabs of the terminal UI and talks to an rxmltv server over the same API as the web page. Why egui, and how
to build it: [docs/GUI.md](docs/GUI.md). The releases have the desktop apps, `rxmltv-web.tar.gz` and the Android package.

#### Notifications

A programme can notify you before it starts. Press `b` on a programme in the Guide (or add a title on the
**Notifications** tab, `3`) and rxmltv tells you `notify_minutes` (default 5) minutes before it starts:

- as a **popup** in the terminal UI (Enter closes it), optionally with a **sound** (a terminal bell);
- and/or through [Apprise](https://appriseit.com/), which reaches Telegram, e-mail, Discord, Pushover, ntfy and about a hundred
  other services. Install `apprise`, put your URLs in Settings > Apprise URLs (or let `apprise_command` use Apprise's own
  configuration), switch on Notifications: Apprise, and try Settings > Send a test notification.

Press `b` on a programme in the Guide. If it has no notification yet, a dialog asks:

- **once** (this airing only) or **every time** (this airing and all the ones after it);
- for "every time": **this channel** only or **all channels**;
- if the programme is **already running** (or over): whether to set the notification for **the next airing only**, for
  **all upcoming airings**, or **none**.

Pressing `b` on a programme that has a notification removes it. The Notifications tab lists all of them, with the minutes
before the start (empty = the default), and changes them: `r` once/every time, `c` this channel/all channels, `m` minutes,
`R` arms a finished one again. The dialog's defaults come from Settings (Notify: repeat, Notify: channels, Notify minutes
before). A "once" notification is done after it was announced. Programmes that have a notification show a coloured dot
before the time (Settings > Notification colour): a "once" notification marks that one airing, an "every time"
notification marks its airing and the ones after it.

The list is kept in `~/.rxmltv/rxmltv.notifications`,
what was announced in `~/.rxmltv/rxmltv.notified`.

Apprise notifications also work when rxmltv runs as a service, with nobody logged in (below). If the terminal UI and
the service both run, the first one that notices a programme announces it; the UI still shows its popup.

#### Pictures in the terminal

In a terminal that speaks the **Kitty graphics protocol** (kitty, Ghostty) or the **iTerm2 inline image protocol**
(iTerm2, WezTerm) the Guide shows **channel logos** before the channel names and the **picture of the programme**
(where the guide has one) in the upper right corner of the details. They come from the `<icon>` elements of the XMLTV file
(rxmltv writes them), are downloaded in the background with curl (or wget), and kept in `<cache>/images`; a failure is shown once in the
status line and written to `<cache>/images/errors.log`. Install `curl` if you have neither (`apt install curl`). A server whose TLS is too old for the system's OpenSSL
(for example "dh key too small") is retried with relaxed TLS parameters and then over plain http; the certificate is still checked. The terminal is recognised
from its environment (Settings > Terminal graphics: `auto`, `kitty`, `iterm2` or `off`; the setting shows what `auto` found);
inside tmux or screen, and in terminals without graphics, nothing changes. Logos and pictures can be switched off separately
(Settings > Channel logos, Programme pictures; `show_logos`, `show_pictures`). Pictures are not shown in the grid layout, and
Sixel is not supported.

The pictures live in `<cache>/images/logos` and `<cache>/images/pictures`. **Settings > Keep programme pictures on disk**
(`cache_pictures`) decides whether programme pictures are kept (off: fetched when shown, not saved; logos are always kept).
**Settings > Download images after update** (`download_images`, `--download-images`) fetches the logos, or the logos and the
pictures of the programmes from yesterday on, into the cache right after an update, so that they show at once. At each update
the cache is tidied: logos of channels that are no longer in the guide and programme pictures older than **Delete pictures
older than (days)** (`picture_cache_days`, default 7) are deleted. `--purge-cache` removes all pictures too.

#### Running as a service

`rxmltv --service` runs without the terminal UI until it is stopped. It updates the guide at the times in
`update_times` (default `04:00`, local time; an update missed while the computer was off is made up when the service
starts), shares it over HTTP if `service_serve = true`, and sends the Apprise notifications. It stays in the foreground:
systemd, launchd, rc.d or Windows start and watch it.

Step-by-step instructions, example service files and a settings example are in **[docs/SERVICE.md](docs/SERVICE.md)** and
[`packaging/service/`](packaging/service/): Linux (systemd, as a system service with its own user or as a service of
your own user with no root), macOS (launchd agent and daemon), FreeBSD (rc.d, and cron without root), Windows (Task
Scheduler without administrator, or a real service with NSSM) and OpenRC. For example, a service of your own user on Linux:

```sh
mkdir -p ~/.config/systemd/user
cp packaging/service/systemd/rxmltv-user.service ~/.config/systemd/user/rxmltv.service
systemctl --user enable --now rxmltv
sudo loginctl enable-linger "$USER"      # keep it running after you log out
```

#### Language

The terminal UI and the messages of a run are available in **English, Czech and Slovak**. The language comes from
the environment (`LC_ALL`, `LC_MESSAGES`, `LANG`: `cs_CZ.UTF-8` gives Czech, `sk_SK.UTF-8` Slovak, anything else English)
unless you choose it: `--lang cs`, `language = cs` in the settings file, or Settings > Language (it changes the whole
interface at once). Weekday and month names follow the language, and so do the **genre names** in the Guide: with
Czech or Slovak you see the genres in that language, with English the English names (genres that are not in the
built-in list are shown as the server gives them). `--help` and the messages about wrong command-line arguments
stay English.

#### Genres in the XMLTV file

Every `<category>` gets a capital first letter (`akční` becomes `Akční`). After each genre that has a known
translation, an English `<category lang="en">` and a Slovak `<category lang="sk">` are added, for example `Akční`
followed by `Action` and `Akčný`, `Dobrodružný` followed by `Adventure` (the Slovak word is the same, so it is not
repeated). The server's own type (`Movie`, `Series`, `Documentary` ...) is English; it gets a Slovak name (`Film`,
`Seriál`, `Dokumentárny`) and is not repeated in English. About 70 common genres are translated; others stay as they
are. Turn the translations off with `--no-english-genres` / `--no-slovak-genres` or in Settings (the capitalisation
stays). The Guide shows each genre in the interface language (see Language above), and the genre dot rules match
any of the languages, so `action`, `akční` and `akčný` all work as keywords.

#### Importing other XMLTV files

`--import <source>` (repeatable), or `import = <source>` lines in the settings file, or **Settings > Import XMLTV sources**
merges other XMLTV files into the guide rxmltv writes. A source is an address, plain or gzip-compressed (`.gz` is unpacked
whatever the name):

| Address | Read with |
|---|---|
| `http://`, `https://`, `dav://`, `davs://` (WebDAV = http/https) | curl |
| `ftp://`, `ftps://`, `sftp://`, `smb://` | curl (`sftp` key: `key=/path/key`) |
| `nfs://host/export/file.xml` | `nfs-cat` from `libnfs-utils` |
| `file:///path/file.xml` or a plain path | read directly |

After the address come optional words: `key=PATH` (SSH key for sftp), `insecure` (skip certificate and host-key checks) and
`only=id,id` (take just these channels from the file, ids separated by commas without spaces; in the terminal UI press `c`
in the source list: the channels of the file are read and shown with check boxes, which you can filter with `/`).
A user name and password go in the address, `ftp://user:password@host/epg.xml`; they are hidden in messages and a settings
file that holds one gets mode 600. Examples:

```sh
rxmltv --groups cz,sk --import https://example.com/guide.xml.gz --import "sftp://me@nas/epg/other.xml key=~/.ssh/id_ed25519"
```

How the result is put together: a channel the guide already has (same XMLTV id) keeps its own programmes, and the import
adds only the days they do not cover (so an import with more days extends the guide); a channel that is new is added with all
its programmes; the same programme from two sources is written once. A source that cannot be read is skipped with a message
and the exit code is 3; the guide is still written. In the terminal UI the editor tests a source (`t`) and shows how many
channels and programmes it holds.

**Only imports.** `--no-server` (Settings > Download from the server) skips the server completely, so the guide is made from the
imported sources alone: the channels you choose with `only=` and their programmes. At least one `--import` is needed.

**Earlier days.** The server gives programmes from today on. `--keep-days <n>` (Settings > Keep previous days, up to 60) keeps the
programmes of the last `n` days from the previous output file when the guide is updated, so that the days that have passed stay
in the file (only for channels that are in the new guide; the file is read before it is replaced).

#### Combining channels

Some stations share one channel on the TV: ČT :D runs by day and ČT art at night, CS Film and CS Horror take turns. The server has them as
separate channels. `--combine` (repeatable; `combine = ...` lines in the settings file; **Settings > Combined channels**, in the web UI
the list of the same name) writes them as **one channel** with the programmes of all of them in time order:

```sh
rxmltv --groups cz --combine "ČT :D, ČT art | ČT :D / ČT art" --combine "CS Film, CS Horror"
```

Each channel is given by its XMLTV id (`rxmltv --list-channels`), its id on the server or its **name** (case and accents do not matter:
`ČT :D`, `ct d`); after `|` comes the name of the combined channel (default: the names joined with ` / `). The **first** channel keeps its XMLTV
id and logo, so a player that knew it keeps working. When one channel of a combination is selected the others are downloaded with it. A
channel is in one combination only; a combination with fewer than two channels found does nothing (a message says which was not found). If
two programmes start at the same moment, the one from the first channel stays.

#### After an update: command and upload

Both work from the terminal UI and from the command line (`--post-command`, `--upload`, or the settings file).
After a successful update rxmltv first runs the command, then uploads. If the command fails, the upload is skipped.
If either fails, the guide is still written and the exit code is 3.

- **Command**: run by the shell (`sh -c`, or `cmd /C` on Windows). `{file}` in it becomes the path of the output
  file (quoted), which is also in the `RXMLTV_OUTPUT` environment variable. What it prints goes to the log.
  Example: `--post-command 'xmltv-tool --in {file} --out /srv/epg/final.xml'`.
- **Upload**: FTP, FTPS (FTP with TLS), SFTP (SSH), WebDAV (`webdav` = http, `webdavs` = https), SMB (a Windows share) and NFS, with user
  name, password, port, folder, file name on the server, and for SFTP an SSH key file (chosen with a file browser in
  the UI) and its passphrase. The transfer is done by the **`curl`** program, which must be installed (Windows 10+
  has it). This keeps rxmltv free of TLS and SSH code. Secrets are given to curl on its standard input, never on its
  command line.
  - The password is stored in the settings file as plain text (the file gets mode 600 on Linux/macOS). Leave
    it empty and set `RXMLTV_UPLOAD_PASSWORD` to keep it out of the file.
  - A folder with a leading `/` is an absolute path (FTP, SFTP); otherwise it is relative to the login folder.
    FTP and SFTP folders are created if missing; WebDAV folders must exist.
  - **SMB** goes through curl (it must be built with SMB support, as most are): the first part of the folder is the share,
    `media/guides` is the folder `guides` on the share `media`. **NFS** needs `nfs-cp` from `libnfs-utils`: the folder
    is the exported folder, then the folders in it (`/export/epg`); NFS has no password. Neither creates missing folders.
  - "Skip certificate check" turns off TLS certificate verification (FTPS, https) and the SSH host key check (SFTP).
    Without it, an SFTP server must be in your `known_hosts` (connect once with `ssh` or `sftp` to add it).

The settings file is plain text, one `key = value` per line: `days`, `output`, `cache_dir`, `concurrency`,
`groups`, repeated `channel`, the yes/no options `clean_cache`, `strip_hd_tv`, `keep_title_numbers`,
`keep_empty_channels`, `no_images`, repeated `import`, `combine`, `use_server`, `keep_days`, `cache_pictures`, `picture_cache_days`, `download_images`, `retry_missing`, `refresh_channels`, `compress_cache`, `english_genres`, `slovak_genres`, `tui_serve`, `graphics`, `show_logos`, `show_pictures`, `serve_port`, `serve_bind`, `web_ui`, `web_user`, `web_password`, `update_times`, `service_serve`, `notify_popup`, `notify_sound`, `notify_apprise`, `apprise_command`, `apprise_urls`, `notify_minutes`, `notify_repeat`, `notify_scope`, `notify_color`, `language` (`en`, `cs` or `sk`), the display options `show_country`, `show_quality`,
`show_new`, `show_rerun`, `primetime` (`HH:MM`), `highlight_primetime`, `guide_layout` (`list`, `grid` or `timeline`), `favorite_color`, repeated `genre_color = keyword = colour`, and `post_command` and the
`upload_*` settings (`upload_after_update`, `upload_protocol`, `upload_host`, `upload_port`, `upload_user`,
`upload_password`, `upload_folder`, `upload_name`, `upload_key`, `upload_key_passphrase`, `upload_insecure`).
Colours are names (`red`, `orange`, `lightblue` ...) or `#rrggbb`.

The UI is a build feature that is on by default. `cargo build --release --no-default-features` leaves it out.

### Group codes

Channel ids in the output look like `cz-ct1-2` (`<group code>-<name>-<id>`). Known groups get a short code:
`cz` (České), `sk`, `en`, `de`, `pl`, `fr`, `hu`, `it`, `ru`, `es`, and `others` (Ostatní). Any other group uses its own
name in lower-case ASCII. Group names are matched ignoring case and diacritics.

### Exit codes

| Code | Meaning |
|------|---------|
| 0 | Success |
| 1 | Channel list could not be loaded, no channels matched, or a fatal error |
| 2 | Bad command line |
| 3 | The guide was written, but an import, the post-update command or the upload failed |
| 130 | Cancelled (Ctrl+C / SIGTERM). Temporary files are removed |

### Man pages and the web page

`man rxmltv` and `man rxmltv.conf` (the `.deb` and `.rpm` packages install them; the sources are in `man/`, and the release
archives carry them in a `man` folder). The web page, with the documentation and the man pages as HTML, is built by
`.github/workflows/pages.yml` from `site/`: turn on GitHub Pages with the source "GitHub Actions" once.

## How it works

- Downloads the channel list, then for every channel and day the programme listing and a detail file per programme.
- Everything is cached in `--cache-dir`. A `.miss` file marks something the server had no data for; it is not asked
  for again for 12 hours (`--retry-missing` overrides this).
- A detail file that belongs to a different programme than the listing entry (stale cache, schedule changed) is fetched
  again and ignored if it is still wrong.
- Structured data (cast, director, year, genre, rating, flags such as HD / premiere / rerun) is used first. Text parsing
  of titles and descriptions only fills in what is missing.
- Programme times are written with the real Europe/Prague UTC offset for that date.
- Memory use stays flat: channels are processed a few at a time and written to a temporary file as they finish.

## Building from source

Needs Rust 1.85 or newer; the Rust of Debian 13 (`apt install cargo`) is enough. `Cargo.toml` says so
(`rust-version`) and uses the version-aware dependency resolver, so cargo picks dependency versions that build with the
Rust you have. If you built before with a newer Rust, delete `Cargo.lock` once so that it is made again that way.

```sh
cargo test
cargo build --release      # binary: target/release/rxmltv
```

On FreeBSD: `pkg install rust`, then the same commands.

The default build has no C dependencies, so it cross-compiles easily (CI uses `cargo zigbuild` for the Linux ARM64 and
RISC-V builds). It talks plain `http://`, which is what the server uses. If the server ever redirects to https, build
with `cargo build --release --features tls`.

## Releases (maintainers)

GitHub Actions (`.github/workflows/build.yml`) builds for Linux, FreeBSD, Windows and macOS on every push to
`main`. To publish a release, bump `version` in `Cargo.toml`, then:

```sh
git tag v1.0.0
git push origin v1.0.0
```

The workflow attaches all archives, the `.deb` and `.rpm` packages (built with
[nfpm](https://nfpm.goreleaser.com/) from `packaging/nfpm.yaml`) and `SHA256SUMS.txt` to a new GitHub release.
Before the first release, set the real `maintainer` and `license` in `packaging/nfpm.yaml`.
