//! Connection to the overlay service (WebSocket) + turning its raw call state into something the
//! overlay can draw: Matrix room names, display names, avatars.

use crate::matrix::{enc, livekit_alias, NotLoggedIn};
use crate::{Cmd, Core};
use anyhow::{bail, Context, Result};
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_tungstenite::tungstenite::Message;

/// Why we couldn't connect, sorted so Settings can explain it in plain words.
#[derive(Debug)]
pub struct ServiceProblem {
    /// "not_installed": the server answered, but not with the overlay service (404, a web page, ...)
    /// "unavailable":   the server answered with a gateway error (5xx): installed but not responding
    /// "unreachable":   no answer at all (network down, DNS, timeout, TLS)
    pub kind: &'static str,
    pub detail: String,
}
impl std::fmt::Display for ServiceProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}
impl std::error::Error for ServiceProblem {}

fn classify(url: &str, e: tokio_tungstenite::tungstenite::Error) -> ServiceProblem {
    use tokio_tungstenite::tungstenite::Error as E;
    let kind = match &e {
        E::Http(resp) => match resp.status().as_u16() {
            500..=599 => "unavailable",
            _ => "not_installed",
        },
        _ => "unreachable",
    };
    ServiceProblem { kind, detail: format!("{url}: {e}") }
}

enum Exit {
    /// settings/login changed: reconnect right away
    Reconnect,
    /// connection dropped; `bool` = we had been fully connected (resets backoff)
    Dropped(bool),
    /// app is shutting down
    Quit,
}

pub async fn run(core: Arc<Core>, mut rx: UnboundedReceiver<Cmd>) {
    let enr = Arc::new(Mutex::new(Cache::default()));
    let mut backoff = 2u64;
    // Settings is brought forward once (per sign-in) if the server has no overlay service,
    // so nobody signs in and then wonders why nothing ever happens
    let mut told_missing = false;
    loop {
        let mut problem = "";
        if core.mx.session().await.is_none() {
            told_missing = false;
            core.set_service_state("signed_out", "");
            core.publish_view(json!({ "calls": [] }));
            loop {
                match rx.recv().await {
                    Some(Cmd::Reconnect) => break,
                    None => return,
                    Some(Cmd::ToggleMute) => core.emit_mute_result(json!({"ok": false, "error": "not signed in"})),
                    _ => {}
                }
            }
            continue;
        }
        // while retrying after an error, keep showing the error rather than flickering to "Connecting…"
        if core.status.lock().unwrap().service != "error" {
            core.set_service_state("connecting", "");
        }
        let exit = match session_once(&core, &mut rx, &enr).await {
            Ok(e) => e,
            Err(e) => {
                if e.downcast_ref::<NotLoggedIn>().is_some() {
                    core.signed_out_externally();
                    continue;
                }
                eprintln!("overlay service: {e:#}");
                problem = e.downcast_ref::<ServiceProblem>().map(|p| p.kind).unwrap_or("other");
                core.set_service_error(problem, &format!("{e:#}"));
                if problem == "not_installed" && !told_missing {
                    told_missing = true;
                    crate::show_settings(&core.app);
                }
                Exit::Dropped(false)
            }
        };
        core.publish_view(json!({ "calls": [] }));
        match exit {
            Exit::Quit => return,
            Exit::Reconnect => {
                backoff = 2;
                continue;
            }
            Exit::Dropped(was_connected) => {
                if was_connected {
                    backoff = 2;
                    core.set_service_state("connecting", &crate::i18n::tr("status.connection_lost"));
                }
            }
        }
        // a server without the service won't grow one in seconds: check every 2 minutes instead
        // (changing the service URL or signing in again still retries right away)
        let wait = if problem == "not_installed" { 120 } else { backoff };
        let sleep = tokio::time::sleep(Duration::from_secs(wait));
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                _ = &mut sleep => break,
                c = rx.recv() => match c {
                    Some(Cmd::Reconnect) => break,
                    Some(Cmd::ToggleMute) => core.emit_mute_result(json!({"ok": false, "error": "not connected to the overlay service"})),
                    None => return,
                    _ => {}
                }
            }
        }
        backoff = (backoff * 2).min(30);
    }
}

