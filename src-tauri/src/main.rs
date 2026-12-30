#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod config;
mod device;
mod engine;
mod feeds;
mod ha;
mod hub;
mod macros;
mod film;
mod meters;
mod vpn;
mod mc;
mod obs;
mod platform;
mod protocol;
mod render;
mod sound;
mod stream;
mod tools;
mod update;
mod web;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{atomic::Ordering, mpsc::channel, Arc, Mutex, RwLock},
    time::Duration,
};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_autostart::ManagerExt;

use config::{Config, Profile, Store};
use hub::{Hub, Msg, Shared};
use platform::Res;

type Hubs<'a> = State<'a, Shared>;
#[derive(Default)]
struct Pending(Mutex<Option<update::Update>>);

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

// ---------------------------------------------------------------- commands used by the GUI

/// The GUI is ready to receive events; answers with everything it needs.
#[tauri::command(async)]
fn start(app: AppHandle, hub: Hubs, pending: State<Pending>) -> Value {
    hub.gui.store(true, Ordering::Relaxed);
    hub.send(Msg::GuiOpened);
    let st = hub.status.lock().unwrap().clone();
    let s = hub.secrets.lock().unwrap().clone();
    json!({
        "config": *hub.cfg.read().unwrap(),
        "catalog": serde_json::from_str::<Value>(render::CATALOG).unwrap_or_default(),
        "sounds": serde_json::from_str::<Value>(sound::LIST).unwrap_or_default(),
        "presets": serde_json::from_str::<Value>(render::PRESETS).unwrap_or_default(),
        "version": update::VERSION,
        "linux": cfg!(target_os = "linux"),
        "needs_setup": platform::needs_setup(),
        "autostart": app.autolaunch().is_enabled().unwrap_or(false),
        "device_error": *hub.device_error.lock().unwrap(),
        "services": {"obs": st.obs},
        "secrets": {
            "obs_password": !s.obs_password.is_empty(),
            "github_token": !s.github_token.is_empty(),
            "ha_token": !s.ha_token.is_empty(),
        },
        "update": *pending.0.lock().unwrap(),
    })
}

#[tauri::command(async)]
fn save_config(hub: Hubs, mut config: Config) -> Res {
    config.normalize();
    let mut cur = hub.cfg.write().unwrap();
    // The active profile belongs to the engine; the GUI's copy may be a moment old.
    if config.profiles.iter().any(|p| p.id == cur.active_profile) {
        config.active_profile = cur.active_profile.clone();
    }
    let (a, b) = (&cur.settings, &config.settings);
    let obs = a.obs_enabled != b.obs_enabled || a.obs_host != b.obs_host || a.obs_port != b.obs_port;
    if *cur == config {
        return Ok(());
    }
    let mc = &config.settings.mc_profile;
    let renamed = *mc == cur.settings.mc_profile && !mc.is_empty() && mc::names(&config, mc) != mc::names(&cur, mc);
    hub.store.save(&config).map_err(|e| format!("Could not save: {e}"))?;
    let sound = a.sound_volume != b.sound_volume || a.sound_out != b.sound_out;
    *cur = config;
    drop(cur);
    hub.send(Msg::Config);
    if sound {
        let _ = hub.sound.send(sound::Cmd::Config);
    }
    if renamed {
        let _ = mc::update(&hub.cfg.read().unwrap().clone());
    }
    if obs {
        let _ = hub.obs.send(obs::Cmd::Reconnect);
    }
    Ok(())
}

#[tauri::command(async)]
fn set_secret(hub: Hubs, name: String, value: String) -> Res {
    let mut s = hub.secrets.lock().unwrap();
    let value = value.trim().to_string();
    match name.as_str() {
        "obs_password" => s.obs_password = value,
        "github_token" => s.github_token = value,
        "ha_token" => s.ha_token = value,
        _ => return Err("unknown setting".into()),
    }
    hub.store.save_secrets(&s).map_err(text)?;
    drop(s);
    if name == "obs_password" {
        let _ = hub.obs.send(obs::Cmd::Reconnect);
    }
    Ok(())
}

#[tauri::command]
fn stop_macros(hub: Hubs) {
    macros::stop_all(&hub);
}

