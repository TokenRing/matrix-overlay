# Matrix game overlay — design

A Discord-style in-game overlay for Matrix voice/video calls (MatrixRTC / Element Call + LiveKit).
Client-agnostic: works no matter which Matrix client each person joined the call from.

## Pieces

```
 game (borderless)          overlay app (Tauri, tray)                 homeserver box
 ┌──────────────┐   draws   ┌──────────────────────────┐  wss  ┌─────────────────────────┐
 │              │◄──────────│ voice widget, hotkeys    │──────►│ overlay-service         │
 │              │  on top   │ Matrix login (MAS/OAuth) │       │  hidden LiveKit member  │──► LiveKit SFU
 └──────────────┘           └──────────────────────────┘       │  speaking / mute state  │
                                       │ https (profiles,      │  mute-own-mic endpoint  │
                                       ▼  avatars, rooms)      └─────────────────────────┘
                                   Synapse
```

### overlay-service (server, `service/`)
* Joins a LiveKit room as a **hidden** participant only while a connected overlay user is in that call.
* Subscribes to **microphone tracks only** — LiveKit sends speaker updates only about participants you are
  subscribed to. Audio stays E2EE-encrypted; it is never decoded.
* Pushes per-user state over a WebSocket: participants, speaking, mic/camera/screenshare state.
* `set_mute` / `toggle_mute`: server-side mute of **the caller's own** mic tracks
  (needs `room.enable_remote_unmute: true` in livekit.yaml).
* Auth: the client sends a Matrix **OpenID token** (`/_matrix/client/v3/user/{id}/openid/request_token`);
  the service verifies it at `/_matrix/federation/v1/openid/userinfo`. The service never sees the user's
  access token. A user only ever receives calls they are currently a participant of
  (lk-jwt-service already verified room membership before letting them in).

### overlay app (client, `app/`) — Tauri (Rust + webview)
* Tray app; Matrix login via MAS (OAuth 2.0 + PKCE, loopback redirect) using matrix-rust-sdk.
* Maps LiveKit room names to Matrix rooms locally:
  `base64_nopad(sha256(json(["<room_id>", "m.call#room"])))` (also `m.call#ROOM` legacy slot).
* Profiles / avatars fetched with the user's own token; initials fallback when no avatar.
* Transparent, always-on-top, click-through window; edit mode (default Shift+`) makes it interactive.
* Hotkeys are user-recorded: press "Edit", the next input (key combo or any mouse button) becomes the bind.
  Implemented with low-level input hooks so mouse buttons work.
* Optional mute/unmute click sound (on/off setting).
* Speaking ring uses a hold/decay (~300–500 ms) — raw speaker updates are bursty.

## WebSocket protocol (`/overlay/v1/ws`)
Client → service
* `{"type":"auth","openid_token":"…","matrix_server_name":"example.org"}` (first message)
* `{"type":"toggle_mute","request_id":"…"}` / `{"type":"set_mute","muted":true,"request_id":"…"}`

Service → client
* `{"type":"hello","user_id":"@me:example.org","service_version":"…"}`
* `{"type":"state","calls":[{"livekit_room":"…","participants":[{"identity","user_id","device_id",
   "is_self","speaking","mic":"on|muted|none","camera":"on|off|none","screenshare":bool}]}]}`
* `{"type":"mute_result","request_id":"…","ok":true,"muted":true,"tracks":1}`
* `{"type":"error","message":"…"}`

## Known future work
* lk-jwt-service ≥ 0.11 uses hashed LiveKit identities (`sha256(json([mxid, member_id]))`); the user id must
  then be resolved from `m.rtc.member` / `org.matrix.msc3401.call.member` state events (member id).
* Linux (KDE Wayland): layer-shell window + XDG GlobalShortcuts portal.

## Phases
0 feasibility ✅ · 1 voice overlay (Windows) · 2 Bazzite/KDE · 3 notifications · 4 chat (read) · 5 quick reply · 6 public release
