//! The General page (`07` P8): the language, "Start with Windows" and
//! Appearance ([`super::general_look`]), Updates
//! ([`super::general_updates`]), Backup ([`super::general_backup`]), "What
//! VANTA changed" with its Reset (`03` F4.4, [`super::changed`]), Optional
//! components ([`super::general_parts`]), Diagnostics
//! ([`super::general_diagnostics`]) and About ([`super::general_about`]).
//! Each under a title as Overview's group is.

use std::rc::Rc;

use super::options::Index;
use super::pages;
use super::settings::{Content, Making, Spot};

/// The options of the pages made so far, for the settings window.
pub fn content() -> Content {
    Rc::new(|b, frames: &Making, index: &mut Index<Spot>| {
        let page = pages::general();
        let Some(frame) = frames.get(page) else {
            return Ok(());
        };
        super::general_look::build(b, frame, page, index)?;
        super::general_updates::build(b, frame, page, index)?;
        super::general_backup::build(b, frame, page, index)?;
        super::changed::build(b, frame, page, index)?;
        super::general_parts::build(b, frame, page, index)?;
        super::general_diagnostics::build(b, frame, page, index)?;
        super::general_about::build(b, frame, page, index)
    })
}
