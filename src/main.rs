#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]
mod audio;
mod bindings;
mod fonts;
mod render;
mod settings;
#[cfg(target_os = "horizon")]
mod switch_input;
mod title_lettering;
mod ui;
mod window_size;
use anyhow::{Context, Result};
use clannad_remake::story::{OPENING_SHOTS, Scene};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use ui::{Action, Signal, Ui, View};

/// The Switch: small allocations off newlib's single malloc lock (see `switch_alloc`).
#[cfg(target_os = "horizon")]
#[global_allocator]
static ALLOCATOR: clannad_remake::switch_alloc::NxAlloc =
    clannad_remake::switch_alloc::NxAlloc::new();
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition},
    event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, NamedKey},
    window::{CursorIcon, Fullscreen, ResizeDirection, Window, WindowId},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum WindowGrip {
    #[default]
    Content,
    Move,
    Resize(ResizeDirection),
}

impl WindowGrip {
    fn at(window: &Window, position: PhysicalPosition<f64>) -> Self {
        // The Switch has one full-screen surface; touches never move or resize it.
        if cfg!(target_os = "horizon") || window.fullscreen().is_some() {
            return Self::Content;
        }
        let scale = window.scale_factor();
        let pos = position.to_logical::<f64>(scale);
        let size = window.inner_size().to_logical::<f64>(scale);
        const EDGE: f64 = 5.;
        const DRAG_BAND_HEIGHT: f64 = 32.;
        use ResizeDirection::*;
        let edge = match (
            pos.x < EDGE,
            pos.x >= size.width - EDGE,
            pos.y < EDGE,
            pos.y >= size.height - EDGE,
        ) {
            (true, _, true, _) => Some(NorthWest),
            (_, true, true, _) => Some(NorthEast),
            (true, _, _, true) => Some(SouthWest),
            (_, true, _, true) => Some(SouthEast),
            (true, _, _, _) => Some(West),
            (_, true, _, _) => Some(East),
            (_, _, true, _) => Some(North),
            (_, _, _, true) => Some(South),
            _ => None,
        };
        if let Some(direction) = edge
            && !window.is_maximized()
        {
            Self::Resize(direction)
        } else if pos.y < DRAG_BAND_HEIGHT {
            Self::Move
        } else {
            Self::Content
        }
    }

    fn cursor(self) -> CursorIcon {
        match self {
            Self::Content => CursorIcon::Default,
            Self::Move => CursorIcon::Grab,
            Self::Resize(direction) => direction.into(),
        }
    }
}

