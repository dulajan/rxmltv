//! The "Settings" tab: the updater's options as a menu.

use std::path::Path;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;
use tokio::runtime::Handle;

use super::files::{self, FilePicker};
use super::genres::GenreEditor;
use super::combine_editor::CombineEditor;
use super::imports::ImportEditor;
use super::input::Input;
use super::picker::{Kind, Picker};
use super::{centered, parse_color, selected_style, Action};
use crate::{config, t, Options};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Language,
    UseServer,
    Days,
    KeepDays,
    Output,
    CacheDir,
    Concurrency,
    Groups,
    Channels,
    Imports,
    Combine,
    CleanCache,
    CompressCache,
    CachePictures,
    PictureCacheDays,
    DownloadImages,
    StripHdTv,
    KeepTitleNumbers,
    KeepEmptyChannels,
    NoImages,
    RetryMissing,
    RefreshChannels,
    EnglishGenres,
    SlovakGenres,
    GuideLayout,
    ShowCountry,
    Graphics,
    ShowLogos,
    ShowPictures,
    ShowQuality,
    ShowNew,
    ShowRerun,
    Primetime,
    HighlightPrimetime,
    FavoriteColor,
    GenreColors,
    NotifyColor,
    NotifyPopup,
    NotifySound,
    NotifyApprise,
    AppriseCommand,
    AppriseUrls,
    NotifyMinutes,
    NotifyRepeat,
    NotifyScope,
    NotifyTest,
    PostCommand,
    UploadAuto,
    UploadProtocol,
    UploadHost,
    UploadPort,
    UploadUser,
    UploadPassword,
    UploadFolder,
    UploadName,
    UploadKey,
    UploadPassphrase,
    UploadInsecure,
    TuiServe,
    ServePort,
    ServeBind,
    WebUi,
    WebDir,
    WebUser,
    WebPassword,
    PublicFile,
    UpdateTimes,
    ServiceServe,
    Save,
    Run,
    UploadNow,
    PurgeCache,
}

const ITEMS: [Item; 72] = [
    Item::Language,
    Item::UseServer,
    Item::Days,
    Item::KeepDays,
    Item::Output,
    Item::CacheDir,
    Item::Concurrency,
    Item::Groups,
    Item::Channels,
    Item::Imports,
    Item::Combine,
    Item::CleanCache,
    Item::CompressCache,
    Item::CachePictures,
    Item::PictureCacheDays,
    Item::DownloadImages,
    Item::StripHdTv,
    Item::KeepTitleNumbers,
    Item::KeepEmptyChannels,
    Item::NoImages,
    Item::RetryMissing,
    Item::RefreshChannels,
    Item::EnglishGenres,
    Item::SlovakGenres,
    Item::GuideLayout,
    Item::ShowCountry,
    Item::Graphics,
    Item::ShowLogos,
    Item::ShowPictures,
    Item::ShowQuality,
    Item::ShowNew,
    Item::ShowRerun,
    Item::Primetime,
    Item::HighlightPrimetime,
    Item::FavoriteColor,
    Item::GenreColors,
    Item::NotifyColor,
    Item::NotifyPopup,
    Item::NotifySound,
    Item::NotifyApprise,
    Item::AppriseCommand,
    Item::AppriseUrls,
    Item::NotifyMinutes,
    Item::NotifyRepeat,
    Item::NotifyScope,
    Item::NotifyTest,
    Item::PostCommand,
    Item::UploadAuto,
    Item::UploadProtocol,
    Item::UploadHost,
    Item::UploadPort,
    Item::UploadUser,
    Item::UploadPassword,
    Item::UploadFolder,
    Item::UploadName,
    Item::UploadKey,
    Item::UploadPassphrase,
    Item::UploadInsecure,
    Item::TuiServe,
    Item::ServePort,
    Item::ServeBind,
    Item::WebUi,
    Item::WebDir,
    Item::WebUser,
    Item::WebPassword,
    Item::PublicFile,
    Item::UpdateTimes,
    Item::ServiceServe,
    Item::Save,
    Item::Run,
    Item::UploadNow,
    Item::PurgeCache,
];

