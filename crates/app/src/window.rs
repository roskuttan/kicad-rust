//! The real window: passes on what the system says, and shows the frames.

use crate::app::{App, Request, Wake};
use crate::film;
use crate::gpu::Stage;
use crate::input::{self, Event, Key};
use crate::kept::Kept;
use crate::looking::Looking;
use crate::prefs::{self, Card};
use crate::question::Next;
use crate::recent;
use crate::rescue::Rescue;
use crate::start;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as Pressed, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Window, WindowId};

pub type Error = Box<dyn std::error::Error>;

/// Sent to the window from other threads.
enum Call {
    Redraw,
    Open(PathBuf),
    Parts(Vec<PathBuf>),
    Create(PathBuf),
    SaveScript(PathBuf),
    SavePack(PathBuf),
    Cards(Vec<Card>),
}

/// Opens the window and stays until it is closed.
pub fn run(file: Option<PathBuf>, looks_only: bool) -> Result<(), Error> {
    let events = EventLoop::<Call>::with_user_event().build()?;
    let mut shell = Shell {
        proxy: events.create_proxy(),
        display: events.owned_display_handle(),
        file,
        looks_only,
        started: Instant::now(),
        open: None,
        failed: None,
    };
    events.run_app(&mut shell)?;
    match shell.failed {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

struct Shell {
    proxy: EventLoopProxy<Call>,
    display: winit::event_loop::OwnedDisplayHandle,
    file: Option<PathBuf>,
    looks_only: bool,
    started: Instant,
    open: Option<Open>,
    failed: Option<Error>,
}

struct Open {
    window: Arc<Window>,
    instance: wgpu::Instance,
    /// The graphics card that draws the window.
    card: Card,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    stage: Stage,
    app: App,
    /// Events since the last frame.
    events: Vec<Event>,
    choosing: bool,
    /// Stays open, as on Linux the text is gone with it.
    clipboard: Option<arboard::Clipboard>,
    /// The app is done, and nothing would be lost.
    closing: bool,
    /// There was a picture.
    shown: bool,
    /// Work in the background has sent something. The app reads that after it has laid out what is
    /// shown, so only the picture after the next one has it.
    heard: bool,
}

impl Shell {
    fn create(&self, on: &ActiveEventLoop) -> Result<Open, Error> {
        let look = Window::default_attributes()
            .with_title(crate::NAME)
            .with_inner_size(LogicalSize::new(1440.0, 900.0))
            .with_min_inner_size(LogicalSize::new(720.0, 480.0));
        // The desktop finds the entry of the menu by this name, and with it the icon.
        #[cfg(target_os = "linux")]
        let look = {
            use winit::platform::{wayland, x11};
            let look = wayland::WindowAttributesExtWayland::with_name(look, "ecad-app", "");
            x11::WindowAttributesExtX11::with_name(look, "ecad-app", "ecad-app")
        };
        let window = Arc::new(on.create_window(look)?);
        let size = window.inner_size();
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle_from_env(
                Box::new(self.display.clone()),
            ));
        let surface = instance.create_surface(window.clone())?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: match start::wants_small_card() {
                true => wgpu::PowerPreference::LowPower,
                false => wgpu::PowerPreference::HighPerformance,
            },
            compatible_surface: Some(&surface),
            ..Default::default()
        }))?;
        let info = adapter.get_info();
        start::note(&format!("{} with {:?}, driver {}", info.name, info.backend, info.driver_info));
        let (device, queue) = pollster::block_on(ecad_render::open(&adapter))?;
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("this graphics card cannot draw in a window")?;
        // Colours are mixed as they are on screen, so the window must not convert them.
        let formats = surface.get_capabilities(&adapter).formats;
        if let Some(plain) = formats.iter().find(|f| {
            matches!(f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm)
        }) {
            config.format = *plain;
        }
        config.present_mode = wgpu::PresentMode::AutoVsync;
        config.desired_maximum_frame_latency = 1;
        surface.configure(&device, &config);

        let stage = Stage::new(device, queue, config.format);
        let proxy = self.proxy.clone();
        let wake: Wake = Arc::new(move || {
            let _ = proxy.send_event(Call::Redraw);
        });
        let mut app = App::new([config.width, config.height], window.scale_factor(), wake);
        app.recent = recent::load();
        app.depth.folder = crate::space::models_folder();
        app.color_places = crate::colors::Places::here();
        app.set_prefs(prefs::load());
        film::ask_system(app.wants_calm.clone());
        app.kept = Kept::load();
        if let Some(file) = recent::own_file("scripts.json", "XDG_STATE_HOME", ".local/state") {
            app.scripts.load(file);
        }
        app.home = crate::welcome::home();
        app.rescue = recent::own_file("unsaved", "XDG_STATE_HOME", ".local/state")
            .and_then(|folder| Rescue::new(&folder).ok());
        if self.looks_only {
            app.looking = Looking::Chosen;
        }
        if let Some(file) = &self.file {
            app.open(file.clone());
        }
        let card = card_of(&adapter, true);
        Ok(Open {
            window,
            instance,
            card,
            surface,
            config,
            stage,
            app,
            events: Vec::new(),
            choosing: false,
            clipboard: None,
            closing: false,
            shown: false,
            heard: false,
        })
    }
}