#[tauri::command(async)]
fn mouse_position() -> Res<(i32, i32)> {
    platform::mouse_pos()
}

/// Lets Minecraft show the names of the user's own keys.
#[tauri::command(async)]
fn minecraft_names(hub: Hubs) -> Res<usize> {
    let cfg = hub.cfg.read().unwrap().clone();
    mc::update(&cfg)
}

#[tauri::command(async)]
fn ha_entities(hub: Hubs) -> Res<Vec<ha::Entity>> {
    ha::entities(&hub)
}

/// Presses a shortcut for the user, so that another program can record it.
#[tauri::command(async)]
fn send_keys(keys: String) -> Res {
    platform::tap_for(&keys, 120)
}

#[tauri::command]
fn goto_page(hub: Hubs, profile: String, page: String) {
    hub.send(Msg::Goto { profile, page });
}

/// Switches the deck off or on.
#[tauri::command]
fn sleep_deck(hub: Hubs, off: bool) {
    hub.send(Msg::Sleep(Some(off)));
}

/// Pressing a control in the GUI does the same as on the deck.
#[tauri::command]
fn press(hub: Hubs, input: protocol::Input) {
    hub.send(Msg::Input { input, from_gui: true });
}

#[tauri::command(async)]
fn list_apps() -> Vec<platform::App> {
    platform::list_apps()
}

#[tauri::command(async)]
fn browsers() -> Vec<platform::Browser> {
    platform::browsers()
}

/// Small preview for the app list.
#[tauri::command(async)]
fn app_icon(id: String) -> Option<String> {
    let (data, _) = platform::app_icon(&id)?;
    let img = render::decode(&data, 48)?;
    let img = if img.width() > 48 { img.thumbnail(48, 48) } else { img };
    Some(data_url(&render::png(&img.into_rgba8())))
}

fn data_url(png: &[u8]) -> String {
    format!("data:image/png;base64,{}", B64.encode(png))
}

/// Copies an app's icon into the user's pictures.
#[tauri::command(async)]
fn use_app_icon(hub: Hubs, id: String) -> Res<String> {
    let (data, ext) = platform::app_icon(&id).ok_or("This app has no icon")?;
    add_picture(&hub, &data, &ext)
}

#[tauri::command(async)]
fn use_favicon(hub: Hubs, url: String) -> Res<String> {
    match web::favicon(&url) {
        Ok(png) => add_picture(&hub, &png, "png"),
        Err(e) => web::brand(&url).ok_or(e),
    }
}

fn add_picture(hub: &Hub, data: &[u8], ext: &str) -> Res<String> {
    let img = render::decode(data, 256).ok_or("This picture can't be read. Use PNG, JPG, WebP, GIF, BMP, ICO or SVG.")?;
    // Keep vector files; shrink everything else to what an 800x480 panel can show.
    let name = if ext == "svg" {
        hub.store.add_asset(data, "svg")
    } else if data.starts_with(b"GIF8") && data.len() <= 15 << 20 {
        hub.store.add_asset(data, "gif") // may move
    } else if img.width() > 1600 || img.height() > 1600 {
        hub.store.add_asset(&render::png(&img.thumbnail(1600, 1600).into_rgba8()), "png")
    } else {
        hub.store.add_asset(&render::png(&img.into_rgba8()), "png")
    };
    Ok(format!("file:{}", name.map_err(text)?))
}

#[tauri::command(async)]
fn import_picture(hub: Hubs, path: Option<String>, data: Option<String>, moving: Option<bool>) -> Res<String> {
    let bytes = match (path, data) {
        (Some(p), _) => {
            if std::fs::metadata(&p).map_err(text)?.len() > 60 << 20 {
                return Err("This picture is too large".into());
            }
            std::fs::read(p).map_err(text)?
        }
        (_, Some(d)) => B64.decode(d.split(',').next_back().unwrap_or("")).map_err(text)?,
        _ => return Err("No picture given".into()),
    };
    if moving == Some(true) && bytes.starts_with(b"GIF8") {
        if let Some(name) = film::from_gif(&hub.store, &bytes) {
            return Ok(name);
        }
    }
    let ext = if bytes.windows(4).take(1024).any(|w| w == b"<svg") { "svg" } else { "png" };
    add_picture(&hub, &bytes, ext)
}

