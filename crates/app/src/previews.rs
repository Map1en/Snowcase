//! 3D thumbnails and the interactive preview, both rendered by unipeek.
//!
//! Thumbnails run in a `--thumb-worker` child process so a crashing graphics driver cannot take
//! the app down. The preview renders offscreen in this process and is shown as a `RenderImage`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use futures::channel::mpsc;
use gpui_kit::*;
use serde_json::{Value, json};
use snowcase_core::ItemId;
use snowcase_core::snapshot::Snapshot;

use crate::library_view::present_path;

pub const WORKER_FLAG: &str = "--thumb-worker";

const THUMB_SIZE: u32 = 512;

const THUMB_VIEW: &str = "3q";

const THUMB_TIMEOUT: Duration = Duration::from_secs(120);

const PREVIEWABLE: [&str; 7] = ["unitypackage", "zip", "7z", "fbx", "vrm", "glb", "gltf"];

/// Where thumbnails are cached. Without it, nothing is rendered (tests, `--smoke`).
pub struct ThumbDir(pub PathBuf);

impl Global for ThumbDir {}

/// Run the worker loop when started as a thumbnail child process.
pub fn run_worker_if_asked() {
    if std::env::args().any(|arg| arg == WORKER_FLAG) {
        let stdin = std::io::stdin().lock();
        let stdout = std::io::stdout().lock();
        std::process::exit(unipeek::serve(stdin, stdout));
    }
}

/// The file unipeek should open for an item: its main file on disk, if it is a format unipeek reads.
pub fn source_of(library: &Snapshot, id: ItemId) -> Option<String> {
    let main = library.main_file(id)?;
    if main.extracted_from_blob_id.is_some() {
        return None;
    }
    let path = present_path(library, id, main.blob_id)?;
    let extension = Path::new(&path).extension()?.to_str()?.to_ascii_lowercase();
    PREVIEWABLE.contains(&extension.as_str()).then_some(path)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Thumb {
    Queued,
    Done {
        /// `None` when unipeek had nothing to draw.
        path: Option<PathBuf>,
        status: String,
        reasons: Vec<String>,
        error: Option<String>,
    },
}

#[derive(Default)]
struct State {
    thumbs: HashMap<String, Thumb>,
    queue: Vec<(String, PathBuf)>,
    started: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    done: mpsc::UnboundedSender<()>,
}

/// Thumbnail queue. The newest request is rendered first, so the cards on screen come before
/// the ones scrolled past.
pub struct Thumbs {
    dir: PathBuf,
    shared: Arc<Shared>,
}

impl Thumbs {
    pub fn new(dir: PathBuf) -> (Self, mpsc::UnboundedReceiver<()>) {
        let (done, finished) = mpsc::unbounded();
        let shared = Arc::new(Shared { state: Mutex::new(State::default()), wake: Condvar::new(), done });
        (Self { dir, shared }, finished)
    }

    pub fn get(&self, source: &str) -> Option<Thumb> {
        self.shared.state.lock().ok()?.thumbs.get(source).cloned()
    }

    /// The thumbnail for `source`, queueing it the first time it is asked for.
    pub fn request(&self, source: &str) -> Thumb {
        let Ok(mut state) = self.shared.state.lock() else {
            return Thumb::Queued;
        };
        if let Some(thumb) = state.thumbs.get(source) {
            return thumb.clone();
        }
        let out = self.dir.join(format!("{}.webp", cache_key(source)));
        if let Some(thumb) = read_cached(&out) {
            state.thumbs.insert(source.to_owned(), thumb.clone());
            return thumb;
        }
        state.thumbs.insert(source.to_owned(), Thumb::Queued);
        state.queue.push((source.to_owned(), out));
        if !state.started {
            state.started = true;
            let shared = self.shared.clone();
            let dir = self.dir.clone();
            std::thread::Builder::new()
                .name("thumbnails".into())
                .spawn(move || work(&shared, &dir))
                .ok();
        }
        self.shared.wake.notify_one();
        Thumb::Queued
    }
}

fn work(shared: &Shared, dir: &Path) {
    std::fs::create_dir_all(dir).ok();
    let mut worker = unipeek::Worker::new(|| {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap_or_else(|_| "snowcase".into()));
        command.arg(WORKER_FLAG);
        command
    })
    .with_timeout(THUMB_TIMEOUT);
    loop {
        let (source, out) = {
            let Ok(mut state) = shared.state.lock() else { return };
            loop {
                if let Some(job) = state.queue.pop() {
                    break job;
                }
                let Ok(next) = shared.wake.wait(state) else { return };
                state = next;
            }
        };
        let request = json!({
            "op": "thumb",
            "source": source,
            "out": out.to_string_lossy(),
            "size": THUMB_SIZE,
            "view": THUMB_VIEW,
        });
        let reply = worker.request(&request).unwrap_or_else(|error| json!({"status": "error", "error": error.to_string()}));
        std::fs::write(out.with_extension("json"), reply.to_string()).ok();
        let thumb = thumb_of(&reply, &out);
        if let Ok(mut state) = shared.state.lock() {
            state.thumbs.insert(source, thumb);
        }
        shared.done.unbounded_send(()).ok();
    }
}

