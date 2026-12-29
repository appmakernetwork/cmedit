//! Deterministic editing and terminal layout. IO is handled by the application.
pub mod app;
pub mod browser;
pub mod buffer;
mod calendar;
pub mod caps;
mod characters;
pub mod config;
pub mod control;
pub mod csv;
pub mod definition;
pub mod dialog;
pub mod document;
pub mod editor;
mod encoding;
pub mod file;
pub mod file_ops;
pub mod folder;
pub mod formats;
pub mod icons;
pub mod input;
pub mod jobs;
pub mod link;
pub mod lint;
pub mod menu;
pub mod pager;
pub mod persistence;
pub mod picker;
pub mod picture;
pub mod platform;
pub mod prose;
pub mod regex;
pub mod render;
pub mod search;
pub mod search_panel;
pub mod settings;
pub mod syntax;
pub mod terminal;
pub mod transfer;
pub mod vector;
pub mod vt;
pub mod width;
pub mod workspace;

#[cfg(test)]
#[path = "../tests/original/mod.rs"]
mod original;
