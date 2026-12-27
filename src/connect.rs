//! The page that explains how to connect an agent, with text to copy that names this program. It
//! is for any MCP client. The website does not have it, because agents cannot reach that.

use std::path::Path;

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};

use crate::{dialog, keymap::Action, settings::Stored};

/// The width of the page without its margins, in logical pixels.
const WIDTH: f32 = 480.0;

pub struct ConnectPlugin;

impl Plugin for ConnectPlugin {
    fn build(&self, app: &mut App) {
        // Found now, because the program may be replaced by a newer one while this runs.
        let program = std::env::current_exe().unwrap_or_else(|_| "distill".into());
        app.insert_resource(Page {
            setup: Setup::of(&program),
            shown: None,
            turned_off: false,
        })
        .add_systems(Update, open)
        .add_systems(EguiPrimaryContextPass, draw);
    }
}

#[derive(Resource)]
struct Page {
    setup: Setup,
    /// What was last copied since the page opened, while it is open.
    shown: Option<Option<Copied>>,
    /// Whether agents were turned off in the settings when the page opened.
    turned_off: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Copied {
    Request,
    Settings,
}

/// The texts to copy.
struct Setup {
    /// What to ask an agent, which can then add distill by itself.
    request: String,
    /// What to add to the settings of a client, in the form that most clients read.
    settings: String,
}

impl Setup {
    fn of(program: &Path) -> Self {
        // As JSON writes it, with quotes and with the backslashes of Windows escaped.
        let quoted = serde_json::Value::from(program.to_string_lossy()).to_string();
        Self {
            request: format!(
                "Add an MCP server named \"distill\" to your settings, for all projects. It runs \
                 the program \"{}\" with the argument \"mcp\".",
                program.display()
            ),
            settings: format!(
                r#"{{
  "mcpServers": {{
    "distill": {{
      "command": {quoted},
      "args": ["mcp"]
    }}
  }}
}}"#
            ),
        }
    }
}

fn open(mut actions: MessageReader<Action>, mut page: ResMut<Page>, settings: Option<Res<Stored>>) {
    if actions.read().any(|action| *action == Action::ConnectAgent) {
        page.shown = Some(None);
        page.turned_off = settings.is_some_and(|settings| !settings.agents());
    }
}

fn draw(mut contexts: EguiContexts, mut page: ResMut<Page>) -> Result {
    let Some(mut copied) = page.shown else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?;
    let (closed, left) = dialog::modal(ctx, "connect an agent", dialog::MARGIN + 4, |ui, _| {
        contents(ui, &page, &mut copied)
    });
    page.shown = (!closed && !left).then_some(copied);
    Ok(())
}

/// Draws the page, and returns whether it was closed.
fn contents(ui: &mut egui::Ui, page: &Page, copied: &mut Option<Copied>) -> bool {
    ui.set_width(WIDTH);
    ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
    ui.label(egui::RichText::new("Connect an agent").size(15.0).strong());
    dialog::quiet(
        ui,
        "An agent can model in distill and look at the result, in this window or in one that it \
         opens. This works with any agent on this computer that can use MCP servers, and has to \
         be set up only once.",
    );
    if page.turned_off {
        let text = "Agents are turned off in the settings, so none can use distill now.";
        ui.colored_label(dialog::FAILED, text);
    }
    ui.add_space(6.0);
    ui.strong("Ask your agent to set it up");
    to_copy(ui, &page.setup.request, Copied::Request, copied);
    ui.add_space(6.0);
    ui.strong("Or add it to the agent's settings yourself");
    to_copy(ui, &page.setup.settings, Copied::Settings, copied);
    dialog::quiet(
        ui,
        "Some agents write their settings in another form, but all need this command and \
         argument. Restart the agent afterwards.",
    );
    let row = egui::Layout::right_to_left(egui::Align::Center);
    ui.with_layout(row, |ui| dialog::main_button(ui, "Done"))
        .inner
}

/// Shows `text`, which is `what`, with a button that copies it and then says so.
fn to_copy(ui: &mut egui::Ui, text: &str, what: Copied, copied: &mut Option<Copied>) {
    egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .corner_radius(dialog::ROUNDING)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(egui::RichText::new(text).monospace()).wrap());
        });
    let (label, name) = match (what, *copied == Some(what)) {
        (_, true) => ("Copied", "Copied"),
        (Copied::Request, false) => ("Copy", "Copy the request"),
        (Copied::Settings, false) => ("Copy", "Copy the settings"),
    };
    let button = ui.button(label);
    // Both buttons say "Copy", which is not enough for a screen reader.
    button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
    if button.clicked() {
        ui.ctx().copy_text(text.to_string());
        *copied = Some(what);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_are_json_that_runs_this_program() {
        for program in ["/opt/my apps/distill", r"C:\Program Files\distill.exe"] {
            let setup = Setup::of(Path::new(program));
            let settings: serde_json::Value = serde_json::from_str(&setup.settings).unwrap();
            let server = &settings["mcpServers"]["distill"];
            assert_eq!(server["command"], program);
            assert_eq!(server["args"], serde_json::json!(["mcp"]));
            assert!(setup.request.contains(program), "{}", setup.request);
        }
    }
}