/// Whether videos can be read without the window's help.
#[tauri::command(async)]
fn has_ffmpeg() -> bool {
    tools::has("ffmpeg")
}

/// The full address of a video on a website, and how many MB of helper programs it still needs.
#[tauri::command(async)]
fn check_stream(url: String) -> Res<(String, u32)> {
    let url = web::normalize(&url)?;
    let mb = tools::missing(&url).iter().map(|t| t.mb).sum();
    Ok((url, mb))
}

#[tauri::command(async)]
fn get_stream_tools(hub: Hubs, url: String) -> Res<bool> {
    tools::install(&tools::missing(&url), |at, all| hub.event("video_progress", json!([at, all])))?;
    Ok(true)
}

/// Tries a sound out, only on this PC's speakers. Stops it if it plays.
#[tauri::command]
fn play_sound(hub: Hubs, file: String) {
    let _ = hub.sound.send(sound::Cmd::Play { path: file, volume: 1.0, again: "stop".into(), test: true });
}

#[tauri::command]
fn stop_sound(hub: Hubs, file: Option<String>) {
    let _ = hub.sound.send(sound::Cmd::Stop(file));
}

#[tauri::command(async)]
fn sound_shape(hub: Hubs, file: String) -> Res<(f32, Vec<f32>)> {
    sound::shape(&hub.store, &file, 200)
}

#[tauri::command(async)]
fn sound_devices() -> Vec<(String, String)> {
    sound::devices()
}

/// Adds a file, given by its path or by what is in it. A number instead of a sound says how many MB of helper
/// programs are needed first.
#[tauri::command(async)]
fn add_sound(hub: Hubs, name: String, data: Option<String>) -> Res<Value> {
    film::STOP.store(false, Ordering::Relaxed);
    let path = PathBuf::from(&name);
    let mut temp = None;
    let path = match data {
        None => path,
        Some(d) => {
            let ext: String = path.extension().unwrap_or_default().to_string_lossy().chars().filter(char::is_ascii_alphanumeric).take(5).collect();
            let p = hub.store.dir.join("assets").join(format!("drop-{}.{ext}", std::process::id()));
            std::fs::write(&p, B64.decode(d.split(',').next_back().unwrap_or("")).map_err(text)?).map_err(text)?;
            temp = Some(p.clone());
            p
        }
    };
    let r = if sound::needs_ffmpeg(&path) && !tools::has("ffmpeg") {
        Ok(json!(tools::FFMPEG.mb))
    } else {
        let stem = PathBuf::from(&name).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        sound::from_file(&hub.store, &path, &stem, |at, all| hub.event("video_progress", json!([at, all]))).map(|s| json!(s))
    };
    if let Some(p) = temp {
        let _ = std::fs::remove_file(p);
    }
    r
}

/// Adds the sound of a link. Ask `check_stream` first.
#[tauri::command(async)]
fn link_sound(hub: Hubs, url: String) -> Res<Option<config::Sound>> {
    film::STOP.store(false, Ordering::Relaxed);
    sound::from_link(&hub.store, &web::normalize(&url)?, |at, all| hub.event("video_progress", json!([at, all])))
}

#[tauri::command(async)]
fn sound_tools(hub: Hubs) -> Res<bool> {
    tools::install(&[tools::FFMPEG], |at, all| hub.event("video_progress", json!([at, all])))?;
    Ok(true)
}

#[tauri::command(async)]
fn import_video(hub: Hubs, path: String) -> Res<Option<String>> {
    film::STOP.store(false, Ordering::Relaxed);
    let fps = hub.cfg.read().unwrap().settings.video_fps;
    let m = film::from_video(&hub.store, &path, fps, |at, all| hub.event("video_progress", json!([at, all])))?.ok_or("FFmpeg is missing")?;
    if film::STOP.load(Ordering::Relaxed) {
        return Ok(None);
    }
    keep_film(&hub, m).map(Some)
}

#[tauri::command]
fn stop_video() {
    film::STOP.store(true, Ordering::Relaxed);
}

fn keep_film(hub: &Hubs, m: film::Maker) -> Res<String> {
    if let Some(n) = m.note() {
        hub.toast(&n);
    }
    m.finish(&hub.store)
}

