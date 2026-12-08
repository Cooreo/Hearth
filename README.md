# Hearth

A quiet, native Minecraft: Java Edition launcher. Rust + egui/eframe, OpenGL (glow),
with a separate MinecraftAuth Java sign-in adapter. No browser shell, bundled web
server, or embedded Microsoft credentials.

## Build

Install **stable Rust**, a C/C++ linker, and **Java 17+** for the sign-in helper.
The helper library itself targets Java 8; the Hearth adapter targets Java 17.

```sh
cargo test --workspace
cargo build --release -p hearth
# Gradle 8.14.3, or another compatible Gradle 8 installation:
gradle -p helper installDist
```

On Linux, install `pkg-config libxkbcommon-dev libxkbcommon-x11-0 libwayland-dev libdbus-1-dev` and an
OpenGL driver. An unlocked Secret Service keychain (GNOME Keyring or equivalent)
is required for account storage. macOS uses Keychain; Windows uses Credential
Manager. Windows x64 builds statically link the CRT.

CI portable bundles include the helper next to the executable; extract the entire
archive, preserving `lib/` and `licenses/`. A Java 17+ installation is still needed
for standalone sign-in. For a source build, run `target/release/hearth`
(`hearth.exe` on Windows). The UI shows its exact data
directory under **Settings**. Copy **the contents** of `helper/build/bundle/` there:

```text
<data directory>/
  auth-helper.jar
  lib/                          # keep all dependency jars beside the helper
    MinecraftAuth-5.0.2.jar
    ...
```

The helper intentionally uses ordinary dependency jars instead of shading the
LGPL library. It can be rebuilt/replaced independently. CI uploads the native
portable platform bundles as well as a separate helper artifact.
Hearth looks for `auth-helper.jar` in this order: the path set in **Settings >
Sign-in**, the per-user data directory, the folder next to the executable
(portable bundle and installed build), and in a development build the Gradle
output under `helper/build/`.

## Sign in

A Microsoft account that owns **Minecraft: Java Edition** is mandatory. There is
no demo, cracked, arbitrary-name, or ownership-bypass login.

### Import from Prism

**Accounts > Import from Prism** reads Prism Launcher's own account list,
`accounts.json` (format version 3) in Prism's data folder:

* Windows: `%APPDATA%\PrismLauncher` (Scoop: `%USERPROFILE%\scoop\persist\prismlauncher`)
* Linux: `$XDG_DATA_HOME/PrismLauncher` (default `~/.local/share/PrismLauncher`;
  Flatpak: `~/.var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher`)
* macOS: `~/Library/Application Support/PrismLauncher`

If Prism keeps its data somewhere else, set the folder in **Settings > Prism
import**. Hearth lists the Microsoft accounts it finds and imports the one you
choose. The file is only read.

The import takes the cheapest route that produces a session Hearth can trust:

1. An unexpired Minecraft access token is checked against Minecraft Services
   (profile and Java ownership) and used as is.
2. If that token is missing, expired or rejected, Hearth renews the session
   through the sign-in helper with the Microsoft refresh token. This needs
   Java 17+, the helper, and the **same** MSA Client ID the token was issued to.

