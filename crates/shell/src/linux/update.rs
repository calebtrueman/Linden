//! New versions come with those of the system, through its package manager. So there is nothing to look for here,
//! and nothing that would replace itself.
use crate::jobs::{Link, Msg};
use smooth_core::i18n::tr;
use smooth_core::release::Release;
use std::path::PathBuf;

/// What came of looking for a new version.
#[allow(dead_code)]
pub enum Answer {
    Newest(Release),
    /// There is no release, or none this program could use.
    Nothing,
    Silence,
}

/// What is remembered between two runs.
pub fn memory_file() -> PathBuf {
    crate::app::file("update.json")
}
pub fn clean() {}
pub fn look(link: &Link) {
    link.send(Msg::Release(Answer::Nothing));
}
pub fn fetch(link: &Link, _: Release, _: bool) {
    link.send(Msg::Updated(Err(tr("Updates come through Discover").into())));
}
pub fn hand_over(_: u32, _: &str, _: &[String]) {}