/// Videos that the window plays and cuts into pictures itself.
#[derive(Default)]
struct Making(Mutex<Option<film::Maker>>);

#[derive(serde::Deserialize)]
struct Shot {
    end: u32,
    jpeg: String,
}

#[tauri::command(async)]
fn film_start(hub: Hubs, making: State<Making>) -> Res {
    *making.0.lock().unwrap() = Some(film::Maker::new(&hub.store)?);
    Ok(())
}

/// Says whether there is room for more.
#[tauri::command(async)]
fn film_add(making: State<Making>, shots: Vec<Shot>) -> Res<bool> {
    let mut m = making.0.lock().unwrap();
    let m = m.as_mut().ok_or("The video was cancelled")?;
    for s in shots {
        if !m.add(s.end, B64.decode(s.jpeg).map_err(text)?)? {
            return Ok(false);
        }
    }
    Ok(true)
}

#[tauri::command(async)]
fn film_end(hub: Hubs, making: State<Making>, keep: bool) -> Res<Option<String>> {
    match making.0.lock().unwrap().take() {
        Some(m) if keep => keep_film(&hub, m).map(Some),
        _ => Ok(None),
    }
}

/// A picture or icon for display in the GUI.
#[tauri::command(async)]
fn picture(hub: Hubs, name: String, panel: bool) -> Option<String> {
    if panel {
        return hub.renderer.panel(&name).map(|p| data_url(&render::png(&p)));
    }
    hub.renderer.icon(&name, 96, image::Rgba([255; 4])).map(|p| data_url(&render::png(&p)))
}

/// All of a picture or video without its view, for moving it around: how it looks and its size.
/// With `at` it is a moment (in ms) of a video that already runs.
#[tauri::command(async)]
fn whole_picture(hub: Hubs, name: String, at: Option<u64>) -> Res<Option<(String, u32, u32)>> {
    let base = config::cut_view(&name).1;
    let img = match (hub.renderer.whole(base, at.unwrap_or(0)), base.strip_prefix(stream::PREFIX)) {
        (Some(i), _) => i,
        (None, Some(url)) if at.is_none() => stream::snapshot(url)?,
        (None, _) if at.is_some() => return Ok(None),
        _ => return Err("This picture can't be read".into()),
    };
    let moves = film::is_film(base) || stream::is_stream(base);
    let src = if moves { format!("data:image/jpeg;base64,{}", B64.encode(film::jpeg(&img))) } else { data_url(&render::png(&img)) };
    Ok(Some((src, img.width(), img.height())))
}

#[tauri::command(async)]
fn icon_library() -> String {
    render::icons_json()
}

#[tauri::command(async)]
fn audio_devices(input: bool) -> Res<Vec<platform::AudioDevice>> {
    platform::audio_devices(input)
}

#[tauri::command(async)]
fn audio_apps() -> Res<Vec<String>> {
    platform::audio_apps()
}

#[tauri::command(async)]
fn running_apps() -> Vec<String> {
    let mut v: Vec<String> = platform::running().into_iter().collect();
    v.sort();
    v
}

#[tauri::command(async)]
fn set_boot_picture(hub: Hubs, name: String) -> Res {
    let p = hub.renderer.panel(&name).ok_or("This picture can't be read")?;
    let jpeg = render::encode(&p, protocol::MAX_BOOT_IMAGE);
    let (tx, rx) = channel();
    hub.send(Msg::BootPicture(jpeg, tx));
    rx.recv_timeout(Duration::from_secs(30)).map_err(|_| "The deck did not answer".to_string())??;
    let mut c = hub.cfg.write().unwrap();
    c.settings.boot_picture = name;
    hub.store.save(&c).map_err(text)
}

#[tauri::command]
fn test_seamless(hub: Hubs) {
    hub.send(Msg::TestSeamless);
}

#[tauri::command]
fn set_autostart(app: AppHandle, on: bool) -> Res<bool> {
    let a = app.autolaunch();
    if on { a.enable() } else { a.disable() }.map_err(text)?;
    // The entry is written without quotes, which breaks for paths with spaces (AppImage).
    #[cfg(target_os = "linux")]
    if on {
        if let Some(file) = app.path().home_dir().ok().map(|h| h.join(".config/autostart/S10 Studio.desktop")) {
            if let Ok(old) = std::fs::read_to_string(&file) {
                std::fs::write(&file, platform::linux::quote_exec(&old)).map_err(text)?;
            }
        }
    }
    a.is_enabled().map_err(text)
}