/// A finished thumbnail from an earlier run, if the file has not changed since.
fn read_cached(out: &Path) -> Option<Thumb> {
    let reply: Value = serde_json::from_slice(&std::fs::read(out.with_extension("json")).ok()?).ok()?;
    // A crash or timeout may not happen again; try those once more.
    (reply["status"] != "error").then(|| thumb_of(&reply, out))
}

fn thumb_of(reply: &Value, out: &Path) -> Thumb {
    let text = |value: &Value| value.as_str().map(str::to_owned);
    Thumb::Done {
        path: out.is_file().then(|| out.to_path_buf()),
        status: text(&reply["status"]).unwrap_or_else(|| "error".into()),
        reasons: reply["reasons"].as_array().into_iter().flatten().filter_map(text).collect(),
        error: text(&reply["error"]),
    }
}

/// The file name of a thumbnail: changes when the file, the renderer or the thumbnail settings do.
fn cache_key(source: &str) -> String {
    let (size, modified) = std::fs::metadata(source)
        .map(|meta| {
            let modified = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |time| time.as_nanos());
            (meta.len(), modified)
        })
        .unwrap_or_default();
    let key = format!("{source}\0{size}\0{modified}\0{}\0{THUMB_VIEW}\0{THUMB_SIZE}", unipeek::RENDERER_VERSION);
    blake3::hash(key.as_bytes()).to_hex()[..32].to_owned()
}

/// The interactive preview in the detail drawer.
pub struct Preview {
    view: Viewport3d,
    image: Option<Arc<RenderImage>>,
    size: (u32, u32),
    last_mouse: Option<Point<Pixels>>,
}

enum Viewport3d {
    Ready(Box<unipeek::Viewport>),
    NoGpu(String),
}

impl Preview {
    pub fn new(gpu: Result<&unipeek::Gpu, String>, source: &str) -> Self {
        let view = match gpu {
            Ok(gpu) => {
                let mut view = unipeek::Viewport::offscreen(gpu, 1, 1);
                view.load(unipeek::Input::from_location(source), unipeek::LoadOptions::default());
                Viewport3d::Ready(Box::new(view))
            }
            Err(error) => Viewport3d::NoGpu(error),
        };
        Self { view, image: None, size: (0, 0), last_mouse: None }
    }

    pub fn set_view(&mut self, view: Option<unipeek::View>, cx: &mut Context<Self>) {
        if let Viewport3d::Ready(viewport) = &mut self.view {
            match view {
                Some(view) => viewport.orbit().preset(view),
                None => viewport.orbit().reset(),
            }
            cx.notify();
        }
    }

