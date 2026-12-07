"""
overlay-service — live call state for the Matrix game overlay.

Joins LiveKit rooms as a hidden participant (only while a connected overlay user is in the call),
subscribes to microphone tracks to receive speaker updates, and streams per-user call state over a
WebSocket. Also lets a user mute/unmute their OWN microphone server-side.

Config (env):
  LIVEKIT_URL            http://matrix-livekit:7880
  LIVEKIT_API_KEY / LIVEKIT_API_SECRET
  HOMESERVER_URL         http://matrix-synapse:8008   (used to verify OpenID tokens)
  ALLOWED_SERVER_NAMES   comma-separated Matrix server names whose users may connect
  LISTEN_PORT            8090
  POLL_INTERVAL          2   (seconds between LiveKit room scans)
  LOG_LEVEL              INFO
  IGDB_CLIENT_ID / IGDB_CLIENT_SECRET
                         optional: Twitch developer app credentials. When set, overlay apps can ask
                         "is this .exe a game?" (IGDB executables data) to show the overlay
                         automatically. Unset = feature off; nothing else changes.
"""
from __future__ import annotations

import asyncio
import json
import logging
import os
import time
from dataclasses import dataclass, field

import aiohttp
from aiohttp import web
from livekit import api, rtc
from livekit.protocol.models import TrackSource as ProtoSource

VERSION = "0.1.0"
SERVICE_IDENTITY = "overlay-service"

LIVEKIT_URL = os.environ.get("LIVEKIT_URL", "http://matrix-livekit:7880")
LIVEKIT_WS = LIVEKIT_URL.replace("http://", "ws://").replace("https://", "wss://")
LK_KEY = os.environ["LIVEKIT_API_KEY"]
LK_SECRET = os.environ["LIVEKIT_API_SECRET"]
HOMESERVER_URL = os.environ.get("HOMESERVER_URL", "http://matrix-synapse:8008").rstrip("/")
ALLOWED_SERVERS = {s.strip() for s in os.environ.get("ALLOWED_SERVER_NAMES", "").split(",") if s.strip()}
LISTEN_PORT = int(os.environ.get("LISTEN_PORT", "8090"))
POLL_INTERVAL = float(os.environ.get("POLL_INTERVAL", "2"))
LEAVE_GRACE = 10.0  # seconds a room stays watched after no overlay user is in it
IGDB_CLIENT_ID = os.environ.get("IGDB_CLIENT_ID", "").strip()
IGDB_CLIENT_SECRET = os.environ.get("IGDB_CLIENT_SECRET", "").strip()

logging.basicConfig(level=os.environ.get("LOG_LEVEL", "INFO"),
                    format="%(asctime)s %(levelname)s %(name)s: %(message)s")
log = logging.getLogger("overlay")
logging.getLogger("livekit").setLevel(logging.WARNING)


def split_identity(identity: str) -> tuple[str | None, str | None]:
    """Legacy lk-jwt identity '@user:server:DEVICE' -> (user_id, device_id). Unknown formats -> (None, None)."""
    if identity.startswith("@") and identity.count(":") >= 2:
        user_id, device = identity.rsplit(":", 1)
        return user_id, device
    return None, None


@dataclass
class PState:
    identity: str
    user_id: str | None
    device_id: str | None
    speaking: bool = False
    mic: str = "none"        # on | muted | none
    camera: str = "none"     # on | off | none
    screenshare: bool = False

    def as_dict(self, viewer: str) -> dict:
        return {"identity": self.identity, "user_id": self.user_id, "device_id": self.device_id,
                "is_self": self.user_id == viewer, "speaking": self.speaking, "mic": self.mic,
                "camera": self.camera, "screenshare": self.screenshare}


