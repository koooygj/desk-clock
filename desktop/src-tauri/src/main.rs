// 탁상시계 윈도우 프로그램
// - 시계 화면(index.html)을 그대로 띄움
// - 타이머가 끝나면 화면 가운데에 맨 위 팝업 창 + 윈도우 알림
// - 창을 닫으면 트레이(작업 표시줄 오른쪽 아래)로 숨고 계속 동작
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_notification::NotificationExt;

/// 타이머 예약 번호. 새로 예약하거나 취소하면 올라가서 이전 예약은 저절로 무효가 됨
struct TimerGen(Arc<AtomicU64>);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// end_at(1970년부터의 밀리초)에 타이머가 끝나도록 예약.
/// popup: 팝업 창 띄우기, notify: 윈도우 알림 보내기 (설정에서 켜고 끔)
#[tauri::command]
fn schedule_timer(app: AppHandle, state: tauri::State<'_, TimerGen>, end_at: f64, popup: bool, notify: bool) {
    let counter = state.0.clone();
    let gen = counter.fetch_add(1, Ordering::SeqCst) + 1;
    let end = end_at.max(0.0) as u64;
    std::thread::spawn(move || {
        loop {
            if counter.load(Ordering::SeqCst) != gen {
                return;
            }
            let now = now_ms();
            if now >= end {
                break;
            }
            std::thread::sleep(Duration::from_millis((end - now).min(500)));
        }
        if counter.load(Ordering::SeqCst) == gen {
            fire(&app, popup, notify);
        }
    });
}

/// 예약 취소 (일시정지·취소·끄기). 떠 있는 팝업도 닫음
#[tauri::command]
fn cancel_timer(app: AppHandle, state: tauri::State<'_, TimerGen>) {
    state.0.fetch_add(1, Ordering::SeqCst);
    close_popup(&app);
}

/// 팝업의 "끄기": 팝업을 닫고 시계 화면에 알람을 멈추라고 알림
#[tauri::command]
fn stop_alarm(app: AppHandle) {
    close_popup(&app);
    let _ = app.emit("alarm-stop", ());
}

/// 팝업의 "열기" / 트레이 아이콘: 시계 창 보이기
#[tauri::command]
fn show_main(app: AppHandle) {
    show_main_window(&app);
}

/// 전체 화면 켜고 끄기 (브라우저 전체 화면 대신 창 자체를 전체 화면으로)
#[tauri::command]
fn toggle_fullscreen(window: tauri::WebviewWindow) {
    let on = window.is_fullscreen().unwrap_or(false);
    let _ = window.set_fullscreen(!on);
}

fn fire(app: &AppHandle, popup: bool, notify: bool) {
    // 시계 창의 알람 소리는 설정과 상관없이 울림
    let _ = app.emit("timer-fired", ());
    if notify {
        let _ = app
            .notification()
            .builder()
            .title("타이머")
            .body("시간이 다 됐어요")
            .show();
    }
    if popup {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || show_popup(&handle));
    }
}

fn show_popup(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("popup") {
        let _ = w.show();
        let _ = w.set_always_on_top(true);
        let _ = w.set_focus();
        return;
    }
    let _ = WebviewWindowBuilder::new(app, "popup", WebviewUrl::App("popup.html".into()))
        .title("타이머")
        .inner_size(380.0, 230.0)
        .resizable(false)
        .decorations(false)
        .always_on_top(true)
        .center()
        .focused(true)
        .build();
}

fn close_popup(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("popup") {
        let _ = w.close();
    }
}

fn show_main_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .manage(TimerGen(Arc::new(AtomicU64::new(0))))
        .invoke_handler(tauri::generate_handler![
            schedule_timer,
            cancel_timer,
            stop_alarm,
            show_main,
            toggle_fullscreen
        ])
        .setup(|app| {
            let open = MenuItem::with_id(app, "open", "열기", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "끝내기", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &quit])?;
            let mut tray = TrayIconBuilder::with_id("main")
                .tooltip("탁상시계")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => show_main_window(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main_window(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            // 시계 창의 X는 끝내지 않고 트레이로 숨김 (끝내기는 트레이 메뉴에서)
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("탁상시계를 시작하지 못했어요");
}
