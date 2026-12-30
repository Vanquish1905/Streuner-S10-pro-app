use super::*;
use std::{collections::HashSet, os::windows::process::CommandExt, path::Path, process::Command, time::Duration};
use windows::{
    core::{Interface, GUID, HRESULT, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, FILETIME, POINT, PROPERTYKEY},
        Graphics::Gdi::*,
        NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2},
        Storage::FileSystem::GetDiskFreeSpaceExW,
        Media::Audio::{Endpoints::{IAudioEndpointVolume, IAudioMeterInformation}, *},
        System::{
            Com::{StructuredStorage::PropVariantToStringAlloc, *},
            Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, GetSystemPowerStatus, SetSuspendState, SYSTEM_POWER_STATUS},
            Registry::*,
            RemoteDesktop::*,
            Shutdown::LockWorkStation,
            SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::*,
        },
        UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
};

const NO_WINDOW: u32 = 0x0800_0000;

fn err(e: windows::core::Error) -> String {
    e.message()
}

/// COM has to be started once per thread.
fn com() {
    thread_local!(static INIT: () = unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); });
    INIT.with(|_| ());
}

unsafe fn take(p: PWSTR) -> String {
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as _));
    s
}

// ---------------------------------------------------------------- processes

fn shell_open(target: &str, args: &str) -> Res {
    com();
    let (t, a) = (HSTRING::from(target), HSTRING::from(args));
    let r = unsafe { ShellExecuteW(None, PCWSTR::null(), &t, &a, PCWSTR::null(), SW_SHOWNORMAL) };
    if r.0 as usize > 32 { Ok(()) } else { Err(format!("Windows could not open {target}")) }
}

pub fn open(target: &str) -> Res {
    shell_open(target, "")
}

pub fn run(cmd: &str) -> Res {
    // raw_arg keeps the user's own quoting intact.
    Command::new("cmd").arg("/C").raw_arg(cmd).creation_flags(NO_WINDOW).spawn().map(|_| ()).map_err(|e| e.to_string())
}

pub fn close_app(name: &str, force: bool) -> Res {
    let exe = format!("{}.exe", name.trim().trim_end_matches(".exe"));
    let mut c = Command::new("taskkill");
    c.args(["/IM", &exe]).creation_flags(NO_WINDOW);
    if force {
        c.arg("/F");
    }
    if c.status().is_ok_and(|s| s.success()) { Ok(()) } else { Err(format!("{name} is not running")) }
}

fn process_name(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        r.ok()?;
        let path = String::from_utf16_lossy(&buf[..len as usize]).to_lowercase();
        Some(path.rsplit('\\').next()?.trim_end_matches(".exe").to_string())
    }
}

pub fn running() -> HashSet<String> {
    let mut pids = vec![0u32; 4096];
    let mut used = 0;
    let size = (pids.len() * 4) as u32;
    unsafe {
        let _ = windows::Win32::System::ProcessStatus::EnumProcesses(pids.as_mut_ptr(), size, &mut used);
    }
    pids.truncate(used as usize / 4);
    pids.into_iter().filter_map(process_name).collect()
}

pub fn active_app() -> Option<String> {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    process_name(pid)
}

// ---------------------------------------------------------------- keyboard & mouse

/// Keys of Japanese and Brazilian keyboards, for when F13 to F24 are used up.
const OWN: [u16; 8] = [0x73, 0x78, 0x79, 0x70, 0x7b, 0x7e, 0x77, 0x7d];

/// The number games know a key by.
pub fn scan_code(code: &str) -> Option<u16> {
    key(code).map(|(s, ext)| s | if ext { 0x100 } else { 0 })
}

/// Scan code and whether it is an "extended" key. Physical, so it fits every keyboard layout.
fn key(code: &str) -> Option<(u16, bool)> {
    const LETTERS: [u16; 26] = [
        0x1e, 0x30, 0x2e, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31, 0x18, 0x19, 0x10, 0x13,
        0x1f, 0x14, 0x16, 0x2f, 0x11, 0x2d, 0x15, 0x2c,
    ];
    if let Some(n) = code.strip_prefix("Raw").and_then(|n| n.parse().ok()) {
        return Some((n, false));
    }
    if let Some(n) = code.strip_prefix("Own").and_then(|n| n.parse::<usize>().ok()) {
        return OWN.get(n.wrapping_sub(1)).map(|s| (*s, false));
    }
    if let Some(l) = code.strip_prefix("Key").filter(|l| l.len() == 1) {
        return LETTERS.get((l.as_bytes()[0]).wrapping_sub(b'A') as usize).map(|s| (*s, false));
    }
    if let Some(d) = code.strip_prefix("Digit").and_then(|d| d.parse::<u16>().ok()) {
        return Some((if d == 0 { 0x0b } else { d + 1 }, false));
    }
    if let Some(d) = code.strip_prefix("Numpad").and_then(|d| d.parse::<usize>().ok()) {
        return [0x52, 0x4f, 0x50, 0x51, 0x4b, 0x4c, 0x4d, 0x47, 0x48, 0x49].get(d).map(|s| (*s, false));
    }
    if let Some(n) = code.strip_prefix('F').and_then(|n| n.parse::<u16>().ok()) {
        return Some((match n {
            1..=10 => 0x3a + n,
            11 | 12 => 0x57 + n - 11,
            13..=23 => 0x64 + n - 13,
            24 => 0x76,
            _ => return None,
        }, false));
    }
    let e = |s| Some((s, true));
    let n = |s| Some((s, false));
    match code {
        "Escape" => n(0x01), "Tab" => n(0x0f), "CapsLock" => n(0x3a), "Space" => n(0x39), "Enter" => n(0x1c),
        "Backspace" => n(0x0e), "Delete" => e(0x53), "Insert" => e(0x52), "Home" => e(0x47), "End" => e(0x4f),
        "PageUp" => e(0x49), "PageDown" => e(0x51), "ArrowUp" => e(0x48), "ArrowDown" => e(0x50),
        "ArrowLeft" => e(0x4b), "ArrowRight" => e(0x4d), "ShiftLeft" => n(0x2a), "ShiftRight" => n(0x36),
        "ControlLeft" => n(0x1d), "ControlRight" => e(0x1d), "AltLeft" => n(0x38), "AltRight" => e(0x38),
        "MetaLeft" | "OSLeft" => e(0x5b), "MetaRight" | "OSRight" => e(0x5c), "ContextMenu" => e(0x5d),
        "PrintScreen" => e(0x37), "ScrollLock" => n(0x46), "Pause" => n(0x45), "NumLock" => e(0x45),
        "NumpadAdd" => n(0x4e), "NumpadSubtract" => n(0x4a), "NumpadMultiply" => n(0x37), "NumpadDivide" => e(0x35),
        "NumpadDecimal" => n(0x53), "NumpadEnter" => e(0x1c), "Minus" => n(0x0c), "Equal" => n(0x0d),
        "BracketLeft" => n(0x1a), "BracketRight" => n(0x1b), "Backslash" => n(0x2b), "IntlBackslash" => n(0x56),
        "Semicolon" => n(0x27), "Quote" => n(0x28), "Backquote" => n(0x29), "Comma" => n(0x33),
        "Period" => n(0x34), "Slash" => n(0x35), "MediaPlayPause" => e(0x22), "MediaTrackNext" => e(0x19),
        "MediaTrackPrevious" => e(0x10), "MediaStop" => e(0x24), "AudioVolumeUp" => e(0x30),
        "AudioVolumeDown" => e(0x2e), "AudioVolumeMute" => e(0x20),
        _ => None,
    }
}