struct App {
    renderer: Option<render::Renderer>,
    ui: Ui,
    next_frame: Instant,
    smoke: bool,
    stage: usize,
    stage_started: Instant,
    smoke_position: String,
    error: Option<String>,
    occluded: bool,
    font_ime: Option<[i32; 4]>,
    window_grip: WindowGrip,
    resize_direction: Option<ResizeDirection>,
    native_aspect: bool,
    consumed_window_press: bool,
    /// The Switch: real-time audio starts once the first frame is on screen, not before it.
    #[cfg(target_os = "horizon")]
    pending_audio: bool,
    /// The Switch: the story's reads wait for the title fade-in, not just for the audio.
    #[cfg(target_os = "horizon")]
    pending_io_release: bool,
    #[cfg(target_os = "horizon")]
    switch: switch_input::SwitchState,
}
impl App {
    fn signal(&mut self, signal: Signal, events: &ActiveEventLoop) {
        match signal {
            Signal::Quit => {
                #[cfg(target_os = "horizon")]
                clannad_remake::switch::exit_mark("已确认退出游戏");
                events.exit();
            }
            Signal::Fullscreen => {
                self.ui.settings.fullscreen = !self.ui.settings.fullscreen;
                self.ui.save_settings();
                self.apply_window_settings();
            }
            Signal::ApplyWindowSettings => self.apply_window_settings(),
            Signal::None => {}
        }
    }
    fn apply_window_settings(&mut self) {
        if let Some(renderer) = &self.renderer {
            let fullscreen = self.ui.settings.fullscreen;
            self.window_grip = WindowGrip::Content;
            self.resize_direction = None;
            renderer.window.set_cursor(CursorIcon::Default);
            renderer
                .window
                .set_fullscreen(fullscreen.then_some(Fullscreen::Borderless(None)));
        }
    }
    fn smoke_step(&mut self, events: &ActiveEventLoop) {
        if !self.smoke || self.stage_started.elapsed() < Duration::from_millis(650) {
            return;
        }
        match self.stage {
            0 => {
                self.ui.perform(Action::Jump("prologue.1000160".into()));
                assert_eq!(self.ui.engine.node().scene, Scene::Snow);
            }
            1 => {
                self.ui.perform(Action::Jump("hill.00040".into()));
            }
            2 => {
                self.ui.perform(Action::Jump("hill.00160".into()));
            }
            3 => {
                self.ui.perform(Action::Jump("hill.sigh".into()));
                assert!(self.ui.audio.speaking());
            }
            4 => {
                self.ui.perform(Action::Start(true));
            }
            5 => {
                self.ui.perform(Action::Jump("hill.nod".into()));
            }
            6 => {
                // Advance once per real frame. Tight-loop clicks cannot finish
                // a transition when the reading preference forbids skipping it.
                if self.ui.engine.node().id != "hill.question" {
                    self.ui.perform(Action::Advance);
                    return;
                }
                assert_eq!(self.ui.engine.node().id, "hill.question");
                assert!(self.ui.audio.speaking());
                self.smoke_position = self.ui.engine.node().id.clone();
                self.ui.save(1);
            }
            7 => {
                self.ui.perform(Action::Jump("hill.surprised".into()));
                assert_eq!(self.ui.engine.node().scene, Scene::NagisaD);
            }
            8 => {
                self.ui.perform(Action::Advance);
                self.ui.perform(Action::Advance);
                self.ui.load(1);
                assert_eq!(self.ui.engine.node().id, self.smoke_position);
            }
            9 => {
                self.ui.perform(Action::Jump("hill.breeze".into()));
                assert_eq!(self.ui.engine.node().scene, Scene::NagisaE);
                assert!(!self.ui.audio.speaking());
            }
            10 => {
                self.ui.perform(Action::Jump("hill.uphill".into()));
                assert_eq!(self.ui.engine.node().scene, Scene::Uphill);
                assert_eq!(self.ui.director.state.resource, "BG011");
            }
            11 => {
                self.ui.load(1);
                assert_eq!(self.ui.engine.node().id, self.smoke_position);
                self.ui.perform(Action::Open(View::History));
            }
            12 => {
                self.ui.perform(Action::Back);
                self.ui.perform(Action::Open(View::Settings));
            }
            13 => {
                self.ui.perform(Action::Back);
                self.ui.perform(Action::Rollback);
            }
            14 => {
                self.ui.perform(Action::Open(View::Scenes));
            }
            15 => {
                println!(
                    "SMOKE_OK shots=10 adapter={:?} audio={} node={}",
                    self.renderer.as_ref().unwrap().adapter_name,
                    self.ui.audio.available(),
                    self.ui.engine.node().id
                );
                events.exit();
            }
            _ => {}
        }
        if self.stage <= 10 {
            eprintln!(
                "SMOKE_SHOT stage={} scene={:?}",
                self.stage,
                self.ui.engine.node().scene
            );
        }
        self.stage += 1;
        self.stage_started = Instant::now();
    }
}
impl ApplicationHandler for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.renderer.is_some() {
            return;
        }
        // The framebuffer must be handed back before the size is set and the EGL surface is
        // created: libnx cannot have both owning the window. Keeping both was tried behind a flag
        // (`late-splash-close`, since removed) and it crashed on hardware.
        #[cfg(target_os = "horizon")]
        {
            clannad_remake::switch::splash_close();
            clannad_remake::startup_mark("过渡已交回窗口");
        }
        let attributes = Window::default_attributes()
            .with_title("CLANNAD")
            .with_decorations(false)
            .with_inner_size({
                let (width, height) = settings::WINDOW_SIZES[self.ui.settings.window_size];
                LogicalSize::new(width, height)
            })
            .with_fullscreen(
                self.ui
                    .settings
                    .fullscreen
                    .then_some(Fullscreen::Borderless(None)),
            )
            .with_min_inner_size(window_size::MIN_SIZE)
            .with_visible(false);
        // The Switch: a 1920x1080 framebuffer when docked, if chosen (before the EGL surface).
        #[cfg(target_os = "horizon")]
        self.switch.prepare_window();
        let result = (|| -> Result<render::Renderer> {
            #[cfg(target_os = "linux")]
            let attributes = {
                // X11 reads the window icon; Wayland shells resolve the matching
                // desktop entry by app ID instead.
                const APP_ID: &str = "org.springhill.clannad-remake";
                let image =
                    image::load_from_memory(include_bytes!("../assets/branding/app-icon.png"))
                        .context("decode Linux application icon")?
                        .thumbnail(256, 256)
                        .into_rgba8();
                let (width, height) = image.dimensions();
                let icon = winit::window::Icon::from_rgba(image.into_raw(), width, height)?;
                let attributes = attributes.with_window_icon(Some(icon));
                if winit::platform::x11::ActiveEventLoopExtX11::is_x11(events) {
                    winit::platform::x11::WindowAttributesExtX11::with_name(
                        attributes,
                        APP_ID,
                        "clannad-remake",
                    )
                } else {
                    winit::platform::wayland::WindowAttributesExtWayland::with_name(
                        attributes,
                        APP_ID,
                        "clannad-remake",
                    )
                }
            };
            let window = Arc::new(events.create_window(attributes)?);
            #[cfg(target_os = "linux")]
            if winit::platform::x11::ActiveEventLoopExtX11::is_x11(events) {
                match window_size::set_x11_aspect(&window) {
                    Ok(()) => self.native_aspect = true,
                    Err(error) => eprintln!("X11 window aspect hint: {error}"),
                }
            }
            pollster::block_on(render::Renderer::new(window, events))
        })();
        clannad_remake::startup_mark("渲染器就绪");
        // FastLoad also slows the GPU: back to normal clocks before anything is drawn (the
        // story may still parse behind the title, a little slower from here).
        #[cfg(target_os = "horizon")]
        clannad_remake::switch::cpu_boost(false);
        match result {
            #[cfg_attr(not(target_os = "horizon"), allow(unused_mut))]
            Ok(mut renderer) => {
                #[cfg(target_os = "horizon")]
                if let Some((width, height)) = self.switch.render_size {
                    renderer.resize(width, height);
                }
                self.ui.set_available_fonts(renderer.font_families());
                // The Switch: reading title.ogg and opening the audio renderer delayed the
                // picture by ~0.45 s; start them after the first frame is presented instead.
                #[cfg(target_os = "horizon")]
                {
                    self.pending_audio = true;
                }
                #[cfg(not(target_os = "horizon"))]
                {
                    // Decode/upload the scene library before starting real-time audio.
                    self.ui.start_audio();
                    clannad_remake::startup_mark("音频就绪");
                }
                eprintln!("Renderer: {}", renderer.adapter_name);
                // The title intro counts from the first frame, not from the start of the
                // renderer build (see Ui::restart_clock).
                self.ui.restart_clock();
                renderer.window.set_visible(true);
                renderer.window.request_redraw();
                self.renderer = Some(renderer);
            }
            Err(error) => {
                self.error = Some(format!("{error:#}"));
                events.exit();
            }
        }
    }
    fn window_event(&mut self, events: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                if !self.smoke && self.ui.view != View::Title {
                    self.ui.autosave();
                }
                events.exit();
            }
            WindowEvent::Resized(size) => {
                #[cfg(target_os = "horizon")]
                let size = self
                    .switch
                    .render_size
                    .map_or(size, |(w, h)| winit::dpi::PhysicalSize::new(w, h));
                if let Some(r) = &mut self.renderer {
                    let size = if self.native_aspect {
                        size
                    } else {
                        window_size::constrain(&r.window, size, self.resize_direction)
                    };
                    r.resize(size.width, size.height);
                }
            }
            WindowEvent::Occluded(value) => {
                self.occluded = value;
                self.next_frame = Instant::now();
            }
            WindowEvent::Focused(focused) => {
                self.ui.audio.set_focused(focused);
                if !focused {
                    self.ui.blur_text_search();
                    self.ui.clear_held_inputs();
                    self.ui.finish_slider();
                    self.ui.set_settings_shift(false);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                // The remap overlay is modal: a touch must not move the UI underneath it.
                #[cfg(target_os = "horizon")]
                if self.switch.overlay_open() {
                    return;
                }
                #[cfg(target_os = "horizon")]
                let position = {
                    let scale = self.switch.touch_scale();
                    PhysicalPosition::new(position.x * scale, position.y * scale)
                };
                if let Some(r) = &self.renderer {
                    let pointer = r.logical_pointer(position.x as f32, position.y as f32);
                    let mut grip = WindowGrip::at(&r.window, position);
                    if grip == WindowGrip::Move
                        && (self.ui.gallery_hit(pointer) || self.ui.timeline_header_hit(pointer))
                    {
                        grip = WindowGrip::Content;
                    }
                    if grip != self.window_grip {
                        r.window.set_cursor(grip.cursor());
                        self.window_grip = grip;
                    }
                    self.ui.pointer_moved(pointer);
                }
            }
            WindowEvent::CursorLeft { .. } => {
                if let Some(r) = &self.renderer
                    && self.window_grip != WindowGrip::Content
                {
                    r.window.set_cursor(CursorIcon::Default);
                }
                self.window_grip = WindowGrip::Content;
                self.ui.pointer_moved((-1., -1.));
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } => {
                #[cfg(target_os = "horizon")]
                if self.switch.overlay_open() {
                    return;
                }
                if button == MouseButton::Left
                    && let Some(r) = &self.renderer
                {
                    self.resize_direction = None;
                    self.consumed_window_press = match self.window_grip {
                        _ if self.ui.is_fast_forwarding() => false,
                        WindowGrip::Move => r.window.drag_window().is_ok(),
                        WindowGrip::Resize(direction) => {
                            let started = r.window.drag_resize_window(direction).is_ok();
                            if started {
                                self.resize_direction = Some(direction);
                            }
                            started
                        }
                        WindowGrip::Content => false,
                    };
                    if self.consumed_window_press {
                        return;
                    }
                }
                self.ui.mouse_pressed(button);
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.ui.set_settings_shift(modifiers.state().shift_key())
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button,
                ..
            } => {
                #[cfg(target_os = "horizon")]
                if self.switch.overlay_open() {
                    return;
                }
                if button == MouseButton::Left && std::mem::take(&mut self.consumed_window_press) {
                    self.resize_direction = None;
                    return;
                }
                let artwork = self
                    .renderer
                    .as_ref()
                    .map_or(&[][..], render::Renderer::presented_artwork);
                let signal = self.ui.mouse_released(button, artwork);
                self.signal(signal, events);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                #[cfg(target_os = "horizon")]
                if self.switch.overlay_open() {
                    return;
                }
                let y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) if self.ui.view == View::Timeline => {
                        (p.y / 60.) as f32
                    }
                    MouseScrollDelta::PixelDelta(p) => p.y as f32,
                };
                let signal = self.ui.wheel(y);
                self.signal(signal, events);
            }
            WindowEvent::Ime(Ime::Commit(text)) => self.ui.type_search_query(&text),
            WindowEvent::Ime(Ime::Preedit(text, _)) => self.ui.search_preedit(text),
            WindowEvent::Ime(Ime::Disabled) => self.ui.search_preedit(String::new()),
            WindowEvent::KeyboardInput { event, .. } => {
                let held = ui::HeldInput::Key(event.physical_key);
                if event.state == ElementState::Released {
                    if event.logical_key == Key::Named(NamedKey::Space) {
                        self.ui.release_gallery_space();
                    }
                    self.ui.release_input(held);
                    return;
                }
                if event.repeat
                    && !self.ui.text_search_active()
                    && !(matches!(self.ui.view, View::Settings | View::Fonts)
                        && matches!(
                            event.logical_key,
                            Key::Named(
                                NamedKey::ArrowLeft
                                    | NamedKey::ArrowRight
                                    | NamedKey::ArrowUp
                                    | NamedKey::ArrowDown
                                    | NamedKey::Home
                                    | NamedKey::End
                            )
                        ))
                {
                    return;
                }
                if !event.repeat
                    && let Some(name) = bindings::keyboard(&event.logical_key)
                    && self.ui.hold_skip_input(&name, held)
                {
                    return;
                }
                let signal = self.ui.key_pressed(&event.logical_key);
                self.signal(signal, events);
            }
            WindowEvent::RedrawRequested => {
                // Include drawing and presentation in the Switch frame budget. A late
                // frame requests one redraw immediately, without accumulating debt.
                #[cfg(target_os = "horizon")]
                {
                    self.next_frame = Instant::now() + self.frame_interval();
                }
                match self.ui.poll_story() {
                    Ok(_installed) => {
                        // 剧本刚装好这一刻是量裸读吞吐的唯一干净窗口：大读取都已结束，
                        // 不会和它要测的对象抢卡。只在 io-bench 开关下跑；读取约 0.8s，
                        // zlib 机内压缩另需数秒。同步落盘，避免诊断结果还在后台线程里
                        // 用户就已经退出或拷走日志。
                        #[cfg(target_os = "horizon")]
                        if _installed && clannad_remake::switch::io_bench_enabled() {
                            clannad_remake::asset_data::bench_read();
                            clannad_remake::switch::startup_flush_sync();
                        }
                    }
                    Err(error) => {
                        self.error = Some(format!("{error:#}"));
                        events.exit();
                        return;
                    }
                }
                self.ui.update();
                #[cfg(target_os = "horizon")]
                {
                    let pcm = self.ui.audio.retained_pcm_bytes();
                    // The cache totals are only needed when a line is actually written; taking
                    // both asset locks every frame contended with the story thread's reads.
                    clannad_remake::switch::memory_tick(pcm, || {
                        clannad_remake::asset_data::cache_bytes()
                    });
                }
                #[cfg_attr(not(target_os = "horizon"), allow(unused_mut))]
                let mut frame = self.ui.frame();
                #[cfg(target_os = "horizon")]
                self.draw_switch_overlay(&mut frame);
                if let Some(renderer) = &mut self.renderer {
                    let ime_rect = self.ui.text_search_rect().map(|[x, y, w, h]| {
                        let (scale, ox, oy) = renderer.geometry();
                        [ox + x * scale, oy + y * scale, w * scale, h * scale]
                            .map(|v| v.round() as i32)
                    });
                    if self.font_ime != ime_rect {
                        if self.font_ime.is_some() != ime_rect.is_some() {
                            renderer.window.set_ime_allowed(ime_rect.is_some());
                        }
                        if let Some([x, y, w, h]) = ime_rect {
                            renderer.window.set_ime_cursor_area(
                                winit::dpi::PhysicalPosition::new(x, y),
                                winit::dpi::PhysicalSize::new(w as u32, h as u32),
                            );
                        }
                        self.font_ime = ime_rect;
                    }
                    renderer.window.set_cursor_visible(self.ui.cursor_visible());
                    if let Err(error) = renderer.draw(&frame) {
                        self.error = Some(format!("{error:#}"));
                        events.exit();
                        return;
                    }
                }
                #[cfg(target_os = "horizon")]
                if std::mem::take(&mut self.pending_audio) {
                    // Decoding the title music is CPU work on this thread (0.40 s measured at
                    // normal clocks). No frame is drawn while it runs, so FastLoad's GPU cost
                    // does not apply here.
                    clannad_remake::switch::cpu_boost(true);
                    self.ui.start_audio();
                    clannad_remake::switch::cpu_boost(false);
                    clannad_remake::startup_mark("音频就绪");
                    // Start-up's own reads are done, but the story still waits. Releasing here
                    // stalled the frames that draw the fade: the card serialises, so the title's
                    // own small picture reads queued behind the 84 MB score. Dropping the mark's
                    // stderr write (fixed27) removed a different stall, not that contention, and
                    // "gate at audio-ready without the stderr write" has never been measured.
                    // The gate opens below, once the intro has played out and Serif is in;
                    // wait_background_io's 10 s deadline still bounds it if no frame arrives.
                    self.pending_io_release = true;
                }
                #[cfg(target_os = "horizon")]
                if self.pending_io_release && self.ui.title_intro_done() {
                    self.pending_io_release = false;
                    // Serif is 47 MB and the title never draws it. Read it here, before the
                    // story: the card does ~51 MB/s however many threads read it, so moving these
                    // 47 MB past the menu brings the menu forward by ~0.9 s. Waiting for the
                    // story's bytes instead would put Serif ~1 s later than that, widening the
                    // fallback-font window for Extras (drawn over the title, ui.rs).
                    fonts::prefetch_serif();
                    clannad_remake::startup_mark("入场动画结束，宋体开始读取");
                }
                #[cfg(target_os = "horizon")]
                if fonts::serif_ready() {
                    if let Some(renderer) = &mut self.renderer {
                        let install_enter = Instant::now();
                        if renderer.install_serif_fonts() {
                            let install_ms = install_enter.elapsed().as_millis();
                            let families_enter = Instant::now();
                            let families = renderer.font_families();
                            let families_ms = families_enter.elapsed().as_millis();
                            let apply_enter = Instant::now();
                            self.ui.set_available_fonts(families);
                            let apply_ms = apply_enter.elapsed().as_millis();
                            clannad_remake::switch::release_background_io();
                            // Split the work from the mark: if the gap is in the logging, these
                            // three stay near zero while the line's own timestamp jumps.
                            clannad_remake::startup_mark(&format!(
                                "宋体已装入字体系统，剧本开始读取（装入{install_ms}ms 字族{families_ms}ms 应用{apply_ms}ms）"
                            ));
                        }
                    }
                }
                self.smoke_step(events);
                #[cfg(not(target_os = "horizon"))]
                {
                    self.next_frame = Instant::now() + self.frame_interval();
                }
            }
            _ => {}
        }
    }
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        #[cfg(target_os = "horizon")]
        if self.renderer.is_some() {
            self.poll_pad(events);
        }
        if self.occluded {
            events.set_control_flow(ControlFlow::Wait);
            return;
        }
        if Instant::now() >= self.next_frame {
            if let Some(renderer) = &self.renderer {
                renderer.window.request_redraw();
            }
            self.next_frame = Instant::now() + self.frame_interval();
        }
        events.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
    }
}
impl App {
    fn frame_interval(&self) -> Duration {
        Duration::from_millis(if self.ui.settings.reduce_cpu { 33 } else { 16 })
    }
}
fn main() -> Result<()> {
    if std::env::args().any(|arg| arg == "--version" || arg == "-V") {
        println!(
            "CLANNAD {} — {}",
            env!("CARGO_PKG_VERSION"),
            env!("CARGO_PKG_AUTHORS")
        );
        return Ok(());
    }
    // The Switch: open the asset banks (RomFS or SD card) before anything reads them.
    #[cfg(target_os = "horizon")]
    {
        clannad_remake::startup_mark("main");
        let boosted = clannad_remake::switch::cpu_boost(true);
        clannad_remake::startup_mark(if boosted {
            "CPU 加速开启"
        } else {
            "CPU 加速不可用"
        });
        clannad_remake::switch::init()?;
        // A black frame while the card is read. No picture is drawn (the white wordmark was
        // removed on request), but the framebuffer open/present/close hand-over is kept: winit/EGL
        // need the window released first, and the title intro was verified against this path.
        if clannad_remake::switch::splash_blank() {
            clannad_remake::startup_mark("启动过渡已就绪（黑帧）");
        }
        // The fonts (~85 MB) load on core 2 while the story and direction parse.
        fonts::prefetch();
    }
    let smoke = std::env::args().any(|a| a == "--smoke-test");
    anyhow::ensure!(
        !(std::env::args().any(|a| a == "--x11") && std::env::args().any(|a| a == "--wayland")),
        "请只选择一种 Linux 窗口后端：--x11 或 --wayland"
    );
    let save_dir = if smoke {
        std::env::temp_dir().join(format!("clannad-runtime-smoke-{}", std::process::id()))
    } else {
        clannad_remake::persistence::save_directory()?
    };
    let mut ui = Ui::new(save_dir.clone())?;
    clannad_remake::startup_mark(if ui.story_loading() {
        "界面就绪，剧本在后台解析"
    } else {
        "剧本与演出就绪"
    });
    clannad_remake::startup_flush();
    clannad_remake::startup_mark("启动日志已交后台写");
    if std::env::args().any(|a| a == "--preview") {
        ui.perform(Action::Start(true));
    }
    if std::env::args().any(|a| a == "--timeline") {
        ui.perform(Action::Open(View::Timeline));
    }
    if std::env::args().any(|a| a == "--gallery") {
        ui.perform(Action::Open(View::Scenes));
    }
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--verbose-audio") {
        ui.enable_verbose_audio_diagnostics();
    }
    if let Some(position) = args.iter().position(|a| a == "--calendar") {
        let day = args
            .get(position + 1)
            .context("--calendar 后需要四位日期，例如 0428")?;
        ui.perform(Action::Calendar(day.clone()));
    }
    if let Some(position) = args.iter().position(|a| a == "--shot") {
        let key = args.get(position + 1).context("--shot 后需要场景名称")?;
        let node = OPENING_SHOTS
            .iter()
            .find(|(name, _, _)| name == key)
            .map(|(_, _, node)| node.to_string())
            .or_else(|| {
                ui.engine
                    .story
                    .nodes
                    .iter()
                    .find(|n| n.id == *key)
                    .map(|n| n.id.clone())
            })
            .context("未知场景，可用开场场景名称或剧情节点编号")?;
        ui.perform(Action::Jump(node));
    }
    let mut builder = EventLoop::builder();
    #[cfg(target_os = "linux")]
    if std::env::args().any(|a| a == "--x11") {
        use winit::platform::x11::EventLoopBuilderExtX11;
        builder.with_x11();
    }
    #[cfg(target_os = "linux")]
    if std::env::args().any(|a| a == "--wayland") {
        use winit::platform::wayland::EventLoopBuilderExtWayland;
        builder.with_wayland();
    }
    let event_loop = builder.build().context("无法创建桌面窗口事件循环")?;
    // Winit's platform init is one of the few start-up steps with no mark of its own. If a gap
    // still shows up before the picture is handed back, this says whether it sits here.
    clannad_remake::startup_mark("事件循环已创建");
    let mut app = App {
        renderer: None,
        ui,
        next_frame: Instant::now(),
        smoke,
        stage: 0,
        stage_started: Instant::now(),
        smoke_position: String::new(),
        error: None,
        occluded: false,
        font_ime: None,
        window_grip: WindowGrip::Content,
        resize_direction: None,
        native_aspect: false,
        consumed_window_press: false,
        #[cfg(target_os = "horizon")]
        pending_audio: false,
        #[cfg(target_os = "horizon")]
        pending_io_release: false,
        #[cfg(target_os = "horizon")]
        switch: switch_input::SwitchState::new(),
    };
    let result = event_loop.run_app(&mut app);
    // The Switch: commit and close the console save data.
    #[cfg(target_os = "horizon")]
    {
        clannad_remake::switch::exit_mark("事件循环已退出，正在提交存档");
        clannad_remake::switch::close_saves();
        clannad_remake::switch::exit_mark("存档已提交，结束进程");
        // Tearing down wgpu/mesa and the audio renderer can hang on the console, which made
        // 退出游戏 freeze. Saves are committed; end the process here. exit() still runs
        // libnx's service cleanup, and the kernel releases the GPU and audio with the process.
        let code = i32::from(result.is_err() || app.error.is_some());
        if let Err(error) = &result {
            clannad_remake::switch::exit_mark(&format!("事件循环错误：{error}"));
        }
        if let Some(error) = &app.error {
            clannad_remake::switch::exit_mark(&format!("错误：{error}"));
        }
        std::process::exit(code);
    }
    if smoke {
        let _ = std::fs::remove_dir_all(save_dir);
    }
    let error = app.error.take();
    #[cfg(target_os = "horizon")]
    eprintln!("[exit] dropping renderer and audio");
    drop(app);
    #[cfg(target_os = "horizon")]
    eprintln!("[exit] app dropped");
    result?;
    if let Some(error) = error {
        anyhow::bail!(error)
    }
    Ok(())
}