class CallWatcher:
    """One hidden connection to one LiveKit room."""

    def __init__(self, hub: "Hub", room_name: str):
        self.hub = hub
        self.name = room_name
        self.room = rtc.Room()
        self.participants: dict[str, PState] = {}
        self.connected = False
        self.unwanted_since: float | None = None

    # -- state ---------------------------------------------------------------------------------
    def _refresh(self, p: rtc.RemoteParticipant) -> None:
        st = self.participants.get(p.identity)
        if st is None:
            uid, dev = split_identity(p.identity)
            st = PState(p.identity, uid, dev)
            self.participants[p.identity] = st
        pubs = list(p.track_publications.values())
        mics = [t for t in pubs if t.source == rtc.TrackSource.SOURCE_MICROPHONE]
        cams = [t for t in pubs if t.source == rtc.TrackSource.SOURCE_CAMERA]
        st.mic = "none" if not mics else ("muted" if all(t.muted for t in mics) else "on")
        st.camera = "none" if not cams else ("off" if all(t.muted for t in cams) else "on")
        st.screenshare = any(t.source == rtc.TrackSource.SOURCE_SCREENSHARE and not t.muted for t in pubs)
        if st.mic != "on":
            st.speaking = False
        for t in mics:  # speaker updates only arrive for participants we are subscribed to
            if not t.subscribed:
                t.set_subscribed(True)

    def user_ids(self) -> set[str]:
        return {p.user_id for p in self.participants.values() if p.user_id}

    def snapshot(self, viewer: str) -> dict:
        return {"livekit_room": self.name,
                "participants": [p.as_dict(viewer) for p in self.participants.values()]}

    def changed(self) -> None:
        self.hub.room_changed(self)

    # -- lifecycle -----------------------------------------------------------------------------
    async def start(self) -> None:
        r = self.room

        @r.on("participant_connected")
        def _pc(p):
            self._refresh(p); self.changed()

        @r.on("participant_disconnected")
        def _pd(p):
            self.participants.pop(p.identity, None); self.changed()

        @r.on("track_published")
        def _tp(pub, p):
            self._refresh(p); self.changed()

        @r.on("track_unpublished")
        def _tu(pub, p):
            self._refresh(p); self.changed()

        @r.on("track_muted")
        def _tm(p, pub):
            if isinstance(p, rtc.RemoteParticipant):
                self._refresh(p); self.changed()

        @r.on("track_unmuted")
        def _tum(p, pub):
            if isinstance(p, rtc.RemoteParticipant):
                self._refresh(p); self.changed()

        @r.on("active_speakers_changed")
        def _as(speakers):
            active = {s.identity for s in speakers}
            dirty = False
            for st in self.participants.values():
                now = st.identity in active and st.mic == "on"
                if st.speaking != now:
                    st.speaking, dirty = now, True
            if dirty:
                self.changed()

        @r.on("disconnected")
        def _dc(reason):
            log.info("watcher %s… disconnected (%s)", self.name[:10], reason)
            self.connected = False
            self.hub.watcher_gone(self)

        token = (api.AccessToken(LK_KEY, LK_SECRET)
                 .with_identity(SERVICE_IDENTITY).with_name("overlay service")
                 .with_grants(api.VideoGrants(room_join=True, room=self.name, hidden=True,
                                              can_publish=False, can_publish_data=False,
                                              can_subscribe=True))
                 .to_jwt())
        await r.connect(LIVEKIT_WS, token, options=rtc.RoomOptions(auto_subscribe=False))
        self.connected = True
        for p in r.remote_participants.values():
            self._refresh(p)
        log.info("watching %s… (%d participants)", self.name[:10], len(self.participants))
        self.changed()

    async def stop(self) -> None:
        if self.connected:
            await self.room.disconnect()
        self.connected = False


@dataclass(eq=False)
class Client:
    ws: web.WebSocketResponse
    user_id: str
    dirty: asyncio.Event = field(default_factory=asyncio.Event)