    /// One line under the preview: loading progress, or what was drawn and why it is incomplete.
    pub fn summary(&self) -> Option<String> {
        let viewport = match &self.view {
            Viewport3d::Ready(viewport) => viewport,
            Viewport3d::NoGpu(error) => return Some(error.clone()),
        };
        if let Some(progress) = viewport.progress() {
            return Some(format!("{:.0}%", progress * 100.));
        }
        if let Some(error) = viewport.error() {
            return Some(error.to_string());
        }
        let scene = viewport.scene()?;
        let report = &scene.report;
        let mut parts = vec![format!("{} △", scene.triangles())];
        if let Some(prefab) = &report.prefab {
            parts.push(prefab.rsplit('/').next().unwrap_or(prefab).to_owned());
        }
        let status = serde_json::to_value(report.status).ok().and_then(|value| value.as_str().map(str::to_owned));
        parts.extend(status);
        let reasons: Vec<String> = report
            .degrades
            .iter()
            .filter_map(|degrade| serde_json::to_value(degrade).ok()?.get("kind")?.as_str().map(str::to_owned))
            .collect();
        if !reasons.is_empty() {
            parts.push(reasons.join(", "));
        }
        Some(parts.join(" · "))
    }

    fn refresh(&mut self, window: &mut Window) {
        let Viewport3d::Ready(viewport) = &mut self.view else { return };
        viewport.update();
        if viewport.progress().is_some() {
            window.request_animation_frame();
        }
        let (width, height) = self.size;
        if width == 0 || height == 0 {
            return;
        }
        viewport.resize(width, height);
        let pixels = match viewport.render() {
            Ok(Some(pixels)) => pixels.to_vec(),
            Ok(None) => return,
            Err(error) => {
                self.view = Viewport3d::NoGpu(error.to_string());
                return;
            }
        };
        // GPUI's RenderImage takes BGRA, which is what the viewport gives.
        let Some(buffer) = image::RgbaImage::from_raw(width, height, pixels) else { return };
        let frames: smallvec::SmallVec<[image::Frame; 1]> = smallvec::smallvec![image::Frame::new(buffer)];
        if let Some(old) = self.image.replace(Arc::new(RenderImage::new(frames))) {
            window.drop_image(old).ok();
        }
    }

    fn orbit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut unipeek::camera::Orbit)) {
        if let Viewport3d::Ready(viewport) = &mut self.view {
            change(viewport.orbit());
            cx.notify();
        }
    }
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh(window);
        let entity = cx.entity().downgrade();
        let scale = window.scale_factor();
        // The canvas only learns the bounds after layout; the frame follows them on the next draw.
        let probe = canvas(
            move |bounds, _, cx| {
                let size = (
                    (f32::from(bounds.size.width) * scale).round() as u32,
                    (f32::from(bounds.size.height) * scale).round() as u32,
                );
                entity
                    .update(cx, |this, cx| {
                        if this.size != size {
                            this.size = size;
                            cx.notify();
                        }
                    })
                    .ok();
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        div()
            .id("preview-3d")
            .relative()
            .size_full()
            .bg(rgb(0x1c1f26))
            .children(self.image.clone().map(|image| img(ImageSource::Render(image)).absolute().size_full()))
            .child(probe)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, _, _| this.last_mouse = Some(event.position)))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, event: &MouseDownEvent, _, _| this.last_mouse = Some(event.position)))
            .on_mouse_down(MouseButton::Middle, cx.listener(|this, event: &MouseDownEvent, _, _| this.last_mouse = Some(event.position)))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let Some(button) = event.pressed_button else { return };
                let Some(last) = this.last_mouse.replace(event.position) else { return };
                let (dx, dy) = (f32::from(event.position.x - last.x), f32::from(event.position.y - last.y));
                match button {
                    MouseButton::Left => this.orbit(cx, |orbit| orbit.rotate(dx, dy)),
                    MouseButton::Right | MouseButton::Middle => this.orbit(cx, |orbit| orbit.pan(dx, dy)),
                    _ => {}
                }
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let steps = event.delta.pixel_delta(px(40.)).y / px(40.);
                this.orbit(cx, |orbit| orbit.zoom(steps));
            }))
    }
}
