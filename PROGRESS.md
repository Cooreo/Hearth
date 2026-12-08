# Progress on this branch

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