class Hub:
    def __init__(self) -> None:
        self.clients: set[Client] = set()
        self.watchers: dict[str, CallWatcher] = {}
        self.lk: api.LiveKitAPI | None = None
        # latest scan: livekit room -> set of user ids present (from the server API)
        self.room_users: dict[str, set[str]] = {}

    # -- client fan-out ------------------------------------------------------------------------
    def calls_for(self, user_id: str) -> list[dict]:
        return [w.snapshot(user_id) for w in self.watchers.values()
                if w.connected and user_id in w.user_ids()]

    def room_changed(self, w: CallWatcher) -> None:
        # few clients; just wake all — client_sender drops unchanged snapshots
        for c in self.clients:
            c.dirty.set()

    def watcher_gone(self, w: CallWatcher) -> None:
        if self.watchers.get(w.name) is w:
            del self.watchers[w.name]
        for c in self.clients:
            c.dirty.set()

    async def client_sender(self, c: Client) -> None:
        last = None
        while not c.ws.closed:
            await c.dirty.wait()
            c.dirty.clear()
            msg = json.dumps({"type": "state", "calls": self.calls_for(c.user_id)})
            if msg != last:
                await c.ws.send_str(msg)
                last = msg
            await asyncio.sleep(0.05)  # coalesce bursts (max ~20 updates/s)

    # -- LiveKit scanning ----------------------------------------------------------------------
    async def scan_loop(self) -> None:
        self.lk = api.LiveKitAPI(LIVEKIT_URL, LK_KEY, LK_SECRET)
        while True:
            try:
                await self.scan_once()
            except Exception as e:  # LiveKit restarting etc.
                log.warning("scan failed: %s: %s", type(e).__name__, e)
            await asyncio.sleep(POLL_INTERVAL)

    async def scan_once(self) -> None:
        wanted_users = {c.user_id for c in self.clients}
        rooms = (await self.lk.room.list_rooms(api.ListRoomsRequest())).rooms if wanted_users or self.watchers else []
        room_users: dict[str, set[str]] = {}
        for r in rooms:
            parts = (await self.lk.room.list_participants(api.ListParticipantsRequest(room=r.name))).participants
            room_users[r.name] = {u for u, _ in (split_identity(p.identity) for p in parts) if u}
        self.room_users = room_users
        now = time.monotonic()
        for name, users in room_users.items():
            if users & wanted_users and name not in self.watchers:
                w = CallWatcher(self, name)
                self.watchers[name] = w
                try:
                    await w.start()
                except Exception as e:
                    log.warning("could not join %s…: %s", name[:10], e)
                    self.watchers.pop(name, None)
        for name, w in list(self.watchers.items()):
            if room_users.get(name, set()) & wanted_users:
                w.unwanted_since = None
            else:
                w.unwanted_since = w.unwanted_since or now
                if now - w.unwanted_since > LEAVE_GRACE:
                    log.info("leaving %s…", name[:10])
                    self.watchers.pop(name, None)
                    await w.stop()
                    for c in self.clients:
                        c.dirty.set()

    # -- mute --------------------------------------------------------------------------------
    async def mute_own(self, user_id: str, muted: bool | None) -> tuple[bool, int]:
        """Mute/unmute the caller's own mic tracks in every call. muted=None toggles.
        Returns (resulting muted state, number of tracks changed)."""
        mine = []
        for room in (await self.lk.room.list_rooms(api.ListRoomsRequest())).rooms:
            for p in (await self.lk.room.list_participants(api.ListParticipantsRequest(room=room.name))).participants:
                if split_identity(p.identity)[0] != user_id:
                    continue
                for t in p.tracks:
                    if t.source == ProtoSource.MICROPHONE:
                        mine.append((room.name, p.identity, t))
        if not mine:
            return False, 0
        if muted is None:
            muted = any(not t.muted for _, _, t in mine)  # anything live -> mute all
        n = 0
        for room, ident, t in mine:
            if t.muted != muted:
                await self.lk.room.mute_published_track(api.MuteRoomTrackRequest(
                    room=room, identity=ident, track_sid=t.sid, muted=muted))
                n += 1
        log.info("%s %s their mic (%d track%s)", user_id, "muted" if muted else "unmuted", n, "" if n == 1 else "s")
        return muted, n


hub = Hub()


