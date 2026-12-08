# Manual test plan

GitHub Actions cannot exercise a real desktop. The Windows runners have no
OpenGL 2.0+, the Linux runner has no display or GPU, and the build sandbox has
no Microsoft or Mojang network access. This plan lists what a person on a real
machine has to check before the work on this branch is called done.

## Before you start

* Windows 10/11 x64 with a graphics driver that provides OpenGL 2.0+.
* Java 17+ for the sign-in helper, and a personal MSA Client ID (see README,
  "Standalone personal MSA client").
* A Microsoft account that owns Minecraft: Java Edition.
* An installer built from this branch: GitHub Actions > **Windows installer** >
  the run for the branch > artifact `Hearth-Windows-Installer`, or a tagged
  release. The installer is not code-signed, so SmartScreen shows an
  unknown-publisher warning.
* Prism Launcher with a signed-in Microsoft account, if the Prism import is to
  be tested.

## What CI already covers

* Formatting, `cargo test --workspace` and clippy on Linux, Windows and macOS.
* A Linux start-up under Xvfb with software OpenGL (`--smoke-test`).
* The sign-in helper's protocol against a mock server.
* The Windows installer: silent install, the installed file layout, the Start
  menu shortcut, and silent uninstall with no leftovers. The launch check is
  recorded as **not verified**, because the runner has no OpenGL 2.0+.

## 1. Install and first launch

1. Run the installer with default options. Expect a per-user install that asks
   for no administrator rights.
2. Start Hearth from the Start menu. Expect one window with the sidebar (Home,
   Versions, Accounts, Console, Settings) and the launch bar at the bottom, and
   no console window flashing at any point.
3. Open Settings > About. The data directory is shown there.

## 2. Home and instances

1. Click **New instance**. Expect a new instance named "World 1" with no
   version, and the launch bar to show "Choose a version first".
2. Click that warning. Expect the Versions screen.
3. Select the instance, then use **Clone**, **Export** and **Delete**.
   * Clone copies the instance, including its worlds.
   * Export writes a `.hearth.zip` into `<data directory>/exports`.
   * Delete asks "Permanently delete this instance?" and removes it only after
     **Delete permanently**.
4. With no instance selected, Clone, Export and Delete stay disabled and say
   "Select an instance first" on hover.

## 3. Versions

1. The official list loads (this needs access to Mojang). Expect a line such as
   "Showing 40 of 120 versions." under the list.
2. Type in the search box and switch between All, Releases, Snapshots and
   Alpha / Beta. Expect the list to narrow, and "No version matches this
   search." when nothing matches.
3. Click a version. Expect "<instance> now uses <version>." and the row to be
   marked as the chosen one.
4. Scroll the list with the wheel. The scroll bar stays visible.
5. Press **Reload**. Expect the list to be fetched again.
6. Resize the window to 850 x 620. Expect the filters to wrap onto their own
   row and nothing to overlap.

## 4. Accounts

1. With no client ID configured, **Sign in with Hearth** is disabled and says
   "Add your MSA Client ID in Settings > Sign-in first".
2. Add the client ID in Settings, then click **Sign in with Hearth**. Expect a
   code, **Copy code** and **Open Microsoft sign-in**. Finish in the browser;
   Hearth continues on its own.
3. Expect the account to show **Connected**, with **Use this account** and
   **Sign out**.
4. **Import from Prism** lists the Microsoft accounts in Prism's
   `accounts.json`; import one. Prism's file is only read.
5. **Temporary token file import**: choose a file with **Browse…**, then
   **Validate and import token file**. After a successful import Hearth offers
   to delete the file; **Keep the file** leaves it.
6. **Sign out** removes the account from Hearth's keychain only.

## 5. Settings

1. **Validate sign-in setup** reports the client ID, the helper jar and the
   Java version. An empty or malformed client ID is named in the message.
2. **Validate Prism folder** reports how many Microsoft accounts the folder's
   `accounts.json` has, and rejects a folder without one.
3. **Validate Java** reports the major version of the chosen Java executable,
   and rejects a path that is not a file.
4. Change RAM, JVM arguments and the instance name; restart Hearth and confirm
   the values were kept.
5. **Browse…** next to the helper jar, helper Java and archive fields opens a
   file dialog.
6. Turn on **Reduce motion**. Expect scrolling and hover/selection animation to
   be instant. Turn it off again, restart, and confirm the choice persisted.
7. Change the accent. Expect the launch button and the selection color to
   change.

## 6. Launching the game

1. With an instance, a version and a connected account, **Let's play** is
   enabled. Click it.
2. Expect a progress bar while files download, the button to read
   "Preparing…", then "Playing" while the game runs.
3. Open Console. Expect the game's output, with access tokens redacted.
   **Copy all** and **Clear console** work.
4. Close the game. Expect the launch bar to return to "Let's play".
5. Disconnect the network and launch again with everything already downloaded.
   An unexpired session launches; an expired one does not.
6. Check whether a black console window appears next to the game (see "Known
   issues" below).

## 7. Window size and scaling

1. At 850 x 620 every screen is usable and the launch bar is visible.
2. At 150% and 200% display scaling, text and icons are sharp and nothing is
   clipped.

## 8. Start-up time

Follow `PERFORMANCE.md`. The 200 ms warm / 500 ms cold targets are unverified.

## 9. Uninstall

Run the uninstaller. Expect the program folder and shortcuts to be removed and
the worlds, settings and keychain accounts to remain.

## 10. Linux and macOS

* Linux: file dialogs need an `xdg-desktop-portal` backend or `zenity`. Account
  storage needs an unlocked Secret Service keychain.
* macOS: account storage uses the Keychain. Check the file dialogs and the
  window at Retina scaling.

## Known issues to confirm or decide

* **Console window for the game on Windows.** Hearth starts the game's Java
  without `CREATE_NO_WINDOW` (the sign-in helper and the Java version checks do
  use it), so Windows opens a console window next to the game. Say if it
  should be hidden.
* **No real desktop run.** Sections 1 to 9 are unverified on a real machine.
  The layout was only reviewed in seeded renders from a local harness that
  uses the real egui with stubbed windowing, file dialogs, keyring and HTTP.