impl Item {
    fn label(self) -> &'static str {
        match self {
            Item::Language => t!("Language"),
            Item::UseServer => t!("Download from the server"),
            Item::Days => t!("Days to download"),
            Item::KeepDays => t!("Keep previous days"),
            Item::CachePictures => t!("Keep programme pictures on disk"),
            Item::PictureCacheDays => t!("Delete pictures older than (days)"),
            Item::DownloadImages => t!("Download images after update"),
            Item::Output => t!("Output file"),
            Item::CacheDir => t!("Cache folder"),
            Item::Concurrency => t!("Parallel downloads"),
            Item::Groups => t!("Channel groups"),
            Item::Channels => t!("Individual channels"),
            Item::Imports => t!("Import XMLTV sources"),
            Item::Combine => t!("Combined channels"),
            Item::CleanCache => t!("Clean the cache first"),
            Item::CompressCache => t!("Compress cache files"),
            Item::StripHdTv => t!("Strip HD / TV from names"),
            Item::KeepTitleNumbers => t!("Keep numbers in titles"),
            Item::KeepEmptyChannels => t!("Write empty channels"),
            Item::NoImages => t!("No programme posters"),
            Item::RetryMissing => t!("Retry missing items"),
            Item::RefreshChannels => t!("Refresh channel list"),
            Item::EnglishGenres => t!("English genre names"),
            Item::SlovakGenres => t!("Slovak genre names"),
            Item::GuideLayout => t!("Guide layout"),
            Item::ShowCountry => t!("Show country codes"),
            Item::Graphics => t!("Terminal graphics"),
            Item::ShowLogos => t!("Channel logos"),
            Item::ShowPictures => t!("Programme pictures"),
            Item::ShowQuality => t!("Show quality tag (HDTV)"),
            Item::ShowNew => t!("Show NEW tag"),
            Item::ShowRerun => t!("Show RERUN tag"),
            Item::Primetime => t!("Primetime"),
            Item::HighlightPrimetime => t!("Highlight primetime"),
            Item::FavoriteColor => t!("Favorite dot colour"),
            Item::GenreColors => t!("Genre dot colours"),
            Item::NotifyColor => t!("Notification colour"),
            Item::NotifyPopup => t!("Notifications: popup"),
            Item::NotifySound => t!("Notifications: sound"),
            Item::NotifyApprise => t!("Notifications: Apprise"),
            Item::AppriseCommand => t!("Apprise command"),
            Item::AppriseUrls => t!("Apprise URLs"),
            Item::NotifyMinutes => t!("Notify minutes before"),
            Item::NotifyRepeat => t!("Notify: repeat"),
            Item::NotifyScope => t!("Notify: channels"),
            Item::NotifyTest => t!("Send a test notification"),
            Item::PostCommand => t!("Command after update"),
            Item::UploadAuto => t!("Upload after update"),
            Item::UploadProtocol => t!("Upload: protocol"),
            Item::UploadHost => t!("Upload: server"),
            Item::UploadPort => t!("Upload: port"),
            Item::UploadUser => t!("Upload: user name"),
            Item::UploadPassword => t!("Upload: password"),
            Item::UploadFolder => t!("Upload: folder"),
            Item::UploadName => t!("Upload: file name"),
            Item::UploadKey => t!("Upload: SSH key file"),
            Item::UploadPassphrase => t!("Upload: key passphrase"),
            Item::UploadInsecure => t!("Skip certificate check"),
            Item::TuiServe => t!("Share over HTTP"),
            Item::ServePort => t!("HTTP port"),
            Item::ServeBind => t!("HTTP address"),
            Item::WebUi => t!("Web UI"),
            Item::WebDir => t!("Web UI files folder"),
            Item::WebUser => t!("Web UI: user name"),
            Item::WebPassword => t!("Web UI: password"),
            Item::PublicFile => t!("XMLTV file without login"),
            Item::UpdateTimes => t!("Update times (service)"),
            Item::ServiceServe => t!("Service: share over HTTP"),
            Item::Save => t!("Save settings"),
            Item::Run => t!("Run the update now"),
            Item::UploadNow => t!("Upload now"),
            Item::PurgeCache => t!("Purge the cache now"),
        }
    }

    fn help(self) -> &'static str {
        match self {
            Item::Language => t!("The language of the interface and of the genre names. Enter or Left/Right change it."),
            Item::UseServer => t!("Download the guide from the server. Switch it off to make the guide from the imported XMLTV sources only."),
            Item::Days => t!("How many days to download, starting today. Left/Right change it by one."),
            Item::KeepDays => t!("How many earlier days stay in the guide when it is updated: their programmes are taken from the previous output file (0 = none, up to 60). Left/Right change it."),
            Item::CachePictures => t!("Keep programme pictures on disk (in the cache folder, images). Off: they are fetched when shown and not kept. Channel logos are always kept."),
            Item::PictureCacheDays => t!("Programme pictures in the cache older than this many days are deleted at an update, and so are logos of channels that are no longer in the guide. Left/Right change it."),
            Item::DownloadImages => t!("Download pictures right after an update: off, logos only, or logos and programme pictures. Enter or Left/Right change it."),
            Item::Output => t!("Where the XMLTV file is written. A name ending in .gz is compressed. The Guide tab reads this file."),
            Item::CacheDir => t!("Downloaded files are kept here, so later runs only fetch what is new."),
            Item::Concurrency => t!("Downloads running at the same time. Be considerate to the server. Left/Right change it by one."),
            Item::Groups => t!("Enter opens the group picker. No groups and no channels picked means every channel."),
            Item::Combine => t!("Channels that share one station (for example ČT :D by day and ČT art at night) are written as one channel, with all their programmes in time order. Enter opens the list."),
            Item::Imports => t!("Enter opens the list of other XMLTV files (http, https, dav, ftp, sftp, smb, nfs, file) to merge into the guide. They may be gzip-compressed."),
            Item::Channels => t!("Enter opens the channel picker: pick single channels, and optionally give them an XMLTV id of your own."),
            Item::CleanCache => t!("Before updating, delete cached files older than today and leftover temporary files."),
            Item::CompressCache => t!("Store cache files gzip-compressed to save disk space (usually about a fifth of the size). Existing files are compressed at the next update; both kinds are always readable."),
            Item::StripHdTv => t!("Remove the separate words HD and TV from channel names and ids (Nova HD becomes Nova). Channel ids you picked change with it."),
            Item::KeepTitleNumbers => t!("Leave (3), (2/6) and roman season numbers in the title instead of writing them as episode numbers."),
            Item::KeepEmptyChannels => t!("Also write channels that have no programmes."),
            Item::NoImages => t!("Do not write poster <icon> elements."),
            Item::RetryMissing => t!("Ask the server again for items it had no data for (normally skipped for 12 hours)."),
            Item::RefreshChannels => t!("Download the channel list again instead of using the cached channels.xml (it is otherwise never refreshed)."),
            Item::EnglishGenres => t!("Write an English name (<category lang=\"en\">) after each genre that has a known translation, in the XMLTV file. First letters are always capitalised."),
            Item::SlovakGenres => t!("Write a Slovak name (<category lang=\"sk\">) after each genre that has a known translation, in the XMLTV file."),
            Item::ShowCountry => t!("Show the country code (CZ, SK ...) before channel names in the Guide and Favorites tabs."),
            Item::Graphics => t!("How pictures are drawn in the terminal: auto (kitty, Ghostty, iTerm2 and WezTerm are recognised), kitty, iterm2, or off. Not inside tmux or screen. Enter or Left/Right change it."),
            Item::ShowLogos => t!("Show channel logos before the channel names in the Guide (needs a terminal that can show pictures)."),
            Item::ShowPictures => t!("Show the picture of the programme, where the guide has one, in the upper right corner of the details (needs a terminal that can show pictures)."),
            Item::GuideLayout => t!("list: channel list and one programme list. grid: one column per channel, like a newspaper listing, with the details below. timeline: one row per channel, time across, like a TV guide on the screen. Enter or Left/Right switch; v switches in the Guide."),
            Item::ShowQuality => t!("Show the quality tag (HDTV) after the show name in the Guide's programme list."),
            Item::ShowNew => t!("Show the NEW tag after the show name in the Guide's programme list."),
            Item::ShowRerun => t!("Show the RERUN tag after the show name in the Guide's programme list."),
            Item::Primetime => t!("The time primetime starts, as HH:MM (default 20:00). The programme that is on at that time is highlighted, and p jumps to it in the Guide."),
            Item::HighlightPrimetime => t!("Highlight the programme that is on at primetime in the Guide (list and grid)."),
            Item::FavoriteColor => t!("The colour of the dot before the time of a favorite show. A colour name (red, orange ...) or #rrggbb."),
            Item::GenreColors => t!("Enter opens the editor: which genre gets which dot colour (shown at the right edge of the programme list)."),
            Item::NotifyColor => t!("The colour of the dot before the time of a programme that has a notification. A colour name or #rrggbb."),
            Item::NotifyPopup => t!("Show a notification window in the terminal UI when a programme is about to start (Enter closes it)."),
            Item::NotifySound => t!("Sound a terminal bell with each notification in the terminal UI."),
            Item::NotifyApprise => t!("Also send each notification through Apprise (https://appriseit.com/). This works in the service mode too, with nobody logged in. Needs the apprise program."),
            Item::AppriseCommand => t!("The Apprise program, with options if you need them, e.g. apprise --tag family or apprise --config /etc/apprise.yml."),
            Item::AppriseUrls => t!("Apprise notification URLs, separated by spaces or commas (e.g. tgram://..., mailto://...). Empty: use Apprise's own configuration. Saved as plain text in the settings file."),
            Item::NotifyMinutes => t!("Default minutes before a programme starts that the notification comes (1 to 1440). Each notification can have its own. Left/Right change it by one."),
            Item::NotifyRepeat => t!("The default choice in the dialog when you press b: once (for the airing you chose) or every time (that airing and the upcoming ones). Enter or Left/Right change it."),
            Item::NotifyScope => t!("The default choice in the dialog: only the channel you pressed b on, or all channels (for every time notifications). Enter or Left/Right change it."),
            Item::NotifyTest => t!("Send a test notification the way the settings above say (popup, sound, Apprise)."),
            Item::PostCommand => t!("A shell command run after a successful update, before the upload. {file} is the output file (also in $RXMLTV_OUTPUT). Empty: none."),
            Item::UploadAuto => t!("Upload the output file to the server below after every update. The Upload tab can always upload by hand. Needs the curl program."),
            Item::UploadProtocol => t!("ftp, ftps (FTP with TLS), sftp (over SSH), webdav (http), webdavs (https), smb (Windows share) or nfs. Enter or Left/Right change it."),
            Item::UploadHost => t!("The server's name or address."),
            Item::UploadPort => t!("Empty: the protocol's usual port (21 FTP/FTPS, 22 SFTP, 80 WebDAV, 443 WebDAVs)."),
            Item::UploadUser => t!("The user name to log in with. Empty: none."),
            Item::UploadPassword => t!("Saved as plain text in the settings file (readable only by you on Linux/macOS). Empty: $RXMLTV_UPLOAD_PASSWORD, if set."),
            Item::UploadFolder => t!("The folder on the server. A leading / is an absolute path (FTP, SFTP); otherwise it is relative to the login folder. Folders are created (FTP, SFTP). WebDAV folders must exist. For smb the first part is the share, for nfs the exported folder."),
            Item::UploadName => t!("The file name on the server. Empty: the name of the output file."),
            Item::UploadKey => t!("SFTP: the SSH private key to log in with. Enter browses for the file, e types the path. Empty: log in with the password."),
            Item::UploadPassphrase => t!("SFTP: the passphrase of the SSH key, if it has one. Saved as plain text in the settings file."),
            Item::UploadInsecure => t!("Do not verify the TLS certificate (FTPS, https) or the SSH host key (SFTP). Only for servers you trust, e.g. a self-signed certificate."),
            Item::TuiServe => t!("Share the output file over HTTP while the terminal UI is open (see the Share tab). To share without the UI, run rxmltv --serve."),
            Item::ServePort => t!("The port of the HTTP server (1 to 65535). Ports below 1024 usually need extra rights. Changes apply at once."),
            Item::WebUi => t!("Serve the web UI, a guide browser for PC and phone, at the address of the HTTP server (next to the XMLTV file)."),
            Item::WebDir => t!("A folder with the web app of the GUI (rxmltv-gui built for the web). The server serves it at the address of the HTTP server instead of the built-in page, which stays at /classic. Empty: ~/.rxmltv/web, if it has an index.html."),
            Item::WebUser => t!("The user name for the login of the HTTP server (HTTP Basic login). It protects the web UI and the XMLTV file."),
            Item::PublicFile => t!("With a web password set, the XMLTV file itself is still served without a login (for players and apps that cannot log in). The web UI and everything else ask for the login."),
            Item::WebPassword => t!("The password for the login. Empty: no login, and the web UI cannot change favorites. Saved as plain text in the settings file (readable only by you on Linux/macOS); sent unencrypted over http. Empty: $RXMLTV_WEB_PASSWORD, if set."),
            Item::ServeBind => t!("The address the HTTP server listens on: 0.0.0.0 (all IPv4 networks), :: (all, including IPv6) or 127.0.0.1 (only this computer). The file is public to everyone who can reach it."),
            Item::UpdateTimes => t!("Service mode: the times of day (HH:MM, separated by commas) when the guide is updated, e.g. 04:30, 16:00. Empty: no scheduled update. A missed update is made up when the service starts."),
            Item::ServiceServe => t!("Service mode: also share the output file over HTTP (port and address as above)."),
            Item::Save => t!("Write these settings to the settings file. `rxmltv --config <file>` then uses them without the terminal UI."),
            Item::Run => t!("Start the update with the settings as they are now (saved or not), then the command and upload if set."),
            Item::UploadNow => t!("Upload the output file now, with a progress bar on the Upload tab."),
            Item::PurgeCache => t!("Delete every cached file, including the channel list (press Enter twice). The next update downloads everything again."),
        }
    }

    /// The heading shown above this item, when it is the first of a group.
    fn section(self) -> Option<&'static str> {
        match self {
            Item::Language => Some(t!("General")),
            Item::UseServer => Some(t!("Download")),
            Item::CleanCache => Some(t!("Cache")),
            Item::StripHdTv => Some(t!("Guide file (XMLTV)")),
            Item::GuideLayout => Some(t!("Display")),
            Item::NotifyColor => Some(t!("Notifications")),
            Item::PostCommand => Some(t!("After an update")),
            Item::UploadAuto => Some(t!("Upload")),
            Item::TuiServe => Some(t!("Sharing over HTTP")),
            Item::UpdateTimes => Some(t!("Service")),
            Item::Save => Some(t!("Actions")),
            _ => None,
        }
    }

    fn is_action(self) -> bool {
        matches!(self, Item::Save | Item::Run | Item::UploadNow | Item::PurgeCache | Item::NotifyTest)
    }

    fn is_flag(self) -> bool {
        matches!(
            self,
            Item::CleanCache
                | Item::CompressCache
                | Item::UseServer
                | Item::CachePictures
                | Item::StripHdTv
                | Item::KeepTitleNumbers
                | Item::KeepEmptyChannels
                | Item::NoImages
                | Item::RetryMissing
                | Item::RefreshChannels
                | Item::EnglishGenres
                | Item::SlovakGenres
                | Item::ShowCountry
                | Item::ShowLogos
                | Item::ShowPictures
                | Item::ShowQuality
                | Item::ShowNew
                | Item::ShowRerun
                | Item::HighlightPrimetime
                | Item::UploadAuto
                | Item::UploadInsecure
                | Item::TuiServe
                | Item::WebUi
                | Item::PublicFile
                | Item::NotifyPopup
                | Item::NotifySound
                | Item::NotifyApprise
                | Item::ServiceServe
        )
    }

    /// Typed into a one-line field.
    fn is_text(self) -> bool {
        matches!(
            self,
            Item::Days
                | Item::KeepDays
                | Item::PictureCacheDays
                | Item::Output
                | Item::CacheDir
                | Item::Concurrency
                | Item::FavoriteColor
                | Item::Primetime
                | Item::NotifyColor
                | Item::AppriseCommand
                | Item::AppriseUrls
                | Item::NotifyMinutes
                | Item::UpdateTimes
                | Item::PostCommand
                | Item::UploadHost
                | Item::UploadPort
                | Item::UploadUser
                | Item::UploadPassword
                | Item::UploadFolder
                | Item::UploadName
                | Item::UploadKey
                | Item::UploadPassphrase
                | Item::ServePort
                | Item::ServeBind
                | Item::WebDir
                | Item::WebUser
                | Item::WebPassword
        )
    }

    fn is_secret(self) -> bool {
        matches!(self, Item::UploadPassword | Item::UploadPassphrase | Item::WebPassword)
    }
}

