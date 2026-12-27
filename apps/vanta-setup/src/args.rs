//! What the installer may be started with.
//!
//! - `/S`: no window. With it an install takes `/user` (only for the one
//!   who runs it), `/driver`, `/taskbar`, `/nomicrophone`, `/nocapture`,
//!   `/nodesktop`, `/nostart` and `/D=<folder>` (`/user` and `/D=` where no
//!   VANTA is yet; where there are two, `/D=` says which); a removal, `/keepwindows` (what VANTA changed in Windows
//!   stays) and `/erase` (its settings go).
//! - `/uninstall`: take VANTA off (the installed copy, `uninstall.exe`,
//!   does so without being told).
//! - `/autoupdate`: an update VANTA itself started: no questions, and it
//!   is opened again at the end. `/D=` is where that VANTA is.
//! - `/work <pipe>`: the part with administrator rights ([`crate::work`]).

use std::path::PathBuf;

use crate::options::{Found, Options};
use crate::work;

/// See the module.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Args {
    pub work: Option<String>,
    pub silent: bool,
    pub uninstall: bool,
    pub update: bool,
    pub only_me: bool,
    pub driver: bool,
    pub taskbar: bool,
    pub no_microphone: bool,
    pub no_capture: bool,
    pub no_desktop: bool,
    pub no_start: bool,
    pub dir: Option<PathBuf>,
    pub keep_windows: bool,
    pub erase: bool,
}

impl Args {
    /// Reads `args`, those after the program's own name `program`. With
    /// `/S` one it does not know is an error: nothing is installed on a
    /// misread wish. Without, the window asks what is wanted, and a word too
    /// many (a blank at a shortcut's end) must not keep it from opening.
    pub fn read(program: &str, args: &[String]) -> Result<Args, String> {
        let mut a = Args {
            uninstall: program.eq_ignore_ascii_case(vanta_core::files::UNINSTALLER),
            ..Args::default()
        };
        let mut unknown = None;
        let mut rest = args.iter().filter(|arg| !arg.trim().is_empty());
        while let Some(arg) = rest.next() {
            if arg.get(..3).is_some_and(|d| d.eq_ignore_ascii_case("/D=")) {
                a.dir = Some(PathBuf::from(&arg[3..]));
                continue;
            }
            let flag = match arg.to_ascii_lowercase().as_str() {
                work::ARG => {
                    a.work = Some(rest.next().cloned().unwrap_or_default());
                    continue;
                }
                "/s" => &mut a.silent,
                "/uninstall" => &mut a.uninstall,
                "/autoupdate" => &mut a.update,
                "/user" => &mut a.only_me,
                "/driver" => &mut a.driver,
                "/taskbar" => &mut a.taskbar,
                "/nomicrophone" => &mut a.no_microphone,
                "/nocapture" => &mut a.no_capture,
                "/nodesktop" => &mut a.no_desktop,
                "/nostart" => &mut a.no_start,
                "/keepwindows" => &mut a.keep_windows,
                "/erase" => &mut a.erase,
                _ => {
                    unknown = unknown.or(Some(arg));
                    continue;
                }
            };
            *flag = true;
        }
        match unknown {
            Some(arg) if a.silent => Err(arg.clone()),
            _ => Ok(a),
        }
    }

    /// What is installed over the VANTA that was `found`, if any, with what
    /// was asked for on the command line. One that is there stays where it
    /// is and for whom it is, as in the window: else there would be two.
    pub fn options(&self, found: Option<&Found>) -> Options {
        let mut o = Options::first(found);
        if found.is_none() {
            if self.only_me {
                o.set_everyone(false);
            }
            if let Some(dir) = &self.dir {
                o.dir.clone_from(dir);
            }
        }
        o.driver |= self.driver;
        o.taskbar |= self.taskbar;
        o.microphone &= !self.no_microphone;
        o.capture &= !self.no_capture;
        o.desktop_shortcut &= !self.no_desktop;
        o.start_with_windows &= !self.no_start;
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(program: &str, args: &[&str]) -> Result<Args, String> {
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        Args::read(program, &args)
    }

    #[test]
    fn the_installed_copy_takes_vanta_off() {
        assert!(read("Uninstall.exe", &[]).unwrap().uninstall);
        assert!(!read("VANTA-Setup.exe", &[]).unwrap().uninstall);
        assert!(read("VANTA-Setup.exe", &["/uninstall"]).unwrap().uninstall);
    }

    #[test]
    fn what_is_asked_for_is_what_is_installed() {
        let a = read(
            "VANTA-Setup.exe",
            &[
                "/S",
                "/user",
                "/NoCapture",
                "/nostart",
                r"/D=D:\Some apps\VANTA",
            ],
        )
        .unwrap();
        assert!(a.silent && !a.uninstall);
        let o = a.options(None);
        assert!(!o.everyone && !o.capture && !o.start_with_windows && !o.driver);
        assert!(o.desktop_shortcut);
        assert_eq!(o.dir, PathBuf::from(r"D:\Some apps\VANTA"));
        // Over one that is there: no second one beside it.
        let there = Found {
            dir: r"C:\Program Files\VANTA".into(),
            everyone: true,
            version: "0.1.0".into(),
            driver: false,
            microphone: true,
            capture: true,
        };
        let o = a.options(Some(&there));
        assert!(o.everyone && !o.capture);
        assert_eq!(o.dir, there.dir);
    }

    /// A blank after the program's name kept the window from opening, and
    /// nothing said why.
    #[test]
    fn a_word_too_many_does_not_keep_the_window_from_opening() {
        for more in [" ", "", "/all"] {
            assert_eq!(read("VANTA-Setup.exe", &[more]), Ok(Args::default()));
        }
        assert!(read("x.exe", &["/S", " "]).unwrap().silent);
        assert!(read("x.exe", &["/later", "/autoupdate"]).unwrap().update);
    }

    #[test]
    fn an_unknown_wish_is_refused() {
        assert_eq!(read("x.exe", &["/all", "/S"]), Err("/all".to_owned()));
        assert_eq!(read("x.exe", &["/S", "/all"]), Err("/all".to_owned()));
        let work = read("x.exe", &["/work", "abc"]).unwrap();
        assert_eq!(work.work.as_deref(), Some("abc"));
    }
}
