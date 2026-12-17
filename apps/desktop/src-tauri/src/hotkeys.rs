//! Windows 全局快捷键控制器（PRD §6.2，基于 Win32 `RegisterHotKey` + 阻塞 `GetMessageW` 零空闲 CPU）。
//!
//! 职责：
//! - 注册/热更新两枚高需求全局静音快捷键：
//!   1. `ID_MIC_MUTE`：一键切换默认物理麦克风静音
//!   2. `ID_OUT_MUTE`：一键切换默认输出设备静音并同步系统托盘静音红叉状态
//! - 严格诚实回报 `RegisterHotKey` 注册失败（例如被其他软件占用快捷键冲突）。

use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use serde::Serialize;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, PeekMessageW, PostThreadMessageW, MSG, PM_NOREMOVE, WM_APP, WM_HOTKEY, WM_QUIT,
};

const ID_MIC_MUTE: i32 = 1;
const ID_OUT_MUTE: i32 = 2;
const WM_RELOAD_HOTKEYS: u32 = WM_APP + 42;

/// 暴露给前端的全局快捷键实时状态。
#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
pub struct HotkeyStatusDto {
    pub mic_mute: String,
    pub out_mute: String,
    pub mic_registered: bool,
    pub out_registered: bool,
    pub mic_error: Option<String>,
    pub out_error: Option<String>,
}

/// 解析后的 Win32 快捷键定义。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedHotkey {
    pub modifiers: u32,
    pub vk: u32,
}

/// 把用户配置的快捷键字符串（如 `"Ctrl+Shift+M"`、`"F9"`）解析为 Win32 参数。
///
/// 返回 `Ok(None)` 表示用户关闭了该快捷键（空串）。
pub fn parse_hotkey(raw: &str) -> Result<Option<ParsedHotkey>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") || trimmed == "关闭" {
        return Ok(None);
    }

    let mut modifiers = MOD_NOREPEAT.0;
    let mut mod_count = 0u8;
    let mut vk: Option<u32> = None;

    for token in trimmed.split('+').map(str::trim).filter(|t| !t.is_empty()) {
        let up = token.to_ascii_uppercase();
        match up.as_str() {
            "CTRL" | "CONTROL" => {
                modifiers |= MOD_CONTROL.0;
                mod_count += 1;
            }
            "ALT" => {
                modifiers |= MOD_ALT.0;
                mod_count += 1;
            }
            "SHIFT" => {
                modifiers |= MOD_SHIFT.0;
                mod_count += 1;
            }
            _ => {
                if vk.is_some() {
                    return Err(format!("快捷键「{trimmed}」包含多个主键"));
                }
                vk = Some(parse_vk(&up)?);
            }
        }
    }

    let key = vk.ok_or_else(|| format!("快捷键「{trimmed}」缺少有效按键"))?;
    let is_standalone_allowed = (0x70..=0x87).contains(&key) || key == 0x13;
    if mod_count == 0 && !is_standalone_allowed {
        return Err("非功能键快捷键必须配合 Ctrl / Alt / Shift 组合使用".into());
    }

    Ok(Some(ParsedHotkey { modifiers, vk: key }))
}

fn parse_vk(up: &str) -> Result<u32, String> {
    if up.len() == 1 {
        let b = up.as_bytes()[0];
        if b.is_ascii_uppercase() || b.is_ascii_digit() {
            return Ok(u32::from(b));
        }
    }
    // F1 - F24（VK_F1 = 0x70 .. VK_F24 = 0x87）
    if let Some(num) = up.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
        if (1..=24).contains(&num) {
            return Ok(0x70 + (num - 1));
        }
    }
    // 小键盘数字键 Numpad0 - Numpad9（及 Num0 - Num9 别名）
    if let Some(num) = up
        .strip_prefix("NUMPAD")
        .or_else(|| up.strip_prefix("NUM"))
        .and_then(|n| if n.len() == 1 { n.parse::<u32>().ok() } else { None })
    {
        if num <= 9 {
            return Ok(0x60 + num);
        }
    }
    let vk = match up {
        // 常用编辑与导航扩展键
        "INSERT" | "INS" => 0x2D,
        "DELETE" | "DEL" => 0x2E,
        "HOME" => 0x24,
        "END" => 0x23,
        "PAGEUP" | "PGUP" | "PRIOR" => 0x21,
        "PAGEDOWN" | "PGDN" | "NEXT" => 0x22,
        "PAUSE" | "BREAK" => 0x13,
        "SCROLLLOCK" | "SCROLL" => 0x91,
        "PRINTSCREEN" | "PRTSC" => 0x2C,
        "SPACE" => 0x20,
        "UP" | "ARROWUP" => 0x26,
        "DOWN" | "ARROWDOWN" => 0x28,
        "LEFT" | "ARROWLEFT" => 0x25,
        "RIGHT" | "ARROWRIGHT" => 0x27,
        // 小键盘运算键
        "NUMPADMULTIPLY" | "MULTIPLY" => 0x6A,
        "NUMPADADD" | "ADD" => 0x6B,
        "NUMPADSUBTRACT" | "SUBTRACT" => 0x6D,
        "NUMPADDECIMAL" | "DECIMAL" => 0x6E,
        "NUMPADDIVIDE" | "DIVIDE" => 0x6F,
        // 常见标点与符号键（支持标准 KeyboardEvent.code 与直观符号别名）
        "MINUS" | "-" => 0xBD,
        "EQUAL" | "EQUALS" | "=" => 0xBB,
        "BRACKETLEFT" | "[" => 0xDB,
        "BRACKETRIGHT" | "]" => 0xDD,
        "SEMICOLON" | ";" => 0xBA,
        "QUOTE" | "'" => 0xDE,
        "COMMA" | "," => 0xBC,
        "PERIOD" | "." => 0xBE,
        "SLASH" | "/" => 0xBF,
        "BACKQUOTE" | "`" => 0xC0,
        "BACKSLASH" | "\\" => 0xDC,
        _ => return Err(format!("不支持的按键名：{up}")),
    };
    Ok(vk)
}

