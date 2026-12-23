use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use snowcase_booth::{FetchError, Fetched};
use wry::{PageLoadEvent, WebContext, WebViewBuilder};

use crate::credentials;
use crate::library_store::Account;

pub const ARGUMENT: &str = "--booth-login";
pub const HOME: &str = "https://accounts.booth.pm/library";
const CREDENTIAL: &str = "Snowcase BOOTH";

pub struct Stored;

impl Account for Stored {
    fn is_signed_in(&self) -> bool {
        credentials::load(CREDENTIAL).is_some()
    }

    fn sign_in(&self) -> Result<bool, String> {
        let Some(session) = sign_in()? else {
            return Ok(false);
        };
        credentials::save(CREDENTIAL, &session).map_err(|error| error.to_string())?;
        Ok(true)
    }

    fn read(&self, url: &str) -> Result<Fetched, FetchError> {
        let session = credentials::load(CREDENTIAL).ok_or(FetchError::Status { code: 401, retry_after: None })?;
        snowcase_booth::get_signed_in(url, &session)
    }

    fn sign_out(&self) {
        credentials::forget(CREDENTIAL);
    }
}

enum Page {
    Opened(String),
    SignedIn,
}

fn sign_in() -> Result<Option<String>, String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut child = Command::new(program)
        .arg(ARGUMENT)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| error.to_string())?;
    let mut session = String::new();
    child.stdout.take().ok_or("no output")?.read_to_string(&mut session).map_err(|error| error.to_string())?;
    let status = child.wait().map_err(|error| error.to_string())?;
    if !status.success() {
        return Err(format!("the sign-in window failed: {status}"));
    }
    Ok(Some(session).filter(|session| !session.is_empty()))
}

pub fn show(title: String, home: &'static str, data: &Path) -> wry::Result<()> {
    let events = EventLoopBuilder::<Page>::with_user_event().build();
    let window = WindowBuilder::new().with_title(&title).with_inner_size(LogicalSize::new(520., 760.)).build(&events).map_err(std::io::Error::other)?;
    let mut context = WebContext::new(Some(data.to_owned()));
    let (secure, _) = home.split_once(':').unwrap_or_default();
    let proxy = events.create_proxy();
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_incognito(true)
        .with_url(home)
        .with_navigation_handler(move |url| url.starts_with(&format!("{secure}:")) || url.starts_with("about:"))
        .with_download_started_handler(|_, _| false)
        .with_on_page_load_handler(move |event, url| {
            let page = match event {
                PageLoadEvent::Finished if url.starts_with(home) => Page::SignedIn,
                _ => Page::Opened(url),
            };
            proxy.send_event(page).ok();
        })
        .build(&window)?;
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(Page::Opened(url)) => {
                let host = url.split('/').nth(2).unwrap_or_default();
                window.set_title(&format!("{title} - {host}"));
            }
            Event::UserEvent(Page::SignedIn) => {
                let cookies = view.cookies_for_url(home).unwrap_or_default();
                let session: Vec<String> = cookies
                    .iter()
                    .filter(|cookie| cookie.http_only().unwrap_or_default())
                    .map(|cookie| format!("{}={}", cookie.name(), cookie.value()))
                    .collect();
                if session.is_empty() {
                    return;
                }
                std::io::stdout().write_all(session.join("; ").as_bytes()).ok();
                *flow = ControlFlow::Exit;
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => *flow = ControlFlow::Exit,
            _ => {}
        }
    })
}