#[cfg(test)]
pub fn has_key(code: &str) -> bool {
    key(code).is_some()
}

pub fn prepare_input() -> bool {
    true
}

fn send(list: &[INPUT]) -> Res {
    let n = unsafe { SendInput(list, std::mem::size_of::<INPUT>() as i32) };
    if n as usize == list.len() {
        Ok(())
    } else {
        Err("Windows blocked the input. A program running as administrator is probably in front.".into())
    }
}

fn key_input(scan: u16, vk: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, ..Default::default() } },
    }
}

pub fn press(shortcut: &str, down: bool) -> Res {
    let mut keys = Vec::new();
    for c in &resolve(shortcut) {
        let c = c.as_str();
        let (scan, ext) = key(c).ok_or_else(|| format!("unknown key {c}"))?;
        let up = if down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP };
        // Media keys and Pause have no reliable scan code, Windows knows them by virtual key.
        let vk = match c {
            "MediaPlayPause" => 0xb3, "MediaTrackNext" => 0xb0, "MediaTrackPrevious" => 0xb1, "MediaStop" => 0xb2,
            "AudioVolumeUp" => 0xaf, "AudioVolumeDown" => 0xae, "AudioVolumeMute" => 0xad, "Pause" => 0x13,
            "PrintScreen" => 0x2c, _ => 0,
        };
        let ext = if ext { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) };
        keys.push(if vk != 0 { key_input(scan, vk, ext | up) } else { key_input(scan, 0, KEYEVENTF_SCANCODE | ext | up) });
    }
    if keys.is_empty() {
        return Err("No shortcut set for this key".into());
    }
    if !down {
        keys.reverse();
    }
    send(&keys)
}

pub fn type_text(s: &str) -> Res {
    for line in s.replace("\r\n", "\n").split_inclusive('\n') {
        let mut v = Vec::new();
        for u in line.trim_end_matches('\n').encode_utf16() {
            v.push(key_input(u, 0, KEYEVENTF_UNICODE));
            v.push(key_input(u, 0, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
        }
        if !v.is_empty() {
            send(&v)?;
        }
        if line.ends_with('\n') {
            tap("Enter")?;
        }
    }
    Ok(())
}

fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, mouseData: data as u32, ..Default::default() } },
    }
}

pub fn mouse_button(button: &str, down: bool) -> Res {
    let (d, u, data) = match button {
        "right" => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
        "middle" => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
        "back" => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 1),
        "forward" => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 2),
        _ => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
    };
    send(&[mouse(if down { d } else { u }, data)])
}

/// Moves the pointer by some pixels. Games see this like a real mouse.
pub fn mouse_by(x: i32, y: i32) -> Res {
    let mut m = mouse(MOUSEEVENTF_MOVE, 0);
    m.Anonymous.mi.dx = x;
    m.Anonymous.mi.dy = y;
    send(&[m])
}

pub fn mouse_pos() -> Res<(i32, i32)> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.map_err(err)?;
    Ok((p.x, p.y))
}

pub fn mouse_to(x: i32, y: i32) -> Res {
    unsafe { SetCursorPos(x, y) }.map_err(err)
}

/// The keys that type a character on the current keyboard layout.
pub fn char_keys(c: char) -> Option<Vec<String>> {
    unsafe {
        let layout = GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), None));
        let v = VkKeyScanExW(u16::try_from(c as u32).ok()?, layout);
        if v == -1 {
            return None;
        }
        let scan = MapVirtualKeyExW((v & 0xff) as u32, MAPVK_VK_TO_VSC, Some(layout));
        let state = v >> 8;
        // AltGr is reported as Ctrl + Alt.
        let mods: &[&str] = match state & 7 {
            0 => &[],
            1 => &["ShiftLeft"],
            6 => &["AltRight"],
            _ => return None,
        };
        (scan != 0).then(|| mods.iter().map(|m| m.to_string()).chain([format!("Raw{scan}")]).collect())
    }
}

