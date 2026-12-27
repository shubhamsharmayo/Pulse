#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(all(windows, not(test)))]
mod icons;
mod session;
mod settings;

#[cfg(not(windows))]
fn main() {
    eprintln!("Pulse requires Windows 10 or 11 with WebView2.");
}

#[cfg(all(windows, not(test)))]
fn main() {
    if let Err(error) = desktop::run() {
        let message = format!("Could not open Pulse. Check that the Microsoft Edge WebView2 runtime is installed.\n\n{error:#}");
        // SAFETY: Modal message with no owner and valid UTF-16 strings.
        #[allow(unsafe_code)]
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
            MessageBoxW(
                None,
                &windows::core::HSTRING::from(message),
                windows::core::w!("Pulse"),
                MB_ICONERROR,
            );
        }
    }
}

#[cfg(all(windows, not(test)))]
mod desktop {
    use crate::session::{Request, Session};
    use anyhow::{Context, Result};
    use platform_windows::WindowsPlatform;
    use serde_json::{json, Value};
    use std::{path::PathBuf, sync::mpsc};
    use tao::{
        dpi::{LogicalSize, PhysicalSize},
        event::{Event, WindowEvent},
        event_loop::{ControlFlow, EventLoopBuilder},
        platform::windows::{IconExtWindows, WindowBuilderExtWindows},
        window::{Icon, Theme, WindowBuilder},
    };
    use wry::{NewWindowResponse, WebContext, WebViewBuilder};

    pub fn run() -> Result<()> {
        // Pulse keeps its rules and journal next to Pulse.exe
        // even when started by a shortcut from a different working directory.
        let exe = std::env::current_exe()?;
        if exe
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("Pulse.exe"))
        {
            std::env::set_current_dir(exe.parent().context("Missing installation directory")?)?;
        }
        let event_loop = EventLoopBuilder::<Value>::with_user_event().build();
        let mut size = LogicalSize::new(1210.0_f64, 840.0_f64);
        if let Some(display) = event_loop.primary_monitor() {
            let screen = display.size().to_logical::<f64>(display.scale_factor());
            size.width = size.width.min(screen.width - 46.);
            size.height = size.height.min(screen.height - 108.);
        }
        let window = WindowBuilder::new()
            .with_title("Pulse  •  Desktop Optimizer")
            .with_theme(Some(Theme::Dark))
            .with_window_icon(Icon::from_resource(1, Some(PhysicalSize::new(32, 32))).ok())
            .with_taskbar_icon(Icon::from_resource(1, Some(PhysicalSize::new(64, 64))).ok())
            .with_background_color((13, 16, 21, 255))
            .with_inner_size(size)
            .with_min_inner_size(LogicalSize::new(740., 510.))
            .build(&event_loop)?;
        let (tx, rx) = mpsc::channel::<String>();
        let proxy = event_loop.create_proxy();
        std::thread::spawn(move || {
            let mut session = None;
            let backend = WindowsPlatform::new();
            for raw in rx {
                let reply = (|| -> Result<Value> {
                    let req = serde_json::from_str::<Request>(&raw)?;
                    if session.is_none() {
                        session = Some(Session::open(PathBuf::from("optimizer.toml"))?);
                    }
                    session
                        .as_mut()
                        .context("Cannot start optimizer")?
                        .handle(&backend, req)
                })()
                .unwrap_or_else(|e| json!({"error":format!("{e:#}")}));
                if proxy.send_event(reply).is_err() {
                    break;
                }
            }
        });
        let data_dir = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .context("Missing local application data folder")?
            .join("PulseOptimizer/WebView");
        let mut context = WebContext::new(Some(data_dir));
        let html = include_str!("index.html")
            .replace("/*styles*/", include_str!("style.css"))
            .replace("/*app*/", include_str!("app.js"));
        // WebView2 reports NavigateToString as a data URI. Only allow the initial embedded document.
        let initial = std::cell::Cell::new(true);
        let webview = WebViewBuilder::new_with_web_context(&mut context)
            .with_html(html)
            .with_background_color((13, 16, 21, 255))
            .with_devtools(false)
            .with_navigation_handler(move |_| initial.replace(false))
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_ipc_handler(move |request| {
                let _ = tx.send(request.into_body());
            })
            .build(&window)?;
        event_loop.run(move |event, _, control| {
            *control = ControlFlow::Wait;
            match event {
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    ..
                } => *control = ControlFlow::Exit,
                Event::UserEvent(reply) => {
                    let _ = webview.evaluate_script(&format!("window.receive({reply})"));
                }
                _ => {}
            }
        })
    }
}

#[cfg(test)]
mod tests;
