# Progress on this branch

## Steps 1–7 on `arena/9a5bbbc3-hearth` (game console, launch stages, play time, keyboard, errors, worlds, Modrinth)

Implemented in order, one commit per step (Steps 3+4 combined at the owner's
request), each verified by CI on Linux/Windows (macOS when runners were
available; macOS jobs were repeatedly cancelled in the runner queue by GitHub
capacity, never by a code failure):

1. Game Java process starts with `CREATE_NO_WINDOW`; stdout/stderr go to a
   timestamped log in `<instance>/logs` (10 newest kept). Non-zero exit shows
   "Game exited with code N" with an Open log button.
2. Play button shows the launch stage: "Checking files (done/total)",
   "Starting Java", "Game running"; disabled while launching.
3. Play time per instance (`play_seconds` in instance metadata), shown on
   cards as "Played 3 h 12 min" / "Never played".
4. Arrow keys move focus/selection between cards, Enter presses Play, Esc
   closes dialogs and the world view.
5. Download errors name the file and the reason; Copy error button copies the
   full error text; empty Home shows "Create your first instance".
6. Clicking a card opens its world list (`saves` folders with `level.dat`,
   newest first, `icon.png` at 64×64 or a placeholder; `level.dat` is never
   parsed). On 1.20+ a world click launches with `--quickPlaySingleplayer`
   and the folder name; older versions show guidance instead.
7. Modrinth "Mods & packs" section in the instance view: search (type,
   Minecraft version and loader facets), newest matching version, primary
   file, SHA-512 (SHA-1 fallback) verification before install, required
   dependencies one level deep listed in a confirm dialog, installs recorded
   in `modrinth-installed.json` and removable from the installed list. Mods
   need a loader; resource packs do not. No accounts, no API key, no icons.

### Not verified — needs a real Windows desktop

CI cannot cover these; do not treat them as verified:

* No console window opens next to the game; the log file is written and
  Open log opens it.
* Launch stage text on the Play button during a real launch.
* Play time accumulating on cards after real sessions, including a crash.
* Keyboard navigation (arrows, Enter, Esc) with real focus behavior.
* Copy error button pasting the full error; empty-state button opening the
  dialog.
* Card click opening worlds; `icon.png` rendering; clicking a world opening
  that world in-game on 1.20+ via `--quickPlaySingleplayer` with the folder
  name. **If the game does not open the world by folder name, check the
  Minecraft Wiki launch-argument page for whether it expects the folder name
  or the display name, switch to whichever works, and report which.**
* Modrinth against the real API (the sandbox cannot reach
  `api.modrinth.com`; response parsing is covered by mock-server tests):
  search results, installing a mod and a resource pack into a real game
  (visible in-game), required-dependency installs, hash verification against
  real files, HTTP 429 handling live, and removal taking effect in-game.

Start-up path is unchanged by these steps (Modrinth and world scanning happen
only on demand), so start-up time should not regress; no start-up measurement
was taken on Windows hardware for this branch.

---

Branch `arena/5e0f5ef6-hearth`, based on `3564d4d`. This file records what was
changed, what was verified and how, and what is still open. The manual checks
that remain are in `TEST_PLAN.md`.

## What changed

* **Launcher UI** (`crates/app`): the UI moved into a library crate and was
  rewritten. Every control now does something: instance create/select/clone/
  export/delete, version search/filter/assign, account sign-in/import/remove,
  console, settings with file pickers and Validate buttons, and a launch bar
  that names what is blocking a launch. Icons are drawn in code. Delete
  actions ask for confirmation. Reduce motion turns off interface animation
  and smooth scrolling.
* **Sign-in** (`crates/auth`, `helper`): paths are resolved explicitly, Prism's
  real `accounts.json` (format version 3) is read, token files are validated
  before import, and a helper request is checked before any event is emitted.
* **Windows** : the Java version checks and the sign-in helper are started
  with `CREATE_NO_WINDOW`.
* **Packaging**: `packaging/windows/hearth.iss` and the `Windows installer`
  workflow build, install, check and uninstall the installer; the helper's
  license text ships in `licenses/`.
* **Dependencies**: `rfd` 0.17 for file dialogs (xdg-desktop-portal on Linux).
  The committed lock file builds on Rust 1.88.0.
* **Docs**: README, DECISIONS and PERFORMANCE were updated.

## Verified

| Check | Result | Where |
| --- | --- | --- |
| Format, `cargo test --workspace`, clippy on Linux, Windows, macOS | pass | `Build and test` |
| Linux start-up under Xvfb with software OpenGL | pass | `Build and test` |
| Helper protocol against a mock server | pass | `Build and test` |
| Silent install, installed file layout, Start menu shortcut, silent uninstall with no leftovers | pass | `Windows installer` |
| Launch of the installed build on Windows | **not verified** | the runner has no OpenGL 2.0+ |
| `cargo check --workspace --all-targets --locked` on Rust 1.88.0 | pass | temporary probe workflow |
| Reduce motion at start-up | pass | unit test in `crates/app` |
| Reduce motion toggle, including the saved value | pass | local harness |
| Layout at 1100 x 760, 850 x 620 and 2x scale | reviewed | local harness |

The local harness uses the real egui crate with stubbed windowing, file
dialogs, keyring and HTTP, so it shows layout and state handling only.

New unit tests in `crates/app` cover version search, Java version parsing,
client ID validation, the launch blockers, installed-version detection, the
Validate errors and Reduce motion.

## Start-up timing

`first_frame_submitted` is the time from process entry to the end of the first
egui update. It is not the time until the window is visible.

| Measurement (release build, software GL under Xvfb) | Base `3564d4d` | This branch |
| --- | --- | --- |
| 15 launches in one job, p50 | 48.7 ms | 51.6 ms |
| Same, second job | not run | 43.6 ms |
| Page cache dropped before each of 5 launches, p50 | 269.7 ms | 281.3 ms |

The before and after jobs ran on different runner machines, and job-to-job
variation is about as large as the difference, so this shows no regression
beyond noise. It says nothing about the 200 ms warm / 500 ms cold targets on
the target Windows hardware; see `PERFORMANCE.md`.

## Not verified

* Anything that needs a real desktop, a real account or Mojang access: the
  installer on a GPU machine, the file dialogs, sign-in, Prism and token file
  import, and launching the game. These are listed in `TEST_PLAN.md`.
* The start-up targets in `PERFORMANCE.md`.

## Decisions for the owner

* **Console window for the game on Windows.** The game's Java is started
  without `CREATE_NO_WINDOW`, so a console window opens next to the game.
  Hiding it is a one-line change; it was left alone because it changes what
  the user sees on the main path.
* **Launch check in the installer workflow.** It cannot pass on GitHub-hosted
  Windows runners. It is recorded as not verified and the workflow continues
  with the uninstall check. A software OpenGL build on the runner would make a
  real launch check possible.

## Temporary files removed

`.github/workflows/probe.yml` and `scripts/probe` were one-off measurement
tools and are deleted on this branch.