fn flag_ref(item: Item, o: &mut Options) -> Option<&mut bool> {
    match item {
        Item::CleanCache => Some(&mut o.clean_cache),
        Item::CompressCache => Some(&mut o.compress_cache),
        Item::UseServer => Some(&mut o.use_server),
        Item::CachePictures => Some(&mut o.cache_pictures),
        Item::StripHdTv => Some(&mut o.strip_hd_tv),
        Item::KeepTitleNumbers => Some(&mut o.keep_title_numbers),
        Item::KeepEmptyChannels => Some(&mut o.keep_empty_channels),
        Item::NoImages => Some(&mut o.no_images),
        Item::RetryMissing => Some(&mut o.retry_missing),
        Item::RefreshChannels => Some(&mut o.refresh_channels),
        Item::EnglishGenres => Some(&mut o.english_genres),
        Item::SlovakGenres => Some(&mut o.slovak_genres),
        Item::ShowCountry => Some(&mut o.ui.show_country),
        Item::ShowLogos => Some(&mut o.ui.show_logos),
        Item::ShowPictures => Some(&mut o.ui.show_pictures),
        Item::ShowQuality => Some(&mut o.ui.show_quality),
        Item::ShowNew => Some(&mut o.ui.show_new),
        Item::ShowRerun => Some(&mut o.ui.show_rerun),
        Item::HighlightPrimetime => Some(&mut o.ui.highlight_primetime),
        Item::UploadAuto => Some(&mut o.upload.enabled),
        Item::UploadInsecure => Some(&mut o.upload.insecure),
        Item::TuiServe => Some(&mut o.tui_serve),
        Item::WebUi => Some(&mut o.web_ui),
        Item::PublicFile => Some(&mut o.public_file),
        Item::NotifyPopup => Some(&mut o.notify_popup),
        Item::NotifySound => Some(&mut o.notify_sound),
        Item::NotifyApprise => Some(&mut o.notify_apprise),
        Item::ServiceServe => Some(&mut o.service_serve),
        _ => None,
    }
}

