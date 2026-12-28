//! Everything that is drawn over the 3D view with egui: the editor's panels, the dialogs, the
//! notices, and the keys.

pub mod clipboard;
#[cfg(not(target_family = "wasm"))]
pub mod connect;
pub mod dialog;
pub mod editor;
pub mod export_panel;
pub mod keymap;
pub mod length_field;
pub mod notice;
pub mod object_window;
pub mod restore_menu;
#[cfg(not(target_family = "wasm"))]
pub mod settings;
pub mod start;
pub mod theme;
pub mod warning_list;
