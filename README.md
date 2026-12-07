# Matrix Overlay

*An unofficial in-game voice overlay for Element Call on Matrix*

<!-- ZACH'S INTRO: written by Zach. Final version still to come. -->

Hi, it's Zach. This application is entirely vibe coded with Claude - let me be upfront about that, but this intro is entirely written by me. I had this companion application written, because I got excited about the high-minded idea that the Matrix Protocol with the Element server (Synapse, in my case) and client applications on top of it, represent. Many of us PC gamers are coming from a certain, how shall we say, "very large and very well-known" application with a purple icon. You know the one. One of my favorite features about that application is its in-game overlay, particularly while in calls. I like to see the little speech rings showing who's talking at any given moment, and most important for me, I like to see when I'm muted, and unmuted. All that is built into that application. But right now, the Element client doesn't support an overlay. This was a feature that was lacking for me.

But Element is a private company. I'm a complete newb vibe coder. Of course they have zero reason to accept any pull request I would offer; why would they? I don't know what I'm doing, clearly, or I would have actually written this myself instead of having it vibe coded on my behalf! So what's easier? Making a "companion" application in two parts - one part hooks into the server I run in my homelab, and one part runs on my Windows gaming PC. The two parts work in tandem to replicate the "Voice" widget from the Overlay of the other program, and carry out the parts I wanted most to game with my friends.

That about covers what I'd like to say about this project. I gave a lot of guidance - about 6 hours worth of typing, I'd estimate - a lot for a human to just "describe things" to an agent, but it was only descriptions, not the code itself. I want to give kudos to actual coders who do this for real. So if this can help anyone else out there, please give it a try on your own Matrix server that uses the Element Call system, and I hope you find it as useful as I do as you quest for ever-more Self Hosting. That's the end of the human written part; the stuff below is technical about privacy, what was used to build, etc. -Zach

<!-- END OF ZACH'S INTRO -->

---

## What it does

While you're in a voice call, Matrix Overlay shows a small panel on top of your game:

- **Who's in the call**, with their avatars.
- **Who's talking right now**: a green ring lights up around whoever is speaking.
- **Who's muted**, including you, so you never have to wonder whether your mic is on.
- **A mute hotkey that works inside games.** Pick any key, key combo or mouse button (like Mouse 4). Optionally, a short tone plays so you can *hear* that you muted or unmuted.

It works no matter which Element app each person joined the call from: desktop, browser or phone.

The overlay only appears while you're in a call, and only over the games you choose (or that it recognises automatically). It never pops up over your browser or desktop unless you ask it to.

## What you need

