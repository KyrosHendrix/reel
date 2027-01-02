use crate::{
    bridge::{self, track_name},
    widgets::{Icon, IconButton, Slider},
};
use futures_channel::mpsc::{unbounded, UnboundedSender};
use futures_util::{
    future::{try_join_all, LocalBoxFuture},
    FutureExt, StreamExt,
};
use gloo::{
    events::{EventListener, EventListenerOptions},
    timers::callback::{Interval, Timeout},
};
use reel_model::{
    Action, Adjustment, AspectRatio, Chapter, DelayTrack, IntroRange, PlaybackProgress, QueueEntry,
    SubtitleAppearance, TrackType, View,
};
use reel_ui::{
    accept_revision, active_skip_with_markers, browser_command, clock, display_title, file_name,
    intro_from_current_chapter, no_intro_note, pasted_paths, queue_tooltip, record_progress,
    repeat_label, repeats_while_held, replaces_preview, shift_after_growth, shortcut, Markers,
    PointerWake, QueueScroll, Scrub, Shortcut, SkipPrompt, SkipTarget, SurfacePress, WheelVolume,
    WindowFit,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    ClipboardEvent, Element, HtmlDialogElement, HtmlElement, HtmlInputElement, KeyboardEvent,
    PointerEvent, WheelEvent,
};
use yew::prelude::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Panel {
    Tracks,
    Speed,
    Appearance,
    Video,
    Intro,
}

#[derive(Deserialize)]
struct DropPayload {
    paths: Vec<String>,
    position: Position,
}
#[derive(Deserialize)]
struct Position {
    x: f64,
    y: f64,
}

pub enum Msg {
    Snapshot(View),
    Progress(PlaybackProgress),
    Connected(Vec<bridge::Subscription>, View),
    Notice(String),
    ClearNotice,
    Action(Action),
    Completed(u64, Result<View, String>),
    Key(KeyboardEvent),
    Paste(ClipboardEvent),
    Wheel(WheelEvent),
    Wake,
    Tick,
    Drop(bool),
    Files(Vec<String>, f64, f64),
    Resize,
    Queue,
    QueuePlaylists(bool),
    Cinema,
    Panel(Panel),
    ClosePanel,
    MarkIntroStart,
    FontMenu,
    Help(bool),
    Fullscreen,
    Pin,
    Window(&'static str),
    WindowState(bool, bool),
    Fit(Option<WindowFit>),
    Scrub(f64, bool),
    ScrubEnd,
    PointerEnd { on_surface: bool },
    SurfaceDown(PointerEvent),
    SurfaceMove(PointerEvent),
    SurfaceClick,
}

pub struct App {
    view: View,
    revision: Option<u64>,
    progress: Option<PlaybackProgress>,
    actions: UnboundedSender<(u64, Action)>,
    queue_action: Callback<Action>,
    queue_playlists_action: Callback<bool>,
    sequence: u64,
    appearance: Option<(u64, SubtitleAppearance)>,
    pause: Option<(u64, bool)>,
    playhead: PlayheadLink,
    missed_revision: Option<u64>,
    intro_start: Option<f64>,
    subscriptions: Vec<bridge::Subscription>,
    _listeners: Vec<EventListener>,
    _tick: Interval,
    notice_timer: Option<Timeout>,
    message: String,
    queue: bool,
    queue_playlists: bool,
    cinema: bool,
    panel: Option<Panel>,
    font_menu: bool,
    help: bool,
    help_ref: NodeRef,
    focus_after_render: Option<String>,
    pointer: Rc<Cell<bool>>,
    fullscreen: bool,
    pinned: bool,
    dropping: bool,
    chrome: PointerWake,
    wheel: WheelVolume,
    press: SurfacePress,
    scrub: Scrub,
    fitted: Option<String>,
    fitting: bool,
    window_fit: Option<WindowFit>,
    margin: f64,
    controls_margin: Option<f64>,
    resize_observer: web_sys::ResizeObserver,
}

fn document() -> web_sys::Document {
    gloo::utils::document()
}
fn window() -> web_sys::Window {
    gloo::utils::window()
}
fn target_element(event: &web_sys::Event) -> Option<Element> {
    event.target().and_then(|t| t.dyn_into().ok())
}
fn controls_margin() -> Option<f64> {
    let controls = document().get_element_by_id("controls")?;
    let height = controls.dyn_into::<HtmlElement>().ok()?.offset_height();
    let viewport = window().inner_height().ok()?.as_f64()?.max(1.0);
    Some(((f64::from(height) + 40.0) / viewport * 720.0).round())
}
fn within(element: Option<&Element>, selector: &str) -> bool {
    element.is_some_and(|e| e.closest(selector).ok().flatten().is_some())
}
fn now() -> f64 {
    js_sys::Date::now()
}

#[derive(Deserialize)]
struct Size {
    width: f64,
    height: f64,
}

#[derive(Deserialize)]
struct Area {
    position: Position,
    size: Size,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Monitor {
    work_area: Area,
}

async fn fit_window(last: Option<WindowFit>, aspect: f64) -> Result<Option<WindowFit>, String> {
    if bridge::window::<bool>("isMaximized", json!([])).await? {
        return Ok(None);
    }
    let screen = window()
        .screen()
        .map_err(|_| "Could not read monitor size".to_string())?;
    let max = (
        f64::from(screen.avail_width().unwrap_or(1920)) * 0.92,
        f64::from(screen.avail_height().unwrap_or(1080)) * 0.92,
    );
    let monitor: Option<Monitor> = bridge::window("currentMonitor", json!([])).await?;
    let before: Size = bridge::window("innerSize", json!([])).await?;
    let current_width = before.width / window().device_pixel_ratio();
    let fit = WindowFit::new(last, current_width, aspect, max);
    bridge::window::<()>(
        "setSize",
        json!([{ "width": fit.width, "height": fit.height }]),
    )
    .await?;
    if let Some(Monitor { work_area }) = monitor {
        keep_on_screen(work_area, before).await?;
    }
    Ok(Some(fit))
}

async fn keep_on_screen(work_area: Area, before: Size) -> Result<(), String> {
    let after: Size = bridge::window("innerSize", json!([])).await?;
    let visible: Position = bridge::window("innerPosition", json!([])).await?;
    let Area { position, size } = work_area;
    let x = shift_after_growth(
        visible.x,
        (before.width, after.width),
        (position.x, size.width),
    );
    let y = shift_after_growth(
        visible.y,
        (before.height, after.height),
        (position.y, size.height),
    );
    if (x, y) != (0.0, 0.0) {
        let outer: Position = bridge::window("outerPosition", json!([])).await?;
        bridge::window::<()>(
            "setPosition",
            json!([{ "x": outer.x + x, "y": outer.y + y }]),
        )
        .await?;
    }
    Ok(())
}

impl App {
    fn send(&mut self, ctx: &Context<Self>, action: Action) -> u64 {
        self.sequence += 1;
        if let Action::SetSubtitleAppearance { value } = &action {
            self.appearance = Some((self.sequence, value.clone()));
        }
        if matches!(action, Action::TogglePause) && !self.view.state.idle_active {
            self.pause = Some((self.sequence, !self.paused()));
        }
        if self
            .actions
            .unbounded_send((self.sequence, action))
            .is_err()
        {
            ctx.link()
                .send_message(Msg::Notice("The playback connection stopped".into()));
        }
        self.sequence
    }

    fn apply(&mut self, ctx: &Context<Self>, mut view: View) -> bool {
        if !accept_revision(self.revision, view.revision) || !view.restore_queue(&self.view) {
            return false;
        }
        if let Some(progress) = self.progress {
            progress.apply_to(&mut view);
        }
        if self.view.state.playlist == view.state.playlist {
            view.state.playlist = self.view.state.playlist.clone();
        }
        if self.view.state.path != view.state.path || view.state.duration <= 0.0 {
            self.scrub = Scrub::default();
        }
        let title_changed = self.view.state.media_title != view.state.media_title;
        if self.view.state.path != view.state.path
            || self.view.intro_range != view.intro_range
            || view.state.idle_active
        {
            self.intro_start = None;
        }
        self.revision = Some(view.revision);
        self.view = view;
        if self.view.state.idle_active {
            self.fitted = None;
        }
        if self.view.state.pause || self.view.state.idle_active {
            self.wake();
        }
        if title_changed {
            let clean = display_title(&self.view.state.media_title);
            let title = if clean.is_empty() {
                "Reel".into()
            } else {
                format!("{clean} - Reel")
            };
            document().set_title(&title);
            Self::window_request(ctx, "setTitle", json!([title]));
        }
        self.fit(ctx);
        true
    }

    fn request_snapshot(ctx: &Context<Self>) {
        let link = ctx.link().clone();
        spawn_local(async move {
            if let Ok(view) = bridge::snapshot().await {
                link.send_message(Msg::Snapshot(view));
            }
        });
    }

    fn paused(&self) -> bool {
        self.pause
            .map_or(self.view.state.pause, |(_, expected)| expected)
    }