fn flag_get(item: Item, o: &Options) -> bool {
    match item {
        Item::CleanCache => o.clean_cache,
        Item::CompressCache => o.compress_cache,
        Item::UseServer => o.use_server,
        Item::CachePictures => o.cache_pictures,
        Item::StripHdTv => o.strip_hd_tv,
        Item::KeepTitleNumbers => o.keep_title_numbers,
        Item::KeepEmptyChannels => o.keep_empty_channels,
        Item::NoImages => o.no_images,
        Item::RetryMissing => o.retry_missing,
        Item::RefreshChannels => o.refresh_channels,
        Item::EnglishGenres => o.english_genres,
        Item::SlovakGenres => o.slovak_genres,
        Item::ShowCountry => o.ui.show_country,
        Item::ShowLogos => o.ui.show_logos,
        Item::ShowPictures => o.ui.show_pictures,
        Item::ShowQuality => o.ui.show_quality,
        Item::ShowNew => o.ui.show_new,
        Item::ShowRerun => o.ui.show_rerun,
        Item::HighlightPrimetime => o.ui.highlight_primetime,
        Item::UploadAuto => o.upload.enabled,
        Item::UploadInsecure => o.upload.insecure,
        Item::TuiServe => o.tui_serve,
        Item::WebUi => o.web_ui,
        Item::PublicFile => o.public_file,
        Item::NotifyPopup => o.notify_popup,
        Item::NotifySound => o.notify_sound,
        Item::NotifyApprise => o.notify_apprise,
        Item::ServiceServe => o.service_serve,
        _ => false,
    }
}

/// The current value of a typed setting, as it is edited.
fn text_of(item: Item, o: &Options) -> String {
    match item {
        Item::Days => o.days.to_string(),
        Item::KeepDays => o.keep_days.to_string(),
        Item::PictureCacheDays => o.picture_cache_days.to_string(),
        Item::Output => o.output.clone(),
        Item::CacheDir => o.cache_dir.clone(),
        Item::Concurrency => o.concurrency.to_string(),
        Item::FavoriteColor => o.ui.favorite_color.clone(),
        Item::Primetime => crate::config::format_clock(o.ui.primetime),
        Item::PostCommand => o.post_command.clone(),
        Item::UploadHost => o.upload.host.clone(),
        Item::UploadPort => o.upload.port.map(|p| p.to_string()).unwrap_or_default(),
        Item::UploadUser => o.upload.username.clone(),
        Item::UploadPassword => o.upload.password.clone(),
        Item::UploadFolder => o.upload.folder.clone(),
        Item::UploadName => o.upload.remote_name.clone(),
        Item::UploadKey => o.upload.key_file.clone(),
        Item::UploadPassphrase => o.upload.key_passphrase.clone(),
        Item::ServePort => o.serve_port.to_string(),
        Item::ServeBind => o.serve_bind.clone(),
        Item::WebDir => o.web_dir.clone(),
        Item::WebUser => o.web_user.clone(),
        Item::WebPassword => o.web_password.clone(),
        Item::NotifyColor => o.ui.notify_color.clone(),
        Item::AppriseCommand => o.apprise_command.clone(),
        Item::AppriseUrls => o.apprise_urls.clone(),
        Item::NotifyMinutes => o.notify_minutes.to_string(),
        Item::UpdateTimes => {
            o.update_times.iter().map(|m| crate::config::format_clock(*m)).collect::<Vec<_>>().join(", ")
        }
        _ => String::new(),
    }
}