pub fn mouse_scroll(x: i32, y: i32) -> Res {
    if y != 0 {
        send(&[mouse(MOUSEEVENTF_WHEEL, y * 120)])?;
    }
    if x != 0 {
        send(&[mouse(MOUSEEVENTF_HWHEEL, x * 120)])?;
    }
    Ok(())
}

// ---------------------------------------------------------------- sound

fn enumerator() -> Res<IMMDeviceEnumerator> {
    com();
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.map_err(err)
}

fn flow(input: bool) -> EDataFlow {
    if input { eCapture } else { eRender }
}

fn endpoint(input: bool) -> Res<IAudioEndpointVolume> {
    unsafe {
        let d = enumerator()?.GetDefaultAudioEndpoint(flow(input), eConsole)
            .map_err(|_| if input { "No microphone found" } else { "No speakers found" })?;
        d.Activate(CLSCTX_ALL, None).map_err(err)
    }
}

pub fn level(input: bool) -> Res<Level> {
    let e = endpoint(input)?;
    unsafe {
        Ok(Level {
            volume: e.GetMasterVolumeLevelScalar().map_err(err)?,
            muted: e.GetMute().map_err(err)?.as_bool(),
        })
    }
}

pub fn change_level(input: bool, c: Change) -> Res {
    let e = endpoint(input)?;
    unsafe {
        match c {
            Change::Mute(m) => {
                let now = e.GetMute().map_err(err)?.as_bool();
                e.SetMute(m.unwrap_or(!now), std::ptr::null()).map_err(err)
            }
            _ => {
                let v = c.volume(e.GetMasterVolumeLevelScalar().map_err(err)?).unwrap_or(0.0);
                e.SetMasterVolumeLevelScalar(v, std::ptr::null()).map_err(err)
            }
        }
    }
}

pub fn audio_devices(input: bool) -> Res<Vec<AudioDevice>> {
    const NAME: PROPERTYKEY =
        PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };
    let en = enumerator()?;
    unsafe {
        let default = en.GetDefaultAudioEndpoint(flow(input), eConsole).and_then(|d| d.GetId()).map(|p| take(p)).unwrap_or_default();
        let list = en.EnumAudioEndpoints(flow(input), DEVICE_STATE_ACTIVE).map_err(err)?;
        let mut out = Vec::new();
        for i in 0..list.GetCount().map_err(err)? {
            let d = list.Item(i).map_err(err)?;
            let id = take(d.GetId().map_err(err)?);
            let name = d.OpenPropertyStore(STGM_READ).and_then(|s| s.GetValue(&NAME))
                .and_then(|v| PropVariantToStringAlloc(&v)).map(|p| take(p)).unwrap_or_else(|_| id.clone());
            out.push(AudioDevice { default: id == default, id, name });
        }
        Ok(out)
    }
}

/// Not in the SDK, but it is what every "switch speakers" tool uses since Windows 7.
#[windows_core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: windows_core::IUnknown {
    unsafe fn get_mix_format(&self) -> HRESULT;
    unsafe fn get_device_format(&self) -> HRESULT;
    unsafe fn reset_device_format(&self) -> HRESULT;
    unsafe fn set_device_format(&self) -> HRESULT;
    unsafe fn get_processing_period(&self) -> HRESULT;
    unsafe fn set_processing_period(&self) -> HRESULT;
    unsafe fn get_share_mode(&self) -> HRESULT;
    unsafe fn set_share_mode(&self) -> HRESULT;
    unsafe fn get_property_value(&self) -> HRESULT;
    unsafe fn set_property_value(&self) -> HRESULT;
    unsafe fn set_default_endpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
    unsafe fn set_endpoint_visibility(&self) -> HRESULT;
}

pub fn set_audio_device(_input: bool, id: &str) -> Res {
    com();
    let id = HSTRING::from(id);
    unsafe {
        let p: IPolicyConfig =
            CoCreateInstance(&GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9), None, CLSCTX_ALL).map_err(err)?;
        for role in [eConsole, eMultimedia, eCommunications] {
            p.set_default_endpoint(PCWSTR(id.as_ptr()), role).ok().map_err(err)?;
        }
    }
    Ok(())
}

fn sessions() -> Res<Vec<(String, ISimpleAudioVolume)>> {
    Ok(controls()?.into_iter().filter_map(|(n, s)| Some((n, s.cast().ok()?))).collect())
}

fn controls() -> Res<Vec<(String, IAudioSessionControl2)>> {
    unsafe {
        let d = enumerator()?.GetDefaultAudioEndpoint(eRender, eConsole).map_err(err)?;
        let m: IAudioSessionManager2 = d.Activate(CLSCTX_ALL, None).map_err(err)?;
        let list = m.GetSessionEnumerator().map_err(err)?;
        let mut out = Vec::new();
        for i in 0..list.GetCount().map_err(err)? {
            let Ok(s) = list.GetSession(i).and_then(|s| s.cast::<IAudioSessionControl2>()) else { continue };
            // Returns an error-like success code for shared sessions, the pid is still right.
            let Ok(pid) = s.GetProcessId() else { continue };
            if let Some(n) = process_name(pid) {
                out.push((n, s));
            }
        }
        Ok(out)
    }
}

pub fn audio_apps() -> Res<Vec<String>> {
    let mut v: Vec<String> = sessions()?.into_iter().map(|s| s.0).collect();
    v.sort();
    v.dedup();
    Ok(v)
}

