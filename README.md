# lineage-rust

A Lineage II Chronicle 4 client written in Rust on top of [wgpu](https://wgpu.rs): engine, renderer,
network protocol (C4, protocol 656) and the in-game interface. It runs natively on desktop, in the
browser (WebAssembly + WebGPU) and on mobile (iOS, Android), and ships with a companion bot
(Tauri + React).

**Play it in your browser: [play.unkbot.com](https://play.unkbot.com)** (Chrome or Edge with WebGPU). No install needed;
the demo connects to the L2Killer server, so you log in with an L2Killer account.

The repository **contains no game files and needs none of the original DLLs**. It reads the data of
a C4 client you already own: maps, meshes, textures, animations, `.dat` tables, `.ini`/`.int` files
and UnrealScript `.u` packages.

> **Legal notice.** Independent, non-profit project, not affiliated with NCSoft or Epic Games.
> "Lineage" is a trademark of NCSoft. You need your own copy of the C4 client; the game data belongs
> to its owners. The code reimplements observed behaviour for interoperability.

| | |
|---|---|
| Platforms | macOS (Apple Silicon, Metal) is the tested target. Windows/Linux through wgpu are not validated yet. Web, iOS and Android are experimental. |
| Language | Rust stable 1.95, edition 2024 |
| Status | Work in progress: login, lobby, world, movement, combat, and most C4 windows work; not everything is ported |
| License | MIT (vendored UE2 readers: Canastra Source License 1.0) |

## Screenshots

Captured from the web build running in Chrome at [play.unkbot.com](https://play.unkbot.com).

![Town with other players, effects and the classic C4 interface](screenshots/crowd.jpg)

| | |
|---|---|
| ![Login lobby](screenshots/lobby.jpg) | ![Character selection](screenshots/character-select.jpg) |
| ![Walking in town](screenshots/town.jpg) | ![Map and inventory windows](screenshots/windows.jpg) |

## Requirements

- Rust **1.95** or newer (`rustup toolchain install 1.95.0`)
- A Lineage II **C4 client folder** on disk (the one that contains `system/`, `maps/`,
  `animations/`, `textures/`, `systextures/`, ...)
- A C4 (protocol 656) server to log in to. Without one you can still explore the world offline.

Per platform you also need:

| Target | Extra tools |
|---|---|
| Web | Python 3, `wasm-bindgen-cli` 0.2.128, the `wasm32-unknown-unknown` target, a browser with WebGPU and OffscreenCanvas in Workers (Chrome/Edge) |
| iOS | Xcode command line tools, the `aarch64-apple-ios` (device) or `aarch64-apple-ios-sim` (simulator) target |
| Android | Android SDK + NDK, `cargo-apk` 0.10.0, the `aarch64-linux-android` target |
| Bot | Node.js 22, pnpm 10 |

Positional sound (skills, voices, steps and monsters heard from where they are) goes through OpenAL. On Windows
put a 64-bit `OpenAL32.dll` beside the executable, for instance `bin/Win64/soft_oal.dll` of
[OpenAL Soft](https://github.com/kcat/openal-soft/releases) under that name: the one in the game client's `system`
folder is 32-bit and cannot be loaded. Without the library these sounds still play, at the loudness their distance
gives, but with no direction.

## Quick start (desktop)

```sh
git clone https://github.com/w3nder/lineage-rust.git
cd lineage-rust
export KILLER_CLIENT_DIR=/path/to/your/c4/client     # folder with system/, maps/, animations/...
cargo build --release -p killer
./target/release/killer                                # login -> character selection -> world
```

The first build takes a while (wgpu). On machines with little RAM use
`CARGO_INCREMENTAL=0 cargo build -j2 --release -p killer`.

### No server? Run it offline

```sh
./target/release/killer --tile 22_22          # open a map tile (Giran) without networking
./target/release/killer --tile 22_22 --demo   # Giran town centre with a crowd of 300 characters
./target/release/killer --lobby login         # lobby screens with synthetic data
```

### Connecting to a server

The login server address (host and port) is edited with the gear button on the login screen and
saved to:

- macOS: `~/Library/Application Support/killer/config.toml`
- Windows: `%APPDATA%\killer\config.toml`
- Linux: `~/.config/killer/config.toml`

```toml
[login]
host = "your.server.example"
port = 2106
```

Type the account and password in the login form. `KILLER_ACCOUNT` pre-fills the account name.
Credentials are never written to logs.

### Command line options

| Option | What it does |
|---|---|
| `--client <dir>` / `KILLER_CLIENT_DIR` | Path to the C4 client folder |
| `--client-url <url>` / `KILLER_CLIENT_URL` | Read the client on demand from an HTTP bucket instead of a local folder (see [Hosting the client data](#hosting-the-client-data)) |
| `--client-token <token>` / `KILLER_CLIENT_TOKEN` | Optional `Authorization: Bearer` token for that bucket |
| `--tile 22_22` | Open one map tile offline |
| `--demo`, `--demo-crowd N` | With `--tile`: stress scene with N characters (default 300) |
| `--lobby login\|servers\|characters\|create` | Open a lobby screen with synthetic data |
| `--hud classic\|modern` | Original C4 interface or the modern theme; the choice is remembered |
| `--chronicle c4\|interlude` / `KILLER_CHRONICLE` | Asset set to use; `interlude` also speaks protocol 746 (Interlude, L2J Mobius), `c4` stays on protocol 656; without it an Interlude client folder is detected at startup and treated as `interlude` (a client downloaded in the app needs a restart) |
| `--hour 12` | Fix the time of day |
| `--screenshot out.png` | Render one frame, save it and exit |

`RUST_LOG=killer=info,killer_world=info` prints what arrives from the server (tables, shortcuts,
inventory, skills, unhandled or malformed packets).

### Controls

- Left click: move / select. Drag with any button: orbit the camera. Wheel: zoom.
- The C4 Alt shortcuts open the windows (`Alt+V`, `Alt+K`, `Alt+T`, `Alt+X`, `Alt+B`, `Alt+C`, ...).
- `F1`-`F12` use the shortcut bar, `Alt+F1`-`Alt+F10` switch its page.
- `F12` saves a screenshot to `~/Pictures/killer/`.

## Web (WebAssembly + WebGPU)

A hosted build of this client runs at [play.unkbot.com](https://play.unkbot.com). To run your own:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.128 --locked
python3 scripts/web.py run            # builds the wasm and serves http://127.0.0.1:8080
```

With rustup installed the script always builds with 1.95.0, whichever `cargo` comes first on the `PATH`. Without
rustup it uses the `cargo` it finds, which needs the wasm target.

Open `http://127.0.0.1:8080` in Chrome or Edge and pick your C4 client folder with the
"open client folder" button. The files are read locally in the browser; nothing is uploaded.
`/?mode=demo` opens the offline Giran preview; `/?mode=demo&crowd=300&varied=1` fills it with 300 equipped characters
of every race, which is the scene used to measure loading and frame times. When `clientUrl` is set in
`web/config.mjs` the page starts by itself in the saved interface style; `/?gate=1` shows the entry screen instead.
`/?lobby=login|servers|characters|create` opens that lobby screen with synthetic data and no server.

A hosted client downloads only the `lobby` list of `web/preload-lobby.json` before the login screen. The rest follows in
the background: its `characters` list, its `effects` list (spells and dropped items), what earlier visits opened,
`web/preload.json`, then everything else. A file the lobby reads that is missing from the list still works, but is read
from the server while the screen waits for it. Spell effects, sounds and dropped items never hold up the picture: what
isn't there yet starts a little later, or not at all once its spell is over.

On iPhone and iPad the hosted client reads byte ranges on demand. It skips the
disk-backed game files, prepared map cache and bulk background downloads.
Use `?stream=1` to test that path in any WebGPU browser.

The web login uses the iOS sign-in panel for both mouse and touch.
The Controls selector on the entry screen defaults to Auto. A coarse primary pointer
selects the same touch controls as iOS. Use `?ui=mobile` or `?ui=desktop` to override
this on hybrid devices, or `?mode=demo&ui=mobile` to try the touch layout offline.
Landscape gives the shortcut bar the most room. On narrow screens the 12 slots wrap
into two rows. Drag the left stick to move, pinch to zoom, and hold a shot on
the bar to toggle automatic use. Target cycles through living, attackable NPCs
less than 900 units away, nearest first. This does not extend attack range. Tap Community Board buttons to follow links and
swipe the page to scroll. The offline board only demonstrates navigation.

Browsers cannot open raw TCP sockets, so online play goes through a small WebSocket gateway. Run it
in a second terminal, pointing at the login and game servers:

```sh
KILLER_LOGIN_TARGET=your.server.example:2106 \
KILLER_GAME_TARGET=your.server.example:7777 \
cargo run --release -p killer-gateway -- --origin http://127.0.0.1:8080
```

It listens on `127.0.0.1:8081`, the default gateway in `web/config.mjs`. `--origin` accepts a
comma-separated list of allowed origins.

To publish a static build:

```sh
python3 scripts/web_dist.py --client-url https://your-bucket.example/c4 --gateway wss://play.example.com/gw
```

The output goes to `dist/web`. `workers/gateway` is the same gateway as a Cloudflare Worker
(`npm install && npx wrangler deploy` after editing the placeholders in `wrangler.toml`; set the
session secret with `npx wrangler secret put SESSION_SECRET` if you enable `REQUIRE_LOGIN`).
Remote hosting requires HTTPS/WSS; do not expose the development server as production.

## iOS

```sh
rustup target add aarch64-apple-ios-sim aarch64-apple-ios
sh scripts/ios_bundle.sh                        # simulator build -> target/ios/Killer.app
sh scripts/ios_bundle.sh aarch64-apple-ios      # device build
```

Set `KILLER_IOS_LOGIN_HOST` at build time for an iPhone dedicated to a private server.
This overrides the saved login host on iOS and uses port 2106. A private IPv4 address
also enables a greeting check on the login screen. Allow Local Network access when
prompted. The check sends no credentials. The game server address returned at login
must also be reachable from the phone.

The app reads game files from `Documents/L2Killer` in its data container. For a local
install, sign the device build with an Apple Development identity and a matching
embedded provisioning profile. The default script signature is ad hoc, which is
suitable for the simulator. After installing the development build, copy the client
directory before first launch (the source folder should contain `system`, `maps`, etc.):

```sh
xcrun devicectl device copy to --device "$UDID" --domain-type appDataContainer \
  --domain-identifier "$BUNDLE_ID" --source "$KILLER_CLIENT_DIR" --destination Documents/L2Killer
```

Alternatively, set `KILLER_CLIENT_URL` (and optionally `KILLER_CLIENT_TOKEN`) at build time
to download assets on launch. `.github/workflows/ios.yml` builds an `.ipa` in CI.

## Android

```sh
rustup target add aarch64-linux-android
cargo install cargo-apk --locked --version 0.10.0
export ANDROID_NDK_ROOT=/path/to/ndk
cargo apk build -p killer --lib
adb install -r target/debug/apk/Killer.apk
# From the directory containing your existing L2Killer folder:
adb shell run-as dev.killer.client mkdir -p files
COPYFILE_DISABLE=1 tar -cf - L2Killer | adb shell -T run-as dev.killer.client tar -xf - -C files
```

Use an ARM64 device with about 7 GB free. Install Android SDK Platform 34,
build tools and an NDK supporting API 34. Launch after the import finishes.
The APK contains no game data. The debug import above uses app-private storage.
Updating with the same signing key keeps the files. Uninstalling removes them.
Existing readable imports under Android/data/dev.killer.client/files/L2Killer
also work. The native client uses Interlude on the private LAN (192.168.2.186:2106)
and the same touch controls as iOS. To test offline, build with
`KILLER_ANDROID_DEMO=1 cargo apk build -p killer --lib` for the Giran demo.
Rebuild without that variable to restore login.

The debug build is unoptimised. For playing, optimise it and keep it debuggable, because the import needs `run-as`:

```sh
CARGO_PROFILE_DEV_OPT_LEVEL=3 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_DEBUG_ASSERTIONS=false \
  CARGO_PROFILE_DEV_OVERFLOW_CHECKS=false cargo apk build -p killer --lib
```

Both apps turn with the phone, upright too. Lock the rotation in the system to keep one way up.

For release builds use `cargo apk build --release -p killer --lib`.
`cargo-apk` needs a release keystore (`CARGO_APK_RELEASE_KEYSTORE` and
`CARGO_APK_RELEASE_KEYSTORE_PASSWORD`); see `.github/workflows/android.yml` for a complete example.

## Bot (Tauri + React)

`apps/killer-bot-ui` is a desktop bot that speaks the same protocol, built on `killer-bot-core`
(session, automation) and `killer-bot-script` (script language).

```sh
cd apps/killer-bot-ui/ui
pnpm install
pnpm build                                      # type-check, tests and the production bundle
cd ..
ui/node_modules/.bin/tauri dev                  # run in development
ui/node_modules/.bin/tauri build                # package (.app/.dmg on macOS, NSIS on Windows)
```

The bot needs only the `.dat` tables and icons from the client. Point it at a local client with
`KILLER_CLIENT_DIR`, or at a bucket with `KILLER_CLIENT_URL`. Passwords are stored in the system
keychain, or read from `KILLER_BOT_PASSWORD` when no keychain is available.

Without `pnpm build` the bot still compiles, so the workspace builds and tests in a fresh checkout, but it
shows a stand-in page. `tauri build` refuses to package it that way.

## Command line tools

```sh
cargo run --release -p killer-cli -- --help
```

Subcommands: `login` (test a login against a server), `package`, `texture`, `object`, `level`,
`system` (inspect client files), `census` and `render` (headless capture of a map tile).

## Hosting the client data

The web, mobile and bot builds can read the client over HTTP instead of from a local folder.
`scripts/client_upload.py` generates the `manifest.json` and uploads a client folder to an
S3-compatible bucket (Cloudflare R2) with the `aws` CLI:

```sh
R2_ACCOUNT_ID=... R2_BUCKET=... R2_PREFIX=c4 python3 scripts/client_upload.py --client "$KILLER_CLIENT_DIR"
```

Use the resulting base URL as `KILLER_CLIENT_URL` / `--client-url` / `clientUrl` in
`web/config.mjs`. No default bucket is configured in this repository: you host your own copy of
the client, under your own responsibility.

## Country flags and bot developers beside names

The browser client shows a small flag before the name of everybody on a public list, `/live-api/tv/countries` of the same
site (or `countries` in `config.mjs`): `{"countries":{"LT":["Name","Another"],"PL":["Third"]}}`, with ISO 3166-1 codes. It is
read every three minutes while players can have names. A server without the list (404) is asked once, and there are no flags
then. The player can switch them off with "Flags" on the Game page of the options. `scripts/flags.sh` makes the picture of
all flags.

The same answer may have `"developers":{"KKK":["Name","Another"]}`: bots and the public name of whoever runs them (3 to 12
letters or digits). Each gets a line "by KKK" over its title, while playing and while watching, also with the flags switched
off. A bot whose title already says so gets no second line.

## Health of a targeted player

The game never shows the HP of a player outside your party. While watching (`?watch=`), the target window has an HP bar
for them if the stream says how much they have: a `StatusUpdate` with the attributes `0x5401` (HP) and `0x5402` (max HP),
0 of 0 to take it back. Without them, as from an older server, there is no bar.

## Clicking somebody while watching

The page around `?watch=` can post `{type:'channels',names:[…]}` with everybody it can switch to. The mouse then lights up those
people, in the party window and in the picture, and a click or tap posts `{type:'pick',name}` back. Switching is up to the page.
Without a list nobody can be clicked.

## Settings while watching

A viewer's graphics and sound are not the player's: `?watch=` ignores the saved `option.ini` and builds one from
`{detail:'low'|'medium'|'high',distance:'near'|'normal'|'far'|'farthest',frames:0|60|30,sound:0–1,music:0–1}` (`web/page-state.mjs`).
The page around it can post `{type:'options',value:{…}}`. The client replaces anything invalid or missing with its default, keeps the result
in `killer.viewer-options`, applies it without a reload and posts `{type:'options',value}` back. It also posts that once at the start.
An empty `value` resets everything.

## Project layout

```
login server --Blowfish--> l2-net --> game server --XOR C4--> l2-net (typed packets)
                                                                  |
                     killer-world (entities, clock, target, inventory, skills, party, movement)
                                                                  |
C4 client --> l2-crypto --> ue2-package / ue2-assets / ue2-level --> l2-catalog --> killer-assets
                                                                  |
                     killer-render (wgpu: BSP, terrain, static and skinned meshes, materials, UI pass)
                                                                  |
                     killer-ui (the game windows: status, chat, target, shortcuts, inventory, ...)
                                                                  |
                     apps/killer (window, input, camera, main loop)
```

| Crate | Purpose |
|---|---|
| `ue2-core`, `ue2-package`, `ue2-assets`, `ue2-level`, `l2-crypto`, `l2-catalog` | Unreal Engine 2 readers vendored from CanastraEngine, with the changes listed in [`crates/VENDORED.md`](crates/VENDORED.md) |
| `l2-dat` | Readers for the `.dat` tables (`npcgrp`, `armorgrp`, `weapongrp`, `skillgrp`, `systemmsg`, ...) |
| `l2-net` | C4 protocol 656: login (Blowfish, RSA), game (XOR with rolling key), all packets |
| `killer-world` | World state and engine rules: movement, session, inventory, chat, animation, party, pets |
| `killer-assets` | The game client as a data source: catalog, scene, characters, animation, options |
| `killer-render` | wgpu renderer: materials, GPU skinning, lighting, fog, sky, 2D UI pass, headless capture |
| `killer-ui`, `killer-font` | The interface: bitmap fonts, draw lists, frames, and one module per window |
| `killer-platform`, `killer-download` | Platform glue and on-demand client download |
| `killer-bot-core`, `killer-bot-script` | Bot engine and its scripting language |
| `apps/killer` | The client (desktop, iOS, Android) |
| `apps/killer-web` | The WebAssembly build of the client; `web/` holds the page that loads it |
| `apps/killer-gateway` | WebSocket-to-TCP gateway for the web client |
| `apps/killer-cli` | Inspection and capture tools |
| `apps/killer-bot-ui` | The bot (Tauri + React) |

## Tests

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
node --test web/*.test.mjs
# A viewer sends nothing, and picture and mouse match at every density. Needs Chromium, a served build with game files and two channels.
node scripts/viewer_check.mjs http://localhost:8000/ FirstChannel SecondChannel
```

The renderer's tests draw on the graphics card. `Headless` opens it once per process and shares it, so they can run in
parallel. Don't open another `wgpu::Instance` in a test: several at once can lock up NVIDIA's driver on Linux.

Tests that read real game data are marked `#[ignore]` and need the client:

```sh
KILLER_CLIENT_DIR=/path/to/your/client cargo test --workspace --no-fail-fast -- --ignored
```

Many were written against the C4 client or against reference scripts that are not in this repository. Those say what
they need, as in `#[ignore = "needs the C4 client: ..."]`, and fail without it. Set `KILLER_INTERLUDE_DIR` to the same
folder to include the tests that ask for it. With the 2007 Interlude client, on Linux, every ignored test without a
reason passes. If one fails, something broke.

## Contributing

- Work on a branch and open a pull request.
- No `unsafe`; `unwrap()`/`expect()` only in tests; no clippy warnings.
- Never commit game files or credentials.

## Licenses

Original code is under the MIT license ([`LICENSE`](LICENSE)). The vendored CanastraEngine crates
are under the Canastra Source License 1.0 ([`crates/LICENSE-CANASTRA`](crates/LICENSE-CANASTRA));
details in [`crates/VENDORED.md`](crates/VENDORED.md). Game data is not part of this repository.
The flags in `web/art/flags.webp` are made from [flag-icons](https://github.com/lipis/flag-icons) (MIT, [`web/art/flags-license.txt`](web/art/flags-license.txt)).