class GameDB:
    """Optional "is this .exe a game?" lookups against IGDB (data by IGDB.com / Twitch).

    * Credentials stay on the server; clients only ever send executable file names.
    * Answers are cached (hits 7 days, misses 1 day) so IGDB sees each name rarely.
    * IGDB allows 4 requests/s; we stay well under it.
    """
    HIT_TTL = 7 * 86400
    MISS_TTL = 86400
    MAX_PER_CLIENT_MINUTE = 30

    def __init__(self) -> None:
        self.enabled = bool(IGDB_CLIENT_ID and IGDB_CLIENT_SECRET)
        self.token: str | None = None
        self.token_expires = 0.0
        self.cache: dict[str, tuple[float, dict | None]] = {}
        self.inflight: dict[str, asyncio.Future] = {}
        self.sem = asyncio.Semaphore(2)
        self.last_call = 0.0
        self.session: aiohttp.ClientSession | None = None

    async def _session(self) -> aiohttp.ClientSession:
        if self.session is None or self.session.closed:
            self.session = aiohttp.ClientSession(timeout=aiohttp.ClientTimeout(total=15))
        return self.session

    async def _token(self) -> str:
        if self.token and time.time() < self.token_expires - 300:
            return self.token
        s = await self._session()
        async with s.post("https://id.twitch.tv/oauth2/token", data={
                "client_id": IGDB_CLIENT_ID, "client_secret": IGDB_CLIENT_SECRET,
                "grant_type": "client_credentials"}) as r:
            body = await r.json(content_type=None)
            if r.status != 200 or "access_token" not in body:
                raise RuntimeError(f"twitch token request failed: HTTP {r.status} {body.get('message', '')}")
        self.token = body["access_token"]
        self.token_expires = time.time() + float(body.get("expires_in", 3600))
        log.info("IGDB: obtained access token (valid %.0f h)", float(body.get("expires_in", 0)) / 3600)
        return self.token

    async def _query(self, endpoint: str, q: str) -> list:
        async with self.sem:
            # pace calls: <= ~3 per second overall
            wait = self.last_call + 0.34 - time.monotonic()
            if wait > 0:
                await asyncio.sleep(wait)
            self.last_call = time.monotonic()
            s = await self._session()
            for attempt in range(2):
                tok = await self._token()
                async with s.post(f"https://api.igdb.com/v4/{endpoint}", data=q.encode(),
                                  headers={"Client-ID": IGDB_CLIENT_ID, "Authorization": f"Bearer {tok}",
                                           "Accept": "application/json"}) as r:
                    if r.status == 401 and attempt == 0:
                        self.token = None
                        continue
                    if r.status == 429:
                        await asyncio.sleep(1.0)
                        continue
                    if r.status != 200:
                        raise RuntimeError(f"IGDB {endpoint}: HTTP {r.status} {(await r.text())[:200]}")
                    return await r.json(content_type=None)
            return []

    async def _fetch(self, exe: str) -> dict | None:
        safe = exe.replace("\\", "").replace('"', "")
        rows = await self._query("executables",
                                 f'fields name, game.name, game.id, game.slug; where name ~ "{safe}"; limit 10;')
        for row in rows:
            g = row.get("game")
            if isinstance(g, dict) and g.get("name"):
                return {"name": g["name"], "igdb_id": g.get("id"), "slug": g.get("slug")}
        return None

    async def lookup(self, exe: str) -> dict | None:
        exe = os.path.basename(exe.replace("\\", "/")).strip().lower()
        if not exe.endswith(".exe") or len(exe) > 120:
            return None
        hit = self.cache.get(exe)
        if hit and time.time() < hit[0]:
            return hit[1]
        if exe in self.inflight:
            return await self.inflight[exe]
        fut = asyncio.get_running_loop().create_future()
        self.inflight[exe] = fut
        try:
            res = await self._fetch(exe)
            self.cache[exe] = (time.time() + (self.HIT_TTL if res else self.MISS_TTL), res)
            log.info("IGDB lookup %s -> %s", exe, res["name"] if res else "no match")
            fut.set_result(res)
            return res
        except Exception as e:
            log.warning("IGDB lookup %s failed: %s", exe, e)
            fut.set_result(None)   # not cached: retried on a later request
            return None
        finally:
            self.inflight.pop(exe, None)


games = GameDB()


async def verify_openid(token: str, server_name: str) -> str | None:
    if server_name not in ALLOWED_SERVERS:
        return None
    url = f"{HOMESERVER_URL}/_matrix/federation/v1/openid/userinfo"
    async with aiohttp.ClientSession() as s:
        async with s.get(url, params={"access_token": token}, timeout=aiohttp.ClientTimeout(total=10)) as r:
            if r.status != 200:
                return None
            sub = (await r.json()).get("sub")
    if not sub or not sub.endswith(":" + server_name):
        return None
    return sub


