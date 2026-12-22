## Flash Monitors 1.0.4

 - Your games and settings can't be wiped by one bad read. If settings.json is locked or damaged when Flash Monitors starts, it's no longer replaced with empty settings. A second copy is kept, and Setup is just as careful.
 - Games are paused for less time. A game carries on as soon as its monitor has switched, instead of always waiting 2.5 seconds. If Flash Monitors is closed at that very moment, it resumes the game the next time it starts.
 - A downloaded update must match the checksum GitHub lists for it.
 - Updated the library that reads backup .zip files.

## Flash Monitors 1.0.3

 - New: Scan finds games from Epic's new launcher (com.epicgames.eglv2) as well as the old one
 - New: Scan finds games from the Rockstar Games Launcher, Amazon Games and Heroic / Legendary
 - New: games that aren't installed any more say "Not installed" on the Games tab, and "Remove missing" clears them out (it asks first)
 - New: when the window opens, Flash Monitors looks for newly installed games and shows "N new games found" with Review / Dismiss
 - New: Settings → General → Look for new games (on by default)

## Flash Monitors 1.0.2

 - New: Settings → General → Do Not Disturb while gaming – hides Windows notifications while a game runs and puts them back when the last game closes (if Do Not Disturb was already on, it's left alone)
 - New: Settings → Backup & restore – save your games, settings and icons to one .zip file, or restore them from one (it asks first)
 - New: Monitors – change each display's refresh rate from the dropdown under it
 - New: Settings → About – version and a link to the GitHub page
 - New: Settings → Troubleshooting → Open file location – shows the crash log in File Explorer (while the crash log is on)
 - Changed: Settings sections are in a more logical order (Sound now comes before iCUE Lighting; Troubleshooting moved below Updates)
 - Changed: "Apply to all" is now a small button with an icon, like "Open file location"

## Flash Monitors 1.0.1

 - New: Settings → Appearance → Theme – Auto (follows Windows' light or dark mode), Light or Dark. Dark stays the default
 - Fixed: in Settings, each row's title and its switch, buttons or dropdown now line up on the same line, and rows are more compact

## Flash Monitors 1.0.0 – first release

Flash Monitors is the Rust rewrite of GameMonitor, with a new name, look and features. It reads
GameMonitor's settings.json and icon cache, so your games and choices carry straight over.

### Games and monitors
 - When a game starts, its monitor becomes the primary display; when the last game closes, the desktop monitor is primary again. A game with no monitor of its own uses the Game monitor from Settings
 - The game is paused for a moment while the displays switch, so it opens on the right screen
 - Game starts are noticed by checking the process list four times a second (no WMI); games added from a scan are also matched by install folder, so launcher stubs work
 - Scan for games finds Steam, Epic Games, GOG, EA app, Ubisoft Connect, Battle.net and Xbox games. It notices launcher games that aren't installed any more and asks before removing them ("Remove N and close" / "Cancel and close"); games you added by hand are never removed
 - Games list: Compact, Standard, Large or Tiles view; filter by launcher; sort by Name or Date added – all remembered

### iCUE lighting and sound
 - Switches your iCUE profile for games and back again (through Corsair's iCUE plugin for the Elgato Stream Deck)
 - Settings → Sound: Game sound output while playing, and Desktop sound output afterwards – or "Restore the previous device". Sound switches run on their own thread, so a slow sound device can never hold up the monitor switch

### Icons
 - Settings → Steam → Use my Steam artwork: Steam games, and non-Steam games you've added to Steam, use the icon Steam shows – including custom icons from Steam Art Manager. Refresh re-syncs them
 - Optional Steam Web API key for Steam's own icons
 - Sharp icons at any display scaling

### Look
 - Blue, dark-only design with a new logo: a flat monitor with a lightning bolt
 - No Windows title bar: minimise, maximise and close are inside the app; drag the header to move, resize from any edge; rounded corners on Windows 11
 - Dark tray menu; left-click the tray icon to open the window
 - Status strip: "Watching for games", and while you play a red light with the game and the monitor it switched to

### Setup and updates
 - Setup wizard (FlashMonitors-Setup-1.0.0.exe) in Flash Monitors' own style: Welcome, Location, Options, Install, Finish. Installs for your Windows user only (no admin prompt), with Start menu and desktop shortcuts, Launch at startup and an Apps & features entry
 - The setup replaces older copies (GameMonitor, earlier Flash Monitors setups or .msi) and keeps your settings
 - Uninstall from Apps & features, with "Also remove my games and settings" (off by default)
 - Settings → Updates → Check for updates: looks for a newer release on GitHub and, if there is one, downloads and installs it (your settings are kept) and starts Flash Monitors again

### Troubleshooting
 - Settings → Troubleshooting → Crash log: FlashMonitors-crash.log records games starting and closing, monitor, iCUE and sound switches, crashes (including crashes in Windows code, with the DLL and offset), and the game watcher stopping for 20 s
