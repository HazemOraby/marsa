//! Pure logic: no Windows code, so all of it can be unit-tested on any OS.
#![forbid(unsafe_code)]
pub mod cards;
pub mod command;
pub mod cursor;
pub mod expose;
pub mod glass;
pub mod icon;
pub mod layout;
pub mod magnify;
pub mod search;
pub mod spring;
pub mod style;
pub mod zones;