async def ws_handler(request: web.Request) -> web.WebSocketResponse:
    ws = web.WebSocketResponse(heartbeat=25)
    await ws.prepare(request)
    try:
        first = await ws.receive_json(timeout=15)
        if first.get("type") != "auth":
            raise ValueError("expected auth")
        user_id = await verify_openid(str(first.get("openid_token", "")), str(first.get("matrix_server_name", "")))
    except Exception:
        user_id = None
    if not user_id:
        await ws.send_json({"type": "error", "message": "authentication failed"})
        await ws.close()
        return ws

    c = Client(ws, user_id)
    hub.clients.add(c)
    log.info("client connected: %s (%d clients)", user_id, len(hub.clients))
    await ws.send_json({"type": "hello", "user_id": user_id, "service_version": VERSION,
                        "features": {"game_detection": games.enabled}})
    c.dirty.set()
    sender = asyncio.create_task(hub.client_sender(c))
    lookups: set[asyncio.Task] = set()
    lookup_times: list[float] = []

    async def game_lookup(req_id, exe: str) -> None:
        res = await games.lookup(exe)
        if not ws.closed:
            await ws.send_json({"type": "game_lookup_result", "request_id": req_id, "exe": exe, "game": res})

    try:
        async for msg in ws:
            if msg.type != aiohttp.WSMsgType.TEXT:
                continue
            try:
                data = json.loads(msg.data)
            except ValueError:
                continue
            kind = data.get("type")
            if kind in ("toggle_mute", "set_mute"):
                want = None if kind == "toggle_mute" else bool(data.get("muted"))
                try:
                    muted, n = await hub.mute_own(user_id, want)
                    await ws.send_json({"type": "mute_result", "request_id": data.get("request_id"),
                                        "ok": n > 0 or want is not None, "muted": muted, "tracks": n})
                except Exception as e:
                    log.warning("mute failed for %s: %s", user_id, e)
                    await ws.send_json({"type": "mute_result", "request_id": data.get("request_id"),
                                        "ok": False, "error": str(e)})
            elif kind == "game_lookup":
                exe = str(data.get("exe", ""))
                now = time.monotonic()
                lookup_times[:] = [t for t in lookup_times if now - t < 60]
                if not games.enabled or len(lookup_times) >= GameDB.MAX_PER_CLIENT_MINUTE:
                    await ws.send_json({"type": "game_lookup_result", "request_id": data.get("request_id"),
                                        "exe": exe, "game": None,
                                        "error": "unavailable" if not games.enabled else "rate limited"})
                    continue
                lookup_times.append(now)
                t = asyncio.create_task(game_lookup(data.get("request_id"), exe))
                lookups.add(t)
                t.add_done_callback(lookups.discard)
    finally:
        for t in lookups:
            t.cancel()
        sender.cancel()
        hub.clients.discard(c)
        log.info("client disconnected: %s (%d clients)", user_id, len(hub.clients))
    return ws


async def health(_: web.Request) -> web.Response:
    return web.json_response({"ok": True, "version": VERSION, "clients": len(hub.clients),
                              "watching": len(hub.watchers), "game_detection": games.enabled})


async def on_startup(app: web.Application) -> None:
    app["scan"] = asyncio.create_task(hub.scan_loop())


def main() -> None:
    if not ALLOWED_SERVERS:
        raise SystemExit("ALLOWED_SERVER_NAMES must be set")
    app = web.Application()
    app.router.add_get("/overlay/v1/ws", ws_handler)
    app.router.add_get("/overlay/v1/health", health)
    app.on_startup.append(on_startup)
    log.info("overlay-service %s on :%d (servers: %s; game detection: %s)", VERSION, LISTEN_PORT,
             ", ".join(sorted(ALLOWED_SERVERS)), "IGDB" if games.enabled else "off")
    web.run_app(app, port=LISTEN_PORT, access_log=None, print=None)


if __name__ == "__main__":
    main()
