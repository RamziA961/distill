//! Tests the app as it runs in its window, but with neither a window nor a GPU. The tests press
//! its buttons and keys, and read its text. Nothing is drawn and no steps run, except in `gpu`.

mod connect;
mod export;
mod files;
#[cfg(feature = "gpu-tests")]
mod gpu;
mod modules;
mod notices;
mod panels;
mod recovery;
mod settings;
mod source_mesh;
mod start;
mod steps;
mod text_fields;

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use bevy::{
    ecs::schedule::SingleThreadedExecutor,
    log::LogPlugin,
    prelude::*,
    render::{
        RenderPlugin,
        settings::{RenderCreation, WgpuSettings},
    },
    window::{PrimaryWindow, WindowCloseRequested},
    winit::WinitPlugin,
};
use bevy_egui::{
    EguiContext, EguiFullOutput, EguiPostUpdateSet, PrimaryEguiContext, egui, input::EguiInputEvent,
};
use egui::accesskit::{Rect, Role};
use kittest::{AccessKitNode, NodeT, Queryable, State};

use crate::ui::{
    editor::{MODULE, SCRIPT},
    object_window::First,
    theme::Icon,
};

/// The app, running for a test.
struct TestApp {
    app: App,
    /// The entity through which the editor draws.
    context: Entity,
    /// Whether the app has asked to close.
    quit: bool,
}

/// The Ctrl key, as shortcuts use it.
const CTRL: egui::Modifiers = egui::Modifiers {
    ctrl: true,
    command: true,
    ..egui::Modifiers::NONE
};

/// What the editor last drew, as egui describes it to screen readers.
#[derive(Resource, Default)]
struct Drawn(Option<State>);

/// Something that was drawn, which can be found by its name.
#[derive(Clone)]
struct Node<'a>(AccessKitNode<'a>);

impl std::fmt::Debug for Node<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        kittest::debug_fmt_node(self, f)
    }
}

impl<'a> NodeT<'a> for Node<'a> {
    fn accesskit_node(&self) -> AccessKitNode<'a> {
        self.0
    }

    fn new_related(&self, node: AccessKitNode<'a>) -> Self {
        Self(node)
    }
}

fn cow() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/objects/cow.distill")
}

/// A new empty folder for one test.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("distill-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Rendering without a GPU, which draws nothing.
fn no_gpu() -> RenderPlugin {
    RenderPlugin {
        render_creation: RenderCreation::Automatic(Box::new(WgpuSettings {
            backends: None,
            ..default()
        })),
        ..default()
    }
}

const ADD: &str = "+ Add";

/// Adds a step with a script to write.
fn add_step(app: &mut TestApp) {
    app.click(ADD);
    app.click(SCRIPT);
}

/// The app with a new object to which a step has been added, and which has never been saved.
fn edited() -> TestApp {
    let mut app = TestApp::new(Some(First::Blank { size: 2.0 }));
    add_step(&mut app);
    assert!(app.title().contains(" * "), "{}", app.title());
    app
}

/// Runs `command` for the user, as a button does.
fn run(app: &mut TestApp, command: distill_protocol::Command) {
    crate::command::run(app.app.world_mut(), command).unwrap();
    app.settle();
}

/// The position of the number field that shows `value`.
fn number_field(app: &TestApp, value: f64) -> Option<egui::Pos2> {
    let drawn = app.drawn();
    let mut fields = drawn.query_all_by_role(Role::SpinButton);
    let field = fields.find(|field| field.0.numeric_value() == Some(value))?;
    let place = field.0.bounding_box()?;
    Some(egui::pos2(
        ((place.x0 + place.x1) / 2.0) as f32,
        ((place.y0 + place.y1) / 2.0) as f32,
    ))
}

impl TestApp {
    /// The app, started with `first`, or with nothing open.
    fn new(first: Option<First>) -> Self {
        Self::rendering(first, no_gpu())
    }

    /// The same as [`Self::new`], but draws with `render`.
    fn rendering(first: Option<First>, render: RenderPlugin) -> Self {
        Self::start(Self::build(first, render))
    }

