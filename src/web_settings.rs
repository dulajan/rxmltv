//! The settings the web UI shows and edits: key, group, kind, label and help (the same texts as the terminal UI).
//! The values are read from and written to the settings file text by `config::setting_values` and
//! `config::apply_settings`, so a change is checked the way the settings file is.

use crate::t;

pub enum Kind {
    Flag,
    Number(u32, u32),
    Text,
    /// Not sent to the browser; an empty value on saving clears it.
    Secret,
    Choice(&'static [&'static str]),
    /// One entry per line (individual channels, import sources, genre colours).
    List,
}

pub struct Spec {
    pub key: &'static str,
    pub group: &'static str,
    pub kind: Kind,
    pub label: &'static str,
    pub help: &'static str,
}

pub fn schema() -> Vec<Spec> {
    vec![
        Spec { key: "language", group: t!("General"), kind: Kind::Choice(&["auto", "en", "cs", "sk"]), label: t!("Language"), help: t!("The language of the interface and of the genre names. Enter or Left/Right change it.") },
        Spec { key: "use_server", group: t!("Download"), kind: Kind::Flag, label: t!("Download from the server"), help: t!("Download the guide from the server. Switch it off to make the guide from the imported XMLTV sources only.") },
        Spec { key: "days", group: t!("Download"), kind: Kind::Number(1, 365), label: t!("Days to download"), help: t!("How many days to download, starting today. Left/Right change it by one.") },
        Spec { key: "keep_days", group: t!("Download"), kind: Kind::Number(0, 60), label: t!("Keep previous days"), help: t!("How many earlier days stay in the guide when it is updated: their programmes are taken from the previous output file (0 = none, up to 60). Left/Right change it.") },
        Spec { key: "output", group: t!("Download"), kind: Kind::Text, label: t!("Output file"), help: t!("Where the XMLTV file is written. A name ending in .gz is compressed. The Guide tab reads this file.") },
        Spec { key: "cache_dir", group: t!("Download"), kind: Kind::Text, label: t!("Cache folder"), help: t!("Downloaded files are kept here, so later runs only fetch what is new.") },
        Spec { key: "concurrency", group: t!("Download"), kind: Kind::Number(1, 64), label: t!("Parallel downloads"), help: t!("Downloads running at the same time. Be considerate to the server. Left/Right change it by one.") },
        Spec { key: "groups", group: t!("Download"), kind: Kind::Text, label: t!("Channel groups"), help: t!("Enter opens the group picker. No groups and no channels picked means every channel.") },
        Spec { key: "channel", group: t!("Download"), kind: Kind::List, label: t!("Individual channels"), help: t!("Enter opens the channel picker: pick single channels, and optionally give them an XMLTV id of your own.") },
        Spec { key: "import", group: t!("Download"), kind: Kind::List, label: t!("Import XMLTV sources"), help: t!("Enter opens the list of other XMLTV files (http, https, dav, ftp, sftp, smb, nfs, file) to merge into the guide. They may be gzip-compressed.") },
        Spec { key: "combine", group: t!("Download"), kind: Kind::List, label: t!("Combined channels"), help: t!("Channels that share one station (for example ČT :D by day and ČT art at night) are written as one channel, with all their programmes in time order. One combination per line: the channels (XMLTV id, id or name) separated by commas, then | and a name for the combined channel (optional).") },
        Spec { key: "clean_cache", group: t!("Cache"), kind: Kind::Flag, label: t!("Clean the cache first"), help: t!("Before updating, delete cached files older than today and leftover temporary files.") },
        Spec { key: "compress_cache", group: t!("Cache"), kind: Kind::Flag, label: t!("Compress cache files"), help: t!("Store cache files gzip-compressed to save disk space (usually about a fifth of the size). Existing files are compressed at the next update; both kinds are always readable.") },
        Spec { key: "cache_pictures", group: t!("Cache"), kind: Kind::Flag, label: t!("Keep programme pictures on disk"), help: t!("Keep programme pictures on disk (in the cache folder, images). Off: they are fetched when shown and not kept. Channel logos are always kept.") },
        Spec { key: "picture_cache_days", group: t!("Cache"), kind: Kind::Number(1, 365), label: t!("Delete pictures older than (days)"), help: t!("Programme pictures in the cache older than this many days are deleted at an update, and so are logos of channels that are no longer in the guide. Left/Right change it.") },
        Spec { key: "download_images", group: t!("Cache"), kind: Kind::Choice(&["off", "logos", "all"]), label: t!("Download images after update"), help: t!("Download pictures right after an update: off, logos only, or logos and programme pictures. Enter or Left/Right change it.") },
        Spec { key: "strip_hd_tv", group: t!("Guide file (XMLTV)"), kind: Kind::Flag, label: t!("Strip HD / TV from names"), help: t!("Remove the separate words HD and TV from channel names and ids (Nova HD becomes Nova). Channel ids you picked change with it.") },
        Spec { key: "keep_title_numbers", group: t!("Guide file (XMLTV)"), kind: Kind::Flag, label: t!("Keep numbers in titles"), help: t!("Leave (3), (2/6) and roman season numbers in the title instead of writing them as episode numbers.") },
        Spec { key: "keep_empty_channels", group: t!("Guide file (XMLTV)"), kind: Kind::Flag, label: t!("Write empty channels"), help: t!("Also write channels that have no programmes.") },
        Spec { key: "no_images", group: t!("Guide file (XMLTV)"), kind: Kind::Flag, label: t!("No programme posters"), help: t!("Do not write poster <icon> elements.") },
        Spec { key: "retry_missing", group: t!("Guide file (XMLTV)"), kind: Kind::Flag, label: t!("Retry missing items"), help: t!("Ask the server again for items it had no data for (normally skipped for 12 hours).") },
        Spec { key: "refresh_channels", group: t!("Guide file (XMLTV)"), kind: Kind::Flag, label: t!("Refresh channel list"), help: t!("Download the channel list again instead of using the cached channels.xml (it is otherwise never refreshed).") },
        Spec { key: "english_genres", group: t!("Guide file (XMLTV)"), kind: Kind::Flag, label: t!("English genre names"), help: t!("Write an English name (<category lang=\"en\">) after each genre that has a known translation, in the XMLTV file. First letters are always capitalised.") },
        Spec { key: "slovak_genres", group: t!("Guide file (XMLTV)"), kind: Kind::Flag, label: t!("Slovak genre names"), help: t!("Write a Slovak name (<category lang=\"sk\">) after each genre that has a known translation, in the XMLTV file.") },
        Spec { key: "guide_layout", group: t!("Display"), kind: Kind::Choice(&["list", "grid"]), label: t!("Guide layout"), help: t!("list: channel list and one programme list. grid: one column per channel, like a newspaper listing, with the details below. Enter or Left/Right switch; v switches in the Guide.") },
        Spec { key: "show_country", group: t!("Display"), kind: Kind::Flag, label: t!("Show country codes"), help: t!("Show the country code (CZ, SK ...) before channel names in the Guide and Favorites tabs.") },
        Spec { key: "graphics", group: t!("Display"), kind: Kind::Choice(&["auto", "kitty", "iterm2", "off"]), label: t!("Terminal graphics"), help: t!("How pictures are drawn in the terminal: auto (kitty, Ghostty, iTerm2 and WezTerm are recognised), kitty, iterm2, or off. Not inside tmux or screen. Enter or Left/Right change it.") },
        Spec { key: "show_logos", group: t!("Display"), kind: Kind::Flag, label: t!("Channel logos"), help: t!("Show channel logos before the channel names in the Guide (needs a terminal that can show pictures).") },
        Spec { key: "show_pictures", group: t!("Display"), kind: Kind::Flag, label: t!("Programme pictures"), help: t!("Show the picture of the programme, where the guide has one, in the upper right corner of the details (needs a terminal that can show pictures).") },
        Spec { key: "show_quality", group: t!("Display"), kind: Kind::Flag, label: t!("Show quality tag (HDTV)"), help: t!("Show the quality tag (HDTV) after the show name in the Guide's programme list.") },
        Spec { key: "show_new", group: t!("Display"), kind: Kind::Flag, label: t!("Show NEW tag"), help: t!("Show the NEW tag after the show name in the Guide's programme list.") },
        Spec { key: "show_rerun", group: t!("Display"), kind: Kind::Flag, label: t!("Show RERUN tag"), help: t!("Show the RERUN tag after the show name in the Guide's programme list.") },
        Spec { key: "primetime", group: t!("Display"), kind: Kind::Text, label: t!("Primetime"), help: t!("The time primetime starts, as HH:MM (default 20:00). The programme that is on at that time is highlighted, and p jumps to it in the Guide.") },
        Spec { key: "highlight_primetime", group: t!("Display"), kind: Kind::Flag, label: t!("Highlight primetime"), help: t!("Highlight the programme that is on at primetime in the Guide (list and grid).") },
        Spec { key: "favorite_color", group: t!("Display"), kind: Kind::Text, label: t!("Favorite dot colour"), help: t!("The colour of the dot before the time of a favorite show. A colour name (red, orange ...) or #rrggbb.") },
        Spec { key: "genre_color", group: t!("Display"), kind: Kind::List, label: t!("Genre dot colours"), help: t!("Enter opens the editor: which genre gets which dot colour (shown at the right edge of the programme list).") },
        Spec { key: "notify_color", group: t!("Notifications"), kind: Kind::Text, label: t!("Notification colour"), help: t!("The colour of the dot before the time of a programme that has a notification. A colour name or #rrggbb.") },
        Spec { key: "notify_popup", group: t!("Notifications"), kind: Kind::Flag, label: t!("Notifications: popup"), help: t!("Show a notification window in the terminal UI when a programme is about to start (Enter closes it).") },
        Spec { key: "notify_sound", group: t!("Notifications"), kind: Kind::Flag, label: t!("Notifications: sound"), help: t!("Sound a terminal bell with each notification in the terminal UI.") },
        Spec { key: "notify_apprise", group: t!("Notifications"), kind: Kind::Flag, label: t!("Notifications: Apprise"), help: t!("Also send each notification through Apprise (https://appriseit.com/). This works in the service mode too, with nobody logged in. Needs the apprise program.") },
        Spec { key: "apprise_command", group: t!("Notifications"), kind: Kind::Text, label: t!("Apprise command"), help: t!("The Apprise program, with options if you need them, e.g. apprise --tag family or apprise --config /etc/apprise.yml.") },
        Spec { key: "apprise_urls", group: t!("Notifications"), kind: Kind::Secret, label: t!("Apprise URLs"), help: t!("Apprise notification URLs, separated by spaces or commas (e.g. tgram://..., mailto://...). Empty: use Apprise's own configuration. Saved as plain text in the settings file.") },
        Spec { key: "notify_minutes", group: t!("Notifications"), kind: Kind::Number(1, 1440), label: t!("Notify minutes before"), help: t!("Default minutes before a programme starts that the notification comes (1 to 1440). Each notification can have its own. Left/Right change it by one.") },
        Spec { key: "notify_repeat", group: t!("Notifications"), kind: Kind::Choice(&["once", "always"]), label: t!("Notify: repeat"), help: t!("The default choice in the dialog when you press b: once (for the airing you chose) or every time (that airing and the upcoming ones). Enter or Left/Right change it.") },
        Spec { key: "notify_scope", group: t!("Notifications"), kind: Kind::Choice(&["channel", "all"]), label: t!("Notify: channels"), help: t!("The default choice in the dialog: only the channel you pressed b on, or all channels (for every time notifications). Enter or Left/Right change it.") },
        Spec { key: "post_command", group: t!("After an update"), kind: Kind::Text, label: t!("Command after update"), help: t!("A shell command run after a successful update, before the upload. {file} is the output file (also in $RXMLTV_OUTPUT). Empty: none.") },
        Spec { key: "upload_after_update", group: t!("Upload"), kind: Kind::Flag, label: t!("Upload after update"), help: t!("Upload the output file to the server below after every update. The Upload tab can always upload by hand. Needs the curl program.") },
        Spec { key: "upload_protocol", group: t!("Upload"), kind: Kind::Choice(&["ftp", "ftps", "sftp", "webdav", "webdavs", "smb", "nfs"]), label: t!("Upload: protocol"), help: t!("ftp, ftps (FTP with TLS), sftp (over SSH), webdav (http), webdavs (https), smb (Windows share) or nfs. Enter or Left/Right change it.") },
        Spec { key: "upload_host", group: t!("Upload"), kind: Kind::Text, label: t!("Upload: server"), help: t!("The server's name or address.") },
        Spec { key: "upload_port", group: t!("Upload"), kind: Kind::Text, label: t!("Upload: port"), help: t!("Empty: the protocol's usual port (21 FTP/FTPS, 22 SFTP, 80 WebDAV, 443 WebDAVs).") },
        Spec { key: "upload_user", group: t!("Upload"), kind: Kind::Text, label: t!("Upload: user name"), help: t!("The user name to log in with. Empty: none.") },
        Spec { key: "upload_password", group: t!("Upload"), kind: Kind::Secret, label: t!("Upload: password"), help: t!("Saved as plain text in the settings file (readable only by you on Linux/macOS). Empty: $RXMLTV_UPLOAD_PASSWORD, if set.") },
        Spec { key: "upload_folder", group: t!("Upload"), kind: Kind::Text, label: t!("Upload: folder"), help: t!("The folder on the server. A leading / is an absolute path (FTP, SFTP); otherwise it is relative to the login folder. Folders are created (FTP, SFTP). WebDAV folders must exist. For smb the first part is the share, for nfs the exported folder.") },
        Spec { key: "upload_name", group: t!("Upload"), kind: Kind::Text, label: t!("Upload: file name"), help: t!("The file name on the server. Empty: the name of the output file.") },
        Spec { key: "upload_key", group: t!("Upload"), kind: Kind::Text, label: t!("Upload: SSH key file"), help: t!("SFTP: the SSH private key to log in with. Enter browses for the file, e types the path. Empty: log in with the password.") },
        Spec { key: "upload_key_passphrase", group: t!("Upload"), kind: Kind::Secret, label: t!("Upload: key passphrase"), help: t!("SFTP: the passphrase of the SSH key, if it has one. Saved as plain text in the settings file.") },
        Spec { key: "upload_insecure", group: t!("Upload"), kind: Kind::Flag, label: t!("Skip certificate check"), help: t!("Do not verify the TLS certificate (FTPS, https) or the SSH host key (SFTP). Only for servers you trust, e.g. a self-signed certificate.") },
        Spec { key: "tui_serve", group: t!("Sharing over HTTP"), kind: Kind::Flag, label: t!("Share over HTTP"), help: t!("Share the output file over HTTP while the terminal UI is open (see the Share tab). To share without the UI, run rxmltv --serve.") },
        Spec { key: "serve_port", group: t!("Sharing over HTTP"), kind: Kind::Number(1, 65535), label: t!("HTTP port"), help: t!("The port of the HTTP server (1 to 65535). Ports below 1024 usually need extra rights. Changes apply at once.") },
        Spec { key: "serve_bind", group: t!("Sharing over HTTP"), kind: Kind::Text, label: t!("HTTP address"), help: t!("The address the HTTP server listens on: 0.0.0.0 (all IPv4 networks), :: (all, including IPv6) or 127.0.0.1 (only this computer). The file is public to everyone who can reach it.") },
        Spec { key: "web_ui", group: t!("Sharing over HTTP"), kind: Kind::Flag, label: t!("Web UI"), help: t!("Serve the web UI, a guide browser for PC and phone, at the address of the HTTP server (next to the XMLTV file).") },
        Spec { key: "web_user", group: t!("Sharing over HTTP"), kind: Kind::Text, label: t!("Web UI: user name"), help: t!("The user name for the login of the HTTP server (HTTP Basic login). It protects the web UI and the XMLTV file.") },
        Spec { key: "web_password", group: t!("Sharing over HTTP"), kind: Kind::Secret, label: t!("Web UI: password"), help: t!("The password for the login. Empty: no login, and the web UI cannot change favorites. Saved as plain text in the settings file (readable only by you on Linux/macOS); sent unencrypted over http. Empty: $RXMLTV_WEB_PASSWORD, if set.") },
        Spec { key: "update_times", group: t!("Service"), kind: Kind::Text, label: t!("Update times (service)"), help: t!("Service mode: the times of day (HH:MM, separated by commas) when the guide is updated, e.g. 04:30, 16:00. Empty: no scheduled update. A missed update is made up when the service starts.") },
        Spec { key: "service_serve", group: t!("Service"), kind: Kind::Flag, label: t!("Service: share over HTTP"), help: t!("Service mode: also share the output file over HTTP (port and address as above).") },
    ]
}
