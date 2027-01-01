# The graphical client (rxmltv-gui)

`gui/` is a graphical client of rxmltv made with [egui](https://www.egui.rs/): a **desktop app** (Linux, macOS, Windows,
FreeBSD), a **web app** (WebAssembly) that the rxmltv server serves itself, and an **Android app** (not tested). It has the tabs of the
terminal UI: Now, Guide (list of channels, programmes of a day, details with the picture), Favorites, Notifications, Search,
Settings (every setting, with the help texts of the terminal UI), Update and Upload. It is a client: the guide, the settings and the
update live in an rxmltv server (`rxmltv --serve`, `rxmltv --service`, or the Share tab of the terminal UI), which it talks to over
the same JSON API as the built-in web page. As there, Update, Upload and Settings need the web password.

## Why egui

The wish was one framework for the web, the desktop and mobile on all systems including FreeBSD. In order of preference:

| | web | Linux / macOS / Windows | FreeBSD | Android | iOS |
|---|---|---|---|---|---|
| [nsh.dev](https://nsh.dev) | yes | yes | **not a target** | yes | yes |
| [gpui.rs](https://www.gpui.rs) | experimental | yes | not tested | no | experimental |
| [egui](https://www.egui.rs/) | yes | yes | yes, through winit (X11/Wayland) | yes | no |

nsh.dev does not list FreeBSD, GPUI has no mobile support and does not test FreeBSD, so egui (eframe) is used. iOS is the one
platform nothing here covers; the web app works in Safari on an iPhone though.

egui and eframe are pinned to 0.31.1: their API changes with nearly every release, and 0.31 builds with Rust 1.81 and newer
(Debian 13 has 1.85).

## Build and run

The GUI is its own crate (`gui/`, with its own workspace), so building rxmltv never builds it.

```sh
cd gui
cargo run --release            # the desktop app
```

On the first start it asks for the address of the server (`http://192.168.1.10:8080`) and, if the server has a password, the
user and the password; they are remembered.

**Linux** needs X11 or Wayland and OpenGL (Mesa). **FreeBSD**: `pkg install rust pkgconf`, then the same; run it under X11 or Wayland
with a working Mesa. **Windows** and **macOS** need nothing more.

### The web app

```sh
cargo install trunk
rustup target add wasm32-unknown-unknown
cd gui && trunk build --release        # writes gui/dist
mkdir -p ~/.rxmltv/web && cp -r dist/* ~/.rxmltv/web/
```

Restart rxmltv: the server now serves the web app at its address (`/`), and the built-in page stays at `/classic`. Another folder:
`--web-dir`, the setting `web_dir` (Settings > Web UI files folder). The web app needs no server address and no login of its own:
the browser asks for the password the server wants. The releases have `rxmltv-web.tar.gz` to unpack into that folder.

### Android (not tested)

```sh
cargo install cargo-apk
rustup target add aarch64-linux-android
cd gui && cargo apk build --release --lib --target aarch64-linux-android
```

It needs the Android SDK and NDK (`ANDROID_HOME`, `ANDROID_NDK_ROOT`) and a key to sign a release build with: make one with `keytool -genkeypair
-keystore rxmltv.keystore -alias rxmltv -keyalg RSA -keysize 2048 -validity 10000` and give it to cargo-apk with the environment
variables `CARGO_APK_RELEASE_KEYSTORE` and `CARGO_APK_RELEASE_KEYSTORE_PASSWORD`. The CI makes a new key for every build, unless the
repository has the secrets `ANDROID_KEYSTORE_B64` (the keystore, base64) and `ANDROID_KEYSTORE_PASSWORD`; only builds signed with the
same key install over each other. The entry point is `android_main` in `gui/src/lib.rs`. The
app is the same as the desktop one: it asks for the address of the server. A server on plain http needs the app to be allowed to use
cleartext traffic, or an https proxy in front of the server.

## Not in it (yet)

Pictures need the server to be reachable with the same login; alerts for programmes about to start (the web page and the terminal UI
show them; the GUI lists the notifications only); channel order and the import editor of the web page and the terminal UI (the
settings lists are edited as text).

The Guide has the three layouts (list, grid, timeline: the button above the programmes switches). The **Server** tab (desktop and Android)
sets the address and the login, and keeps the last servers used.