#[derive(Debug, Clone)]
struct Desire {
    mic_mute: String,
    out_mute: String,
    /// 录制快捷键期间临时挂起系统级全局注册，避免 Win32 截获正在按下的已有热键。
    suspended: bool,
}

/// 跨线程全局快捷键管理器。
pub struct HotkeyManager {
    desire: Arc<Mutex<Desire>>,
    status: Arc<Mutex<HotkeyStatusDto>>,
    thread_id: Arc<Mutex<Option<u32>>>,
}

impl Default for HotkeyManager {
    fn default() -> Self {
        Self::new()
    }
}

impl HotkeyManager {
    #[must_use]
    pub fn new() -> Self {
        Self {
            desire: Arc::new(Mutex::new(Desire {
                mic_mute: String::new(),
                out_mute: String::new(),
                suspended: false,
            })),
            status: Arc::new(Mutex::new(HotkeyStatusDto::default())),
            thread_id: Arc::new(Mutex::new(None)),
        }
    }

    /// 启动专用 Win32 消息循环线程并完成初始快捷键注册（仅在应用桌面正常模式调用一次）。
    pub fn start(
        &self,
        app: tauri::AppHandle,
        initial_mic: &str,
        initial_out: &str,
    ) {
        {
            let mut d = self.desire.lock().unwrap();
            d.mic_mute = initial_mic.trim().to_string();
            d.out_mute = initial_out.trim().to_string();
        }
        {
            let tid_guard = self.thread_id.lock().unwrap();
            if tid_guard.is_some() {
                drop(tid_guard);
                let _ = self.update_hotkeys(initial_mic, initial_out);
                return;
            }
            drop(tid_guard);
        }

        let desire = Arc::clone(&self.desire);
        let status = Arc::clone(&self.status);
        let thread_id_slot = Arc::clone(&self.thread_id);
        let (tx, rx) = mpsc::channel::<()>();

        let spawned = std::thread::Builder::new()
            .name("submixr-hotkeys".into())
            .spawn(move || unsafe {
                let tid = GetCurrentThreadId();
                let mut msg = MSG::default();
                // 确保消息队列在本线程立即创建，避免 PostThreadMessage 丢失早期信号
                let _ = PeekMessageW(&mut msg, Some(HWND::default()), 0, 0, PM_NOREMOVE);
                *thread_id_slot.lock().unwrap() = Some(tid);

                apply_on_thread(&desire, &status);
                let _ = tx.send(());

                while GetMessageW(&mut msg, Some(HWND::default()), 0, 0).as_bool() {
                    if msg.message == WM_QUIT {
                        break;
                    }
                    if msg.message == WM_RELOAD_HOTKEYS {
                        apply_on_thread(&desire, &status);
                    } else if msg.message == WM_HOTKEY {
                        let id = msg.wParam.0 as i32;
                        let app_handle = app.clone();
                        std::thread::spawn(move || {
                            handle_hotkey_trigger(&app_handle, id);
                        });
                    }
                }

                let _ = UnregisterHotKey(Some(HWND::default()), ID_MIC_MUTE);
                let _ = UnregisterHotKey(Some(HWND::default()), ID_OUT_MUTE);
            });

        if spawned.is_ok() {
            let _ = rx.recv_timeout(std::time::Duration::from_millis(800));
        }
    }

