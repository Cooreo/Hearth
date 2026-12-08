# Engineering decisions

* **Scope transparency:** ship real vanilla launcher paths first. Do not add
  decorative buttons for unimplemented roadmap features or call the full mission
  complete. README tracks gaps explicitly.
* **Authentication protocol boundary:** only MinecraftAuth performs Microsoft,
  Xbox and Minecraft token exchange/refresh. Rust may validate an imported game
  token against Minecraft Services, but never relabels an OAuth access token.
* **Prism import:** Hearth reads the format Prism actually writes, checked
  against Prism's `launcher/minecraft/auth` sources (`AccountList::loadV3`,
  `AccountData::resumeStateFromV3`): `<data folder>/accounts.json` with
  `formatVersion` 3, `msa-client-id`, `msa.refresh_token` and `ygg.token`.
  Only that file is read, never written. The earlier `profiles/*/auth_token.json`
  guess and the four-field camelCase "Prism token" were wrong and are removed;
  the Windows default folder is `%APPDATA%\PrismLauncher`, not
  `%APPDATA%\prism-launcher` (Prism wiki, data locations).
* **Expiry conflict:** the strict safety requirement wins: expired/missing tokens
  cannot launch offline. No assumption of a universal 24-hour lifetime.
* **Imported refresh:** an unexpired Minecraft access token is validated against
  Minecraft Services and used as is (cheapest valid route, no Java needed). A
  missing, expired or rejected token is renewed only through the helper's
  `import` command, which performs a real MinecraftAuth refresh with the
  configured client ID. A refresh token issued to another client ID is never
  used: Hearth says so plainly instead of failing later. Hearth never fabricates
  a library session from loose token fields.
* **Storage:** keyring holds a versioned, chunked account collection (including full session JSON);
  settings hold only non-secret UI/instance configuration. Tokens are not logged.
* **Client configuration:** every helper command must provide a personal-account
  public client ID. The library is explicitly configured for the common tenant;
  no built-in launcher ID or tenant-specific identifier is used. Public app
  registration and Minecraft API approval are external prerequisites, not things
  Hearth can grant or bypass.
* **Java:** official metadata's javaVersion is authoritative. Old metadata lacking
  this field uses Java 8 / jre-legacy, never a version-number heuristic. Unsupported
  official runtime platforms require a user-supplied matching Java executable.
* **Helper packaging:** Java 17 adapter, pinned MinecraftAuth 5.0.2 (Java 8 minimum
  checked from v5.0.2 gradle.properties). Ordinary replaceable dependency jars
  accompany the executable jar rather than shading LGPL code.
* **GUI API:** egui/eframe 0.33.3 is pinned to an inspected stable API and Rust 1.88
  baseline. The current upstream latest release was checked (0.38.0); upgrading
  is deliberately not mixed with first implementation. CI uses latest stable Rust.
* **Startup:** only the settings cache is read on the UI startup path. The much
  larger manifest cache is loaded by the post-first-update worker. The trace
  describes submission timing, not a fabricated physical presentation benchmark.
* **Network:** synchronous blocking I/O lives exclusively on workers. Six download
  threads, checksum verification, bounded helper output, no async runtime before
  the first update. UI changes arrive over channels and explicitly wake egui.
* **Settings:** a single lazy writer preserves edit order and avoids competing
  writes to the same temporary file. UI never joins an I/O worker.
* **Original visuals:** procedural block/pixel art avoids asset decoding, external
  fonts, licensing ambiguity, and large startup allocations. The Reduce motion
  setting turns off interface animation and smooth scrolling. No perpetual
  background animation burns idle CPU.
* **Build environment:** static.rust-lang.org, crates.io, Maven, release-asset blob
  hosts, Microsoft and Mojang are inaccessible from this sandbox. A local Rust
  formatter/compiler was installed through npm-distributed Rust components;
  dependency builds run on GitHub-hosted CI. Log blob downloads are also blocked,
  so CI publishes sanitized build diagnostics through the GitHub Checks API.

* **Windows credential size:** session JSON is split into <=900-byte UTF-8 chunks,
  with a keychain-only generation index committed last. This fits native credential
  blob limits, handles Unicode, preserves the previous generation on write failure,
  and deletes obsolete secret chunks after successful replacement. No token spill
  file is used as a fallback. Tests use an in-memory fault-injecting vault.

* **Refresh failure classification:** cached tokens are allowed only on network
  unavailability/timeouts, never on server refusals (including 403), malformed
  helper output, or ownership denial. Helper pipe writes also run under the
  overall process deadline, so a child that never reads stdin cannot hang a worker.
* **Two Java selections:** the optional game Java override is separate from the
  helper's Java 17+ path, so playing Java 8 games cannot break authentication.
* **Explicit sign-in only:** the "auto" authentication mode and its silent
  Prism import at startup are removed. Importing an account is now a deliberate
  action on the Accounts screen, and the mode selector that only fed that
  behaviour is gone rather than left as a dead control.
* **Token files:** the reader accepts Prism account lists, single Prism account
  objects, MinecraftAuth sessions and flat token objects, and rejects anything
  Minecraft Services does not accept. It only reads the file; after a
  successful import it asks before offering to delete it. Prism's own
  `accounts.json` is never offered for deletion, because that would sign the
  user out of Prism.
* **Plain-language failures:** keychain, network and process errors are logged
  with their raw text for diagnostics and replaced in the UI by a message that
  names the exact path or setting to change. No OS error code reaches the UI.

* **Windows installer:** Inno Setup packages the launcher together with
  `auth-helper.jar` and its `lib/` folder. Installation is per-user with no
  elevation, no bundled Java downloads, no sign-in automation and no
  code-signing claim. The workflow builds both components from the checked-out
  commit (no pinned run IDs), then tests silent install, a real launch of the
  installed executable and silent uninstall with no leftovers. Shortcuts carry
  an explicit working directory so child processes never inherit an
  uninstalled or deleted folder. Tagged versions publish the tested installer
  and its SHA-256 checksum to the GitHub Release. Uninstall intentionally
  retains worlds, settings and OS-keychain accounts.
* **Helper process independence:** the sign-in helper is started with an
  explicit working directory (Hearth's own data folder, created if missing) and
  its Java and jar paths are checked before the process is spawned. Windows
  fails `CreateProcess` with "The system cannot find the path specified. (os
  error 3)" when the inherited working directory no longer exists or when the
  program path contains a missing directory; both were reproduced on a Windows
  runner. Paths are resolved from the executable location, the data folder or
  an explicit absolute setting, never from the process working directory.
* **Console windows on Windows:** the Java version checks and the sign-in
  helper are started with `CREATE_NO_WINDOW`, because the launcher is a
  windowed program. The game process is started without it; whether the
  game's console window should be hidden is left to the owner.
* **Installer launch check:** GitHub-hosted Windows runners provide only
  OpenGL 1.1, so the installed launcher cannot open a window there. The
  installer workflow records the launch check as not verified and still fails
  on any other launch error.
