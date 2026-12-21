#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    if let Err(error) = windows_app::run() {
        windows_app::show_error(&error);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Rutter WebView host requires Windows.");
    std::process::exit(1);
}

#[cfg(windows)]
mod windows_app {
    use std::path::Path;
    use tao::{
        dpi::{LogicalSize, PhysicalPosition},
        event::{Event, WindowEvent},
        event_loop::{ControlFlow, EventLoop},
        window::WindowBuilder,
    };
    use wry::WebViewBuilder;

    fn file_url(path: &Path) -> Result<String, String> {
        let path = path.canonicalize().map_err(|e| e.to_string())?;
        let text = path.to_string_lossy();
        let text = text
            .strip_prefix(r"\\?\")
            .unwrap_or(&text)
            .replace('\\', "/");
        let mut url = String::from("file:///");
        for byte in text.bytes() {
            if byte.is_ascii_alphanumeric() || b"/:-._~".contains(&byte) {
                url.push(byte as char);
            } else {
                url.push_str(&format!("%{byte:02X}"));
            }
        }
        Ok(url)
    }

    pub fn run() -> Result<(), String> {
        let page = std::env::args_os()
            .nth(1)
            .ok_or("An index.html path is required.")?;
        let url = file_url(Path::new(&page))?;
        let title = std::env::args()
            .nth(2)
            .unwrap_or_else(|| "Rutter".into())
            .split(['_', '-'])
            .filter(|word| !word.is_empty())
            .map(|word| {
                let mut chars = word.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        let event_loop = EventLoop::new();
        let window = WindowBuilder::new()
            .with_title(title)
            .with_inner_size(LogicalSize::new(595.0, 526.0))
            .build(&event_loop)
            .map_err(|e| e.to_string())?;
        if let Some(monitor) = window
            .current_monitor()
            .or_else(|| window.primary_monitor())
        {
            let screen = monitor.size();
            let origin = monitor.position();
            let size = window.outer_size();
            window.set_outer_position(PhysicalPosition::new(
                origin.x + (screen.width as i32 - size.width as i32) / 2,
                origin.y + (screen.height as i32 - size.height as i32) / 2,
            ));
        }
        let webview = WebViewBuilder::new()
            .with_url(url)
            .build(&window)
            .map_err(|e| {
                format!(
                    "Could not start WebView2. Microsoft Edge WebView2 Runtime is required. {e}"
                )
            })?;
        event_loop.run(move |event, _, control_flow| {
            let _keep_alive = (&window, &webview);
            *control_flow = ControlFlow::Wait;
            if let Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } = event
            {
                *control_flow = ControlFlow::Exit;
            }
        });
    }

    pub fn show_error(error: &str) {
        use std::ffi::c_void;
        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(
                window: *mut c_void,
                text: *const u16,
                title: *const u16,
                flags: u32,
            ) -> i32;
        }
        let text: Vec<u16> = error.encode_utf16().chain(Some(0)).collect();
        let title: Vec<u16> = "Rutter".encode_utf16().chain(Some(0)).collect();
        unsafe {
            MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), 0x10);
        }
    }
}