fn script_dialog(dialog: rfd::AsyncFileDialog, folder: Option<PathBuf>) -> rfd::AsyncFileDialog {
    let dialog = dialog.add_filter("Script", &["kern"]);
    match folder {
        Some(folder) => dialog.set_directory(folder),
        None => dialog,
    }
}

fn card_of(adapter: &wgpu::Adapter, draws: bool) -> Card {
    let info = adapter.get_info();
    let software = info.device_type == wgpu::DeviceType::Cpu;
    Card { name: info.name, software, draws }
}

/// Opens a file, or a folder in the file manager of the system.
fn open_another() -> std::io::Result<()> {
    let mut child = start::another()?.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn show_folder(folder: &Path) -> std::io::Result<()> {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(program).arg(folder).spawn()?;
    // Nobody else waits for it to end.
    std::thread::spawn(move || child.wait());
    Ok(())
}

impl Open {
    fn clipboard(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.clipboard.is_none() {
            self.clipboard = arboard::Clipboard::new().ok();
        }
        self.clipboard.as_mut()
    }

    fn frame(&mut self, now: f64, proxy: &EventLoopProxy<Call>) -> Option<f64> {
        use wgpu::CurrentSurfaceTexture as Got;
        self.app.update(self.events.drain(..), now);
        for r in std::mem::take(&mut self.app.requests) {
            match r {
                Request::Title(name) => self.window.set_title(&format!("{name} - {}", crate::NAME)),
                Request::Recent => recent::save(&self.app.recent),
                Request::Prefs => prefs::save(&self.app.prefs),
                Request::FindCards => self.find_cards(proxy),
                Request::Show(folder) => {
                    if let Err(e) = show_folder(&folder) {
                        self.app.tell(format!("This cannot be shown: {e}"), true);
                    }
                }
                Request::Keep => self.app.kept.save(),
                Request::ChooseFile => self.choose(proxy),
                Request::ChooseProgram(folder) => {
                    let dialog = rfd::AsyncFileDialog::new()
                        .set_title("The program of the processor")
                        .add_filter(
                            "Programs",
                            &["hex", "elf", "bin", "ihex", "py", "HEX", "ELF", "BIN"],
                        );
                    let dialog = match folder {
                        Some(folder) => dialog.set_directory(folder),
                        None => dialog,
                    };
                    self.ask(proxy, dialog, None);
                }
                Request::ChooseDrawing(folder) => {
                    let dialog = rfd::AsyncFileDialog::new()
                        .set_title("A drawing of the case or the board")
                        .add_filter("DXF drawings", &["dxf", "DXF"]);
                    let dialog = match folder {
                        Some(folder) => dialog.set_directory(folder),
                        None => dialog,
                    };
                    self.ask(proxy, dialog, None);
                }
                Request::ChooseMeasured(folder) => {
                    let dialog = rfd::AsyncFileDialog::new()
                        .set_title("A file of a network analyzer")
                        .add_filter(
                            "Touchstone",
                            &["s1p", "s2p", "s4p", "ts", "S1P", "S2P", "S4P"],
                        );
                    let dialog = match folder {
                        Some(folder) => dialog.set_directory(folder),
                        None => dialog,
                    };
                    self.ask(proxy, dialog, None);
                }
                Request::ChooseColors => {
                    let dialog = rfd::AsyncFileDialog::new()
                        .set_title("A colour file of KiCad")
                        .add_filter("Colour files", &["json", "JSON"]);
                    self.ask(proxy, dialog, None);
                }
                Request::ChooseScript(folder) => {
                    let dialog = rfd::AsyncFileDialog::new().set_title("Open a script");
                    self.ask(proxy, script_dialog(dialog, folder), None);
                }
                Request::ChooseParts => self.choose_parts(proxy),
                Request::ChooseFolder => self.choose_folder(proxy),
                Request::NameScript(folder, name) => {
                    let dialog = rfd::AsyncFileDialog::new().set_title("Save the script");
                    let dialog = dialog.set_file_name(format!("{name}.kern"));
                    self.ask(proxy, script_dialog(dialog, folder), Some(Call::SaveScript));
                }
                Request::NamePack(name) => {
                    let dialog = rfd::AsyncFileDialog::new().set_title("Save the pack of parts");
                    let dialog = dialog.set_file_name(format!("{name}.pack"));
                    let dialog = dialog.add_filter("Pack of parts", &["pack"]);
                    self.ask(proxy, dialog, Some(Call::SavePack));
                }
                Request::KeepScripts => self.app.scripts.keep(),
                Request::NameProject => self.name_project(proxy),
                Request::Close => self.closing = true,
                Request::Window => {
                    if let Err(e) = open_another() {
                        self.app.tell(format!("No other window can be opened: {e}"), true);
                    }
                }
                Request::Copy(text) => {
                    if let Some(clipboard) = self.clipboard() {
                        let _ = clipboard.set_text(text);
                    }
                }
                Request::Paste => {
                    if let Some(text) = self.clipboard().and_then(|c| c.get_text().ok()) {
                        self.events.push(Event::Paste(text));
                        self.window.request_redraw();
                    }
                }
            }
        }
        let texture = match self.surface.get_current_texture() {
            Got::Success(t) | Got::Suboptimal(t) => t,
            Got::Outdated | Got::Lost => {
                self.surface.configure(self.stage.device(), &self.config);
                self.window.request_redraw();
                return None;
            }
            // Busy: what has changed must still be shown.
            Got::Timeout => {
                self.window.request_redraw();
                return None;
            }
            // Hidden: the system asks again when there is something to see.
            _ => return None,
        };
        let more =
            self.app.draw(&mut self.stage, &texture.texture.create_view(&Default::default()));
        self.window.pre_present_notify();
        self.stage.queue().present(texture);
        if !std::mem::replace(&mut self.shown, true) {
            start::shown();
        }
        self.window.set_cursor(match self.app.ui.cursor {
            input::Cursor::Arrow => CursorIcon::Default,
            input::Cursor::Hand => CursorIcon::Pointer,
            input::Cursor::Grabbing => CursorIcon::Grabbing,
            input::Cursor::Cross => CursorIcon::Crosshair,
            input::Cursor::Text => CursorIcon::Text,
        });
        if more | std::mem::take(&mut self.heard) {
            self.window.request_redraw();
        }
        self.app.next_change()
    }

    /// Looks for the graphics cards of the computer, which can take a moment.
    fn find_cards(&self, proxy: &EventLoopProxy<Call>) {
        let (instance, own, proxy) = (self.instance.clone(), self.card.clone(), proxy.clone());
        std::thread::spawn(move || {
            let all = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
            let mut cards = vec![own];
            for card in all.iter().map(|a| card_of(a, false)) {
                // The same card is found once for each way to talk to it.
                if !cards.iter().any(|c| c.name == card.name) {
                    cards.push(card);
                }
            }
            let _ = proxy.send_event(Call::Cards(cards));
        });
    }

    /// Asks for a file. The window goes on meanwhile.
    fn choose(&mut self, proxy: &EventLoopProxy<Call>) {
        if self.choosing {
            return;
        }
        self.choosing = true;
        let ours = ["kicad_pro", "kicad_pcb", "kicad_sch", "pro", "sch"].map(str::to_owned);
        // Some systems tell large and small letters apart.
        let others = ecad_formats::ENDINGS
            .iter()
            .flat_map(|e| [(*e).to_owned(), e.to_lowercase(), e.to_uppercase()]);
        let all: Vec<String> = ours.iter().cloned().chain(others).collect();
        let mut dialog = rfd::AsyncFileDialog::new()
            .set_title("Open a design")
            .add_filter("Designs of KiCad and other programs", &all)
            .add_filter("KiCad project, board or schematic", &ours)
            .set_parent(&self.window);
        if let Some(dir) = self.app.doc.as_ref().and_then(|d| d.path.parent()) {
            dialog = dialog.set_directory(dir);
        }
        let answer = dialog.pick_file();
        let proxy = proxy.clone();
        std::thread::spawn(move || {
            let call = match pollster::block_on(answer) {
                Some(file) => Call::Open(file.path().to_owned()),
                None => Call::Open(PathBuf::new()),
            };
            let _ = proxy.send_event(call);
        });
    }

    /// Asks for a folder with designs of another program.
    fn choose_folder(&mut self, proxy: &EventLoopProxy<Call>) {
        if self.choosing {
            return;
        }
        self.choosing = true;
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("A folder with designs and libraries of another program")
            .set_parent(&self.window);
        let answer = dialog.pick_folder();
        let proxy = proxy.clone();
        std::thread::spawn(move || {
            let folder = pollster::block_on(answer).map(|f| f.path().to_owned());
            let _ = proxy.send_event(Call::Open(folder.unwrap_or_default()));
        });
    }

    /// Asks for files with parts.
    fn choose_parts(&mut self, proxy: &EventLoopProxy<Call>) {
        if self.choosing {
            return;
        }
        self.choosing = true;
        // Some systems tell large and small letters apart.
        let all = crate::add_parts::ENDINGS.iter();
        let all: Vec<String> =
            all.flat_map(|e| [(*e).to_owned(), e.to_lowercase(), e.to_uppercase()]).collect();
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Add downloaded parts")
            .add_filter("Zips of part sites, libraries, symbols and footprints", &all)
            .set_parent(&self.window);
        let answer = dialog.pick_files();
        let proxy = proxy.clone();
        std::thread::spawn(move || {
            let files = pollster::block_on(answer).unwrap_or_default();
            let files = files.iter().map(|f| f.path().to_owned()).collect();
            let _ = proxy.send_event(Call::Parts(files));
        });
    }

    /// Asks for a script, or for a file to save one in.
    fn ask(
        &mut self,
        proxy: &EventLoopProxy<Call>,
        dialog: rfd::AsyncFileDialog,
        save: Option<fn(PathBuf) -> Call>,
    ) {
        if self.choosing {
            return;
        }
        self.choosing = true;
        let dialog = dialog.set_parent(&self.window);
        let proxy = proxy.clone();
        let answer: std::pin::Pin<Box<dyn Future<Output = _> + Send>> = if save.is_some() {
            Box::pin(dialog.save_file())
        } else {
            Box::pin(dialog.pick_file())
        };
        std::thread::spawn(move || {
            let file = pollster::block_on(answer).map(|f| f.path().to_owned());
            let call = match (file, save) {
                (Some(file), Some(save)) => save(file),
                (file, _) => Call::Open(file.unwrap_or_default()),
            };
            let _ = proxy.send_event(call);
        });
    }

    /// Asks for the name and place of a new project.
    fn name_project(&mut self, proxy: &EventLoopProxy<Call>) {
        if self.choosing {
            return;
        }
        self.choosing = true;
        let mut dialog = rfd::AsyncFileDialog::new()
            .set_title("Name the new project")
            .set_file_name("project")
            .set_parent(&self.window);
        // Next to the folder of the project that is open.
        let folder = self.app.doc.as_ref().and_then(|d| d.path.parent()?.parent());
        if let Some(folder) = folder {
            dialog = dialog.set_directory(folder);
        }
        let answer = dialog.save_file();
        let proxy = proxy.clone();
        std::thread::spawn(move || {
            let call = match pollster::block_on(answer) {
                Some(file) => Call::Create(file.path().to_owned()),
                None => Call::Open(PathBuf::new()),
            };
            let _ = proxy.send_event(call);
        });
    }

    fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        (self.config.width, self.config.height) = (width, height);
        self.surface.configure(self.stage.device(), &self.config);
        self.events.push(Event::Resize([width, height]));
    }
}