pub fn change_app(name: &str, c: Change) -> Res {
    let want = name.trim().trim_end_matches(".exe").to_lowercase();
    let mut hit = false;
    for (_, v) in sessions()?.into_iter().filter(|s| s.0 == want) {
        hit = true;
        unsafe {
            match c {
                Change::Mute(m) => {
                    let now = v.GetMute().map_err(err)?.as_bool();
                    v.SetMute(m.unwrap_or(!now), std::ptr::null()).map_err(err)?;
                }
                _ => {
                    let n = c.volume(v.GetMasterVolume().map_err(err)?).unwrap_or(1.0);
                    v.SetMasterVolume(n, std::ptr::null()).map_err(err)?;
                }
            }
        }
    }
    if hit { Ok(()) } else { Err(format!("{name} is not playing any sound")) }
}

/// Reading the level takes microseconds here, so a slow poll is the simplest reliable way.
pub fn watch_audio(f: impl Fn(bool)) {
    let mut last = None;
    loop {
        let now = (level(false).ok(), level(true).ok());
        if last != Some(now) {
            last = Some(now);
            f(false);
        }
        std::thread::sleep(Duration::from_millis(700));
    }
}

/// Volumes and loudness of the programs that play sound.
pub struct Mixer {
    meters: Vec<(String, IAudioMeterInformation)>,
    ends: std::collections::HashMap<bool, (std::time::Instant, Option<IAudioMeterInformation>)>,
}

impl Mixer {
    /// Windows is asked this often, which takes well under a millisecond per program.
    pub const PAUSE: Duration = Duration::from_millis(700);

    pub fn new() -> Self {
        Self { meters: vec![], ends: Default::default() }
    }

    pub fn apps(&mut self) -> Vec<(Vec<String>, Level)> {
        self.meters.clear();
        let mut out = Vec::new();
        for (name, s) in controls().unwrap_or_default() {
            // Programs that ended stay in the list for a while.
            if unsafe { s.GetState() }.is_ok_and(|x| x == AudioSessionStateExpired) {
                continue;
            }
            let Ok(v) = s.cast::<ISimpleAudioVolume>() else { continue };
            let level = unsafe {
                Level { volume: v.GetMasterVolume().unwrap_or(1.0), muted: v.GetMute().is_ok_and(|m| m.as_bool()) }
            };
            if let Ok(m) = s.cast() {
                self.meters.push((name.clone(), m));
            }
            out.push((vec![name], level));
        }
        out
    }

    /// How loud it is right now.
    pub fn peaks(&mut self, want: &[crate::meters::Target]) -> std::collections::HashMap<crate::meters::Target, f32> {
        use crate::meters::Target;
        let peak = |m: &IAudioMeterInformation| unsafe { m.GetPeakValue() }.unwrap_or(0.0);
        want.iter().map(|t| {
            let v = match t {
                Target::App(n) => self.meters.iter().filter(|m| m.0 == *n).map(|m| peak(&m.1)).fold(0.0, f32::max),
                _ => {
                    let input = *t == Target::Mic;
                    let e = self.ends.entry(input).or_insert_with(|| (std::time::Instant::now(), end_meter(input)));
                    // The user may have chosen other speakers.
                    if e.0.elapsed() > Duration::from_secs(3) {
                        *e = (std::time::Instant::now(), end_meter(input));
                    }
                    e.1.as_ref().map_or(0.0, peak)
                }
            };
            (t.clone(), v)
        }).collect()
    }
}

fn end_meter(input: bool) -> Option<IAudioMeterInformation> {
    unsafe { enumerator().ok()?.GetDefaultAudioEndpoint(flow(input), eConsole).ok()?.Activate(CLSCTX_ALL, None).ok() }
}

/// Whether Caps Lock ("caps"), Num Lock ("num") or Scroll Lock ("scroll") is on.
pub fn lock_key(which: &str) -> Option<bool> {
    let k = match which {
        "num" => VK_NUMLOCK,
        "scroll" => VK_SCROLL,
        _ => VK_CAPITAL,
    };
    Some(unsafe { GetKeyState(k.0 as i32) } & 1 != 0)
}

// ---------------------------------------------------------------- installed programs

pub fn list_apps() -> Vec<App> {
    com();
    let mut out = Vec::new();
    let _: windows::core::Result<()> = (|| unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut one = [None];
            let mut got = 0;
            if items.Next(&mut one, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            let Some(it) = one[0].take() else { break };
            let (Ok(name), Ok(id)) = (it.GetDisplayName(SIGDN_NORMALDISPLAY), it.GetDisplayName(SIGDN_PARENTRELATIVEPARSING))
            else { continue };
            let (name, id) = (take(name), take(id));
            let low = format!("{name} {id}").to_lowercase();
            // The start menu also lists web links, manuals and uninstallers.
            if ["uninstall", "deinstall", "http:", "https:", ".chm", ".url", ".txt", ".pdf", ".htm"].iter().any(|b| low.contains(b)) {
                continue;
            }
            let file = id.rsplit('\\').next().unwrap_or("").to_lowercase();
            let exe = match file.strip_suffix(".exe") {
                Some(e) => e.to_string(),
                None => name.to_lowercase().replace(' ', ""),
            };
            out.push(App { id, name, exe, suggested: false });
        }
        Ok(())
    })();
    rank(out, &running())
}

pub fn app_icon(id: &str) -> Option<(Vec<u8>, String)> {
    com();
    unsafe {
        let path = HSTRING::from(format!("shell:AppsFolder\\{id}"));
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(&path, None).ok()?;
        let bmp = f.GetImage(windows::Win32::Foundation::SIZE { cx: 256, cy: 256 }, SIIGBF_ICONONLY).ok()?;
        let img = bitmap(bmp);
        let _ = DeleteObject(bmp.into());
        Some((crate::render::png(&img?), "png".into()))
    }
}