    fn progress(&mut self, progress: PlaybackProgress) -> bool {
        let prompt = self.skip_prompt();
        let known = self.revision.is_some().then_some(&mut self.view);
        if !record_progress(&mut self.progress, known, progress) {
            return false;
        }
        if self.cinema || self.panel == Some(Panel::Intro) || prompt != self.skip_prompt() {
            return true;
        }
        if let Some(playhead) = self
            .playhead
            .borrow()
            .as_ref()
            .filter(|_| self.chrome.is_visible())
        {
            playhead.emit(self.shown_playhead());
        }
        false
    }

    fn shown_playhead(&self) -> Playhead {
        Playhead {
            time: self.scrub.value().unwrap_or(self.view.state.time_pos),
            buffered: self.view.state.demuxer_cache_time,
        }
    }

    fn has_video(&self) -> bool {
        self.view
            .state
            .track_list
            .iter()
            .any(|track| track.track_type == TrackType::Video)
    }

    fn skip_prompt(&self) -> Option<SkipPrompt> {
        let state = &self.view.state;
        (self.has_video()
            && !state.idle_active
            && !self.cinema
            && !self.queue
            && self.panel.is_none()
            && !self.help
            && self.scrub.value().is_none())
        .then(|| {
            active_skip_with_markers(
                state,
                state.time_pos,
                Markers {
                    saved_intro: self.view.intro_range,
                    detected_intro: self.view.detected_intro,
                    credits_start: self.view.credits_start,
                },
            )
        })
        .flatten()
    }

    fn fit(&mut self, ctx: &Context<Self>) {
        let state = &self.view.state;
        let (Some(path), Some(aspect)) = (&state.path, state.recorded_aspect()) else {
            return;
        };
        if self.fullscreen || self.fitting || self.fitted.as_ref() == Some(path) {
            return;
        }
        self.fitted = Some(path.clone());
        self.fitting = true;
        let last = self.window_fit;
        let link = ctx.link().clone();
        spawn_local(async move {
            let fit = fit_window(last, aspect).await.unwrap_or_else(|error| {
                link.send_message(Msg::Notice(format!("Could not fit the window: {error}")));
                None
            });
            link.send_message(Msg::Fit(fit));
        });
    }

    fn wake(&mut self) -> bool {
        self.chrome.wake(now())
    }

    fn window_request(ctx: &Context<Self>, method: &'static str, args: Value) {
        let link = ctx.link().clone();
        spawn_local(async move {
            if let Err(error) = bridge::window::<()>(method, args).await {
                link.send_message(Msg::Notice(format!(
                    "Could not update the player window: {error}"
                )));
            }
        });
    }

    fn window_toggle(ctx: &Context<Self>, pin: bool) {
        let link = ctx.link().clone();
        spawn_local(async move {
            let result = async {
                let method = if pin { "isAlwaysOnTop" } else { "isFullscreen" };
                let value = !bridge::window::<bool>(method, json!([])).await?;
                bridge::window::<()>(
                    if pin {
                        "setAlwaysOnTop"
                    } else {
                        "setFullscreen"
                    },
                    json!([value]),
                )
                .await?;
                Ok::<_, String>(value)
            }
            .await;
            match result {
                Ok(value) => link.send_message(Msg::WindowState(pin, value)),
                Err(error) => link.send_message(Msg::Notice(format!(
                    "Could not update the player window: {error}"
                ))),
            }
        });
    }

    fn set_panel(&mut self, panel: Option<Panel>) {
        let previous = self.panel;
        self.panel = panel;
        self.press = SurfacePress::default();
        self.font_menu = false;
        self.wake();
        self.focus_after_render = Some(
            match panel {
                Some(Panel::Tracks | Panel::Speed | Panel::Video | Panel::Intro) => {
                    "#menu button:not(:disabled)"
                }
                Some(Panel::Appearance) => "#appearance button",
                None if previous == Some(Panel::Speed) => "button[aria-label='Playback speed']",
                None if matches!(previous, Some(Panel::Video | Panel::Intro)) => {
                    "button[aria-label='Video adjustments']"
                }
                None => "button[aria-label='Subtitles and audio']",
            }
            .into(),
        );
    }

    fn appearance_value(&self) -> &SubtitleAppearance {
        self.appearance
            .as_ref()
            .map(|(_, value)| value)
            .unwrap_or(&self.view.preferences.subtitle_appearance)
    }

    fn key(&mut self, ctx: &Context<Self>, event: KeyboardEvent) {
        if event.alt_key() || event.meta_key() || event.default_prevented() {
            return;
        }
        let key = event.key();
        if browser_command(&key, event.ctrl_key()) {
            event.prevent_default();
        }
        if key == "Escape" && event.repeat() {
            event.prevent_default();
            return;
        }
        if self.cinema {
            if key == "Escape" {
                event.prevent_default();
                ctx.link().send_message(Msg::Cinema);
            } else if key == "Tab" {
                self.wake();
            } else if shortcut(&key, event.ctrl_key()).is_some()
                && !([" ", "Enter"].contains(&key.as_str())
                    && within(target_element(&event).as_ref(), "#cinema-toggle"))
            {
                event.prevent_default();
            }
            return;
        }
        if key == "Tab" {
            self.pointer.set(false);
            self.wake();
            return;
        }
        if key == "Escape" {
            if self.font_menu {
                self.font_menu = false;
                self.focus_after_render = Some("#font-trigger".into());
            } else if self.panel.is_some() {
                self.set_panel(None);
            } else if self.help {
                ctx.link().send_message(Msg::Help(false));
            } else if self.queue_playlists {
                self.show_queue_playlists(false);
            } else if self.queue {
                self.toggle_queue();
            } else if self.fullscreen {
                ctx.link().send_message(Msg::Fullscreen);
            }
            event.prevent_default();
            return;
        }
        let target = target_element(&event);
        if within(target.as_ref(), "[role=menu]")
            && ["ArrowDown", "ArrowUp", "Home", "End"].contains(&key.as_str())
        {
            if let Some(menu) = target
                .as_ref()
                .and_then(|t| t.closest("[role=menu]").ok().flatten())
            {
                if let Ok(nodes) = menu.query_selector_all("button:not(:disabled)") {
                    let buttons: Vec<HtmlElement> = (0..nodes.length())
                        .filter_map(|i| nodes.item(i)?.dyn_into().ok())
                        .collect();
                    if !buttons.is_empty() {
                        let active = document().active_element();
                        let index = buttons
                            .iter()
                            .position(|b| active.as_ref() == Some(b.as_ref()))
                            .unwrap_or(0);
                        let next = match key.as_str() {
                            "Home" => 0,
                            "End" => buttons.len() - 1,
                            "ArrowUp" => (index + buttons.len() - 1) % buttons.len(),
                            _ => (index + 1) % buttons.len(),
                        };
                        let _ = buttons[next].focus();
                    }
                }
            }
            event.prevent_default();
            return;
        }
        if self.panel == Some(Panel::Tracks) {
            if let Some(Shortcut::Player(action @ Action::ShiftSubtitles { .. })) =
                shortcut(&key, event.ctrl_key())
            {
                event.prevent_default();
                self.send(ctx, action);
                return;
            }
        }
        let pointer = self.pointer.get();
        if self.help
            || self.panel.is_some()
            || within(
                target.as_ref(),
                "input:not([type=range]), textarea, select, [contenteditable=true], [role=dialog]",
            )
            || (!pointer && within(target.as_ref(), "input[type=range]"))
        {
            return;
        }
        if !pointer && (key == " " || key == "Enter") && within(target.as_ref(), "button") {
            return;
        }
        if let Some(action) = shortcut(&key, event.ctrl_key()) {
            event.prevent_default();
            if event.repeat() && !repeats_while_held(&action) {
                return;
            }
            self.wake();
            match action {
                Shortcut::Player(action) => {
                    self.send(ctx, action);
                }
                Shortcut::Fullscreen => ctx.link().send_message(Msg::Fullscreen),
                Shortcut::Queue => self.toggle_queue(),
                Shortcut::Pin => ctx.link().send_message(Msg::Pin),
                Shortcut::Help => ctx.link().send_message(Msg::Help(true)),
            }
        }
    }

    fn toggle_queue(&mut self) {
        self.queue = !self.queue;
        self.queue_playlists = false;
        self.wake();
        self.focus_after_render = Some(
            if self.queue {
                "#queue-view-toggle"
            } else {
                "button[aria-label='Queue']"
            }
            .into(),
        );
    }

    fn show_queue_playlists(&mut self, show: bool) {
        self.queue_playlists = show;
        self.wake();
        self.focus_after_render = Some("#queue-view-toggle".into());
    }

    fn action(&self, ctx: &Context<Self>, action: Action) -> Callback<MouseEvent> {
        ctx.link().callback(move |_| Msg::Action(action.clone()))
    }

    fn intro_position(&self) -> Option<f64> {
        let state = &self.view.state;
        (!state.idle_active
            && state.video_params.is_some()
            && state.path.is_some()
            && !state.seeking
            && !state.paused_for_cache
            && self.scrub.value().is_none()
            && (0.0..state.duration).contains(&state.time_pos))
        .then_some(state.time_pos)
    }

