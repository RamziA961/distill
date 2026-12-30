//! Tests showing the mesh that an object was made from in place of the result.

use super::*;
use crate::view::{source_view::SourceView, triangles::ShowEdges};

/// Whether each source mesh in the app is drawn. There should be one at most.
fn sources(app: &mut TestApp) -> Vec<bool> {
    let world = app.app.world_mut();
    let mut sources = world.query_filtered::<&InheritedVisibility, With<SourceView>>();
    sources.iter(world).map(|shown| shown.get()).collect()
}

#[test]
fn the_mesh_that_an_object_was_made_from_can_be_shown() {
    let mut app = TestApp::new(Some(First::File(cow())));
    assert_eq!(sources(&mut app), [false]);
    app.enter(Icon::SourceMesh);
    assert_eq!(sources(&mut app), [true]);
    assert!(!app.shows(Icon::Section.glyph()));
    assert!(app.app.world().resource::<ShowEdges>().0);
    app.click(Icon::Wireframe.glyph());
    assert!(!app.app.world().resource::<ShowEdges>().0);
    app.enter(Icon::Field);
    assert_eq!(sources(&mut app), [false]);

    // The mesh goes away together with its object.
    app.press(egui::Key::N, CTRL);
    assert_eq!(app.title(), "untitled — distill");
    assert!(sources(&mut app).is_empty());
    let drawn = app.drawn();
    let button = drawn.get_by_label(Icon::SourceMesh.glyph());
    assert!(button.0.is_disabled());
}
