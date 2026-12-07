# Privacy: what Matrix Overlay reads, and where it goes

Matrix Overlay sends **nothing** to the developers or to any third party. All data stays
**on your computer** or goes **only to your own Matrix server**, which your server admin runs.

## Read on your computer (never leaves it)

| What | Why |
| --- | --- |
| The program that owns the window in front (its .exe path), checked about 3 times a second | Show the overlay only over Registered Applications and games |
| The list of programs with open windows (only when you click "Choose a running app…") | Let you pick an app to register |
| Game store install lists: Steam (`libraryfolders.vdf`, `appmanifest_*.acf`), Epic (`ProgramData\Epic\...\Manifests`), GOG, Ubisoft Connect, EA and Battle.net (registry install entries), Xbox (`.GamingRoot`) | Recognise installed games automatically. These lists are only read, never changed. |
| Your hotkey, and only while you record it in Settings or press it | The mute and edit-mode hotkeys. Other keys are not recorded or logged. |
| Windows registry: install entries of GOG, Ubisoft Connect, EA, Battle.net and Steam | Find installed games. The registry is **only read**; the app never writes to it. |

## Stored on your computer

| What | Where |
| --- | --- |
| Settings: hotkeys, Registered Applications, overlay position and look, ignored games. No passwords or tokens. | `%LOCALAPPDATA%\com.heiseheise.matrix-overlay\settings.json` (plain JSON; Local, so it never roams to other PCs) |
| Sign-in session (access and refresh tokens) | Windows Credential Manager, entry `session.matrix-overlay`, encrypted by Windows with your login. Signing out removes it. |
| WebView2 browser data for the Settings and overlay pages (cache) | `%LOCALAPPDATA%\com.heiseheise.matrix-overlay\EBWebView\` |

To remove everything: sign out (or delete the Credential Manager entry), then delete `%LOCALAPPDATA%\com.heiseheise.matrix-overlay\`.

## Sent to your Matrix server (and nowhere else)

| What | Why |
| --- | --- |
| Normal Matrix sign-in, plus room and member lookups | Show who is in your call |
| A Matrix OpenID token | Prove to the overlay service who you are |
| Mute requests (your own microphone only) | The mute hotkey |
| **Only if "Detect games automatically" is on and your server offers it:** the bare .exe file name of an unrecognised program in front (e.g. `hades2.exe`). Never the full path, and never programs under `C:\Windows` or known non-games like browsers or chat apps. | Your server looks the name up in IGDB.com's game database (see below) |

## What your server admin's overlay service does with it

The game lookup is made by **your server**, using your admin's own IGDB/Twitch API keys. IGDB
sees requests from the server, not from you, and receives only the .exe name. Results are
cached on the server.

<!-- Draft for the GitHub README. Keep this in sync whenever a feature starts reading or sending anything new. -->