    fn choose(&self, ctx: &Context<Self>, action: Action) -> Callback<MouseEvent> {
        let link = ctx.link().clone();
        Callback::from(move |_| {
            link.send_message(Msg::Action(action.clone()));
            link.send_message(Msg::ClosePanel);
        })
    }
}

impl Component for App {
    type Message = Msg;
    type Properties = ();

    fn create(ctx: &Context<Self>) -> Self {
        let (actions, mut queue) = unbounded::<(u64, Action)>();
        let link = ctx.link().clone();
        spawn_local(async move {
            let mut pending = None;
            while let Some((mut id, mut action)) = match pending.take() {
                Some(value) => Some(value),
                None => queue.next().await,
            } {
                while let Ok((next_id, next_action)) = queue.try_recv() {
                    if replaces_preview(&action, &next_action) {
                        id = next_id;
                        action = next_action;
                    } else {
                        pending = Some((next_id, next_action));
                        break;
                    }
                }
                let result = bridge::action(&action).await;
                link.send_message(Msg::Completed(id, result));
            }
        });
        let link = ctx.link().clone();
        spawn_local(async move {
            let result = async {
                let connecting: Vec<LocalBoxFuture<_>> = vec![
                    bridge::subscribe("player-state", link.callback(Msg::Snapshot)).boxed_local(),
                    bridge::subscribe("player-progress", link.callback(Msg::Progress))
                        .boxed_local(),
                    bridge::subscribe("player-notice", link.callback(Msg::Notice)).boxed_local(),
                    bridge::subscribe::<Value>(
                        "tauri://drag-enter",
                        link.callback(|_| Msg::Drop(true)),
                    )
                    .boxed_local(),
                    bridge::subscribe::<Value>(
                        "tauri://drag-leave",
                        link.callback(|_| Msg::Drop(false)),
                    )
                    .boxed_local(),
                    bridge::subscribe::<DropPayload>(
                        "tauri://drag-drop",
                        link.callback(|p: DropPayload| {
                            Msg::Files(p.paths, p.position.x, p.position.y)
                        }),
                    )
                    .boxed_local(),
                ];
                let subscriptions = try_join_all(connecting).await?;
                let view = bridge::snapshot().await?;
                Ok::<_, String>((subscriptions, view))
            }
            .await;
            match result {
                Ok((subscriptions, view)) => link.send_message(Msg::Connected(subscriptions, view)),
                Err(error) => link.send_message(Msg::Notice(format!(
                    "Could not connect to the playback engine: {error}"
                ))),
            }
        });
        let mut listeners = vec![];
        let doc = document();
        let link = ctx.link().clone();
        listeners.push(EventListener::new_with_options(
            &doc,
            "keydown",
            EventListenerOptions::enable_prevent_default(),
            move |e| {
                if let Some(e) = e.dyn_ref::<KeyboardEvent>() {
                    link.send_message(Msg::Key(e.clone()));
                }
            },
        ));
        let pointer = Rc::new(Cell::new(false));
        let pointer_down = pointer.clone();
        listeners.push(EventListener::new_with_options(
            &doc,
            "pointerdown",
            EventListenerOptions::run_in_capture_phase(),
            move |_| pointer_down.set(true),
        ));
        for (kind, released) in [("pointerup", true), ("pointercancel", false)] {
            let link = ctx.link().clone();
            listeners.push(EventListener::new_with_options(
                &doc,
                kind,
                EventListenerOptions::run_in_capture_phase(),
                move |e| {
                    link.send_message(Msg::PointerEnd {
                        on_surface: released && within(target_element(e).as_ref(), "#surface"),
                    })
                },
            ));
        }
        let link = ctx.link().clone();
        listeners.push(EventListener::new(&window(), "blur", move |_| {
            link.send_message(Msg::ScrubEnd)
        }));
        let link = ctx.link().clone();
        listeners.push(EventListener::new(&doc, "paste", move |e| {
            if let Some(e) = e.dyn_ref::<ClipboardEvent>() {
                link.send_message(Msg::Paste(e.clone()));
            }
        }));
        let link = ctx.link().clone();
        listeners.push(EventListener::new(&doc, "wheel", move |e| {
            if let Some(e) = e.dyn_ref::<WheelEvent>() {
                link.send_message(Msg::Wheel(e.clone()));
            }
        }));
        listeners.push(EventListener::new_with_options(
            &doc,
            "contextmenu",
            EventListenerOptions::enable_prevent_default(),
            |e| e.prevent_default(),
        ));
        let link = ctx.link().clone();
        let tick = Interval::new(250, move || link.send_message(Msg::Tick));
        Self {
            view: View::default(),
            revision: None,
            progress: None,
            actions,
            queue_action: ctx.link().callback(Msg::Action),
            queue_playlists_action: ctx.link().callback(Msg::QueuePlaylists),
            sequence: 0,
            appearance: None,
            pause: None,
            playhead: PlayheadLink::default(),
            missed_revision: None,
            intro_start: None,
            subscriptions: vec![],
            _listeners: listeners,
            _tick: tick,
            notice_timer: None,
            message: String::new(),
            queue: false,
            queue_playlists: false,
            cinema: false,
            panel: None,
            font_menu: false,
            help: false,
            help_ref: NodeRef::default(),
            focus_after_render: None,
            pointer,
            fullscreen: false,
            pinned: false,
            dropping: false,
            chrome: PointerWake::shown(now()),
            wheel: WheelVolume::default(),
            press: SurfacePress::default(),
            scrub: Scrub::default(),
            fitted: None,
            fitting: false,
            window_fit: None,
            margin: -1.0,
            controls_margin: None,
            resize_observer: {
                let link = ctx.link().clone();
                let callback = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
                    link.send_message(Msg::Resize)
                })
                .into_js_value();
                web_sys::ResizeObserver::new(callback.unchecked_ref()).unwrap()
            },
        }
    }