A refresh token is bound to the application that obtained it. If Prism's
`msa-client-id` differs from the Client ID in Settings, Hearth says so: it
imports a still-valid token but warns that it cannot renew it, and it refuses
to renew an expired one ("This session was created with another client ID. Use
Sign in via Hearth instead."). Nothing is saved if any step fails.

### Token file import

**Accounts > Temporary token file import** reads a JSON file you choose. It
accepts a Prism `accounts.json` with exactly one Microsoft account, a single
Prism account object, a MinecraftAuth session, or a flat object with a
Minecraft access token (`access_token`, `accessToken`, `minecraft_access_token`
or `token`, with optional `expires_at`, `refresh_token` and `client_id`).
**A Microsoft OAuth token is not a Minecraft access token**; the file is
rejected if Minecraft Services does not accept the token for both profile and
Java ownership, or if Hearth cannot renew it. The file is only read. After a
successful import Hearth offers to delete it and never deletes without your
confirmation.

### Standalone personal MSA client

1. Register/configure a **public client application supporting personal Microsoft
   accounts and device-code flow**. Start at
   <https://developer.microsoft.com/en-us/identity>. Microsoft may route personal
   app registration through its identity platform portal. No tenant-specific ID,
   client secret, paid Azure cloud service, or server is required by Hearth.
2. Enable public-client/device-code flow and personal Microsoft accounts (or both
   organizational and personal accounts). Minecraft/Xbox API access for a custom
   application may require Microsoft's approval. Creating a client ID alone does
   **not** guarantee Minecraft API access.
3. Put the application/client ID in **Settings > Sign-in > MSA Client ID**, or set
   `MSA_CLIENT_ID` in the environment before starting Hearth. Environment wins.
4. Install the helper bundle as above; ensure `java` is on PATH. The helper requires
   Java 17+ (its executable can be set separately in **Settings > Sign-in**),
   independently of the Java runtime selected for an old game version.
5. Click **Sign-in via Hearth**, open the displayed Microsoft URL, and enter the code.

Hearth always passes the client ID explicitly. It never borrows a launcher client
ID or silently uses MinecraftAuth's predefined client. The helper selects the
library's `MICROSOFT_ONLINE_COMMON` environment. A 403 is terminal, not a retry loop:
check application approval/configuration or switch modes.

The serialized library session and game tokens live **only in your OS keychain**.
Settings contain no credentials. Signing out removes the account from Hearth's
keychain account collection, not from your Microsoft account. Imported source
files are never rewritten; a token file is deleted only if you confirm the
offer that follows a successful import.

### Offline behavior

A previously verified, **unexpired** keychain session can use downloaded files
without online validation. A standalone session is refreshed on launch; an
unexpired existing token can be used when refresh fails with a network error or timeout.
Server authentication/ownership refusals never enable cached-session fallback. Expired or
missing sessions show **Account Expired** / sign-in instructions, never a made-up
identity. Token expiry is read from the library/import, **not assumed to be 24h**.

Minecraft metadata, libraries, assets, logging configuration, natives, and Java
runtimes are downloaded only from allowlisted Mojang/Minecraft HTTPS origins,
including redirects. Cached files are SHA-1 checked; old Maven libraries use the
official `.sha1` sidecar. Six download workers resume partial files and deduplicate
shared asset destinations. If a required file is missing offline, the launch
fails with an actionable download error rather than launching an incomplete game.

## Using Hearth

* **Home:** create isolated instances, select one, clone it (including worlds), or
  export a `.hearth.zip` backup into `<data>/exports`.
* **Versions:** search/filter releases, snapshots, alpha and beta from the official
  version manifest. Clicking a version assigns it to the selected instance.
* **Accounts:** connect multiple accounts and choose which to launch with.
* **Console:** bounded, in-memory game stdout/stderr with access-token redaction.
* **Settings:** instance name, RAM, one JVM argument per line, game Java override,
  sign-in client ID and helper paths, Prism data folder, accent, reduced motion,
  and archive import.

Only import trusted instance archives: mods and JVM arguments can execute code.
Extraction rejects traversal and symlinks; instance imports have a 16 GB expanded
size budget. Close the game before cloning/exporting worlds to avoid inconsistent
backups. The UI disables those operations while its game process is running.

## Startup and profiling

```sh
RUST_LOG=info target/release/hearth --trace-startup
```

`first_frame_submitted` measures process-entry to completion of the first egui
update, **not OS-compositor presentation or click latency**. Before that update,
Hearth reads only a small settings file, creates the native window, and paints
procedural art. No network, Java process, keychain access, directory scan, image
decoding or async runtime is on that path. Background work begins after the first
update. The initially hidden window avoids an unpainted white surface.

The 200 ms warm / 500 ms cold target has **not been verified on the requested
Windows hardware**. See `PERFORMANCE.md` for an honest measurement procedure.
There are no continuous ambient animations; egui sleeps until input, progress, or
background results request a repaint. No external textures, Mojang art or fonts
are included. The block landscape is original procedural vector art.

## Status and limitations

This is a first native implementation, not completion of the entire three-milestone
roadmap. Implemented: official vanilla metadata/install/launch paths, isolated
instances with clone/import/export, OS-keychain accounts, helper login/refresh,
Prism `accounts.json` import, token file import, search/filter, themes, console,
and CI.

**Not implemented:** Fabric/Quilt/NeoForge/Forge installers, Modrinth browser,
`.mrpack`, dependency updates, instance icons, 3D skins/capes, screenshot
gallery, server ping/list, news, rich crash diagnosis, animated screen transitions,
parallax and launch particles. No inactive menu entries pretend otherwise.
A real owned-account interactive end-to-end launch and GPU/startup benchmarking
must be performed on a desktop; this restricted build sandbox has neither a
display nor Microsoft/Mojang network access. Do not treat metadata unit fixtures as
proof that all historical clients work on every modern GPU/OS.
See `PROGRESS.md` for what was verified on this branch and `TEST_PLAN.md` for
the manual checks that remain.

## Helper wire protocol

One JSON request per stdin line, one event per stdout line. Every command requires
`client_id`, including `profile` and `refresh`:

```json
{"command":"login","client_id":"YOUR-PERSONAL-CLIENT-ID"}
{"command":"import","client_id":"YOUR-PERSONAL-CLIENT-ID","refresh_token":"..."}
{"command":"refresh","client_id":"YOUR-PERSONAL-CLIENT-ID","session":{}}
{"command":"profile","client_id":"YOUR-PERSONAL-CLIENT-ID","session":{}}
```

The last two examples require a real serialized library session instead of `{}`.
Events: `device_code`, `progress`, `session`, `profile`, `error`. Session events
contain the full MinecraftAuth serialization plus launch metadata. Never capture
real session output in logs or commit it. An `error` event carries a stable
`code` (`msa_invalid_client`, `msa_invalid_grant`, `not_owned`, `timeout`,
`network`, `invalid_request`, ...) so the launcher can explain the failure
without guessing; no credential value is ever written to an event. The helper
is started with an explicit working directory (Hearth's data folder), stderr is
discarded by Rust, requests time out, and early helper termination is handled
gracefully.

## License

Hearth's original code: MIT. MinecraftAuth 5.0.2: LGPL-3.0-or-later, source at
<https://github.com/RaphiMC/MinecraftAuth/tree/v5.0.2>. Dependency licenses must
accompany redistributed binaries; see `THIRD_PARTY.md`. Minecraft is a trademark
of Mojang/Microsoft. This project is independent and unaffiliated.