/// What the menu shows after the label.
fn value_text(item: Item, o: &Options) -> String {
    let flag = |on: bool| (if on { "[x]" } else { "[ ]" }).to_string();
    let or_none = |text: String| if text.is_empty() { t!("(none)").to_string() } else { text };
    let or_unset = |text: String| if text.is_empty() { t!("(not set)").to_string() } else { text };
    match item {
        Item::Language => o.language.name().to_string(),
        Item::Groups => match &o.groups {
            Some(groups) => groups.join(", "),
            None => t!("(none picked)").to_string(),
        },
        Item::Channels => match o.channels.len() {
            0 => t!("(none picked)").to_string(),
            n => t!("{count} picked", count = n),
        },
        Item::GenreColors => t!("{count} rules", count = o.ui.genre_colors.len()),
        Item::Combine => match o.combines.len() {
            0 => t!("(none)").to_string(),
            n => t!("{count} combinations", count = n),
        },
        Item::Imports => match o.imports.len() {
            0 => t!("(none)").to_string(),
            n => t!("{count} sources", count = n),
        },
        Item::KeepDays => match o.keep_days {
            0 => t!("none").to_string(),
            n => t!("{count} days", count = n),
        },
        Item::PictureCacheDays => t!("{count} days", count = o.picture_cache_days),
        Item::DownloadImages => match o.download_images.as_str() {
            "logos" => t!("logos only").to_string(),
            "all" => t!("logos and programme pictures").to_string(),
            _ => t!("off").to_string(),
        },
        Item::Graphics => {
            let detected = super::images::detect().map(|p| p.name()).unwrap_or("-");
            match o.ui.graphics.as_str() {
                "auto" => t!("auto (this terminal: {detected})", detected = detected),
                other => other.to_string(),
            }
        }
        Item::GuideLayout => match o.ui.layout() {
            "grid" => t!("grid (channels as columns)"),
            "timeline" => t!("timeline (channels as rows, time across)"),
            _ => t!("list"),
        }
        .to_string(),
        Item::UploadProtocol => o.upload.protocol.label().to_string(),
        Item::UploadPort => match o.upload.port {
            Some(port) => port.to_string(),
            None => t!("{port} (usual)", port = o.upload.protocol.default_port()),
        },
        Item::UploadPassword | Item::UploadPassphrase | Item::WebPassword => {
            if text_of(item, o).is_empty() {
                t!("(not set)").to_string()
            } else {
                "********".to_string()
            }
        }
        Item::PostCommand | Item::UploadHost | Item::UploadUser | Item::UploadFolder | Item::UploadKey => {
            or_unset(text_of(item, o))
        }
        Item::UploadName => {
            let own = text_of(item, o);
            if own.is_empty() {
                t!("(output file name)").to_string()
            } else {
                own
            }
        }
        Item::Days
        | Item::Output
        | Item::CacheDir
        | Item::Concurrency
        | Item::FavoriteColor
        | Item::Primetime
        | Item::ServePort
        | Item::ServeBind
        | Item::WebDir
        | Item::WebUser => text_of(item, o),
        Item::CleanCache
        | Item::CompressCache
        | Item::UseServer
        | Item::CachePictures
        | Item::StripHdTv
        | Item::KeepTitleNumbers
        | Item::KeepEmptyChannels
        | Item::NoImages
        | Item::RetryMissing
        | Item::RefreshChannels
        | Item::EnglishGenres
        | Item::SlovakGenres
        | Item::ShowCountry
        | Item::ShowLogos
        | Item::ShowPictures
        | Item::ShowQuality
        | Item::ShowNew
        | Item::ShowRerun
        | Item::HighlightPrimetime
        | Item::UploadAuto
        | Item::UploadInsecure
        | Item::TuiServe
        | Item::WebUi
        | Item::PublicFile
        | Item::NotifyPopup
        | Item::NotifySound
        | Item::NotifyApprise
        | Item::ServiceServe => flag(flag_get(item, o)),
        Item::NotifyRepeat => o.notify_repeat.label().to_string(),
        Item::NotifyScope => o.notify_scope.label().to_string(),
        Item::NotifyMinutes => t!("{minutes} min", minutes = o.notify_minutes),
        Item::NotifyColor => text_of(item, o),
        Item::AppriseCommand => text_of(item, o),
        Item::AppriseUrls => match crate::notify::split_urls(&o.apprise_urls).len() {
            0 => t!("(not set)").to_string(),
            n => t!("{count} URL(s)", count = n),
        },
        Item::UpdateTimes => or_none(text_of(item, o)),
        Item::Save | Item::Run | Item::UploadNow | Item::PurgeCache | Item::NotifyTest => String::new(),
    }
}

struct Edit {
    item: Item,
    input: Input,
    error: Option<String>,
}

pub struct SettingsTab {
    /// The scroll state of the drawn rows (items, headings and blank lines).
    state: ListState,
    /// The selected item: a position in ITEMS.
    index: usize,
    edit: Option<Edit>,
    picker: Option<Picker>,
    genres: Option<GenreEditor>,
    imports: Option<ImportEditor>,
    combine: Option<CombineEditor>,
    files: Option<FilePicker>,
    dirty: bool,
    /// Enter was pressed once on "Purge the cache now"; the next Enter does it.
    purge_armed: bool,
}