    fn update(&mut self, ctx: &Context<Self>, message: Msg) -> bool {
        if self.cinema
            && !matches!(
                &message,
                Msg::Snapshot(_)
                    | Msg::Progress(_)
                    | Msg::Connected(_, _)
                    | Msg::Completed(_, _)
                    | Msg::Notice(_)
                    | Msg::ClearNotice
                    | Msg::Tick
                    | Msg::Resize
                    | Msg::Wake
                    | Msg::WindowState(_, _)
                    | Msg::Fit(_)
                    | Msg::Key(_)
                    | Msg::Cinema
            )
        {
            return false;
        }
        match message {
            Msg::Snapshot(view) => {
                if view.queue_omitted && view.queue_revision != self.view.queue_revision {
                    if self.revision.is_some() {
                        Self::request_snapshot(ctx);
                    } else {
                        self.missed_revision = Some(view.revision);
                    }
                    return false;
                }
                return self.apply(ctx, view);
            }
            Msg::Progress(progress) => return self.progress(progress),
            Msg::Connected(subscriptions, view) => {
                self.subscriptions = subscriptions;
                if self
                    .missed_revision
                    .is_some_and(|missed| missed > view.revision)
                {
                    Self::request_snapshot(ctx);
                }
                return self.apply(ctx, view);
            }
            Msg::Notice(message) => {
                self.message = message;
                let link = ctx.link().clone();
                self.notice_timer = Some(Timeout::new(1800, move || {
                    link.send_message(Msg::ClearNotice)
                }));
            }
            Msg::ClearNotice => self.message.clear(),
            Msg::Action(action) => {
                self.send(ctx, action);
            }
            Msg::Completed(id, result) => {
                let mut render = match result {
                    Ok(view) => self.apply(ctx, view),
                    Err(error) => {
                        ctx.link().send_message(Msg::Notice(error));
                        false
                    }
                };
                if self.pause.is_some_and(|(pressed, _)| pressed == id) {
                    self.pause = None;
                    render = true;
                }
                if self
                    .appearance
                    .as_ref()
                    .is_some_and(|(draft_id, _)| *draft_id == id)
                {
                    self.appearance = None;
                    render = true;
                }
                render |= self.scrub.completed(id);
                return render;
            }
            Msg::Key(event) => {
                self.key(ctx, event);
                if self.focus_after_render.is_some() {
                    self.pointer.set(false);
                }
            }
            Msg::Paste(event) => {
                if !within(
                    target_element(&event).as_ref(),
                    "input, textarea, [contenteditable=true]",
                ) {
                    let paths = event
                        .clipboard_data()
                        .and_then(|d| d.get_data("text").ok())
                        .map(|text| pasted_paths(&text))
                        .unwrap_or_default();
                    if !paths.is_empty() {
                        self.send(
                            ctx,
                            Action::OpenPaths {
                                paths,
                                append: false,
                            },
                        );
                    }
                }
            }
            Msg::Wheel(event) => {
                if !within(
                    target_element(&event).as_ref(),
                    "[role=menu], #queue, [role=dialog]",
                ) {
                    if let Some(action) = self.wheel.scroll(event.delta_y()) {
                        self.send(ctx, action);
                    }
                }
                return false;
            }
            Msg::Wake => return self.wake(),
            Msg::Tick => {
                let busy = if self.cinema {
                    "#cinema-toggle:hover"
                } else if self.pointer.get() {
                    "[data-player-chrome]:hover, [data-player-chrome] input:not([type=range]):focus"
                } else {
                    "[data-player-chrome]:hover, [data-player-chrome]:not(#center-play):focus-within, #center-play :focus-visible"
                };
                if self.chrome.is_visible()
                    && !self.paused()
                    && !self.view.state.idle_active
                    && !self.help
                    && self.panel.is_none()
                    && self.scrub.value().is_none()
                    && now() - self.chrome.last_wake() >= 2200.0
                    && document().query_selector(busy).ok().flatten().is_none()
                {
                    self.chrome.hide();
                } else {
                    return false;
                }
            }
            Msg::Drop(value) => self.dropping = value,
            Msg::Resize => {
                let margin = controls_margin();
                let changed = self.controls_margin != margin;
                self.controls_margin = margin;
                return changed;
            }
            Msg::Files(paths, x, y) => {
                self.dropping = false;
                let append = self.queue
                    && self.chrome.is_visible()
                    && document().get_element_by_id("queue").is_some_and(|e| {
                        let scale = window().device_pixel_ratio();
                        let rect = e.get_bounding_client_rect();
                        (rect.left()..rect.right()).contains(&(x / scale))
                            && (rect.top()..rect.bottom()).contains(&(y / scale))
                    });
                self.send(ctx, Action::OpenPaths { paths, append });
            }
            Msg::Cinema => {
                self.cinema = !self.cinema;
                self.queue = false;
                self.queue_playlists = false;
                self.set_panel(None);
                self.scrub = Scrub::default();
                self.dropping = false;
                self.focus_after_render = Some("#cinema-toggle".into());
            }
            Msg::Queue => self.toggle_queue(),
            Msg::QueuePlaylists(show) => {
                self.show_queue_playlists(show);
                if show {
                    self.send(ctx, Action::RefreshPlaylists);
                }
            }
            Msg::Panel(panel) => self.set_panel(if self.panel == Some(panel) {
                None
            } else {
                Some(panel)
            }),
            Msg::ClosePanel => self.set_panel(None),
            Msg::MarkIntroStart => {
                let Some(time) = self.intro_position() else {
                    return false;
                };
                self.intro_start = Some(time);
                self.set_panel(None);
                ctx.link().send_message(Msg::Notice(format!(
                    "Intro start marked at {}",
                    clock(time)
                )));
            }
            Msg::FontMenu => {
                self.font_menu = !self.font_menu;
                self.focus_after_render = Some(
                    if self.font_menu {
                        "#font-menu button"
                    } else {
                        "#font-trigger"
                    }
                    .into(),
                );
            }
            Msg::Help(value) => {
                self.help = value;
                self.wake();
                if !value {
                    if let Some(dialog) = self.help_ref.cast::<HtmlDialogElement>() {
                        dialog.close();
                    }
                }
            }
            Msg::Fullscreen => Self::window_toggle(ctx, false),
            Msg::Pin => Self::window_toggle(ctx, true),
            Msg::Window(method) => Self::window_request(ctx, method, json!([])),
            Msg::WindowState(pin, value) => {
                if pin {
                    self.pinned = value;
                    ctx.link().send_message(Msg::Notice(
                        if value { "Pinned on top" } else { "Unpinned" }.into(),
                    ));
                } else {
                    self.fullscreen = value;
                }
                self.wake();
            }
            Msg::Fit(fit) => {
                self.window_fit = fit.or(self.window_fit);
                self.fitting = false;
                self.fit(ctx);
                return false;
            }
            Msg::Scrub(value, exact) => {
                if self.view.state.duration > 0.0 {
                    let id = self.send(
                        ctx,
                        Action::Seek {
                            fraction: value / self.view.state.duration,
                            exact,
                        },
                    );
                    self.scrub.seek(value, exact.then_some(id));
                }
            }
            Msg::ScrubEnd => {
                if let Some(value) = self.scrub.uncommitted() {
                    ctx.link().send_message(Msg::Scrub(value, true));
                }
                return false;
            }
            Msg::PointerEnd { on_surface } => {
                if !on_surface {
                    self.press = SurfacePress::default();
                }
                if self.scrub.uncommitted().is_some() {
                    let link = ctx.link().clone();
                    Timeout::new(0, move || link.send_message(Msg::ScrubEnd)).forget();
                }
                return false;
            }
            Msg::SurfaceDown(event) => {
                if event.button() == 0 && self.panel.is_none() {
                    self.press = SurfacePress::at(event.client_x(), event.client_y());
                }
            }
            Msg::SurfaceMove(event) => {
                let held = event.buttons() & 1 != 0;
                let position = (event.client_x(), event.client_y());
                if self.press.drags(position, held, self.fullscreen) {
                    Self::window_request(ctx, "startDragging", json!([]));
                }
                return false;
            }
            Msg::SurfaceClick => {
                if self.press.click() && self.paused() {
                    self.send(ctx, Action::TogglePause);
                }
            }
        }
        true
    }

    fn destroy(&mut self, _: &Context<Self>) {
        self.resize_observer.disconnect();
    }

    fn rendered(&mut self, ctx: &Context<Self>, first: bool) {
        if first {
            for id in ["app", "controls"] {
                self.resize_observer
                    .observe(&document().get_element_by_id(id).unwrap());
            }
        }
        if self.help {
            if let Some(dialog) = self.help_ref.cast::<HtmlDialogElement>() {
                if !dialog.open() {
                    let _ = dialog.show_modal();
                }
            }
        }
        if let Some(selector) = self.focus_after_render.take() {
            if let Some(element) = document()
                .query_selector(&selector)
                .ok()
                .flatten()
                .and_then(|e| e.dyn_into::<HtmlElement>().ok())
            {
                let _ = element.focus();
            }
        }
        let subtitles = self
            .view
            .state
            .track_list
            .iter()
            .any(|t| t.track_type == TrackType::Sub && t.selected == Some(true));
        let margin = if self.chrome.is_visible() && !self.cinema && subtitles {
            let Some(margin) = self.controls_margin else {
                return;
            };
            margin
        } else {
            36.0
        };
        if self.margin != margin {
            self.margin = margin;
            self.send(ctx, Action::SetSubtitleMargin { value: margin });
        }
    }