    /// 热更新快捷键并同步等待热键线程完成 Win32 重注册，返回真实注册结果。
    pub fn update_hotkeys(&self, mic_mute: &str, out_mute: &str) -> Result<HotkeyStatusDto, String> {
        let mic_norm = mic_mute.trim().to_string();
        let out_norm = out_mute.trim().to_string();
        // 先行静态校验，防止写入非法组合
        let _ = parse_hotkey(&mic_norm)?;
        let _ = parse_hotkey(&out_norm)?;
        if !mic_norm.is_empty() && mic_norm.eq_ignore_ascii_case(&out_norm) {
            return Err("麦克风静音与主输出静音不能设置为相同的快捷键".into());
        }

        {
            let mut d = self.desire.lock().unwrap();
            d.mic_mute = mic_norm;
            d.out_mute = out_norm;
            // 显式提交新热键时自动退出录制挂起态，防止前端异常关闭录制后热键永久失效
            d.suspended = false;
        }

        if let Some(tid) = *self.thread_id.lock().unwrap() {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_RELOAD_HOTKEYS, Default::default(), Default::default());
            }
            // 短等待热键线程处理完成消息并写回状态
            std::thread::sleep(std::time::Duration::from_millis(40));
        }

        Ok(self.status())
    }

    /// 在前端录制快捷键期间临时注销/恢复已注册的 Win32 全局热键（防止按下当前热键被系统截获）。
    pub fn set_suspended(&self, suspended: bool) {
        {
            let mut d = self.desire.lock().unwrap();
            if d.suspended == suspended {
                return;
            }
            d.suspended = suspended;
        }

        if let Some(tid) = *self.thread_id.lock().unwrap() {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_RELOAD_HOTKEYS, Default::default(), Default::default());
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }

    /// 读取当前全局快捷键注册状态。
    #[must_use]
    pub fn status(&self) -> HotkeyStatusDto {
        self.status.lock().unwrap().clone()
    }
}

unsafe fn register_single(id: i32, raw: &str) -> (bool, Option<String>) {
    let _ = UnregisterHotKey(Some(HWND::default()), id);
    match parse_hotkey(raw) {
        Ok(None) => (false, None),
        Ok(Some(hk)) => {
            if RegisterHotKey(
                Some(HWND::default()),
                id,
                HOT_KEY_MODIFIERS(hk.modifiers),
                hk.vk,
            )
            .is_ok()
            {
                crate::debug_log::info("hotkey", format!("已注册全局快捷键：{raw} (id={id})"));
                (true, None)
            } else {
                crate::debug_log::warn("hotkey", format!("全局快捷键注册冲突或失败：{raw} (id={id})"));
                (
                    false,
                    Some(format!("快捷键「{raw}」已被其他程序占用或不可用")),
                )
            }
        }
        Err(e) => (false, Some(e)),
    }
}

unsafe fn apply_on_thread(desire: &Arc<Mutex<Desire>>, status: &Arc<Mutex<HotkeyStatusDto>>) {
    let d = desire.lock().unwrap().clone();
    if d.suspended {
        let _ = UnregisterHotKey(Some(HWND::default()), ID_MIC_MUTE);
        let _ = UnregisterHotKey(Some(HWND::default()), ID_OUT_MUTE);
        crate::debug_log::debug("hotkey", "已临时挂起全局快捷键注册（录制模式）");
        return;
    }

    let (mic_ok, mic_err) = register_single(ID_MIC_MUTE, &d.mic_mute);
    let (out_ok, out_err) = register_single(ID_OUT_MUTE, &d.out_mute);

    let mut st = status.lock().unwrap();
    st.mic_mute = d.mic_mute;
    st.out_mute = d.out_mute;
    st.mic_registered = mic_ok;
    st.out_registered = out_ok;
    st.mic_error = mic_err;
    st.out_error = out_err;
}