#[tauri::command(async)]
fn setup_access() -> Res<bool> {
    platform::setup_access()?;
    std::thread::sleep(Duration::from_millis(500));
    platform::prepare_input();
    Ok(platform::needs_setup())
}

#[tauri::command(async)]
/// Says how many videos were left out because they are too big to share.
fn export_profile(hub: Hubs, id: String, path: String) -> Res<u32> {
    let c = hub.cfg.read().unwrap();
    let p = c.profiles.iter().find(|p| p.id == id).ok_or("Profile not found")?;
    let body = serde_json::to_string(p).map_err(text)?;
    let mut assets = BTreeMap::new();
    let mut left_out = std::collections::BTreeSet::new();
    for part in body.split("file:").skip(1) {
        let name: String = part.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '.').collect();
        let file = hub.store.asset(&name);
        if file.as_ref().and_then(|p| p.metadata().ok()).is_some_and(|m| m.len() > 100 << 20) {
            left_out.insert(name);
        } else if let Some(data) = file.and_then(|p| std::fs::read(p).ok()) {
            assets.insert(name, B64.encode(data));
        }
    }
    let sounds: Vec<_> = c.sounds.iter().filter(|s| assets.contains_key(s.file.trim_start_matches("file:"))).collect();
    let out = json!({"s10_studio_profile": 1, "profile": p, "assets": assets, "sounds": sounds});
    std::fs::write(path, out.to_string()).map_err(text)?;
    Ok(left_out.len() as u32)
}

/// Returns the new profile and whether it contains things that run programs.
#[tauri::command(async)]
fn import_profile(hub: Hubs, path: String) -> Res<Value> {
    let v: Value = serde_json::from_slice(&std::fs::read(path).map_err(text)?).map_err(|_| "This is not a profile file")?;
    if v["s10_studio_profile"] != 1 {
        return Err("This is not a profile file".into());
    }
    let mut body = v["profile"].to_string();
    let mut files = BTreeMap::new();
    for (name, data) in v["assets"].as_object().into_iter().flatten() {
        let bytes = B64.decode(data.as_str().unwrap_or("")).map_err(text)?;
        let new = if film::is_film(name) {
            if !film::Reel::check(&bytes) {
                return Err("This profile file is damaged".into());
            }
            format!("file:{}", hub.store.add_asset(&bytes, "film").map_err(text)?)
        } else if let Some(ext) = sound::FILES.iter().find(|e| name.ends_with(&format!(".{e}"))) {
            if !sound::check(&bytes) {
                return Err("This profile file is damaged".into());
            }
            format!("file:{}", hub.store.add_asset(&bytes, ext).map_err(text)?)
        } else {
            add_picture(&hub, &bytes, if name.ends_with(".svg") { "svg" } else { "png" })?
        };
        body = body.replace(&format!("file:{name}"), &new);
        files.insert(format!("file:{name}"), new);
    }
    let mut body: Value = serde_json::from_str(&body).map_err(|_| "This profile file is damaged")?;
    config::modernize(&mut body);
    let mut p: Profile = serde_json::from_value(body).map_err(|_| "This profile file is damaged")?;
    p.id = format!("p{}", std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis()));
    let probe = Config { profiles: vec![p.clone()], ..Default::default() };
    let risky = ["cmd.run", "file.open", "app.open", "http.request", "key.text", "text.line", "game.chat", "macro.run", "info.command", "clip.fthr", "ha."].iter().any(|k| probe.uses(k));
    // Names, volumes and cuts of its sounds.
    let sounds: Vec<config::Sound> = v["sounds"].as_array().into_iter().flatten().filter_map(|s| {
        let mut s: config::Sound = serde_json::from_value(s.clone()).ok()?;
        s.file = files.get(&s.file)?.clone();
        (!hub.cfg.read().unwrap().sounds.iter().any(|x| x.file == s.file)).then_some(s)
    }).collect();
    Ok(json!({"profile": p, "risky": risky, "sounds": sounds}))
}