async fn session_once(core: &Arc<Core>, rx: &mut UnboundedReceiver<Cmd>, enr: &Arc<Mutex<Cache>>) -> Result<Exit> {
    let (token, server_name) = core.mx.openid_token().await?;
    let url = core.service_ws_url().await?;
    let (mut ws, _) = match tokio::time::timeout(Duration::from_secs(15), tokio_tungstenite::connect_async(url.as_str())).await {
        Err(_) => return Err(ServiceProblem { kind: "unreachable", detail: format!("{url}: timed out") }.into()),
        Ok(Err(e)) => return Err(classify(&url, e).into()),
        Ok(Ok(c)) => c,
    };
    ws.send(Message::Text(
        json!({"type": "auth", "openid_token": token, "matrix_server_name": server_name}).to_string().into(),
    ))
    .await?;

    let hello = tokio::time::timeout(Duration::from_secs(15), ws.next()).await.context("no reply from overlay service")?;
    let v: Value = match hello {
        Some(Ok(Message::Text(t))) => serde_json::from_str(&t)?,
        Some(Ok(other)) => bail!("unexpected reply: {other:?}"),
        Some(Err(e)) => return Err(e.into()),
        None => bail!("overlay service closed the connection"),
    };
    if v["type"] == "error" {
        bail!("overlay service: {}", v["message"].as_str().unwrap_or("error"));
    }
    if v["type"] != "hello" {
        bail!("unexpected first message: {v}");
    }
    core.set_service_version(v["service_version"].as_str().unwrap_or("?"));
    core.set_game_detection_available(v["features"]["game_detection"].as_bool().unwrap_or(false));
    core.set_service_state("connected", "");

    let mut calls = json!([]);
    let mut ping = tokio::time::interval(Duration::from_secs(25));
    ping.tick().await;
    let mut req_id: u64 = 0;
    loop {
        tokio::select! {
            m = ws.next() => match m {
                None | Some(Ok(Message::Close(_))) => return Ok(Exit::Dropped(true)),
                Some(Err(e)) => { eprintln!("overlay service socket: {e}"); return Ok(Exit::Dropped(true)); }
                Some(Ok(Message::Text(t))) => {
                    let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
                    match v["type"].as_str() {
                        Some("state") => {
                            calls = v["calls"].clone();
                            core.publish_view(build_view(core, enr, &calls));
                        }
                        Some("mute_result") => core.emit_mute_result(v),
                        Some("game_lookup_result") => core.game_lookup_result(
                            v["exe"].as_str().unwrap_or(""),
                            v["game"]["name"].as_str().map(str::to_string),
                            v.get("error").is_some(),
                        ),
                        Some("error") => eprintln!("overlay service error: {v}"),
                        _ => {}
                    }
                }
                Some(Ok(_)) => {}
            },
            c = rx.recv() => match c {
                None => { let _ = ws.close(None).await; return Ok(Exit::Quit); }
                Some(Cmd::Reconnect) => { let _ = ws.close(None).await; return Ok(Exit::Reconnect); }
                Some(Cmd::ToggleMute) => {
                    req_id += 1;
                    ws.send(Message::Text(json!({"type": "toggle_mute", "request_id": req_id}).to_string().into())).await?;
                }
                Some(Cmd::Rerender) => core.publish_view(build_view(core, enr, &calls)),
                Some(Cmd::GameLookup(exe)) => {
                    req_id += 1;
                    ws.send(Message::Text(json!({"type": "game_lookup", "request_id": req_id, "exe": exe}).to_string().into())).await?;
                }
            },
            _ = ping.tick() => { ws.send(Message::Ping(Default::default())).await?; }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// enrichment cache: filled by background fetches, which then ask for a re-render
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct Cache {
    /// LiveKit room name -> Matrix room id
    aliases: HashMap<String, String>,
    aliases_fetched: Option<Instant>,
    room_names: HashMap<String, Option<String>>,
    /// (room id or "", user id) -> (display name, avatar mxc)
    members: HashMap<(String, String), (Option<String>, Option<String>)>,
    /// mxc -> data: URL (None = failed / no avatar)
    avatars: HashMap<String, Option<String>>,
    inflight: HashSet<String>,
}

fn spawn_fetch<F>(core: &Arc<Core>, enr: &Arc<Mutex<Cache>>, key: String, fut: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    {
        let mut c = enr.lock().unwrap();
        if !c.inflight.insert(key.clone()) {
            return;
        }
    }
    let core = core.clone();
    let enr = enr.clone();
    tauri::async_runtime::spawn(async move {
        fut.await;
        enr.lock().unwrap().inflight.remove(&key);
        let _ = core.cmd_tx.send(Cmd::Rerender);
    });
}

fn build_view(core: &Arc<Core>, enr: &Arc<Mutex<Cache>>, calls: &Value) -> Value {
    let calls = calls.as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    for call in &calls {
        let lk_room = call["livekit_room"].as_str().unwrap_or("").to_string();

        // which Matrix room is this?
        let (room_id, need_aliases) = {
            let c = enr.lock().unwrap();
            let rid = c.aliases.get(&lk_room).cloned();
            let stale = c.aliases_fetched.map(|t| t.elapsed() > Duration::from_secs(20)).unwrap_or(true);
            (rid.clone(), rid.is_none() && stale)
        };
        if need_aliases {
            let (core2, enr2) = (core.clone(), enr.clone());
            spawn_fetch(core, enr, "aliases".into(), async move {
                if let Ok(Some(v)) = core2.mx.get_json("/_matrix/client/v3/joined_rooms").await {
                    let mut map = HashMap::new();
                    for r in v["joined_rooms"].as_array().into_iter().flatten().filter_map(|r| r.as_str()) {
                        for slot in ["m.call#room", "m.call#ROOM"] {
                            map.insert(livekit_alias(r, slot), r.to_string());
                        }
                    }
                    let mut c = enr2.lock().unwrap();
                    c.aliases = map;
                    c.aliases_fetched = Some(Instant::now());
                } else {
                    enr2.lock().unwrap().aliases_fetched = Some(Instant::now());
                }
            });
        }

        let room_name = room_id.as_ref().and_then(|rid| {
            let known = enr.lock().unwrap().room_names.get(rid).cloned();
            match known {
                Some(n) => n,
                None => {
                    let (core2, enr2, rid2) = (core.clone(), enr.clone(), rid.clone());
                    spawn_fetch(core, enr, format!("name:{rid}"), async move {
                        let n = core2
                            .mx
                            .get_json(&format!("/_matrix/client/v3/rooms/{}/state/m.room.name", enc(&rid2)))
                            .await
                            .ok()
                            .flatten()
                            .and_then(|v| v["name"].as_str().map(str::to_string))
                            .filter(|s| !s.is_empty());
                        enr2.lock().unwrap().room_names.insert(rid2, n);
                    });
                    None
                }
            }
        });

        // merge devices of the same user (e.g. phone + desktop both in the call)
        let mut people: Vec<Value> = Vec::new();
        for p in call["participants"].as_array().into_iter().flatten() {
            let uid = p["user_id"].as_str().map(str::to_string);
            let key = uid.clone().unwrap_or_else(|| p["identity"].as_str().unwrap_or("?").to_string());
            if let Some(existing) = people.iter_mut().find(|e| e["key"] == key.as_str()) {
                let any = |a: &Value, b: &Value| a.as_bool().unwrap_or(false) || b.as_bool().unwrap_or(false);
                existing["speaking"] = json!(any(&existing["speaking"], &p["speaking"]));
                existing["screenshare"] = json!(any(&existing["screenshare"], &p["screenshare"]));
                existing["is_self"] = json!(any(&existing["is_self"], &p["is_self"]));
                let mic = |s: &Value| match s.as_str() { Some("on") => 2, Some("muted") => 1, _ => 0 };
                if mic(&p["mic"]) > mic(&existing["mic"]) {
                    existing["mic"] = p["mic"].clone();
                }
                if p["camera"] == "on" {
                    existing["camera"] = json!("on");
                }
                continue;
            }
            let (name, avatar) = match &uid {
                Some(u) => resolve_member(core, enr, room_id.as_deref(), u),
                None => (key.clone(), None),
            };
            people.push(json!({
                "key": key,
                "user_id": uid,
                "name": name,
                "avatar": avatar,
                "is_self": p["is_self"],
                "speaking": p["speaking"],
                "mic": p["mic"],
                "camera": p["camera"],
                "screenshare": p["screenshare"],
            }));
        }
        people.sort_by(|a, b| {
            let sa = a["is_self"].as_bool().unwrap_or(false);
            let sb = b["is_self"].as_bool().unwrap_or(false);
            sb.cmp(&sa).then_with(|| {
                a["name"].as_str().unwrap_or("").to_lowercase().cmp(&b["name"].as_str().unwrap_or("").to_lowercase())
            })
        });
        out.push(json!({ "livekit_room": lk_room, "room_id": room_id, "room_name": room_name, "participants": people }));
    }
    json!({ "calls": out })
}

fn localpart(uid: &str) -> String {
    uid.trim_start_matches('@').split(':').next().unwrap_or(uid).to_string()
}

/// (display name, avatar data URL) from cache; schedules fetches for whatever is missing.
fn resolve_member(core: &Arc<Core>, enr: &Arc<Mutex<Cache>>, room_id: Option<&str>, uid: &str) -> (String, Option<String>) {
    let mkey = (room_id.unwrap_or("").to_string(), uid.to_string());
    let cached = enr.lock().unwrap().members.get(&mkey).cloned();
    let Some((dn, mxc)) = cached else {
        let (core2, enr2, mkey2) = (core.clone(), enr.clone(), mkey.clone());
        spawn_fetch(core, enr, format!("member:{}|{}", mkey.0, mkey.1), async move {
            let (rid, uid) = (&mkey2.0, &mkey2.1);
            let mut v = None;
            if !rid.is_empty() {
                v = core2
                    .mx
                    .get_json(&format!("/_matrix/client/v3/rooms/{}/state/m.room.member/{}", enc(rid), enc(uid)))
                    .await
                    .ok()
                    .flatten();
            }
            if v.is_none() {
                v = core2.mx.get_json(&format!("/_matrix/client/v3/profile/{}", enc(uid))).await.ok().flatten();
            }
            let v = v.unwrap_or(Value::Null);
            let dn = v["displayname"].as_str().map(str::to_string).filter(|s| !s.is_empty());
            let av = v["avatar_url"].as_str().map(str::to_string).filter(|s| s.starts_with("mxc://"));
            enr2.lock().unwrap().members.insert(mkey2, (dn, av));
        });
        return (localpart(uid), None);
    };
    let name = dn.unwrap_or_else(|| localpart(uid));
    let Some(mxc) = mxc else { return (name, None) };
    let cached = enr.lock().unwrap().avatars.get(&mxc).cloned();
    match cached {
        Some(url) => (name, url),
        None => {
            let (core2, enr2, mxc2) = (core.clone(), enr.clone(), mxc.clone());
            spawn_fetch(core, enr, format!("avatar:{mxc}"), async move {
                let path = mxc2.trim_start_matches("mxc://");
                let url = async {
                    let (ct, bytes) = core2
                        .mx
                        .get_bytes(&format!("/_matrix/client/v1/media/thumbnail/{path}?width=96&height=96&method=crop"))
                        .await?;
                    anyhow::Ok(format!("data:{ct};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
                }
                .await
                .ok();
                enr2.lock().unwrap().avatars.insert(mxc2, url);
            });
            (name, None)
        }
    }
}