    fn view(&self, ctx: &Context<Self>) -> Html {
        let state = &self.view.state;
        let paused = self.paused();
        let has_video = self.has_video();
        let clean_title = display_title(&state.media_title);
        let playback_title = (has_video && !state.idle_active && !clean_title.is_empty())
            .then_some(clean_title.as_str());
        let dismiss = ctx.link().batch_callback(|event: PointerEvent| {
            (!within(
                target_element(&event).as_ref(),
                "#menu, #appearance, [data-menu-trigger]",
            ))
            .then_some(Msg::ClosePanel)
        });
        let toggle_center = ctx.link().callback(|event: MouseEvent| {
            if event.detail() != 0 {
                if let Some(button) = target_element(&event)
                    .and_then(|target| target.closest("button").ok().flatten())
                    .and_then(|button| button.dyn_into::<HtmlElement>().ok())
                {
                    let _ = button.blur();
                }
            }
            Msg::Action(Action::TogglePause)
        });
        let skip_prompt = self.skip_prompt();
        let skip_action = skip_prompt.map(|prompt| {
            let duration = state.duration;
            ctx.link().callback(move |event: MouseEvent| {
                if event.detail() != 0 {
                    if let Some(button) = target_element(&event)
                        .and_then(|target| target.closest("button").ok().flatten())
                        .and_then(|button| button.dyn_into::<HtmlElement>().ok())
                    {
                        let _ = button.blur();
                    }
                }
                match prompt.target {
                    SkipTarget::Seek(position) => Msg::Action(Action::Seek {
                        fraction: ((position + 0.05) / duration).clamp(0.0, 1.0),
                        exact: true,
                    }),
                    SkipTarget::NextEpisode => Msg::Action(Action::Next),
                }
            })
        });
        html! {
            <div id="app" data-chrome={if self.chrome.is_visible() { "shown" } else { "hidden" }} data-fullscreen={self.fullscreen.to_string()} data-cinema={self.cinema.then_some("")}
                onpointermove={ctx.link().callback(|_| Msg::Wake)} onpointerdown={if self.panel.is_some() { dismiss } else { ctx.link().callback(|_| Msg::Wake) }}>
                <div id="surface" onpointerdown={ctx.link().callback(Msg::SurfaceDown)} onpointermove={ctx.link().callback(Msg::SurfaceMove)}
                    onclick={ctx.link().callback(|_| Msg::SurfaceClick)}
                    ondblclick={ctx.link().callback(|_| Msg::Fullscreen)}/>
                if state.idle_active {
                    <section id="empty">
                        if self.revision.is_some() {
                        <img src="logo.svg" alt="" draggable="false"/>
                        <h1>{"Drop a file to play"}</h1>
                        <p class="muted">{"Video, audio, a folder, or paste a link"}</p>
                        <button class="primary" disabled={self.cinema} onclick={self.action(ctx, Action::OpenFiles { append: false, subtitles: false })}>{"Open file "}<kbd>{"Ctrl O"}</kbd></button>
                        <button class="muted" disabled={self.cinema} onclick={ctx.link().callback(|_| Msg::Help(true))}>{"Press "}<kbd>{"?"}</kbd>{" for shortcuts"}</button>
                        }
                    </section>
                } else if !has_video {
                    <section id="audio"><Icon name="music"/><p>{&clean_title}</p></section>
                } else if !state.vo_configured {
                    <div id="video-pending"/>
                }
                if !self.cinema {
                    <div id="playback-scrim" data-player-chrome=""/>
                }
                if (has_video || paused)
                    && !state.idle_active
                    && !self.cinema
                    && !state.seeking
                    && !state.paused_for_cache
                {
                    <div id="center-play" data-player-chrome="">
                        <IconButton class="play" label={if paused { "Play" } else { "Pause" }} icon={if paused { "play" } else { "pause" }} onclick={toggle_center}/>
                    </div>
                }
                if state.seeking || state.paused_for_cache { <div id="spinner" role="status" aria-label="Buffering"><span/></div> }
                <div id="osd" class="glass" role="status" aria-live="polite">{&self.message}</div>
                if self.dropping { <div id="drop">{"Drop to play"}</div> }
                <header id="topbar" data-player-chrome="" data-tauri-drag-region="">
                    if state.idle_active {
                        <span data-tauri-drag-region="">{"Reel"}</span>
                    }
                    <div class="window-buttons">
                        <IconButton label="Minimize" icon="minus" disabled={self.cinema} onclick={ctx.link().callback(|_| Msg::Window("minimize"))}/>
                        <IconButton label="Maximize" icon="square" disabled={self.cinema} onclick={ctx.link().callback(|_| Msg::Window("toggleMaximize"))}/>
                        <IconButton label="Close" icon="x" disabled={self.cinema} onclick={ctx.link().callback(|_| Msg::Window("close"))}/>
                    </div>
                </header>
                if self.queue {
                    <QueuePanel entries={state.playlist.clone()} saved_names={self.view.saved_playlists.clone()} repeat={repeat_label(&state.loop_file, &state.loop_playlist)}
                        show_playlists={self.queue_playlists} on_show_playlists={self.queue_playlists_action.clone()} on_action={self.queue_action.clone()}/>
                }
                if let (Some(prompt), Some(onclick)) = (skip_prompt, skip_action) {
                    <button id="skip-segment" class="glass" type="button" {onclick}>
                        <span>{prompt.label}</span>
                        <Icon name="next"/>
                    </button>
                }
                {self.controls_view(ctx, playback_title)}
                if let Some(panel) = self.panel {
                    if panel == Panel::Appearance { {self.appearance_view(ctx)} } else { {self.menu_view(ctx, panel)} }
                }
                {self.help_view(ctx)}
            </div>
        }
    }
}

#[derive(PartialEq, Properties)]
struct QueueProps {
    entries: Arc<[QueueEntry]>,
    saved_names: Arc<[String]>,
    repeat: &'static str,
    show_playlists: bool,
    on_show_playlists: Callback<bool>,
    on_action: Callback<Action>,
}

#[function_component(QueuePanel)]
fn queue_panel(props: &QueueProps) -> Html {
    let name_input = use_node_ref();
    let move_focus = use_mut_ref(|| None::<(i64, usize)>);
    {
        let move_focus = move_focus.clone();
        use_effect_with(
            (props.entries.clone(), props.show_playlists),
            move |(entries, show_playlists)| {
                let mut pending = move_focus.borrow_mut();
                if *show_playlists {
                    pending.take();
                    return;
                }
                let Some((id, previous_index)) = *pending else {
                    return;
                };
                if entries
                    .get(previous_index)
                    .is_some_and(|entry| entry.id == id)
                {
                    return;
                }
                pending.take();
                let row = format!("#queue li[data-queue-id='{id}']");
                let focus_lost = document().active_element().is_some_and(|element| {
                    element.tag_name() == "BODY"
                        || (element.has_attribute("disabled") && within(Some(&element), &row))
                });
                if focus_lost {
                    if let Some(title) = document()
                        .query_selector(&format!("{row} .queue-title"))
                        .ok()
                        .flatten()
                        .and_then(|element| element.dyn_into::<HtmlElement>().ok())
                    {
                        let _ = title.focus();
                    }
                }
            },
        );
    }
    let current = props
        .entries
        .iter()
        .position(|entry| entry.current == Some(true));
    let list = use_node_ref();
    let scroll = use_state_eq(|| QueueScroll::at(current.unwrap_or_default(), 0));
    {
        let list = list.clone();
        let scroll = scroll.clone();
        use_effect_with(props.show_playlists, move |show_playlists| {
            let list = list.cast::<Element>().filter(|_| !show_playlists);
            let Some(list) = list else {
                return;
            };
            if let Some(current) = current {
                let hidden =
                    (current + 1) as f64 * row_height(&list) - f64::from(list.client_height());
                if hidden > 0.0 {
                    list.set_scroll_top(hidden.ceil() as i32);
                }
            }
            show_rows(&list, &scroll);
        });
    }
    {
        let list = list.clone();
        let scroll = scroll.clone();
        use_effect_with(props.show_playlists, move |_| {
            let watched = list.cast::<Element>().map(|list| {
                let measured = list.clone();
                let resized = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
                    show_rows(&measured, &scroll)
                });
                let observer =
                    web_sys::ResizeObserver::new(resized.as_ref().unchecked_ref()).unwrap();
                observer.observe(&list);
                (observer, resized)
            });
            move || {
                if let Some((observer, _resized)) = watched {
                    observer.disconnect();
                }
            }
        });
    }
    let onscroll = {
        let list = list.clone();
        let scroll = scroll.clone();
        Callback::from(move |_: Event| {
            if let Some(list) = list.cast::<Element>() {
                show_rows(&list, &scroll);
            }
        })
    };
    let total = props.entries.len();
    let rows = scroll.rendered(total);
    let spacing = (rows.len() < total).then(|| {
        format!(
            "padding-top:calc({} * var(--queue-row));padding-bottom:calc({} * var(--queue-row))",
            rows.start,
            total - rows.end
        )
    });
    let show_playlists = props.show_playlists;
    let toggle = props.on_show_playlists.reform(move |_| !show_playlists);
    let save = {
        let name_input = name_input.clone();
        let on_action = props.on_action.clone();
        Callback::from(move |event: SubmitEvent| {
            event.prevent_default();
            if let Some(input) = name_input.cast::<HtmlInputElement>() {
                on_action.emit(Action::SavePlaylist {
                    name: input.value(),
                });
            }
        })
    };
    html! {
        <aside id="queue" class="glass deep" data-player-chrome="" aria-label="Queue">
        if show_playlists {
            <header><h2>{"Playlists"}</h2><button id="queue-view-toggle" class="secondary" onclick={toggle}>{"Back to queue"}</button></header>
            <div key="playlists" class="queue-scroll">
                <form class="playlist-form" onsubmit={save}>
                    <input ref={name_input} aria-label="Playlist name" placeholder="Playlist name" maxlength="80" required=true disabled={props.entries.is_empty()}/>
                    <button type="submit" class="secondary" disabled={props.entries.is_empty()}>{"Save queue"}</button>
                </form>
                <ol>{for props.saved_names.iter().map(|name| {
                    let open = {
                        let name = name.clone();
                        let on_show_playlists = props.on_show_playlists.clone();
                        let on_action = props.on_action.clone();
                        Callback::from(move |_| {
                            on_action.emit(Action::OpenPlaylist { name: name.clone() });
                            on_show_playlists.emit(false);
                        })
                    };
                    let export = Action::ExportPlaylist { name: Some(name.clone()) };
                    let remove = Action::RemovePlaylist { name: name.clone() };
                    html! {
                        <li key={name.clone()}>
                            <button class="queue-title" title={format!("Open {name}")} onclick={open}>{name}</button>
                            <button class="secondary" aria-label={format!("Export {name}")} onclick={props.on_action.reform(move |_| export.clone())}>{"Export"}</button>
                            <IconButton label={format!("Remove playlist {name}")} icon="x" onclick={props.on_action.reform(move |_| remove.clone())}/>
                        </li>
                    }
                })}</ol>
                if props.saved_names.is_empty() { <p class="muted">{"No saved playlists"}</p> }
            </div>
        } else {
            <header><h2>{"Queue"}</h2>
                <button id="queue-view-toggle" class="secondary" onclick={toggle}>{"Playlists"}</button>
                <button class="secondary" aria-label="Export queue" disabled={props.entries.is_empty()} onclick={props.on_action.reform(|_| Action::ExportPlaylist { name: None })}>{"Export"}</button>
                <button class="secondary" onclick={props.on_action.reform(|_| Action::CycleRepeat)}>{props.repeat}</button>
                <button class="secondary" onclick={props.on_action.reform(|_| Action::OpenFiles { append: true, subtitles: false })}>{"Add"}</button>
            </header>
            <div key="queue" class="queue-scroll" tabindex="-1" ref={list} {onscroll}><ol style={spacing}>{for rows.map(|index| {
                let entry = &props.entries[index];
                html! {
                    <QueueRow key={entry.id} entry={entry.clone()} {index} {total}
                        previous={index.checked_sub(1).map(|index| props.entries[index].id)}
                        after_next={props.entries.get(index + 2).map(|entry| entry.id)}
                        move_focus={move_focus.clone()} on_action={props.on_action.clone()}/>
                }
            })}</ol>
            if props.entries.is_empty() { <p class="muted">{"Drop files here to queue them"}</p> }
            </div>
        }
        </aside>
    }
}