impl ApplicationHandler<Call> for Shell {
    fn resumed(&mut self, on: &ActiveEventLoop) {
        if self.open.is_some() {
            return;
        }
        match self.create(on) {
            Ok(open) => {
                open.window.request_redraw();
                self.open = Some(open);
            }
            Err(e) => {
                self.failed = Some(e);
                on.exit();
            }
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some(open) = &mut self.open {
            open.app.scripts.keep();
            if open.closing
                && let Some(rescue) = open.app.rescue.take()
            {
                rescue.end();
            }
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, call: Call) {
        let Some(open) = &mut self.open else { return };
        match call {
            Call::Redraw => open.heard = true,
            Call::Open(path) => {
                open.choosing = false;
                if !path.as_os_str().is_empty() {
                    open.events.push(Event::File(path));
                }
            }
            Call::Parts(files) => {
                open.choosing = false;
                open.events.extend(files.into_iter().map(Event::File));
            }
            Call::Create(path) => {
                open.choosing = false;
                open.events.push(Event::Create(path));
            }
            Call::SaveScript(path) => {
                open.choosing = false;
                open.events.push(Event::SaveScript(path));
            }
            Call::SavePack(path) => {
                open.choosing = false;
                open.events.push(Event::SavePack(path));
            }
            Call::Cards(cards) => open.events.push(Event::Cards(cards)),
        }
        open.window.request_redraw();
    }

    fn new_events(&mut self, on: &ActiveEventLoop, cause: winit::event::StartCause) {
        if let winit::event::StartCause::ResumeTimeReached { .. } = cause {
            on.set_control_flow(ControlFlow::Wait);
            if let Some(open) = &self.open {
                open.window.request_redraw();
            }
        }
    }

    fn window_event(&mut self, on: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(open) = &mut self.open else { return };
        match event {
            WindowEvent::CloseRequested => {
                open.app.leave(Next::Close);
                // Without a question the window closes at once, even if it is hidden.
                if open.app.requests.contains(&Request::Close) {
                    return on.exit();
                }
            }
            WindowEvent::RedrawRequested => {
                let now = self.started.elapsed().as_secs_f64();
                let next = open.frame(now, &self.proxy);
                if open.closing {
                    return on.exit();
                }
                on.set_control_flow(match next {
                    Some(s) => ControlFlow::WaitUntil(Instant::now() + Duration::from_secs_f64(s)),
                    None => ControlFlow::Wait,
                });
                return;
            }
            WindowEvent::Resized(size) => open.resize(size.width, size.height),
            WindowEvent::KeyboardInput { event, .. } => {
                let key = key(&event.logical_key);
                if event.state == ElementState::Released {
                    open.events.extend(key.map(Event::KeyUp));
                } else {
                    open.events.extend(key.map(Event::Key));
                    let text = event.text.filter(|t| !t.chars().any(char::is_control));
                    open.events.extend(text.map(|t| Event::Text(t.to_string())));
                }
            }
            other => match translate(other) {
                Some(e) => open.events.push(e),
                None => return,
            },
        }
        open.window.request_redraw();
    }
}

fn translate(event: WindowEvent) -> Option<Event> {
    Some(match event {
        WindowEvent::CursorMoved { position, .. } => Event::Pointer([position.x, position.y]),
        WindowEvent::CursorLeft { .. } => Event::PointerLeft,
        WindowEvent::MouseInput { state, button, .. } => {
            let button = match button {
                MouseButton::Left => input::Button::Left,
                MouseButton::Middle => input::Button::Middle,
                MouseButton::Right => input::Button::Right,
                _ => return None,
            };
            match state {
                ElementState::Pressed => Event::Press(button),
                ElementState::Released => Event::Release(button),
            }
        }
        WindowEvent::MouseWheel { delta, .. } => match delta {
            MouseScrollDelta::LineDelta(_, y) => Event::Wheel(y as f64),
            MouseScrollDelta::PixelDelta(by) => Event::Scroll([by.x, by.y]),
        },
        WindowEvent::PinchGesture { delta, .. } => Event::Pinch(1.0 + delta),
        WindowEvent::ModifiersChanged(m) => Event::Mods(mods(m.state())),
        WindowEvent::ScaleFactorChanged { scale_factor, .. } => Event::Scale(scale_factor),
        WindowEvent::HoveredFile(_) => Event::FileOver(true),
        WindowEvent::HoveredFileCancelled => Event::FileOver(false),
        WindowEvent::DroppedFile(path) => Event::File(path),
        WindowEvent::Focused(false) => Event::LostFocus,
        _ => return None,
    })
}

fn mods(m: ModifiersState) -> input::Mods {
    let command = if cfg!(target_os = "macos") { m.super_key() } else { m.control_key() };
    input::Mods { command, shift: m.shift_key(), alt: m.alt_key() }
}

fn key(key: &Pressed) -> Option<Key> {
    Some(match key {
        Pressed::Character(c) => Key::Letter(c.chars().next()?.to_lowercase().next()?),
        Pressed::Named(n) => match n {
            NamedKey::Escape => Key::Escape,
            NamedKey::Enter => Key::Enter,
            NamedKey::Tab => Key::Tab,
            NamedKey::Space => Key::Space,
            NamedKey::Backspace => Key::Backspace,
            NamedKey::Delete => Key::Delete,
            NamedKey::ArrowUp => Key::Up,
            NamedKey::ArrowDown => Key::Down,
            NamedKey::ArrowLeft => Key::Left,
            NamedKey::ArrowRight => Key::Right,
            NamedKey::Home => Key::Home,
            NamedKey::End => Key::End,
            NamedKey::PageUp => Key::PageUp,
            NamedKey::PageDown => Key::PageDown,
            NamedKey::F1 => Key::F(1),
            NamedKey::F2 => Key::F(2),
            NamedKey::F3 => Key::F(3),
            NamedKey::F4 => Key::F(4),
            NamedKey::F5 => Key::F(5),
            NamedKey::F6 => Key::F(6),
            NamedKey::F7 => Key::F(7),
            NamedKey::F8 => Key::F(8),
            NamedKey::F9 => Key::F(9),
            NamedKey::F10 => Key::F(10),
            NamedKey::F11 => Key::F(11),
            NamedKey::F12 => Key::F(12),
            _ => return None,
        },
        _ => return None,
    })
}
