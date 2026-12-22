# Flash Monitors

<p align="center"><img src="logo.png" alt="Flash Monitors logo" width="128"></p>

Plays fullscreen games on any monitor: when a game starts, Flash Monitors makes its monitor
the primary display (and switches your iCUE profile, if you like), then switches back when
the last game closes.

Flash Monitors is the Rust version of GameMonitor, with a new blue design in dark or light mode. It reads
the same `settings.json` and icon cache, so your games and choices carry straight over.

<p align="center">
  <img src="docs/screenshots/games.png" alt="Flash Monitors games list in dark and light mode" width="720">
</p>

<p align="center">
  <img src="docs/screenshots/settings.png" alt="Flash Monitors settings in dark and light mode" width="49%">
  <img src="docs/screenshots/settings-more.png" alt="Flash Monitors backup, updates and about settings in dark and light mode" width="49%">
</p>

<p align="center">
  <img src="docs/screenshots/monitors.png" alt="Flash Monitors displays panel with refresh rates in dark and light mode" width="49%">
</p>

## Download

Get `FlashMonitors-Setup-x.y.z.exe` from the
[latest release](https://github.com/planetpannett/flash-monitors/releases/latest) and run it.
Once installed, **Settings → Updates → Check now** finds and installs newer versions for you.

## Building

1. **Install Rust** (once): download and run `rustup-init.exe` from https://rustup.rs and
   accept the defaults. If it says the Visual Studio C++ build tools are missing, let it
   install them (or install "Build Tools for Visual Studio" with **Desktop development
   with C++**).
2. Open a new Command Prompt in this folder and run `build.bat`, or:

   ```
   cargo build --release
   ```

   The first build downloads the libraries and takes a few minutes; later builds are quick.
3. The program is `target\release\FlashMonitors.exe` (`build.bat` also copies it to `dist\`).

## Setup wizard (.exe) – recommended

Run `build-installer.bat` to build `dist\FlashMonitors-Setup-1.0.4.exe`. It only needs Rust: the
setup is Flash Monitors' own program (`FlashMonitorsSetup.exe`, same look as the app) with
FlashMonitors.exe packed inside it, so it's one file to share.

The wizard has a sidebar with the steps – Welcome → Location → Options → Install → Finish:

* **Welcome** – if Flash Monitors (or GameMonitor) is already on the PC, a blue note says which
  version and that it'll be closed, removed and updated, with your settings kept.
* **Location** – defaults to `%LOCALAPPDATA%\Programs\Flash Monitors` (or where it's installed
  now). Installs for your Windows user only, so there's no admin prompt.
* **Options** – Start menu shortcut, desktop shortcut, Launch at startup (each starts the way
  you had it before).
* **Install** – each step ticks off as it runs; **Finish** has "Launch Flash Monitors now".

While installing it:

* closes a running Flash Monitors / GameMonitor;
* copies settings.json and the icon cache over from the old copy if the install folder has none
  (from this setup's last install, the older Inno setup or .msi, wherever "Launch at startup"
  pointed, or %APPDATA%\FlashMonitors);
* removes the older version – an earlier install from this setup in another folder, the older Inno
  setup.exe install (run quietly), the .msi install, and GameMonitor's startup entry;
* writes FlashMonitors.exe and uninstall.exe, makes the shortcuts (with the app icon and taskbar
  id), sets "Launch at startup", and adds Flash Monitors to Apps & features.

Uninstalling from Apps & features opens the same-style window, with "Also remove my games and
settings" (off by default, so a reinstall picks them up again).

For scripted updates: `FlashMonitors-Setup-1.0.4.exe --silent` updates with the same folder and
choices, no window. `uninstall.exe --uninstall --silent` removes it and keeps settings.

## Installer (.msi)

Run `build-msi.bat` to build `dist\FlashMonitors-1.0.4.msi`. It needs Rust and the .NET SDK
(https://dotnet.microsoft.com/download); a private copy of the WiX Toolset is installed into
`.wix-tools` the first time. The installer is a small wizard (Welcome → Install folder → Install → Finish, with
"Launch Flash Monitors" ticked) and installs for your Windows user only, so there's no admin
prompt. Default folder: `%LOCALAPPDATA%\Programs\Flash Monitors`.

Once installed, Flash Monitors has its icon everywhere: the program itself, the Start menu
and desktop shortcuts, Apps & features (Add/Remove Programs), the taskbar (pinning keeps the
icon) and the tray. Installing a newer .msi upgrades in place; your settings are kept.

On the first run, settings.json and the icon cache are copied over from the copy of Flash
Monitors (or GameMonitor) that "Launch at startup" was pointing at, so your games carry over.
If the program is installed somewhere that can't be written to (e.g. Program Files), its
settings go to `%APPDATA%\FlashMonitors` instead.

## Moving over from GameMonitor

1. Quit GameMonitor (tray icon → Quit).
2. Copy `FlashMonitors.exe` into the folder that has your `settings.json`.
3. Start it. If "Launch at startup" was on, GameMonitor's startup entry is replaced with
   Flash Monitors' automatically. You can delete the old `GameMonitor.exe` afterwards.

## The window

* No Windows title bar: drag the header to move the window, double-click it to maximise.
  Minimise, maximise and close are in the top-right corner; resize from any edge.
* **Games** tab: Compact / Standard / Large / Tiles view (buttons next to Sort by); filter by launcher (All games, a launcher, or Added manually), sort by Name or Date added (newest
  first); each game's monitor, rename (pencil, or double-click the name), remove (✕).
  The tab shows how many games you have. Games that aren't installed any more say
  **Not installed**, and **Remove missing** clears them out (it asks first).
* When the window opens, Flash Monitors quietly looks for newly installed games and shows
  "N new games found" – **Review** opens the scan, **Dismiss** hides them until something new turns up.
* **Scan for games**, **Monitors** and **Add game** are at the right of the tab row. Scan finds games
  from Steam, Epic Games (old and new launcher), GOG, EA app, Ubisoft Connect, Battle.net, Xbox,
  Rockstar Games Launcher, Amazon Games and Heroic / Legendary.
* **Monitors**: the display layout – click a display to make it primary, and change each
  display's refresh rate from the dropdown under it.
* **Settings** tab, top to bottom:
  * General – launch at startup, Do Not Disturb while gaming, look for new games
  * Appearance – theme (Auto, Light or Dark), game list view
  * Monitors – game and desktop monitor, Apply to all
  * Sound – game and desktop sound output, or restore the previous device
  * iCUE Lighting – game and desktop profiles
  * Steam – your Steam artwork, optional API key for Steam icons
  * Backup & restore – save your games, settings and icons to one .zip, or load one back
  * Updates – check for updates and install them
  * Troubleshooting – crash log on/off, open its file location
  * About – version and a link to this page
* The strip at the bottom shows whether games are being watched; while you play its light turns red
  and it shows the game and the monitor it was switched to. If the tray part isn't
  running, click **Start it**.

## How it runs

It runs as two programs from the same exe:

* **Background part** (tray icon): watches for games, switches the monitor and iCUE
  profile. No window, so nothing graphical runs while you play.
* **Window** (`FlashMonitors.exe --ui`): only runs while it's open. Starting the exe again,
  "Open Flash Monitors" in the tray, or left-clicking the tray icon opens it or brings it
  forward.

## Command line

| | |
|---|---|
| `FlashMonitors.exe` | Start in the tray and open the window |
| `FlashMonitors.exe --startup` | Start in the tray only (used by "Launch at startup") |
| `FlashMonitors.exe --launch-game "Name"` | Switch monitor, run the game, wait, switch back |
| Steam launch options | `"C:\path\FlashMonitors.exe" --launch-game "Name" %command%` |

## iCUE profiles

Flash Monitors drives Corsair's iCUE plugin for the Elgato Stream Deck (it must be
installed; the Stream Deck app doesn't need to run). Keep iCUE's SDK setting on, and remove
any Linked Apps from the profiles you use, or iCUE switches back when focus changes.

## Steam icons (optional)

**Use my Steam artwork** (Settings → Steam): Steam games use the icon Steam shows in its
library – your custom icon if you set one with Steam Art Manager, which saves custom icons for
Steam games over Steam's own (`Steam\appcache\librarycache`). Without one, the game's logo
(from `Steam\userdata\<id>\config\grid`) on a dark tile, or the top of its cover, is used.
Non-Steam games you've added to Steam work too: Flash Monitors matches them to Steam's
shortcuts (by exe, install folder or name) and uses their custom icon. It needs no key, and is
refreshed when the window opens and every time you scan. Click **Refresh** next to the switch to re-sync every Steam game's icon straight away
(from your artwork, and from Steam if you've added a key). Order used: your artwork, then
Steam's official icon (with an API key), then the icon inside the game's exe.

**Steam API key:**

Get a Steam Web API key at https://steamcommunity.com/dev/apikey (any domain name will do),
paste it into Settings → Steam and click Save. Steam games then show Steam's own icons. They're
refreshed every time you scan for games; Refresh icons fetches them straight away. The key is
saved in settings.json.

## Files

* `settings.json` – your settings (same format as GameMonitor)
* `icon-cache\` – game icons (Steam icons are `steam-<appid>.png`)
* `FlashMonitors-crash.log` – events and any errors, if something goes wrong. Switch it off in
  Settings → Troubleshooting → Crash log (this also deletes the file)