fn row_height(list: &Element) -> f64 {
    list.query_selector("li")
        .ok()
        .flatten()
        .map(|row| row.get_bounding_client_rect().height())
        .filter(|height| *height > 0.0)
        .unwrap_or(32.0)
}

fn show_rows(list: &Element, scroll: &UseStateHandle<QueueScroll>) {
    let next = queue_scroll(list);
    if focused_row(list).is_some_and(|(index, total)| !next.rendered(total).contains(&index)) {
        if let Some(list) = list.dyn_ref::<HtmlElement>() {
            let _ = list.focus();
        }
    }
    scroll.set(next);
}

fn focused_row(list: &Element) -> Option<(usize, usize)> {
    let row = document().active_element()?.closest("li").ok()??;
    let number = |name| row.get_attribute(name)?.parse::<usize>().ok();
    let position = number("aria-posinset").filter(|_| list.contains(Some(&row)))?;
    Some((position.checked_sub(1)?, number("aria-setsize")?))
}

fn queue_scroll(list: &Element) -> QueueScroll {
    let height = row_height(list);
    QueueScroll::at(
        (f64::from(list.scroll_top()) / height) as usize,
        (f64::from(list.client_height()) / height).ceil() as usize,
    )
}

#[derive(Properties, PartialEq)]
struct QueueRowProps {
    entry: QueueEntry,
    index: usize,
    total: usize,
    previous: Option<i64>,
    after_next: Option<i64>,
    move_focus: Rc<RefCell<Option<(i64, usize)>>>,
    on_action: Callback<Action>,
}