#[tauri::command(async)]
fn check_update(hub: Hubs, pending: State<Pending>) -> Res<Option<update::Update>> {
    let token = hub.secrets.lock().unwrap().github_token.clone();
    let u = update::check(&token)?;
    *pending.0.lock().unwrap() = u.clone();
    Ok(u)
}

#[tauri::command(async)]
fn install_update(app: AppHandle, hub: Hubs, pending: State<Pending>) -> Res {
    let u = pending.0.lock().unwrap().clone().ok_or("No update found")?;
    let token = hub.secrets.lock().unwrap().github_token.clone();
    let mut last = -1;
    update::install(&u, &hub.store.dir, &token, |p| {
        let pct = (p * 100.0) as i32;
        if pct != last {
            last = pct;
            hub.event("update_progress", json!(pct));
        }
    })?;
    if cfg!(windows) {
        quit(&app); // the installer starts the new version
    } else {
        goodbye(&hub);
        app.restart();
    }
    Ok(())
}

// ---------------------------------------------------------------- window, tray, start and end

fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    // Created on demand and destroyed on close: without a window there is no browser engine in memory.
    let r = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
        .title("S10 Studio")
        .inner_size(1180.0, 780.0)
        .min_inner_size(940.0, 640.0)
        .center()
        // Lets the page itself handle dragging, both for keys and for dropped pictures.
        .disable_drag_drop_handler()
        .build();
    if let Err(e) = r {
        eprintln!("could not open the window: {e}");
    }
}

fn goodbye(hub: &Shared) {
    macros::stop_all(hub);
    let (tx, rx) = channel();
    hub.send(Msg::Quit(tx));
    let _ = rx.recv_timeout(Duration::from_secs(2));
    let (tx, rx) = channel();
    let _ = hub.sound.send(sound::Cmd::Quit(tx));
    let _ = rx.recv_timeout(Duration::from_secs(2));
}

fn quit(app: &AppHandle) {
    goodbye(&app.state::<Shared>());
    app.exit(0);
}

fn start_threads(app: &AppHandle, dir: PathBuf) -> std::io::Result<Shared> {
    let store = Store::new(dir)?;
    update::clean(&store.dir);
    tools::init(&store.dir);
    let cfg = store.load();
    store.sweep_assets(&cfg);
    let (tx, rx) = channel();
    let (deck, deck_rx) = channel();
    let (ob, ob_rx) = channel();
    let (so, so_rx) = channel();
    let handle = app.clone();
    let hub: Shared = Arc::new(Hub {
        cfg: RwLock::new(cfg),
        secrets: Mutex::new(store.secrets()),
        renderer: render::Renderer::new(store.clone()),
        store,
        status: Default::default(),
        device: Default::default(),
        device_error: Default::default(),
        gui: false.into(),
        tx,
        deck,
        obs: ob,
        sound: so,
        meters: Default::default(),
        emit: Box::new(move |name, v| {
            let _ = handle.emit(name, v);
        }),
    });
    let go = |name: &str, f: Box<dyn FnOnce() + Send>| {
        std::thread::Builder::new().name(name.into()).spawn(f).map(|_| ())
    };
    let engine = engine::Engine::new(hub.clone());
    go("engine", Box::new(move || engine.run(rx)))?;
    let h = hub.clone();
    go("deck", Box::new(move || device::run(h, deck_rx)))?;
    let h = hub.clone();
    go("obs", Box::new(move || obs::run(h, ob_rx)))?;
    let h = hub.clone();
    go("sound", Box::new(move || sound::run(so_rx, h)))?;
    let h = hub.clone();
    go("meters", Box::new(move || meters::run(h)))?;
    let h = hub.clone();
    go("audio", Box::new(move || {
        platform::prepare_input();
        platform::watch_audio(|program| {
            if program {
                return h.meters.poke();
            }
            let (out, mic) = (platform::level(false).unwrap_or_default(), platform::level(true).unwrap_or_default());
            h.update(|s| {
                s.out = out;
                s.mic = mic;
            });
        })
    }))?;
    Ok(hub)
}