/// Checks and applies what was typed for a setting.
fn commit(item: Item, text: &str, o: &mut Options) -> Result<(), String> {
    let text = text.trim();
    let not_empty = |what: &str| {
        if text.is_empty() {
            Err(t!("{what} must not be empty.", what = what))
        } else {
            Ok(text.to_string())
        }
    };
    match item {
        Item::Days => o.days = crate::parse_positive(t!("Days"), text)?,
        Item::KeepDays => o.keep_days = crate::parse_range(t!("Keep previous days"), text, 0, 60)?,
        Item::PictureCacheDays => {
            o.picture_cache_days = crate::parse_range(t!("Delete pictures older than (days)"), text, 1, 365)?
        }
        Item::Concurrency => o.concurrency = crate::parse_concurrency(t!("Parallel downloads"), text)?,
        Item::Output => {
            let output = crate::util::expand_home(&not_empty(t!("The output file name"))?).to_string_lossy().to_string();
            // refuse a folder that cannot be made, and say why (a file has that name); a missing one is offered
            if let Some(folder) = crate::util::output_folder(&output) {
                if let crate::util::FolderState::BlockedByFile(file) = crate::util::folder_state(&folder) {
                    return Err(crate::util::blocked_message(&folder, &file));
                }
            }
            o.output = output;
        }
        Item::CacheDir => o.cache_dir = not_empty(t!("The cache folder"))?,
        Item::FavoriteColor => {
            if !config::valid_color(text) {
                return Err(t!("Not a colour: use a name like red, orange, lightblue, or #rrggbb.").to_string());
            }
            o.ui.favorite_color = text.to_ascii_lowercase();
        }
        Item::Primetime => {
            o.ui.primetime = crate::config::parse_clock(text)
                .ok_or_else(|| t!("The time must be HH:MM, for example 20:00.").to_string())?;
        }
        Item::NotifyColor => {
            if !config::valid_color(text) {
                return Err(t!("Not a colour: use a name like red, orange, lightblue, or #rrggbb.").to_string());
            }
            o.ui.notify_color = text.to_ascii_lowercase();
        }
        Item::AppriseCommand => o.apprise_command = not_empty(t!("The Apprise command"))?,
        Item::AppriseUrls => o.apprise_urls = text.to_string(),
        Item::NotifyMinutes => {
            o.notify_minutes = text
                .parse::<u32>()
                .ok()
                .filter(|m| (1..=1440).contains(m))
                .ok_or_else(|| t!("The number of minutes must be from 1 to 1440.").to_string())?;
        }
        Item::UpdateTimes => {
            let mut times = Vec::new();
            for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                times.push(
                    config::parse_clock(part).ok_or_else(|| t!("Times must look like 04:30, 16:00.").to_string())?,
                );
            }
            o.update_times = times;
        }
        Item::PostCommand => o.post_command = text.to_string(),
        Item::UploadHost => o.upload.host = text.to_string(),
        Item::UploadPort => {
            o.upload.port = if text.is_empty() {
                None
            } else {
                Some(
                    text.parse::<u16>()
                        .ok()
                        .filter(|p| *p > 0)
                        .ok_or_else(|| t!("The port must be a number from 1 to 65535.").to_string())?,
                )
            };
        }
        Item::ServePort => {
            o.serve_port = text
                .parse::<u16>()
                .ok()
                .filter(|p| *p > 0)
                .ok_or_else(|| t!("The port must be a number from 1 to 65535.").to_string())?;
        }
        Item::ServeBind => o.serve_bind = not_empty(t!("The HTTP address"))?,
        Item::WebDir => o.web_dir = text.trim().to_string(),
        Item::WebUser => o.web_user = not_empty(t!("The user name"))?,
        Item::WebPassword => o.web_password = text.to_string(),
        Item::UploadUser => o.upload.username = text.to_string(),
        Item::UploadPassword => o.upload.password = text.to_string(),
        Item::UploadFolder => o.upload.folder = text.to_string(),
        Item::UploadName => o.upload.remote_name = text.to_string(),
        Item::UploadKey => o.upload.key_file = text.to_string(),
        Item::UploadPassphrase => o.upload.key_passphrase = text.to_string(),
        _ => {}
    }
    Ok(())
}

impl SettingsTab {
    pub fn new() -> Self {
        SettingsTab { state: ListState::default(), index: 0, edit: None, picker: None, genres: None, imports: None, combine: None, files: None, dirty: false, purge_armed: false }
    }

    pub fn dirty(&self) -> bool {
        self.dirty
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn mark_saved(&mut self) {
        self.dirty = false;
    }

    pub fn captures_text(&self) -> bool {
        self.edit.is_some() || self.picker.is_some() || self.genres.is_some() || self.imports.is_some() || self.combine.is_some() || self.files.is_some()
    }

    pub fn hints(&self) -> &'static str {
        if let Some(picker) = &self.picker {
            picker.hints()
        } else if let Some(combine) = &self.combine {
            combine.hints()
        } else if let Some(imports) = &self.imports {
            imports.hints()
        } else if let Some(genres) = &self.genres {
            genres.hints()
        } else if self.files.is_some() {
            FilePicker::hints()
        } else if self.edit.is_some() {
            t!("Enter accept · Esc cancel")
        } else {
            t!("↑↓ move · Enter edit / toggle / open · ←→ change a number · s save · ? help · q quit")
        }
    }

    /// Called regularly (the channel picker waits for the server in the background).
    pub fn tick(&mut self) {
        if let Some(picker) = &mut self.picker {
            picker.tick();
        }
        if let Some(imports) = &mut self.imports {
            imports.tick();
        }
    }

    fn selected(&self) -> Item {
        ITEMS[self.index.min(ITEMS.len() - 1)]
    }

