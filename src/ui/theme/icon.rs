//! The app's icons. All of them are from Phosphor, so they have the same size and weight.

use bevy::prelude::*;
use bevy_egui::{EguiContext, egui};
use egui_phosphor::regular;

use crate::ui::theme;

/// What an icon stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, strum::EnumIter)]
pub enum Icon {
    /// The model shaded as a solid.
    Shaded,
    /// How many samples the preview takes for each pixel.
    StepCount,
    ThinWalls,
    /// An x-ray view of the model's inside.
    Sign,
    Section,
    /// Cut away the other side of the section.
    Flip,
    Ruler,
    /// How thick a wall is.
    Thickness,
    Camera,
    CameraLight,
    /// The distance field that the steps made.
    Field,
    /// The mesh that the object was made from.
    SourceMesh,
    /// The mesh that an export would write.
    ExportedMesh,
    /// The solid that an export could write.
    Solid,
    /// The edges of a mesh's triangles.
    Wireframe,
    /// What is wrong with a mesh.
    Problems,
    /// The grid that the model stands on.
    Floor,
    Help,
    /// Shows advice while the pointer is over it.
    Hint,
    /// Connect an agent.
    Agent,
    Settings,
    Preview,
    /// The one before, and the next one.
    Previous,
    Next,
    MoveUp,
    MoveDown,
    Remove,
    /// Something went wrong.
    Failed,
    Undo,
    Redo,
    History,
    /// A mesh for 3D printing.
    StlMesh,
    /// A mesh for modelling.
    ObjMesh,
    /// A mesh for games and the web.
    GltfMesh,
    /// The model as a stack of layers.
    Slices,
    /// Something was done.
    Done,
    /// The pipeline's panel.
    Pipeline,
    /// The script editor, and a step that runs a script.
    Script,
    /// The library functions that scripts can use.
    Functions,
    /// A step that is built into the app.
    BuiltIn,
    /// A module of the object, which its scripts can use.
    Module,
    /// Move the script editor to a separate window.
    PopOut,
    /// Move back into the app's window.
    PutBack,
    /// The ways to begin.
    OpenFile,
    NewObject,
    ImportMesh,
    Examples,
}

impl Icon {
    /// The icon's character in the icon font, for use within text.
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Shaded => regular::SPHERE,
            Self::StepCount => regular::FIRE,
            Self::ThinWalls => regular::WALL,
            Self::Sign => regular::BONE,
            Self::Section => regular::SCISSORS,
            Self::Flip => regular::FLIP_HORIZONTAL,
            Self::Ruler => regular::RULER,
            Self::Thickness => regular::ARROWS_IN_LINE_HORIZONTAL,
            Self::Camera => regular::VIDEO_CAMERA,
            Self::CameraLight => regular::FLASHLIGHT,
            Self::Field => regular::WAVES,
            Self::SourceMesh => regular::POLYGON,
            Self::ExportedMesh => regular::TRIANGLE,
            Self::Solid => regular::NUT,
            Self::Wireframe => regular::GLOBE,
            Self::Problems => regular::BUG,
            Self::Floor => regular::GRID_FOUR,
            Self::Help => regular::QUESTION,
            Self::Hint => regular::INFO,
            Self::Agent => regular::ROBOT,
            Self::Settings => regular::GEAR,
            Self::Preview => regular::EYE,
            Self::Previous => regular::CARET_LEFT,
            Self::Next => regular::CARET_RIGHT,
            Self::MoveUp => regular::ARROW_UP,
            Self::MoveDown => regular::ARROW_DOWN,
            Self::Remove => regular::TRASH,
            Self::Failed => regular::WARNING,
            Self::Undo => regular::ARROW_U_UP_LEFT,
            Self::Redo => regular::ARROW_U_UP_RIGHT,
            Self::History => regular::CLOCK_COUNTER_CLOCKWISE,
            Self::StlMesh => regular::CUBE,
            Self::ObjMesh => regular::CUBE_TRANSPARENT,
            Self::GltfMesh => regular::GAME_CONTROLLER,
            Self::Slices => regular::STACK,
            Self::Done => regular::CHECK_CIRCLE,
            Self::Pipeline => regular::SIDEBAR_SIMPLE,
            Self::Script => regular::CODE,
            Self::Functions => regular::BOOK_OPEN,
            Self::BuiltIn => regular::PACKAGE,
            Self::Module => regular::PUZZLE_PIECE,
            Self::PopOut => regular::ARROW_SQUARE_OUT,
            Self::PutBack => regular::ARROW_SQUARE_IN,
            Self::OpenFile => regular::FOLDER_OPEN,
            Self::NewObject => regular::FILE_PLUS,
            Self::ImportMesh => regular::DOWNLOAD_SIMPLE,
            Self::Examples => regular::SHAPES,
        }
    }

    /// The icon at the size for the toolbar.
    pub fn large(self) -> egui::RichText {
        egui::RichText::new(self.glyph()).size(theme::ICON_SIZE)
    }
}

/// egui's own fonts, with the icon font added to them.
fn fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    fonts
}

/// Gives each window in which egui draws the icon font and the app's look. This takes
/// effect in egui's next frame.
pub fn style_windows(mut contexts: Query<&mut EguiContext, Added<EguiContext>>) {
    for mut context in &mut contexts {
        let context = context.get_mut();
        context.set_fonts(fonts());
        theme::apply(context);
    }
}

#[cfg(test)]
mod tests {
    use strum::IntoEnumIterator;

    use super::*;

    /// Every icon exists in the fonts, and no two controls look the same.
    #[test]
    fn every_icon_can_be_drawn_and_is_its_own() {
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts());
        let mut output = ctx.run_ui(default(), |ui| {
            for icon in Icon::iter() {
                let font = egui::TextStyle::Body.resolve(ui.style());
                let drawn = ui.fonts_mut(|fonts| fonts.has_glyphs(&font, icon.glyph()));
                assert!(drawn, "{icon:?} is in no font");
            }
        });
        // Nothing draws the frame, so its font textures are never uploaded.
        output.textures_delta.clear();
        let glyphs: std::collections::HashSet<_> = Icon::iter().map(Icon::glyph).collect();
        assert_eq!(glyphs.len(), Icon::iter().count());
    }
}
