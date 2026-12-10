//! AutoForum Search — moteur de recherche local pour forums d'électronique et de réparation automobile.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod bregex;
mod config;
mod dates;
mod db;
mod extract;
mod glossary;
mod ingest;
mod langdetect;
mod collect;
mod search;
mod stem;
mod textnorm;
mod translate;
#[cfg(test)]
mod difftest;

fn main() {
    println!("AutoForum Search");
}