unsafe fn bitmap(bmp: HBITMAP) -> Option<image::RgbaImage> {
    let mut b = BITMAP::default();
    GetObjectW(bmp.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut b as *mut _ as _));
    let (w, h) = (b.bmWidth, b.bmHeight.abs());
    if w <= 0 || h <= 0 || w > 1024 || h > 1024 {
        return None;
    }
    let mut info = BITMAPINFO::default();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        biHeight: -h, // top-down
        biPlanes: 1,
        biBitCount: 32,
        ..Default::default()
    };
    let mut px = vec![0u8; (w * h * 4) as usize];
    let dc = GetDC(None);
    let n = GetDIBits(dc, bmp, 0, h as u32, Some(px.as_mut_ptr() as _), &mut info, DIB_RGB_COLORS);
    ReleaseDC(None, dc);
    if n == 0 {
        return None;
    }
    let opaque = px.chunks(4).all(|p| p[3] == 0);
    for p in px.chunks_mut(4) {
        p.swap(0, 2);
        if opaque {
            p[3] = 255;
        } else if p[3] > 0 {
            // Windows stores premultiplied colors.
            for i in 0..3 {
                p[i] = (p[i] as u32 * 255 / p[3] as u32).min(255) as u8;
            }
        }
    }
    image::RgbaImage::from_raw(w as u32, h as u32, px)
}

pub fn launch_app(id: &str, args: &str) -> Res {
    shell_open(&format!("shell:AppsFolder\\{id}"), args)
}

/// What the program of an app is called, if its id tells.
pub fn app_names(id: &str) -> Vec<String> {
    let file = id.rsplit('\\').next().unwrap_or("").to_lowercase();
    file.strip_suffix(".exe").map(|n| vec![n.to_string()]).unwrap_or_default()
}

/// The program that opens web addresses.
fn browser_file() -> Res<String> {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let r = unsafe { AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_EXECUTABLE, &HSTRING::from("https"), PCWSTR::null(), Some(PWSTR(buf.as_mut_ptr())), &mut len) };
    r.ok().map_err(|_| "No standard browser is set")?;
    Ok(String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(0)]))
}

const BROWSERS: &str = "Clients\\StartMenuInternet";

/// Where browsers register: for this user, for everyone, and 32-bit ones.
fn browser_roots() -> [(HKEY, String); 3] {
    [(HKEY_CURRENT_USER, format!("SOFTWARE\\{BROWSERS}")), (HKEY_LOCAL_MACHINE, format!("SOFTWARE\\{BROWSERS}")), (HKEY_LOCAL_MACHINE, format!("SOFTWARE\\WOW6432Node\\{BROWSERS}"))]
}

/// The unnamed text value of a registry key.
fn reg_text(root: HKEY, path: &str) -> Option<String> {
    let mut buf = [0u16; 2048];
    let mut len = std::mem::size_of_val(&buf) as u32;
    let r = unsafe { RegGetValueW(root, &HSTRING::from(path), PCWSTR::null(), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut len)) };
    r.is_ok().then(|| String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(0)])).filter(|s| !s.is_empty())
}

fn reg_keys(root: HKEY, path: &str) -> Vec<String> {
    let mut out = vec![];
    unsafe {
        let mut k = HKEY::default();
        if RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut k).is_err() {
            return out;
        }
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(k, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None).is_err() {
                break;
            }
            out.push(String::from_utf16_lossy(&name[..len as usize]));
        }
        let _ = RegCloseKey(k);
    }
    out
}

/// The program in a start command: `"C:\\a b\\x.exe" -flag` or `C:\\a b\\x.exe`.
fn program(cmd: &str) -> String {
    match cmd.strip_prefix('"') {
        Some(c) => c.split('"').next().unwrap_or("").into(),
        None => cmd.to_ascii_lowercase().find(".exe").map_or(cmd, |i| &cmd[..i + 4]).into(),
    }
}

/// The file of a registered browser, if it is still there.
fn registered(id: &str) -> Option<String> {
    let cmd = |(root, path): (HKEY, String)| reg_text(root, &format!("{path}\\{id}\\shell\\open\\command"));
    browser_roots().into_iter().filter_map(cmd).map(|c| program(&c)).find(|f| Path::new(f).is_file())
}

pub fn browsers() -> Vec<Browser> {
    let mut v: Vec<Browser> = vec![];
    for (root, path) in browser_roots() {
        for id in reg_keys(root, &path) {
            // Internet Explorer only opens Edge these days.
            if !id.eq_ignore_ascii_case("IEXPLORE.EXE") && !v.iter().any(|b| b.id == id) && registered(&id).is_some() {
                v.push(Browser { name: reg_text(root, &format!("{path}\\{id}")).unwrap_or(id.clone()), id });
            }
        }
    }
    v.sort_by_key(|b| b.name.to_lowercase());
    v
}