    pub fn on_key(&mut self, key: KeyEvent, o: &mut Options, handle: &Handle) -> Action {
        if let Some(picker) = self.picker.as_mut() {
            let outcome = picker.on_key(key, o);
            if outcome.changed {
                self.dirty = true;
            }
            if outcome.close {
                self.picker = None;
            }
            return Action::None;
        }

        if let Some(combine) = self.combine.as_mut() {
            let outcome = combine.on_key(key, o);
            if outcome.changed {
                self.dirty = true;
            }
            if outcome.close {
                self.combine = None;
            }
            return Action::None;
        }

        if let Some(imports) = self.imports.as_mut() {
            let outcome = imports.on_key(key, o);
            if outcome.changed {
                self.dirty = true;
            }
            if outcome.close {
                self.imports = None;
            }
            return Action::None;
        }

        if let Some(genres) = self.genres.as_mut() {
            let outcome = genres.on_key(key, o);
            if outcome.changed {
                self.dirty = true;
            }
            if outcome.close {
                self.genres = None;
            }
            return Action::None;
        }

        if let Some(picker) = self.files.as_mut() {
            match picker.on_key(key) {
                files::Outcome::Stay => {}
                files::Outcome::Cancel => self.files = None,
                files::Outcome::Chosen(path) => {
                    o.upload.key_file = path.to_string_lossy().to_string();
                    self.dirty = true;
                    self.files = None;
                }
            }
            return Action::None;
        }

        if let Some(edit) = self.edit.as_mut() {
            match key.code {
                KeyCode::Esc => self.edit = None,
                KeyCode::Enter => match commit(edit.item, &edit.input.value(), o) {
                    Ok(()) => {
                        let was_output = edit.item == Item::Output;
                        self.edit = None;
                        self.dirty = true;
                        if was_output {
                            return Action::CheckFolder; // ask whether to create the folder if it is missing
                        }
                    }
                    Err(message) => edit.error = Some(message),
                },
                _ => {
                    let _ = edit.input.handle(&key);
                    edit.error = None;
                }
            }
            return Action::None;
        }

        let armed = std::mem::take(&mut self.purge_armed); // any other key cancels it
        let last = ITEMS.len() as i64 - 1;
        let current = self.index as i64;
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.index = (current - 1).clamp(0, last) as usize,
            KeyCode::Down | KeyCode::Char('j') => self.index = (current + 1).clamp(0, last) as usize,
            KeyCode::PageUp => self.index = (current - 10).clamp(0, last) as usize,
            KeyCode::PageDown => self.index = (current + 10).clamp(0, last) as usize,
            KeyCode::Home | KeyCode::Char('g') => self.index = 0,
            KeyCode::End | KeyCode::Char('G') => self.index = last as usize,
            KeyCode::Char('s') => return Action::SaveConfig,
            KeyCode::Char('e') if self.selected() == Item::UploadKey => self.begin_edit(o),
            KeyCode::Left | KeyCode::Char('-') => self.adjust(o, -1),
            KeyCode::Right | KeyCode::Char('+') => self.adjust(o, 1),
            KeyCode::Enter | KeyCode::Char(' ') => return self.activate(o, handle, armed),
            _ => {}
        }
        Action::None
    }

    fn adjust(&mut self, o: &mut Options, delta: i64) {
        match self.selected() {
            Item::Days => o.days = (i64::from(o.days) + delta).clamp(1, 365) as u32,
            Item::KeepDays => o.keep_days = (i64::from(o.keep_days) + delta).clamp(0, 60) as u32,
            Item::PictureCacheDays => {
                o.picture_cache_days = (i64::from(o.picture_cache_days) + delta).clamp(1, 365) as u32
            }
            Item::DownloadImages => {
                const MODES: [&str; 3] = ["off", "logos", "all"];
                let at = MODES.iter().position(|m| *m == o.download_images).unwrap_or(0) as i64;
                o.download_images = MODES[(at + delta.signum()).rem_euclid(3) as usize].to_string();
            }
            Item::Concurrency => {
                o.concurrency = (o.concurrency as i64 + delta).clamp(1, crate::MAX_CONCURRENCY as i64) as usize
            }
            Item::UploadProtocol => o.upload.protocol = o.upload.protocol.step(delta as i32),
            Item::GuideLayout => o.ui.cycle_layout(),
            Item::Graphics => {
                const MODES: [&str; 4] = ["auto", "kitty", "iterm2", "off"];
                let at = MODES.iter().position(|m| *m == o.ui.graphics).unwrap_or(0) as i64;
                o.ui.graphics = MODES[(at + delta.signum()).rem_euclid(4) as usize].to_string();
            }
            Item::NotifyMinutes => o.notify_minutes = (i64::from(o.notify_minutes) + delta).clamp(1, 1440) as u32,
            Item::NotifyRepeat => o.notify_repeat = o.notify_repeat.flip(),
            Item::NotifyScope => o.notify_scope = o.notify_scope.flip(),
            Item::Language => {
                o.language = o.language.step(delta as i32);
                crate::i18n::set(o.language); // the whole interface switches at once
            }
            _ => return,
        }
        self.dirty = true;
    }

    fn begin_edit(&mut self, o: &Options) {
        let item = self.selected();
        self.edit = Some(Edit { item, input: Input::new(&text_of(item, o)), error: None });
    }

    fn activate(&mut self, o: &mut Options, handle: &Handle, armed: bool) -> Action {
        let item = self.selected();
        match item {
            Item::Groups | Item::Channels => {
                let kind = if item == Item::Groups { Kind::Groups } else { Kind::Channels };
                self.picker = Some(Picker::open(handle, o.cache_dir.clone(), o.strip_hd_tv, kind));
                Action::None
            }
            Item::GenreColors => {
                self.genres = Some(GenreEditor::open(o));
                Action::None
            }
            Item::Combine => {
                self.combine = Some(CombineEditor::open(o));
                Action::None
            }
            Item::Imports => {
                self.imports = Some(ImportEditor::open(o, handle.clone()));
                Action::None
            }
            Item::UploadKey => {
                self.files = Some(FilePicker::open(&o.upload.key_file));
                Action::None
            }
            Item::UploadProtocol | Item::GuideLayout | Item::Language | Item::NotifyRepeat | Item::NotifyScope | Item::Graphics | Item::DownloadImages => {
                self.adjust(o, 1);
                Action::None
            }
            Item::Save => Action::SaveConfig,
            Item::Run => Action::StartUpdate,
            Item::UploadNow => Action::StartUpload,
            Item::NotifyTest => Action::TestNotification,
            Item::PurgeCache => {
                if armed {
                    Action::PurgeCache
                } else {
                    self.purge_armed = true;
                    Action::Status(t!(
                        "This deletes ALL cached files in {path}. Press Enter again to do it, any other key to cancel.",
                        path = crate::util::expand_home(&o.cache_dir).display()
                    ))
                }
            }
            _ if item.is_text() => {
                self.begin_edit(o);
                Action::None
            }
            _ => {
                if let Some(flag) = flag_ref(item, o) {
                    *flag = !*flag;
                    self.dirty = true;
                }
                if item == Item::StripHdTv && !o.channels.is_empty() {
                    Action::Status(t!("Channel ids change with this option: check the picked channels again.").to_string())
                } else {
                    Action::None
                }
            }
        }
    }

    // ---------- drawing ----------

    pub fn draw(
        &mut self,
        f: &mut Frame,
        area: Rect,
        o: &Options,
        config_path: &Path,
        categories: &[(String, usize)],
    ) {
        if let Some(picker) = &mut self.picker {
            picker.draw(f, area, o);
            return;
        }
        if let Some(combine) = &mut self.combine {
            combine.draw(f, area, o);
            return;
        }
        if let Some(imports) = &mut self.imports {
            imports.draw(f, area, o);
            return;
        }
        if let Some(genres) = &mut self.genres {
            genres.draw(f, area, o, categories);
            return;
        }
        if let Some(picker) = &mut self.files {
            picker.draw(f, area);
            return;
        }

        let [list_area, info_area] = Layout::vertical([Constraint::Min(8), Constraint::Length(9)]).areas(area);

        // The rows: a heading (with a blank line above it) before each group, then the items of the group.
        let heading = Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD);
        let selected_item = self.index.min(ITEMS.len() - 1);
        let mut rows: Vec<ListItem<'static>> = Vec::new();
        let (mut selected_row, mut heading_row, mut last_heading) = (0, 0, 0);
        for (i, &item) in ITEMS.iter().enumerate() {
            if let Some(title) = item.section() {
                if !rows.is_empty() {
                    rows.push(ListItem::new(""));
                }
                last_heading = rows.len();
                rows.push(ListItem::new(Line::styled(format!("── {title} ──"), heading)));
            }
            if i == selected_item {
                selected_row = rows.len();
                heading_row = last_heading;
            }

            rows.push(if item.is_action() {
                let text = match item {
                    Item::Save => t!("> {label} to {path}", label = item.label(), path = config_path.display()),
                    _ => format!("> {}", item.label()),
                };
                ListItem::new(Line::styled(
                    format!("  {text}"),
                    Style::new().fg(Color::Green).add_modifier(Modifier::BOLD),
                ))
            } else {
                let mut spans = vec![Span::raw(format!("  {:<34}", item.label()))];
                if item == Item::FavoriteColor || item == Item::NotifyColor {
                    let color = if item == Item::FavoriteColor { &o.ui.favorite_color } else { &o.ui.notify_color };
                    spans.push(Span::styled("● ", Style::new().fg(parse_color(color))));
                }
                let value_style = if item.is_flag() { Style::new().fg(Color::Yellow) } else { Style::new() };
                spans.push(Span::styled(value_text(item, o), value_style));
                ListItem::new(Line::from(spans))
            });
        }
        let items = rows;

        // keep the heading of the selected group in view when its first item is selected
        self.state.select(Some(selected_row));
        if self.state.offset() > heading_row && selected_row <= heading_row + 1 {
            *self.state.offset_mut() = heading_row;
        }

        let title = if self.dirty {
            format!(" {} ", t!("Settings (unsaved changes)"))
        } else {
            format!(" {} ", t!("Settings"))
        };
        let list = List::new(items)
            .block(Block::bordered().title(title).border_style(Style::new().fg(Color::Cyan)))
            .highlight_style(selected_style())
            .highlight_symbol("▸ ");
        f.render_stateful_widget(list, list_area, &mut self.state);

        let lines = vec![
            Line::styled(self.selected().help(), Style::new().fg(Color::White)),
            Line::raw(""),
            Line::from(vec![
                Span::styled(t!("Writes: "), Style::new().fg(Color::Cyan)),
                Span::raw(config::selection_summary(o)),
            ]),
            Line::from(vec![
                Span::styled(t!("Command: "), Style::new().fg(Color::Cyan)),
                Span::raw(config::command_line(o)),
            ]),
            Line::from(vec![
                Span::styled(t!("From the saved file: "), Style::new().fg(Color::Cyan)),
                Span::raw(format!("rxmltv --config {}", config_path.display())),
            ]),
        ];
        f.render_widget(
            Paragraph::new(lines).wrap(Wrap { trim: false }).block(Block::bordered().title(format!(" {} ", t!("About this setting")))),
            info_area,
        );

        if let Some(edit) = &self.edit {
            let popup = centered(area, area.width.saturating_sub(8).min(80), 6);
            f.render_widget(Clear, popup);
            let block = Block::bordered()
                .title(format!(" {} ", edit.item.label()))
                .border_style(Style::new().fg(Color::Yellow));
            let inner = block.inner(popup);
            f.render_widget(block, popup);

            let width = inner.width.saturating_sub(1) as usize;
            let spans = if edit.item.is_secret() { edit.input.masked_spans(width) } else { edit.input.spans(width) };
            let mut lines = vec![Line::from(spans)];
            lines.push(match &edit.error {
                Some(message) => Line::styled(message.clone(), Style::new().fg(Color::Red)),
                None => Line::raw(""),
            });
            lines.push(Line::styled(t!("Enter accepts, Esc cancels"), Style::new().fg(Color::DarkGray)));
            f.render_widget(Paragraph::new(lines), inner);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_checked() {
        let mut o = Options::default();
        assert!(commit(Item::Days, "3", &mut o).is_ok());
        assert_eq!(o.days, 3);
        assert!(commit(Item::Days, "0", &mut o).is_err());
        assert!(commit(Item::Days, "abc", &mut o).is_err());
        assert_eq!(o.days, 3); // unchanged after a mistake
        assert!(commit(Item::Concurrency, " 8 ", &mut o).is_ok());
        assert_eq!(o.concurrency, 8);
        // typing cannot go beyond what the arrow keys allow
        assert!(commit(Item::Concurrency, "64", &mut o).is_ok());
        assert!(commit(Item::Concurrency, "65", &mut o).is_err());
        assert_eq!(o.concurrency, 64);
    }

    #[test]
    fn an_output_folder_blocked_by_a_file_is_refused() {
        let dir = std::env::temp_dir().join(format!("rxmltv-test-{}-output-folder", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("epg");
        std::fs::write(&file, "x").unwrap();

        let mut o = Options::default();
        let blocked = file.join("guide.xml");
        let error = commit(Item::Output, blocked.to_string_lossy().as_ref(), &mut o).unwrap_err();
        assert!(error.contains("is a file, not a folder"), "{error}");
        assert_eq!(o.output, Options::default().output); // not changed

        // a folder that merely does not exist is accepted (the app offers to create it)
        let missing = dir.join("new-folder").join("guide.xml");
        commit(Item::Output, missing.to_string_lossy().as_ref(), &mut o).unwrap();
        assert!(o.output.ends_with("guide.xml"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn paths_must_not_be_empty() {
        let mut o = Options::default();
        assert!(commit(Item::Output, "   ", &mut o).is_err());
        assert!(commit(Item::Output, "guide.xml.gz", &mut o).is_ok());
        assert_eq!(o.output, "guide.xml.gz");
        assert!(commit(Item::CacheDir, "", &mut o).is_err());
    }

    #[test]
    fn ports_and_colours_are_checked() {
        let mut o = Options::default();
        assert!(commit(Item::UploadPort, "2121", &mut o).is_ok());
        assert_eq!(o.upload.port, Some(2121));
        assert!(commit(Item::UploadPort, "0", &mut o).is_err());
        assert!(commit(Item::UploadPort, "99999", &mut o).is_err());
        assert_eq!(o.upload.port, Some(2121));
        assert!(commit(Item::UploadPort, "", &mut o).is_ok());
        assert_eq!(o.upload.port, None);

        assert!(commit(Item::FavoriteColor, "Pink", &mut o).is_ok());
        assert_eq!(o.ui.favorite_color, "pink");
        assert!(commit(Item::FavoriteColor, "no", &mut o).is_err());
        assert_eq!(o.ui.favorite_color, "pink");
    }

    #[test]
    fn upload_texts_are_stored() {
        let mut o = Options::default();
        commit(Item::UploadHost, " ftp.example.com ", &mut o).unwrap();
        commit(Item::UploadPassword, "secret", &mut o).unwrap();
        commit(Item::PostCommand, "gzip -k {file}", &mut o).unwrap();
        assert_eq!(o.upload.host, "ftp.example.com");
        assert_eq!(o.upload.password, "secret");
        assert_eq!(o.post_command, "gzip -k {file}");
        assert_eq!(value_text(Item::UploadPassword, &o), "********"); // never shown
        assert_eq!(text_of(Item::UploadHost, &o), "ftp.example.com");
    }

    #[test]
    fn every_flag_has_a_reference() {
        let mut o = Options::default();
        for item in ITEMS {
            assert_eq!(flag_ref(item, &mut o).is_some(), item.is_flag());
        }
    }

    #[test]
    fn flags_show_as_check_boxes() {
        let mut o = Options::default();
        assert_eq!(value_text(Item::NoImages, &o), "[ ]");
        o.no_images = true;
        assert_eq!(value_text(Item::NoImages, &o), "[x]");
        assert_eq!(value_text(Item::ShowRerun, &o), "[x]"); // on by default
    }

    #[test]
    fn the_item_list_is_complete() {
        // every item appears exactly once
        for (i, a) in ITEMS.iter().enumerate() {
            for b in &ITEMS[i + 1..] {
                assert!(a != b);
            }
        }
    }
}
