//! 图片预览悬浮窗：从 Mod 详情缩略图双击打开，独立置顶窗口显示原图。
//! 窗口复用前端入口（index.html?window=image-preview），当前载荷由后端保存，
//! 保证窗口首次加载与后续切换图片都能拿到最新路径。

use serde::{Deserialize, Serialize};
use std::sync::{Mutex, MutexGuard, OnceLock};
use tauri::{Emitter, Manager};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImagePreviewPayload {
    pub path: String,
    pub title: String,
}

static CURRENT: OnceLock<Mutex<Option<ImagePreviewPayload>>> = OnceLock::new();

fn state() -> &'static Mutex<Option<ImagePreviewPayload>> {
    CURRENT.get_or_init(|| Mutex::new(None))
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// 前端挂载时读取当前要显示的图片（事件可能早于页面加载完成而丢失）
#[tauri::command]
pub fn get_image_preview() -> Option<ImagePreviewPayload> {
    lock(state()).clone()
}

/// 隐藏预览悬浮窗（再次双击缩略图会重新显示并刷新图片）
#[tauri::command]
pub fn close_image_preview(app: tauri::AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("image-preview") {
        window.hide().map_err(|e| format!("隐藏图片预览失败: {e}"))?;
    }
    Ok(())
}

fn show_on_main(app: &tauri::AppHandle, payload: ImagePreviewPayload) -> Result<(), String> {
    let mut created = false;
    let window = match app.get_webview_window("image-preview") {
        Some(window) => window,
        None => {
            created = true;
            tauri::WebviewWindowBuilder::new(
                app,
                "image-preview",
                tauri::WebviewUrl::App("index.html?window=image-preview".into()),
            )
            .title("图片预览")
            .inner_size(760.0, 800.0)
            .min_inner_size(280.0, 220.0)
            .always_on_top(true)
            .skip_taskbar(true)
            .visible(false)
            .build()
            .map_err(|e| format!("创建图片预览窗口失败: {e}"))?
        }
    };
    let title: String = {
        let name: String = payload.title.trim().chars().take(60).collect();
        if name.is_empty() { "图片预览".into() } else { format!("图片预览 - {name}") }
    };
    let _ = window.set_title(&title);
    if created {
        let _ = window.center();
    }
    window.show().map_err(|e| format!("显示图片预览失败: {e}"))?;
    window.set_focus().map_err(|e| format!("聚焦图片预览失败: {e}"))?;
    if let Err(e) = app.emit_to("image-preview", "image-preview-changed", payload) {
        eprintln!("发送图片预览更新失败: {e}");
    }
    Ok(())
}

/// 显示/更新图片预览悬浮窗（任意线程可调用；窗口创建在主线程执行）
pub fn show_preview(app: &tauri::AppHandle, path: &str, title: &str) -> Result<(), String> {
    let payload = ImagePreviewPayload {
        path: path.to_string(),
        title: title.to_string(),
    };
    *lock(state()) = Some(payload.clone());
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let result = show_on_main(&handle, payload);
        if sender.send(result).is_err() {
            eprintln!("图片预览调用方已断开");
        }
    })
    .map_err(|e| format!("调度图片预览失败: {e}"))?;
    receiver
        .recv()
        .map_err(|e| format!("获取图片预览结果失败: {e}"))?
}
