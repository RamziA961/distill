//! Everything that is drawn with egui: the editor's panels, the dialogs, the menus and the notices,
//! as well as the keys. This may use any other part of the app, but only `main` uses this. The
//! object, the commands and the exports therefore also work without a window.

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