/// Opens an address in this browser, or in the standard one if it is empty.
pub fn open_web(browser: &str, url: &str, private: bool) -> Res {
    if browser.is_empty() && !private {
        return open(url);
    }
    let file = if browser.is_empty() { browser_file()? } else { registered(browser).ok_or(NO_BROWSER)? };
    let mut c = Command::new(&file);
    if private {
        c.arg(private_flag(&format!("{} {browser}", file.rsplit('\\').next().unwrap_or(""))).ok_or(NO_PRIVATE)?);
    }
    c.arg(url).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Browsers bring themselves to the front here once they are allowed to.
pub fn browser_names(_: &str) -> Vec<String> {
    vec![]
}

/// Only a program that just got input may put windows in front or allow it to others. This input does nothing.
pub fn allow_front() {
    let _ = send(&[mouse(MOUSE_EVENT_FLAGS(0), 0)]);
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

/// All windows, the last used ones first.
pub fn windows() -> Vec<Window> {
    use windows::{core::BOOL, Win32::Foundation::{HWND, LPARAM}};
    unsafe extern "system" fn add(w: HWND, out: LPARAM) -> BOOL {
        let tool = GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
        if IsWindowVisible(w).as_bool() && !tool && GetWindowTextLengthW(w) > 0 {
            let mut pid = 0;
            GetWindowThreadProcessId(w, Some(&mut pid));
            (*(out.0 as *mut Vec<Window>)).push((w.0 as u64, process_name(pid).into_iter().collect()));
        }
        true.into()
    }
    let mut v: Vec<Window> = vec![];
    unsafe {
        let _ = EnumWindows(Some(add), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

pub fn front_window() -> Option<u64> {
    let w = unsafe { GetForegroundWindow() };
    (!w.is_invalid()).then_some(w.0 as u64)
}

pub fn raise(w: u64) {
    let w = windows::Win32::Foundation::HWND(w as *mut _);
    allow_front();
    unsafe {
        if IsIconic(w).as_bool() {
            let _ = ShowWindow(w, SW_RESTORE);
        }
        let _ = SetForegroundWindow(w);
        let _ = BringWindowToTop(w);
    }
}

// ---------------------------------------------------------------- session & system

pub fn is_locked() -> bool {
    unsafe {
        let mut p = PWSTR::null();
        let mut n = 0;
        if WTSQuerySessionInformationW(None, WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut p, &mut n).is_err() {
            return false;
        }
        let info = &*(p.0 as *const WTSINFOEXW);
        let locked = info.Level == 1 && info.Data.WTSInfoExLevel1.SessionFlags as u32 == WTS_SESSIONSTATE_LOCK;
        WTSFreeMemory(p.0 as _);
        locked
    }
}

pub fn system(what: &str) -> Res {
    let shutdown = |a: &[&str]| {
        Command::new("shutdown").args(a).creation_flags(NO_WINDOW).spawn().map(|_| ()).map_err(|e| e.to_string())
    };
    match what {
        "lock" => unsafe { LockWorkStation() }.map_err(err),
        "sleep" => {
            unsafe { SetSuspendState(false, false, false) };
            Ok(())
        }
        "shutdown" => shutdown(&["/s", "/t", "0"]),
        "restart" => shutdown(&["/r", "/t", "0"]),
        "logout" => shutdown(&["/l"]),
        "screenshot" => tap("MetaLeft+ShiftLeft+KeyS"),
        "desktop" => tap("MetaLeft+KeyD"),
        "taskmgr" => open("taskmgr.exe"),
        "files" => open("explorer.exe"),
        "settings" => open("ms-settings:"),
        "calc" => open("calc.exe"),
        _ => Err(format!("unknown system action {what}")),
    }
}

/// (busy, total) processor time since boot.
pub fn cpu_times() -> (u64, u64) {
    let (mut i, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe {
        let _ = GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u));
    }
    let n = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    let total = n(k) + n(u); // kernel time includes idle time
    (total - n(i), total)
}

/// Used share of the memory, 0.0 ..= 1.0
pub fn memory() -> f32 {
    let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe {
        let _ = GlobalMemoryStatusEx(&mut m);
    }
    m.dwMemoryLoad as f32 / 100.0
}

/// Bytes received and sent since boot, without virtual adapters.
pub fn net_bytes() -> (u64, u64) {
    let mut sum = (0, 0);
    unsafe {
        let mut t = std::ptr::null_mut();
        if GetIfTable2(&mut t).is_err() || t.is_null() {
            return sum;
        }
        for r in std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize) {
            // Bit 0: real hardware, bit 1: a filter on top of another adapter.
            if r.InterfaceAndOperStatusFlags._bitfield & 3 == 1 {
                sum.0 += r.InOctets;
                sum.1 += r.OutOctets;
            }
        }
        FreeMibTable(t as _);
    }
    sum
}

/// (free, total) bytes of the drive that holds `path`.
pub fn disk(path: &str) -> Option<(u64, u64)> {
    let p = HSTRING::from(if path.is_empty() { "C:\\" } else { path });
    let (mut free, mut total) = (0, 0);
    unsafe { GetDiskFreeSpaceExW(&p, Some(&mut free), Some(&mut total), None) }.ok()?;
    Some((free, total))
}

/// Charge (0.0 ..= 1.0) and whether it is charging.
pub fn battery() -> Option<(f32, bool)> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.ok()?;
    (s.BatteryLifePercent <= 100 && s.BatteryFlag != 128).then_some((s.BatteryLifePercent as f32 / 100.0, s.ACLineStatus == 1))
}

/// Only NVIDIA cards tell their load in a simple way, and those are asked through their own tool.
pub fn gpu_load() -> Option<f32> {
    None
}

pub fn uptime() -> u64 {
    unsafe { GetTickCount64() / 1000 }
}

/// Runs a command and returns what it prints.
pub fn capture(cmd: &str) -> Res<String> {
    let o = Command::new("cmd").arg("/C").raw_arg(cmd).creation_flags(NO_WINDOW).output().map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).trim().into())
    } else {
        Err(format!("The command failed: {}", String::from_utf8_lossy(&o.stderr).trim()))
    }
}

/// A helper program, started without any window.
pub fn tool(prog: &str) -> Command {
    let mut c = Command::new(prog);
    c.creation_flags(NO_WINDOW);
    c
}

// ---------------------------------------------------------------- Proton VPN