    /// The app before it starts, so that a test can add to it.
    fn build(first: Option<First>, render: RenderPlugin) -> App {
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
                .set(render)
                .set(crate::window_plugin())
                .disable::<WinitPlugin>()
                // Every test would set the same global logger.
                .disable::<LogPlugin>(),
        )
        .add_plugins(crate::editing(first))
        .init_resource::<Drawn>()
        .add_systems(
            PostUpdate,
            keep_drawn
                .after(EguiPostUpdateSet::EndPass)
                .before(EguiPostUpdateSet::ProcessOutput),
        );
        app
    }

    /// Starts `app`, and runs it until it has drawn.
    fn start(mut app: App) -> Self {
        app.finish();
        app.cleanup();
        // Run the systems on this thread, because `files::scripted` keeps the answers of a test
        // for its thread.
        for (_, schedule) in app.world_mut().resource_mut::<Schedules>().iter_mut() {
            schedule.set_executor(SingleThreadedExecutor::new());
        }
        let mut test = Self {
            app,
            context: Entity::PLACEHOLDER,
            quit: false,
        };
        test.frame();
        let world = test.app.world_mut();
        let mut contexts =
            world.query_filtered::<(Entity, &mut EguiContext), With<PrimaryEguiContext>>();
        let (context, mut egui) = contexts.single_mut(world).unwrap();
        let egui = egui.get_mut();
        egui.enable_accesskit();
        // A click is a press and a release in separate frames. On a slow machine a frame can take
        // so long that egui would take the click for a long press.
        egui.options_mut(|options| options.input_options.max_click_duration = f64::INFINITY);
        test.context = context;
        test.settle();
        test
    }

    fn frame(&mut self) {
        self.app.update();
        self.quit |= self.app.should_exit().is_some();
    }

    /// Runs enough frames for an action to become visible.
    fn settle(&mut self) {
        for _ in 0..4 {
            self.frame();
        }
    }

    /// Runs the app until `done` returns true, for work that happens in the background. The time
    /// limit is only there for a test that would never end, because a busy machine may be slow.
    fn run_until(&mut self, done: impl Fn(&mut Self) -> bool) {
        let started = Instant::now();
        while !done(self) {
            assert!(
                started.elapsed() < Duration::from_secs(180),
                "{:#?}",
                self.drawn()
            );
            self.frame();
        }
    }

    /// Everything that is drawn.
    fn drawn(&self) -> Node<'_> {
        let drawn = self.app.world().resource::<Drawn>();
        Node(drawn.0.as_ref().expect("the editor has drawn").root())
    }

    /// Whether something with the text `label` is drawn.
    fn shows(&self, label: &str) -> bool {
        self.drawn().query_all_by_label(label).next().is_some()
    }

    /// The title of the app's window.
    fn title(&mut self) -> String {
        let world = self.app.world_mut();
        let mut windows = world.query_filtered::<&Window, With<PrimaryWindow>>();
        windows.single(world).unwrap().title.clone()
    }

    /// Clicks the item with the text `label`. There must be exactly one, and it must not be
    /// greyed out.
    fn click(&mut self, label: &str) {
        let drawn = self.drawn();
        let node = drawn.get_by_label(label).0;
        assert!(!node.is_disabled(), "{label} is greyed out");
        let place = node.bounding_box().expect("it is on the screen");
        self.click_in(place);
    }

    /// Chooses the mode of the 3D view whose button has this `icon`.
    fn enter(&mut self, icon: Icon) {
        self.click(icon.glyph());
        // The toolbar has other tools now, and takes a few frames to find its place.
        self.settle();
    }

    /// The places of the lists that show `shown`, from the top.
    fn lists_of(&self, shown: &str) -> Vec<Rect> {
        let drawn = self.drawn();
        let lists = drawn.query_all_by_role(Role::ComboBox);
        let lists = lists.filter(|list| list.0.value().as_deref() == Some(shown));
        let mut places: Vec<_> = lists.filter_map(|list| list.0.bounding_box()).collect();
        places.sort_by(|a, b| a.y0.total_cmp(&b.y0));
        places
    }

    /// The text in the script editor.
    fn script(&self) -> String {
        let drawn = self.drawn();
        let script = drawn.get_by_role(Role::MultilineTextInput);
        script.0.value().unwrap_or_default()
    }

    /// Clicks in the script editor and types `text`.
    fn type_in_script(&mut self, text: &str) {
        let drawn = self.drawn();
        let script = drawn.get_by_role(Role::MultilineTextInput);
        let place = script.0.bounding_box().expect("it is on the screen");
        self.click_in(place);
        self.send(egui::Event::Text(text.to_string()));
    }

    /// Clicks in the middle of `place`.
    fn click_in(&mut self, place: Rect) {
        self.click_with(egui::PointerButton::Primary, place);
    }

    /// Clicks in the middle of `place` with `button`.
    fn click_with(&mut self, button: egui::PointerButton, place: Rect) {
        let at = egui::pos2(
            ((place.x0 + place.x1) / 2.0) as f32,
            ((place.y0 + place.y1) / 2.0) as f32,
        );
        self.send(egui::Event::PointerMoved(at));
        for pressed in [true, false] {
            self.send(egui::Event::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers: default(),
            });
        }
        self.settle();
    }

    /// Closes the app's window, as the button in its title bar does.
    fn close_window(&mut self) {
        let world = self.app.world_mut();
        let mut windows = world.query_filtered::<Entity, With<PrimaryWindow>>();
        let window = windows.single(world).unwrap();
        world.write_message(WindowCloseRequested { window });
        self.settle();
    }

    /// Presses `key` with `modifiers`.
    fn press(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
        for pressed in [true, false] {
            self.send(egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            });
        }
        self.settle();
    }

    /// Sends `event` in a frame of its own.
    fn send(&mut self, event: egui::Event) {
        let context = self.context;
        self.app
            .world_mut()
            .write_message(EguiInputEvent { context, event });
        self.frame();
    }
}

fn keep_drawn(mut drawn: ResMut<Drawn>, outputs: Query<&EguiFullOutput, With<PrimaryEguiContext>>) {
    for output in &outputs {
        let update =
            (output.as_ref()).and_then(|output| output.platform_output.accesskit_update.clone());
        if let Some(update) = update {
            match &mut drawn.0 {
                Some(state) => state.update(update),
                none => *none = Some(State::new(update)),
            }
        }
    }
}