#[function_component(QueueRow)]
fn queue_row(props: &QueueRowProps) -> Html {
    let QueueRowProps {
        entry,
        index,
        total,
        on_action,
        ..
    } = props;
    let (id, index) = (entry.id, *index);
    let title = display_title(
        entry
            .title
            .as_deref()
            .filter(|title| !title.is_empty())
            .unwrap_or(&file_name(&entry.filename)),
    );
    let move_entry = |before| {
        let move_focus = props.move_focus.clone();
        let on_action = on_action.clone();
        Callback::from(move |event: MouseEvent| {
            *move_focus.borrow_mut() = (event.detail() == 0).then_some((id, index));
            on_action.emit(Action::MoveQueue { id, before });
        })
    };
    html! {
        <li data-queue-id={id.to_string()} aria-posinset={(index + 1).to_string()} aria-setsize={total.to_string()} aria-current={entry.current.filter(|v| *v).map(|_| "true")}>
            <button class="queue-title" title={queue_tooltip(&title, &entry.filename)} onclick={on_action.reform(move |_| Action::SelectQueue { id })}>{&title}</button>
            <IconButton label={format!("Move {title} up")} icon="up" disabled={index == 0} onclick={move_entry(props.previous)}/>
            <IconButton label={format!("Move {title} down")} icon="down" disabled={index + 1 == *total} onclick={move_entry(props.after_next)}/>
            <IconButton label={format!("Remove {title} from queue")} icon="x" onclick={on_action.reform(move |_| Action::RemoveQueue { id })}/>
        </li>
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Playhead {
    time: f64,
    buffered: f64,
}

type PlayheadLink = Rc<RefCell<Option<Callback<Playhead>>>>;

#[derive(Properties, PartialEq)]
struct SeekRowProps {
    playhead: Playhead,
    link: PlayheadLink,
    duration: f64,
    chapters: Vec<Chapter>,
    remaining: bool,
    cinema: bool,
    oninput: Callback<f64>,
    oncommit: Callback<f64>,
    onremaining: Callback<MouseEvent>,
}

struct SeekRow {
    playhead: Playhead,
}

impl Component for SeekRow {
    type Message = Playhead;
    type Properties = SeekRowProps;

    fn create(ctx: &Context<Self>) -> Self {
        let props = ctx.props();
        *props.link.borrow_mut() = Some(ctx.link().callback(|playhead| playhead));
        Self {
            playhead: props.playhead,
        }
    }

    fn update(&mut self, _: &Context<Self>, playhead: Playhead) -> bool {
        let moved = self.playhead != playhead;
        self.playhead = playhead;
        moved
    }

    fn changed(&mut self, ctx: &Context<Self>, _: &SeekRowProps) -> bool {
        self.playhead = ctx.props().playhead;
        true
    }

    fn view(&self, ctx: &Context<Self>) -> Html {
        let SeekRowProps {
            duration,
            chapters,
            remaining,
            cinema,
            oninput,
            oncommit,
            onremaining,
            ..
        } = ctx.props();
        let Playhead { time, buffered } = self.playhead;
        html! {
            <>
                if !cinema {
                    <SeekTimeline {time} duration={*duration} {buffered} chapters={chapters.clone()} oninput={oninput.clone()} oncommit={oncommit.clone()}/>
                }
                <span class="time">{clock(time)}</span>
                <button class="time" aria-label="Toggle remaining time" onclick={onremaining.clone()}>
                    {if *remaining { format!("-{}", clock(duration - time)) } else { clock(*duration) }}
                </button>
            </>
        }
    }
}

#[derive(Properties, PartialEq)]
struct SeekTimelineProps {
    time: f64,
    duration: f64,
    buffered: f64,
    chapters: Vec<Chapter>,
    oninput: Callback<f64>,
    oncommit: Callback<f64>,
}

#[function_component(SeekTimeline)]
fn seek_timeline(props: &SeekTimelineProps) -> Html {
    let duration = props.duration;
    let rail = use_node_ref();
    let hover = use_state_eq(|| None::<f64>);
    let move_pointer = {
        let rail = rail.clone();
        let hover = hover.clone();
        Callback::from(move |event: PointerEvent| {
            if let Some(rail) = rail.cast::<Element>() {
                let rect = rail.get_bounding_client_rect();
                if rect.width() > 0.0 {
                    hover.set(Some(
                        ((f64::from(event.client_x()) - rect.left()) / rect.width())
                            .clamp(0.0, 1.0),
                    ));
                }
            }
        })
    };
    let leave = {
        let hover = hover.clone();
        Callback::from(move |_: PointerEvent| hover.set(None))
    };
    let preview = hover.filter(|_| duration > 0.0).map(|fraction| {
        let seconds = fraction * duration;
        let chapter = props
            .chapters
            .iter()
            .rev()
            .find(|chapter| chapter.time <= seconds)
            .and_then(|chapter| chapter.title.as_deref());
        (seconds, chapter)
    });
    let position = format!("--seek-position:{}%", hover.unwrap_or_default() * 100.0);
    let time_label = preview.map(|(seconds, _)| clock(seconds));
    let chapter_title = preview.and_then(|(_, title)| title);
    let buffered = if duration > 0.0 {
        (props.buffered / duration * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    html! {
        <div id="seek-area" ref={rail} onpointermove={move_pointer} onpointerleave={leave}>
            <div class="buffer" role="progressbar" aria-label="Buffered" aria-valuemin="0" aria-valuemax="100"
                aria-valuenow={buffered.to_string()} style={format!("width:{buffered}%")}/>
            <Slider label="Seek" value={props.time.min(duration.max(1.0))} max={duration.max(1.0)} step={0.1} disabled={duration <= 0.0}
                text={format!("{} of {}", clock(props.time), clock(duration))}
                oninput={props.oninput.clone()} oncommit={props.oncommit.clone()}/>
            if duration > 0.0 {
                <div class="chapters" aria-hidden="true">{for props.chapters.iter().filter(|c| c.time > 0.0).map(|c| html! { <i style={format!("left:{}%", c.time / duration * 100.0)}/> })}</div>
            }
            <div class="seek-tooltip" hidden={preview.is_none()} aria-hidden="true" style={position}>
                <div class="seek-tooltip-content">
                    {time_label}
                    if let Some(title) = chapter_title { <span class="muted">{title}</span> }
                </div>
            </div>
        </div>
    }
}

impl App {
    fn controls_view(&self, ctx: &Context<Self>, playback_title: Option<&str>) -> Html {
        let state = &self.view.state;
        let time = self.shown_playhead().time;
        let duration = state.duration;
        let last = state
            .playlist
            .last()
            .is_some_and(|entry| entry.current == Some(true));
        html! {
            <section id="controls" data-player-chrome="" aria-label="Playback controls">
                if let Some(title) = playback_title {
                    <h1 id="playback-title" dir="auto">{title}</h1>
                }
                <fieldset class="seek-row" disabled={self.cinema}>
                    <SeekRow playhead={self.shown_playhead()} link={self.playhead.clone()} {duration} chapters={state.chapter_list.clone()}
                        remaining={self.view.preferences.remaining} cinema={self.cinema}
                        oninput={ctx.link().callback(|value| Msg::Scrub(value, false))} oncommit={ctx.link().callback(|value| Msg::Scrub(value, true))}
                        onremaining={self.action(ctx, Action::ToggleRemaining)}/>
                </fieldset>
                <div class="control-row">
                    <fieldset class="volume-controls control-group" disabled={self.cinema}>
                        <IconButton label={if state.mute { "Unmute" } else { "Mute" }} icon={if state.mute || state.volume == 0.0 { "mute" } else { "volume" }} onclick={self.action(ctx, Action::ToggleMute)}/>
                        <Slider label="Volume" value={if state.mute { 0.0 } else { state.volume.min(100.0) }} max={100.0} oninput={ctx.link().callback(|value| Msg::Action(Action::SetVolume { value }))}/>
                    </fieldset>
                    <fieldset class="transport-controls" disabled={self.cinema}>
                        <IconButton class="wide-only" label="Previous" icon="previous" onclick={self.action(ctx, Action::Previous)}/>
                        <IconButton class="skip" label="Back 10 seconds" icon="back" onclick={self.action(ctx, Action::SeekBy { delta: -10.0 })}/>
                        <IconButton class="play" label={if self.paused() || state.idle_active { "Play" } else { "Pause" }} icon={if self.paused() || state.idle_active { "play" } else { "pause" }} disabled={state.idle_active} onclick={self.action(ctx, Action::TogglePause)}/>
                        <IconButton class="skip" label="Forward 10 seconds" icon="forward" onclick={self.action(ctx, Action::SeekBy { delta: 10.0 })}/>
                        <IconButton class="wide-only" label="Next" icon="next" disabled={last && !reel_model::repeats(&state.loop_playlist)} onclick={self.action(ctx, Action::Next)}/>
                    </fieldset>
                    <div class="right-controls control-group">
                        <fieldset class="viewing-options" disabled={self.cinema}>
                            <button class="icon-button" data-menu-trigger="" aria-label="Subtitles and audio" title="Subtitles and audio" aria-expanded={(self.panel == Some(Panel::Tracks) || self.panel == Some(Panel::Appearance)).to_string()}
                                onclick={ctx.link().callback(|_| Msg::Panel(Panel::Tracks))}><Icon name="captions"/></button>
                            <button class="speed" data-menu-trigger="" aria-label="Playback speed" title="Playback speed" aria-expanded={(self.panel == Some(Panel::Speed)).to_string()} onclick={ctx.link().callback(|_| Msg::Panel(Panel::Speed))}>{format!("{}×", state.speed)}</button>
                            <button class="icon-button" data-menu-trigger="" aria-label="Video adjustments" title="Video adjustments" aria-expanded={matches!(self.panel, Some(Panel::Video | Panel::Intro)).to_string()} disabled={state.video_params.is_none()}
                                onclick={ctx.link().callback(|_| Msg::Panel(Panel::Video))}><Icon name="video-adjustments"/></button>
                            <IconButton label="Queue" icon="queue" expanded={self.queue} onclick={ctx.link().callback(|_| Msg::Queue)}/>
                            <IconButton label={if self.fullscreen { "Exit full screen" } else { "Full screen" }} icon={if self.fullscreen { "shrink" } else { "expand" }} onclick={ctx.link().callback(|_| Msg::Fullscreen)}/>
                        </fieldset>
                        <button id="cinema-toggle" class="icon-button" type="button"
                            aria-label={if self.cinema { "Unlock cinema mode" } else { "Cinema mode" }}
                            aria-pressed={self.cinema.to_string()}
                            title={if self.cinema { "Unlock cinema mode (Esc)" } else { "Cinema mode: lock controls" }}
                            onclick={ctx.link().callback(|_| Msg::Cinema)}>
                            <Icon name={if self.cinema { "lock" } else { "unlock" }}/>
                        </button>
                    </div>
                </div>
                if self.cinema {
                    <div id="cinema-progress" aria-hidden="true">
                        <span class="time">{clock(time)}</span>
                        <div class="cinema-rail" style={format!("--fill:{}%", if duration > 0.0 { (time / duration * 100.0).clamp(0.0, 100.0) } else { 0.0 })}/>
                        <span class="time">{format!("-{}", clock(duration - time))}</span>
                    </div>
                }
            </section>
        }
    }

    fn menu_view(&self, ctx: &Context<Self>, panel: Panel) -> Html {
        let state = &self.view.state;
        let label = match panel {
            Panel::Speed => "Playback speed",
            Panel::Video => "Video adjustments",
            Panel::Intro => "Intro timing",
            _ => "Subtitles and audio",
        };
        html! {
            <div id="menu" class={classes!("menu", "glass", (panel == Panel::Video).then_some("video-menu"))} role="menu" aria-label={label} data-player-chrome="">
                if panel == Panel::Speed {
                    {for [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0].iter().map(|&value| html! {
                        <button role="menuitemradio" aria-checked={(state.speed == value).to_string()} onclick={self.choose(ctx, Action::SetSpeed { value })}>
                            {if value == 1.0 { "Normal".into() } else { format!("{value}×") }}
                        </button>
                    })}
                } else if panel == Panel::Video {
                    <div class="adjustment-row" role="group" aria-label="Video scaling">
                        <span class="video-label">{"Scaling"}</span>
                        {for [(false, "Fit"), (true, "Fill")].map(|(fill, label)| html! {
                            <button role="menuitemradio" aria-checked={((state.panscan > 0.0) == fill).to_string()}
                                onclick={self.action(ctx, Action::SetFill { fill })}>{label}</button>
                        })}
                    </div>
                    <div class="adjustment-row aspect-options" role="group" aria-label="Aspect ratio">
                        <span class="video-label">{"Aspect ratio"}</span>
                        {for [
                            (AspectRatio::Original, "Original"), (AspectRatio::Square, "1:1"),
                            (AspectRatio::Standard, "4:3"), (AspectRatio::Widescreen, "16:9"),
                            (AspectRatio::Ultrawide, "21:9"),
                        ].map(|(ratio, label)| {
                            let actual = state.video_aspect_override.as_f64().filter(|value| *value > 0.0);
                            let selected = match (actual, ratio.ratio()) {
                                (Some(actual), Some(expected)) => (actual - expected).abs() < 0.001,
                                (None, None) => true,
                                _ => false,
                            };
                            html! {
                                <button role="menuitemradio" aria-checked={selected.to_string()}
                                    onclick={self.action(ctx, Action::SetAspectRatio { ratio })}>{label}</button>
                            }
                        })}
                    </div>
                    <div class="adjustment-row" role="group" aria-label="Rotation">
                        <span class="video-label">{"Rotation"}</span>
                        <span class="adjustment-value">{format!("{}°", state.video_rotate)}</span>
                        <button role="menuitem" onclick={self.action(ctx, Action::RotateVideo { reset: false })}>{"Rotate 90°"}</button>
                        <button role="menuitem" aria-label="Reset rotation" onclick={self.action(ctx, Action::RotateVideo { reset: true })}>{"Reset"}</button>
                    </div>
                    <button role="menuitem" onclick={ctx.link().callback(|_| Msg::Panel(Panel::Intro))}>{"Intro timing…"}</button>
                } else if panel == Panel::Intro {
                    {self.intro_controls(ctx)}
                } else {
                    {self.delay_controls(ctx, DelayTrack::Subtitle, "Subtitle delay", state.sub_delay)}
                    {self.delay_controls(ctx, DelayTrack::Audio, "Audio delay", state.audio_delay)}
                    <hr/>
                    <h3>{"Subtitles"}</h3>
                    <button role="menuitemradio" aria-checked={(!state.track_list.iter().any(|t| t.track_type == TrackType::Sub && t.selected == Some(true))).to_string()}
                        onclick={self.choose(ctx, Action::SelectTrack { track_type: TrackType::Sub, id: None })}>{"Off"}</button>
                    {for state.track_list.iter().filter(|t| t.track_type == TrackType::Sub).map(|t| html! {
                        <button role="menuitemradio" aria-checked={t.selected.unwrap_or(false).to_string()} onclick={self.choose(ctx, Action::SelectTrack { track_type: TrackType::Sub, id: Some(t.id) })}>{track_name(t)}</button>
                    })}
                    <button role="menuitem" onclick={self.choose(ctx, Action::OpenFiles { append: false, subtitles: true })}>{"Add subtitle file…"}</button>
                    <button role="menuitem" onclick={ctx.link().callback(|_| Msg::Panel(Panel::Appearance))}>{"Appearance…"}</button>
                    if state.track_list.iter().filter(|t| t.track_type == TrackType::Audio).count() > 1 {
                        <hr/><h3>{"Audio"}</h3>
                        {for state.track_list.iter().filter(|t| t.track_type == TrackType::Audio).map(|t| html! {
                            <button role="menuitemradio" aria-checked={t.selected.unwrap_or(false).to_string()} onclick={self.choose(ctx, Action::SelectTrack { track_type: TrackType::Audio, id: Some(t.id) })}>{track_name(t)}</button>
                        })}
                    }
                }
            </div>
        }
    }

    fn intro_controls(&self, ctx: &Context<Self>) -> Html {
        let state = &self.view.state;
        let Some(path) = state.path.as_ref().filter(|_| !state.idle_active) else {
            return html! { <h3>{"Open a video to set intro timing"}</h3> };
        };
        let position = self.intro_position();
        let saved = self.view.intro_range;
        let detected = self.view.detected_intro.filter(|_| saved.is_none());
        let start = self
            .intro_start
            .or_else(|| saved.or(detected).map(|range| range.start));
        let chapter = position.and_then(|time| intro_from_current_chapter(state, time));
        let marked = start
            .zip(position)
            .map(|(start, end)| IntroRange { start, end })
            .filter(|range| range.valid_for(state.duration));
        let save = |range| {
            self.choose(
                ctx,
                Action::SaveIntro {
                    path: path.clone(),
                    range,
                },
            )
        };
        let heading = if let Some(start) = self.intro_start {
            format!("Intro start marked at {}", clock(start))
        } else if let Some(range) = saved {
            format!("Saved intro {}–{}", clock(range.start), clock(range.end))
        } else if let Some(range) = detected {
            format!("Detected intro {}–{}", clock(range.start), clock(range.end))
        } else {
            "Intro timing".into()
        };
        html! {
            <>
                <h3>{heading}</h3>
                if let Some(note) = no_intro_note(&self.view) {
                    <p id="intro-note" role="status">{note}</p>
                }
                if let Some(range) = chapter {
                    <button role="menuitem" onclick={save(range)}>
                        {format!("Use current chapter ({}–{})", clock(range.start), clock(range.end))}
                    </button>
                }
                <button role="menuitem" disabled={position.is_none()} onclick={ctx.link().callback(|_| Msg::MarkIntroStart)}>
                    {"Mark intro start"}
                </button>
                <button role="menuitem" disabled={marked.is_none()} onclick={marked.map(save)}>
                    {"Mark intro end"}
                </button>
                if saved.is_some() || detected.is_some() {
                    <button role="menuitem" onclick={self.choose(ctx, Action::ClearIntro { path: path.clone() })}>
                        {if saved.is_some() { "Clear saved intro" } else { "Ignore detected intro" }}
                    </button>
                }
            </>
        }
    }

    fn delay_controls(
        &self,
        ctx: &Context<Self>,
        track: DelayTrack,
        label: &'static str,
        delay: f64,
    ) -> Html {
        html! {
            <div class="adjustment-row" role="group" aria-label={label}>
                <span>{label}</span>
                <output class="adjustment-value" aria-label={label}>{format!("{delay:+.3}s")}</output>
                {for [
                    (Adjustment::Decrease, "−", format!("Decrease {label} by 100 ms")),
                    (Adjustment::Increase, "+", format!("Increase {label} by 100 ms")),
                    (Adjustment::Reset, "Reset", format!("Reset {label}")),
                ].map(|(adjustment, text, action_label)| html! {
                    <button role="menuitem" aria-label={action_label.clone()} title={action_label}
                        onclick={self.action(ctx, Action::AdjustDelay { track, adjustment })}>{text}</button>
                })}
            </div>
        }
    }

    fn appearance_view(&self, ctx: &Context<Self>) -> Html {
        let value = self.appearance_value();
        html! {
            <section id="appearance" class="glass menu" data-slot="popover-content" role="dialog" aria-labelledby="subtitle-appearance-title" aria-describedby="subtitle-appearance-description" data-player-chrome="">
                <header><h2 id="subtitle-appearance-title">{"Subtitle appearance"}</h2>
                    <IconButton label="Close subtitle appearance" icon="x" onclick={ctx.link().callback(|_| Msg::ClosePanel)}/>
                </header>
                <div class="appearance-fields">
                    <div class="field font-field"><span id="subtitle-font-label" class="muted">{"Font"}</span>
                        <button id="font-trigger" class="secondary" aria-labelledby="subtitle-font-label subtitle-font-value" aria-haspopup="menu" aria-expanded={self.font_menu.to_string()} onclick={ctx.link().callback(|_| Msg::FontMenu)}><span id="subtitle-font-value">{&value.font}</span></button>
                        if self.font_menu {
                            <div id="font-menu" class="glass menu" role="menu" aria-label="Subtitle font">
                                {for SubtitleAppearance::FONTS.into_iter().map(|font| {
                                    let mut next = value.clone(); next.font = font.into();
                                    let link = ctx.link().clone();
                                    html! { <button role="menuitemradio" aria-checked={(value.font == font).to_string()} onclick={Callback::from(move |_| {
                                        link.send_message(Msg::Action(Action::SetSubtitleAppearance { value: next.clone() })); link.send_message(Msg::FontMenu);
                                    })}>{font}</button> }
                                })}
                            </div>
                        }
                    </div>
                    {for [("size", "Size", "Text size", value.size, 18.0, 72.0, 1.0),
                        ("outline", "Outline", "Outline thickness", value.outline_size, 0.0, 6.0, 0.5),
                        ("position", "Position", "Vertical position", value.position, 0.0, 100.0, 1.0)]
                        .iter().map(|&(key, label, accessible, current, min, max, step)| {
                            let value = value.clone();
                            let oninput = ctx.link().callback(move |number| {
                                let mut next = value.clone();
                                match key { "size" => next.size = number, "outline" => next.outline_size = number, _ => next.position = number }
                                Msg::Action(Action::SetSubtitleAppearance { value: next })
                            });
                            html! { <div class="field numeric"><span class="muted">{label}</span>
                                <Slider label={accessible} value={current} {min} {max} {step} {oninput} text={if key == "outline" && current == 0.0 { "Soft shadow, no outline".into() } else { format!("{current} {}", if key == "position" { "percent, 100 is bottom" } else { "scaled pixels" }) }}/>
                                <output class="muted">{format!("{current}{}", if key == "position" { "%" } else { "" })}</output>
                            </div> }
                        })}
                    {for [(false, "Text color", "Text"), (true, "Outline color", "Border")].iter().map(|&(outline, label, short)| html! {
                        <div class="field" role="group" aria-label={label}><span class="muted">{short}</span><div class="swatches">
                            {for [("White", "#FFFFFF"), ("Yellow", "#FFE066"), ("Green", "#A3E635"), ("Black", "#000000")].iter().map(|&(name, color)| {
                                let mut next = value.clone();
                                if outline { next.outline_color = color.into(); } else { next.color = color.into(); }
                                html! { <button class="swatch" aria-label={format!("{label}: {name}")} title={name}
                                    aria-pressed={(if outline { &value.outline_color } else { &value.color } == color).to_string()}
                                    onclick={self.action(ctx, Action::SetSubtitleAppearance { value: next })}><span style={format!("background:{color}")}/></button> }
                            })}
                        </div></div>
                    })}
                </div>
                <footer><p id="subtitle-appearance-description" class="muted" title="Applies to text subtitles. Styled ASS and image subtitles may retain their original appearance.">{"Saved automatically"}</p>
                    <button aria-label="Reset to defaults" class="muted" onclick={self.action(ctx, Action::SetSubtitleAppearance { value: SubtitleAppearance::default() })}>{"Reset"}</button>
                </footer>
            </section>
        }
    }

    fn help_view(&self, ctx: &Context<Self>) -> Html {
        let shortcuts = [
            ("Play or pause", "Space / K"),
            ("Seek 5 seconds", "← / →"),
            ("Seek 10 seconds", "J / L"),
            ("Jump to 0–90%", "0–9"),
            ("Step one frame", ", / ."),
            ("Volume", "↓ / ↑"),
            ("Mute", "M"),
            ("Speed", "[ / ]"),
            ("Previous or next", "P / N"),
            ("Cycle subtitles", "C"),
            ("Cycle audio track", "A"),
            ("Subtitle delay", "Z / X"),
            ("Full screen", "F / F11"),
            ("Queue", "Q"),
            ("Screenshot", "S"),
            ("Keep on top", "T"),
            ("Open file", "Ctrl+O"),
            ("Shortcuts", "?"),
        ];
        html! {
            <dialog id="help" class="glass" ref={self.help_ref.clone()} aria-labelledby="help-title" aria-describedby="help-description"
                onclose={ctx.link().callback(|_| Msg::Help(false))}>
                <header><h2 id="help-title">{"Keyboard shortcuts"}</h2><IconButton label="Close shortcuts" icon="x" disabled={self.cinema} onclick={ctx.link().callback(|_| Msg::Help(false))}/></header>
                <p id="help-description" class="muted">{"Control playback from your keyboard."}</p>
                <dl>{for shortcuts.iter().map(|(label, keys)| html! { <div><dt class="muted">{label}</dt><dd><kbd>{keys}</kbd></dd></div> })}</dl>
            </dialog>
        }
    }
}
