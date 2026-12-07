# Engineering decisions

* **Scope transparency:** ship real vanilla launcher paths first. Do not add
  decorative buttons for unimplemented roadmap features or call the full mission
  complete. README tracks gaps explicitly.
* **Authentication protocol boundary:** only MinecraftAuth performs Microsoft,
  Xbox and Minecraft token exchange/refresh. Rust may validate an imported game
  token against Minecraft Services, but never relabels an OAuth access token.
* **Prism ambiguity:** the requested per-profile token schema is supported as a
  compatibility format, not represented as Prism's universal real schema.
  Common `accounts.json` layouts are not silently parsed. No fabricated
  'Prism-version fixtures' claim compatibility with files we did not obtain.
* **Expiry conflict:** the strict safety requirement wins: expired/missing tokens
  cannot launch offline. No assumption of a universal 24-hour lifetime.
* **Imported refresh:** a loose four-field token export does not contain the full
  MinecraftAuth chain or a safe client configuration. It is not converted into a
  fake library session. Refresh imports in Prism or use standalone login.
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
  fonts, licensing ambiguity, and large startup allocations. Reduced-motion flag
  disables progress animation. No perpetual background animation burns idle CPU.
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
  absolute Java path and an explicit working directory. Windows fails
  `CreateProcess` with "The system cannot find the path specified. (os error 3)"
  when the inherited working directory no longer exists, which is what an
  extracted-and-cleaned portable bundle or a stale shortcut produces.