- **Windows 10 or 11.** A Linux version for the KDE Plasma desktop is planned (see [Linux](#linux) below).
- **An account on a Matrix server whose admin has installed the overlay service.** The overlay gets "who's talking" from a small companion program that runs next to the Matrix server. If you're not sure whether your server has it, ask your server admin and point them to [For server admins](#for-server-admins).
- **Calls made with Element Call**, the built-in voice and video calls in Element.
- **Games in Borderless or Windowed mode.** Like Discord's overlay, it can't draw over games running in *exclusive fullscreen*. Most games have a "Borderless" or "Fullscreen Windowed" option in their video settings, and it usually looks identical.

## Install

1. Download `Matrix-Overlay_x.y.z_x64-setup.exe` from the [Releases](../../releases) page.
2. Run it. It installs for your Windows user only, so no admin password is needed.
3. **Windows will probably warn you with "Windows protected your PC".** That's because this is a free hobby project, and the installer isn't signed with a paid certificate. Click **More info**, then **Run anyway**.
4. Matrix Overlay starts and puts an icon in your system tray (near the clock). Click the icon at any time to open Settings.

It doesn't start with Windows yet, so launch it from the Start menu before your gaming session.

## First-time setup

1. **Sign in.** Type your Matrix server (for example `matrix.example.com`) and click Sign in. Your browser opens your server's normal sign-in page. The overlay app never sees your password.
2. **Set your mute hotkey.** In Settings → Hotkeys, click Change next to Toggle mute and press the key, combo or mouse button you want.
3. **Choose where the overlay appears.** In Settings → Registered Applications:
   - **Detect games automatically** (on by default) recognises games installed through Steam, Epic, GOG, Ubisoft Connect, Xbox / Game Pass, EA and Battle.net. If your server offers it, other games are looked up in the [IGDB.com](https://api-docs.igdb.com) game database too.
   - **Choose a running app** or **Browse for an .exe** to add anything that wasn't detected.
   - **Always show** puts the overlay over everything during calls.
4. **Move the overlay** where you like: press **Shift + `** (the key above Tab), drag the panel, then click anywhere else. The new spot is saved as you go.

That's it. Join a call in Element, start your game, and the overlay appears.

## Settings at a glance

Hover over any setting's name in the app for a longer explanation.

| Section | What's there |
| --- | --- |
| Account | Who you're signed in as, and whether the overlay is connected to your server |
| Overlay | Opacity, size, when to show names and people, position |
| Registered Applications | Which programs the overlay appears over, plus automatic game detection |
| Sound | The mute/unmute tone and its volume |
| Hotkeys | Toggle mute, and move/edit the overlay |
| Advanced | A custom overlay service address (only if your admin tells you to) |
| About | Version numbers, and Credits & Licenses |

## Troubleshooting

**The overlay doesn't show up in my game.**
- Are you in a call? The overlay is only there during calls (or while you're moving it).
- Is the game in **Borderless / Windowed** mode? It can't appear over exclusive fullscreen.
- Is the game recognised? Open Settings while the game is running in the background. Under Registered Applications, the **Last app in front** box tells you what the overlay thinks of the game, with a button to add it.

**The mute hotkey doesn't work.**
- Check that Settings → Account says **Connected**. Muting goes through your server.
- Some games run as administrator. Windows blocks hotkeys from normal apps while an admin game is in front. Running Matrix Overlay as administrator too fixes this.

**Mute says "failed".**
- You need to have a microphone active in the call. The overlay can only mute *your own* mic, never anyone else's.

## Privacy

Everything Matrix Overlay reads stays on your PC or goes to your own Matrix server. **Nothing is sent to the developer or to anyone else.** See [PRIVACY.md](PRIVACY.md) for exactly what it reads, where it's stored and what (little) is sent to your server.

## Linux

A Linux version is planned for the **KDE Plasma desktop on Wayland**, such as CachyOS, Bazzite's desktop mode or Kubuntu. Two limits are known up front:
- **Steam Gaming Mode / gamescope** (Bazzite's Game Mode, Steam Deck-style sessions): no overlay can draw there, including Discord's. It only works from the normal desktop.
- **GNOME** doesn't offer the "draw above everything" feature the overlay needs, so GNOME isn't planned for now.

## For server admins

The app needs the **overlay service**, a small Docker container that runs next to your Matrix server. It quietly listens to your LiveKit server to see who's speaking and muted, and sends that to signed-in overlay users. It requires:

- Synapse with **Element Call** working through LiveKit (MatrixRTC).
- Your LiveKit API key and secret.
- Your reverse proxy forwarding `https://<your homeserver>/overlay` to the container on port 8090, with WebSocket support turned on.

To set it up:

1. Get [`docker-compose.example.yml`](service/docker-compose.example.yml) and [`.env.example`](service/.env.example)
   from the `service/` folder, or from the latest **Server** release on the [Releases](../../releases) page
   (where it's called `env.example`, since GitHub doesn't allow file names starting with a dot).
2. Copy the `overlay-service` block into the compose file that runs your Synapse and LiveKit, so they share
   a Docker network. Rename `.env.example` to `.env` and fill in your LiveKit key pair and server name.
3. Start it with `docker compose up -d overlay-service`. The image is ready-made, so there's nothing to build.
4. In your reverse proxy, send `https://<your homeserver>/overlay` to the container on port 8090, with
   WebSocket support on. If `https://<your homeserver>/overlay/v1/health` answers, you're done.

Optional: to turn on game recognition through [IGDB.com](https://api-docs.igdb.com), create a free
Twitch developer app and put its Client ID and Secret in `.env`. The steps are in `.env.example`.

The app and the service have separate version numbers and separate releases (**Client** and **Server**).
Each release says which versions of the other side it works with.

What the service can and can't do:
- It joins a call's LiveKit room as a **hidden, listen-only** participant, and only while someone with the overlay is in that call. It doesn't record audio.
- It only accepts users from the server names you list. Users prove who they are with a standard Matrix OpenID token.
- The mute command can only ever mute **the requesting user's own microphone**.
- With IGDB turned on, users' apps may send a bare program name (like `hades2.exe`). Your server looks it up and caches the answer.

Health check: `GET /overlay/v1/health`.

## Translations

Matrix Overlay is in English for now, but every bit of its text lives in one plain file per language,
so adding yours doesn't need any programming. Copy `app/ui/lang/en.json`, translate the right-hand
side of each line, and open a pull request. [docs/TRANSLATING.md](docs/TRANSLATING.md) walks through it.
The app picks your Windows display language automatically, and anything not yet translated shows in English.

## Building from source

The Windows app is [Tauri 2](https://tauri.app) (Rust plus plain HTML/JS, in `app/`). The server service is Python (in `service/`). `docs/DESIGN.md` has the architecture. To build: install Rust and the Tauri CLI, then run `cargo tauri build` in `app/src-tauri`.

## Credits

Built with Tauri, Rust, Microsoft WebView2 and many open-source libraries. The full list and every license text are in the app under **Settings → About → Credits & Licenses**.

## License

MIT. See [LICENSE](LICENSE). The open-source libraries the app uses keep their own licenses, listed in the app under Credits & Licenses.