fn watch_updates(app: AppHandle) {
    std::thread::spawn(move || {
        // Opened by the user, or started with the PC, which may still be connecting to the internet.
        let background = std::env::args().any(|a| a == "--background");
        std::thread::sleep(Duration::from_secs(if background { 20 } else { 2 }));
        loop {
            let hub = app.state::<Shared>();
            let mut wait = 6 * 3600;
            if hub.cfg.read().unwrap().settings.auto_update {
                let token = hub.secrets.lock().unwrap().github_token.clone();
                match update::check(&token) {
                    Ok(Some(u)) => {
                        hub.event("update", json!(u));
                        *app.state::<Pending>().0.lock().unwrap() = Some(u);
                    }
                    Ok(None) => {}
                    Err(_) => wait = 900,
                }
            }
            std::thread::sleep(Duration::from_secs(wait));
        }
    });
}

fn main() {
    // The Windows installer asks for a newer version this way before it finishes.
    let args: Vec<String> = std::env::args().collect();
    if let [_, a, to] = &args[..] {
        if a == "--fetch-latest" {
            std::process::exit(match update::fetch_newer(std::path::Path::new(to)) {
                Ok(true) => 0,
                Ok(false) => 2,
                Err(_) => 1,
            });
        }
    }
    #[cfg(target_os = "linux")]
    if std::path::Path::new("/proc/driver/nvidia").exists() && std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        // Avoids an empty window with NVIDIA's driver.
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }

    let app = tauri::Builder::default()
        // Must be first: a second start only shows the window of the running app.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show_window(app)))
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec!["--background"])))
        .plugin(tauri_plugin_dialog::init())
        .manage(Pending::default())
        .manage(Making::default())
        .invoke_handler(tauri::generate_handler![
            start, save_config, set_secret, stop_macros, mouse_position, minecraft_names, ha_entities, send_keys, goto_page, press, sleep_deck, list_apps, browsers, app_icon, use_app_icon,
            use_favicon, import_picture, whole_picture, has_ffmpeg, play_sound, stop_sound, sound_shape, sound_devices, add_sound, link_sound, sound_tools, check_stream, get_stream_tools, import_video, stop_video, film_start, film_add, film_end, picture, icon_library, audio_devices, audio_apps, running_apps,
            set_boot_picture, test_seamless, set_autostart, setup_access, export_profile, import_profile,
            check_update, install_update
        ])
        .setup(|app| {
            let dir = match std::env::var_os("S10_CONFIG_DIR") {
                Some(d) => d.into(),
                None => app.path().app_config_dir()?,
            };
            let h = app.handle();
            app.manage(start_threads(h, dir)?);

            let open = MenuItem::with_id(app, "open", "Open S10 Studio", true, None::<&str>)?;
            let off = MenuItem::with_id(app, "sleep", "Turn the deck off or on", true, None::<&str>)?;
            let exit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let tray = TrayIconBuilder::with_id("tray")
                .icon(app.default_window_icon().ok_or("no icon")?.clone())
                .tooltip("S10 Studio")
                .menu(&Menu::with_items(app, &[&open, &off, &exit])?)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, e| match e.id().as_ref() {
                    "open" => show_window(app),
                    "sleep" => app.state::<Shared>().send(Msg::Sleep(None)),
                    "quit" => quit(app),
                    _ => {}
                })
                .on_tray_icon_event(|t, e| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                        show_window(t.app_handle());
                    }
                })
                .build(app);
            if let Err(e) = tray {
                eprintln!("no tray icon: {e}");
            }
            if !std::env::args().any(|a| a == "--background") {
                show_window(h);
            }
            watch_updates(h.clone());
            Ok(())
        })
        .on_window_event(|w, e| {
            if let WindowEvent::Destroyed = e {
                w.state::<Shared>().gui.store(false, Ordering::Relaxed);
                // Hand the memory the window needed back to the system.
                #[cfg(all(target_os = "linux", target_env = "gnu"))]
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_secs(1));
                    // SAFETY: plain libc call without arguments that could be invalid.
                    unsafe { libc::malloc_trim(0) };
                });
            }
        })
        .build(tauri::generate_context!())
        .expect("could not start S10 Studio");

    app.run(|_, e| {
        // Closing the window keeps the deck working in the background.
        if let RunEvent::ExitRequested { code: None, api, .. } = e {
            api.prevent_exit();
        }
    });
}