/// Something that changes with every connection, or `None` while there is none.
pub fn vpn_device() -> Option<String> {
    use windows::core::GUID;
    // The adapters that Proton's app creates. They only exist while it is connected.
    const OWN: [GUID; 2] = [GUID::from_u128(0xEAB2262D_9AB1_5975_7D92_334D06F4972B), GUID::from_u128(0xAC128890_BDB1_CE5C_D1DB_EFB01DE370B2)];
    let wide = |s: &[u16]| String::from_utf16_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())]).to_lowercase();
    unsafe {
        let mut t = std::ptr::null_mut();
        if GetIfTable2(&mut t).is_err() || t.is_null() {
            return None;
        }
        let rows = std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize);
        let hit = rows.iter().find(|r| {
            r.OperStatus.0 == 1 && (OWN.contains(&r.InterfaceGuid) || wide(&r.Alias).starts_with("protonvpn"))
        }).map(|r| r.InterfaceIndex.to_string());
        FreeMibTable(t as _);
        hit
    }
}

/// Proton's app for Windows doesn't tell other programs which server it uses.
pub fn vpn_status() -> Option<String> {
    None
}

pub fn vpn_connect(args: &[String]) -> Res {
    if args.len() > 1 {
        return Err("Proton VPN for Windows can't be told where to connect. Choose it in Proton's app as the default connection and set this key to Fastest or default".into());
    }
    if vpn_device().is_some() { Ok(()) } else { proton_button("ConnectionCardConnectButton") }
}

pub fn vpn_disconnect() -> Res {
    if vpn_device().is_none() { Ok(()) } else { proton_button("ConnectionCardDisconnectButton") }
}

pub fn vpn_set(_: &str, _: &str) -> Res {
    Err("On Windows, Proton VPN can only change this in its own app".into())
}

/// Brings Proton's window to the front, presses one of its buttons and puts everything back.
fn proton_button(id: &str) -> Res {
    use windows::Win32::UI::Accessibility::*;
    com();
    let dir = std::env::var("ProgramFiles").unwrap_or("C:\\Program Files".into());
    let exe = Path::new(&dir).join("Proton\\VPN\\ProtonVPN.Launcher.exe");
    if !exe.exists() {
        return Err("Proton VPN is not installed. Get it from protonvpn.com and sign in once".into());
    }
    let before = unsafe { GetForegroundWindow() };
    let open = proton_window().is_some();
    shell_open(&exe.to_string_lossy(), "")?;
    let auto: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.map_err(err)?;
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20); // it may have to start first
    let press = |w| -> windows::core::Result<()> {
        unsafe {
            let c = auto.CreatePropertyCondition(UIA_AutomationIdPropertyId, &windows::Win32::System::Variant::VARIANT::from(id))?;
            let b = auto.ElementFromHandle(w)?.FindFirst(TreeScope_Descendants, &c)?;
            b.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?.Invoke()
        }
    };
    loop {
        std::thread::sleep(std::time::Duration::from_millis(250));
        if let Some(w) = proton_window() {
            if press(w).is_ok() {
                unsafe {
                    if !open {
                        let _ = ShowWindow(w, SW_MINIMIZE);
                    }
                    let _ = SetForegroundWindow(before);
                }
                return Ok(());
            }
        }
        if std::time::Instant::now() > end {
            return Err("Proton VPN did not react. Open it once and check that you are signed in".into());
        }
    }
}

fn proton_window() -> Option<windows::Win32::Foundation::HWND> {
    use windows::{core::BOOL, Win32::Foundation::{HWND, LPARAM}};
    unsafe extern "system" fn look(w: HWND, out: LPARAM) -> BOOL {
        let mut pid = 0;
        GetWindowThreadProcessId(w, Some(&mut pid));
        let hit = IsWindowVisible(w).as_bool() && GetWindowTextLengthW(w) > 0 && process_name(pid).as_deref() == Some("protonvpn.client");
        if hit {
            *(out.0 as *mut HWND) = w;
        }
        BOOL(!hit as i32)
    }
    let mut w = HWND::default();
    unsafe {
        let _ = EnumWindows(Some(look), LPARAM(&mut w as *mut _ as isize));
    }
    (!w.is_invalid()).then_some(w)
}

// ---------------------------------------------------------------- staying awake, dark mode

/// Windows forgets the wish when the thread that made it ends.
pub fn keep_awake(on: bool) -> Res {
    static STOP: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>> = std::sync::Mutex::new(None);
    let mut stop = STOP.lock().unwrap();
    *stop = None; // ends the old thread
    if on {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED) };
            let _ = rx.recv();
            unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        });
        *stop = Some(tx);
    }
    Ok(())
}

const THEME: &str = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";

pub fn is_dark() -> Option<bool> {
    let o = tool("reg").args(["query", THEME, "/v", "AppsUseLightTheme"]).output().ok()?;
    Some(String::from_utf8_lossy(&o.stdout).trim_end().ends_with("0x0"))
}

pub fn set_dark(on: bool) -> Res {
    for k in ["AppsUseLightTheme", "SystemUsesLightTheme"] {
        let s = tool("reg").args(["add", THEME, "/v", k, "/t", "REG_DWORD", "/d", if on { "0" } else { "1" }, "/f"]).output();
        if !s.is_ok_and(|s| s.status.success()) {
            return Err("Windows did not accept the change".into());
        }
    }
    let what = HSTRING::from("ImmersiveColorSet");
    unsafe {
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, windows::Win32::Foundation::WPARAM(0),
            windows::Win32::Foundation::LPARAM(what.as_ptr() as isize), SMTO_ABORTIFHUNG, 200, None);
    }
    Ok(())
}

fn session() -> Option<windows::Media::Control::GlobalSystemMediaTransportControlsSession> {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as Manager;
    com();
    Manager::RequestAsync().ok()?.get().ok()?.GetCurrentSession().ok()
}