fn handle_hotkey_trigger(app: &tauri::AppHandle, id: i32) {
    use std::sync::atomic::Ordering;
    use tauri::{Emitter, Manager};

    match id {
        ID_MIC_MUTE => {
            if let Some(ep) = crate::system_audio::get_default_capture() {
                if let Ok(cur) = crate::system_audio::get_endpoint_mute(&ep) {
                    if let Ok(next) = crate::system_audio::set_endpoint_mute(&ep, !cur) {
                        let _ = app.emit("routes-updated", ());
                        eprintln!("[hotkey] 麦克风静音状态已切换为 {next}");
                        crate::debug_log::info("hotkey", format!("热键触发：默认麦克风静音状态 -> {next}"));
                    }
                }
            }
        }
        ID_OUT_MUTE => {
            if let Some(ep) = crate::system_audio::get_default_render() {
                if let Ok(cur) = crate::system_audio::get_endpoint_mute(&ep) {
                    if let Ok(next) = crate::system_audio::set_endpoint_mute(&ep, !cur) {
                        let st = app.state::<Arc<crate::state::AppState>>();
                        st.default_out_muted.store(next, Ordering::SeqCst);
                        crate::tray::sync_tray_icon(app);
                        let _ = app.emit("routes-updated", ());
                        eprintln!("[hotkey] 主输出静音状态已切换为 {next}");
                        crate::debug_log::info("hotkey", format!("热键触发：默认主输出静音状态 -> {next}"));
                    }
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_hotkey_handles_valid_and_disabled_inputs() {
        assert_eq!(parse_hotkey("").unwrap(), None);
        assert_eq!(parse_hotkey("  none ").unwrap(), None);
        assert_eq!(parse_hotkey("关闭").unwrap(), None);

        let hk1 = parse_hotkey("Ctrl+Shift+M").unwrap().expect("应解析成功");
        assert_eq!(hk1.vk, u32::from(b'M'));
        assert_ne!(hk1.modifiers & MOD_CONTROL.0, 0);
        assert_ne!(hk1.modifiers & MOD_SHIFT.0, 0);
        assert_ne!(hk1.modifiers & MOD_NOREPEAT.0, 0);

        let hk_fn = parse_hotkey("f9").unwrap().expect("功能键可单独使用");
        assert_eq!(hk_fn.vk, 0x78);
    }

    #[test]
    fn parse_hotkey_rejects_unmodified_letter_or_multi_keys() {
        assert!(parse_hotkey("M").is_err());
        assert!(parse_hotkey("Ctrl+A+B").is_err());
        assert!(parse_hotkey("Ctrl+Alt").is_err());
        assert!(parse_hotkey("Minus").is_err());
        assert!(parse_hotkey("Numpad1").is_err());
    }

    #[test]
    fn parse_hotkey_supports_extended_numpad_and_oem_symbol_keys() {
        // F13 - F24 与 Pause 允许单独绑定
        assert_eq!(parse_hotkey("F13").unwrap().unwrap().vk, 0x7C);
        assert_eq!(parse_hotkey("F24").unwrap().unwrap().vk, 0x87);
        assert_eq!(parse_hotkey("Pause").unwrap().unwrap().vk, 0x13);

        // 导航与编辑键
        assert_eq!(parse_hotkey("Ctrl+Insert").unwrap().unwrap().vk, 0x2D);
        assert_eq!(parse_hotkey("Ctrl+Delete").unwrap().unwrap().vk, 0x2E);
        assert_eq!(parse_hotkey("Alt+Home").unwrap().unwrap().vk, 0x24);
        assert_eq!(parse_hotkey("Alt+End").unwrap().unwrap().vk, 0x23);
        assert_eq!(parse_hotkey("Ctrl+Shift+PageUp").unwrap().unwrap().vk, 0x21);
        assert_eq!(parse_hotkey("Ctrl+Shift+PageDown").unwrap().unwrap().vk, 0x22);

        // 小键盘数字键
        assert_eq!(parse_hotkey("Ctrl+Numpad0").unwrap().unwrap().vk, 0x60);
        assert_eq!(parse_hotkey("Alt+Numpad9").unwrap().unwrap().vk, 0x69);

        // 符号键与符号别名
        assert_eq!(parse_hotkey("Ctrl+Minus").unwrap().unwrap().vk, 0xBD);
        assert_eq!(parse_hotkey("Ctrl+-").unwrap().unwrap().vk, 0xBD);
        assert_eq!(parse_hotkey("Ctrl+Equal").unwrap().unwrap().vk, 0xBB);
        assert_eq!(parse_hotkey("Ctrl+BracketLeft").unwrap().unwrap().vk, 0xDB);
        assert_eq!(parse_hotkey("Ctrl+[").unwrap().unwrap().vk, 0xDB);
        assert_eq!(parse_hotkey("Ctrl+BracketRight").unwrap().unwrap().vk, 0xDD);
        assert_eq!(parse_hotkey("Ctrl+Semicolon").unwrap().unwrap().vk, 0xBA);
        assert_eq!(parse_hotkey("Ctrl+Quote").unwrap().unwrap().vk, 0xDE);
        assert_eq!(parse_hotkey("Ctrl+Comma").unwrap().unwrap().vk, 0xBC);
        assert_eq!(parse_hotkey("Ctrl+Period").unwrap().unwrap().vk, 0xBE);
        assert_eq!(parse_hotkey("Ctrl+Slash").unwrap().unwrap().vk, 0xBF);
        assert_eq!(parse_hotkey("Ctrl+Backquote").unwrap().unwrap().vk, 0xC0);
        assert_eq!(parse_hotkey("Ctrl+Backslash").unwrap().unwrap().vk, 0xDC);
    }

    #[test]
    fn hotkey_manager_suspend_toggles_flag_cleanly() {
        let mgr = HotkeyManager::new();
        mgr.set_suspended(true);
        assert!(mgr.desire.lock().unwrap().suspended);
        mgr.set_suspended(false);
        assert!(!mgr.desire.lock().unwrap().suspended);
    }
}
