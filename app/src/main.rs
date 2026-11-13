//! NoteRift — a native Windows 11 rich-text notepad.
//!
//! One process, one DirectComposition surface. No HTML, no XAML, no child
//! controls: every pixel in this program is drawn with Direct2D/DirectWrite.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod chrome;
mod fluent_paths;
mod editor;
mod gfx;
mod icons;
mod popups;
mod uia;
mod ui;
mod win;

fn main() {
    win::run();
}