/// What is playing, through the system's media controls.
pub fn playing() -> Option<Track> {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status;
    let s = session()?;
    let p = s.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
    let title = p.Title().ok()?.to_string();
    if title.is_empty() {
        return None;
    }
    let artist = p.Artist().map(|a| a.to_string()).unwrap_or_default();
    let album = p.AlbumTitle().map(|a| a.to_string()).unwrap_or_default();
    let playing = s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|x| x == Status::Playing);
    let (mut at, mut length) = (0.0, 0.0);
    if let Ok(t) = s.GetTimelineProperties() {
        let secs = |d: windows::core::Result<windows::Foundation::TimeSpan>| d.map_or(0.0, |d| d.Duration as f64 / 1e7);
        (at, length) = (secs(t.Position()), secs(t.EndTime()));
        // Players only report the position now and then. Windows counts from 1601 in steps of 100 ns.
        if let (true, Ok(then)) = (playing, t.LastUpdatedTime()) {
            let now = std::time::UNIX_EPOCH.elapsed().map_or(0.0, |d| d.as_secs_f64()) + 11_644_473_600.0;
            let gone = now - then.UniversalTime as f64 / 1e7;
            if (0.0..86_400.0).contains(&gone) {
                at += gone;
            }
        }
        if length > 0.0 {
            at = at.min(length);
        }
    }
    Some(Track { cover: format!("{artist}\n{album}\n{title}"), title, artist, at, length, playing })
}

/// The picture of the song or album.
pub fn cover(_: &Track) -> Option<Vec<u8>> {
    use windows::Storage::Streams::DataReader;
    let s = session()?.TryGetMediaPropertiesAsync().ok()?.get().ok()?.Thumbnail().ok()?.OpenReadAsync().ok()?.get().ok()?;
    let n = s.Size().ok()?.min(10 << 20) as u32;
    let r = DataReader::CreateDataReader(&s.GetInputStreamAt(0).ok()?).ok()?;
    let got = r.LoadAsync(n).ok()?.get().ok()?;
    let mut v = vec![0; got as usize];
    r.ReadBytes(&mut v).ok()?;
    Some(v)
}

pub fn needs_setup() -> bool {
    false
}

pub fn setup_access() -> Res {
    Ok(())
}

/// Starts the installer silently. It closes this app, replaces it and starts it again.
pub fn install_package(path: &Path) -> Res {
    Command::new(path).args(["/P", "/R", "/UPDATE"]).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_numbers_are_sane() {
        let (b, t) = cpu_times();
        assert!(t > 0 && b <= t);
        assert!((0.0..=1.0).contains(&memory()));
        assert!(!running().is_empty());
        is_locked();
    }

    /// Must also work on a PC without speakers, like the one that builds the installers.
    #[test]
    fn sound_and_media_can_be_asked_any_time() {
        use crate::meters::Target;
        let mut m = Mixer::new();
        let apps = m.apps();
        assert!(apps.iter().all(|a| (0.0..=1.0).contains(&a.1.volume)));
        let p = m.peaks(&[Target::Out, Target::Mic, Target::App("nothing".into())]);
        assert!(p.len() == 3 && p.values().all(|v| (0.0..=1.0).contains(v)));
        assert_eq!(p[&Target::App("nothing".into())], 0.0);
        if let Some(t) = playing() {
            cover(&t);
        }
        assert!(lock_key("caps").is_some());
        assert_eq!(app_names("{6D80}\\Some App\\Tool.exe"), ["tool"]);
        allow_front();
        let _ = (windows(), front_window());
        eprintln!("browser: {:?}", browser_file());
        assert!(vpn_device().is_none() && proton_window().is_none());
        keep_awake(true).unwrap();
        keep_awake(false).unwrap();
        let dark = is_dark().unwrap();
        set_dark(!dark).unwrap();
        assert_eq!(is_dark(), Some(!dark));
        set_dark(dark).unwrap();
    }

    #[test]
    fn finds_apps_with_icons() {
        let apps = list_apps();
        assert!(!apps.is_empty());
        let hit = apps.iter().take(20).find_map(|a| app_icon(&a.id)).expect("an icon");
        assert!(image::load_from_memory(&hit.0).is_ok());
    }
}

pub const BOARD: &str = "";

/// Windows needs a driver for this, such as VB-CABLE.
pub fn virtual_mic(on: bool) -> Res {
    if on { Err("This only exists on Linux".into()) } else { Ok(()) }
}

#[cfg(test)]
mod browser_tests {
    use super::*;

    #[test]
    fn finds_registered_browsers() {
        assert_eq!(program(r#""C:\a b\x.exe" -osint"#), r"C:\a b\x.exe");
        assert_eq!(program(r"C:\a b\X.EXE -y"), r"C:\a b\X.EXE");
        let me = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let base = format!("SOFTWARE\\{BROWSERS}");
        let set = |path: &str, text: &str| {
            let w: Vec<u16> = text.encode_utf16().chain([0]).collect();
            let r = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(format!("{base}\\{path}")), PCWSTR::null(), REG_SZ.0, Some(w.as_ptr().cast()), w.len() as u32 * 2) };
            assert!(r.is_ok());
        };
        set("S10Test", "S10 Test Browser");
        set("S10Test\\shell\\open\\command", &format!("\"{me}\""));
        set("S10Gone", "Removed Browser");
        set("S10Gone\\shell\\open\\command", "\"C:\\nothing\\here.exe\"");
        let all = browsers();
        for k in ["S10Test", "S10Gone"] {
            let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(format!("{base}\\{k}"))) };
        }
        assert!(all.contains(&Browser { id: "S10Test".into(), name: "S10 Test Browser".into() }), "{all:?}");
        assert!(!all.iter().any(|b| b.id == "S10Gone"), "{all:?}");
        assert_eq!(open_web("S10Gone", "https://a.b", false), Err(NO_BROWSER.to_string()));
    }
}
