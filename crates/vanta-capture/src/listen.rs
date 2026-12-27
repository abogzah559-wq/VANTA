//! Whose sound is recorded (`05` C3). Windows gives the sound of one process
//! and those it started: what the user asks for is worked out from it.
//!
//! It gives everything but one's too, but tears a hole of 30 ms into it each
//! time another app begins to play or ends, and as long a one into the
//! game's sound when who is left out changes. One app's own sound is whole
//! whatever the others do.

/// What of the PC's sound is recorded.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Listen {
    #[default]
    Everything,
    /// The app whose window is recorded; everything where a screen is.
    Game,
    /// Everything but these programs (`discord.exe`).
    But(Vec<String>),
}

impl Listen {
    /// As the recorder's command line has it. A file's name has no `|`.
    pub fn word(&self) -> String {
        match self {
            Self::Everything => "all".into(),
            Self::Game => "game".into(),
            Self::But(names) => format!("but|{}", names.join("|")),
        }
    }

    /// `None`: nothing is recorded.
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "off" => None,
            "game" => Some(Self::Game),
            w => Some(match w.strip_prefix("but|") {
                Some(names) => Self::But(
                    names
                        .split('|')
                        .filter(|n| !n.is_empty())
                        .map(str::to_owned)
                        .collect(),
                ),
                None => Self::Everything,
            }),
        }
    }
}

/// A program that plays sound, or could.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playing {
    pub pid: u32,
    /// It plays at this moment.
    pub now: bool,
    /// Its file's name.
    pub name: String,
    /// The processes that started it, the nearest first.
    pub parents: Vec<(u32, String)>,
}

/// Whether a program with a session can be heard: Windows' own sound engine
/// has one while something is recorded, and plays nothing.
pub fn plays(name: &str) -> bool {
    !name.eq_ignore_ascii_case("audiodg.exe")
}

impl Playing {
    /// The first process of the same program above it: an app's sound often
    /// comes from a process of its own.
    fn top(&self) -> u32 {
        let same = |(_, name): &&(u32, String)| name.eq_ignore_ascii_case(&self.name);
        self.parents
            .iter()
            .take_while(same)
            .last()
            .map_or(self.pid, |(pid, _)| *pid)
    }

    fn under(&self, pid: u32) -> bool {
        self.pid == pid || self.parents.iter().any(|(p, _)| *p == pid)
    }
}

/// The processes to hear, each with those it started, for all of `playing`
/// but the programs in `out`.
///
/// A program that is silent is not heard for those it started: they are
/// heard by themselves until it plays. Its sound would be theirs too, and
/// Windows tears holes into that when one of them begins or ends.
pub fn without(playing: &[Playing], out: &[String]) -> Vec<u32> {
    let is_out = |p: &&Playing| out.iter().any(|o| o.eq_ignore_ascii_case(&p.name));
    let stays = playing.iter().filter(|p| !is_out(p));
    let mut only: Vec<u32> = stays.map(Playing::top).collect();
    only.sort_unstable();
    only.dedup();
    let known = |pid: u32| playing.iter().find(|p| p.pid == pid || p.top() == pid);
    // One that started an app to leave out cannot be heard without it; one
    // that another of these started is heard with that one.
    let bad: Vec<u32> = only
        .iter()
        .copied()
        .filter(|o| playing.iter().filter(is_out).any(|p| p.under(*o)))
        .collect();
    only.retain(|o| !bad.contains(o));
    let above = |h: u32, o: u32| h != o && known(o).is_some_and(|p| p.under(h));
    let heads = only.clone();
    only.retain(|o| {
        let plays = playing.iter().any(|p| p.now && p.top() == *o);
        plays || !heads.iter().any(|under| above(*o, *under))
    });
    let heads = only.clone();
    only.retain(|o| !heads.iter().any(|h| above(*h, *o)));
    only
}

/// Those of `playing` that nobody hears while they are silent, though they
/// are not to be left out: when one begins to play, it is to be asked again.
pub fn silent(playing: &[Playing], out: &[String], heard: &[u32]) -> Vec<u32> {
    let is_out = |p: &&Playing| out.iter().any(|o| o.eq_ignore_ascii_case(&p.name));
    let not_heard = |p: &&Playing| !p.now && !heard.iter().any(|h| p.under(*h));
    let all = playing.iter().filter(|p| !is_out(p)).filter(not_heard);
    all.map(|p| p.pid).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(pid: u32, name: &str, parents: &[(u32, &str)]) -> Playing {
        Playing {
            pid,
            now: true,
            name: name.into(),
            parents: parents.iter().map(|(p, n)| (*p, (*n).into())).collect(),
        }
    }

    fn out(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| (*n).into()).collect()
    }

    #[test]
    fn windows_sound_engine_is_no_program_to_hear() {
        assert!(!plays("AUDIODG.EXE") && plays("audio.exe") && plays("game.exe"));
    }

    const DESKTOP: (u32, &str) = (4, "explorer.exe");

    /// Each by itself: who else plays or stops is nothing to the game's.
    #[test]
    fn with_nothing_to_leave_out_it_is_each_of_them() {
        let playing = [
            app(10, "game.exe", &[DESKTOP]),
            app(22, "Discord.exe", &[(20, "Discord.exe"), DESKTOP]),
        ];
        assert_eq!(without(&playing, &[]), [10, 20]);
        assert_eq!(without(&playing[..1], &[]), [10]);
        assert_eq!(without(&[], &out(&["discord.exe"])), []);
    }

    #[test]
    fn one_app_is_left_out_with_all_its_processes() {
        let playing = [
            app(10, "game.exe", &[DESKTOP]),
            app(22, "Discord.exe", &[(20, "Discord.exe"), DESKTOP]),
        ];
        assert_eq!(without(&playing, &out(&["discord.exe"])), [10]);
    }

    #[test]
    fn two_are_left_out() {
        let playing = [
            app(10, "game.exe", &[DESKTOP]),
            app(22, "Discord.exe", &[(20, "Discord.exe"), DESKTOP]),
            app(30, "music.exe", &[DESKTOP]),
            app(41, "browser.exe", &[(40, "browser.exe"), DESKTOP]),
        ];
        let taps = without(&playing, &out(&["discord.exe", "music.exe"]));
        assert_eq!(taps, [10, 40]);
    }

    /// Leaving a launcher out must not leave out the game it started.
    #[test]
    fn a_game_is_heard_though_its_launcher_is_left_out() {
        let launcher = (5, "launcher.exe");
        let playing = [
            app(5, "launcher.exe", &[DESKTOP]),
            app(10, "game.exe", &[launcher, DESKTOP]),
        ];
        let taps = without(&playing, &out(&["launcher.exe"]));
        assert_eq!(taps, [10]);
    }

    /// The desktop itself started the app that is left out: hearing it would
    /// bring that app back.
    #[test]
    fn what_started_an_app_that_is_left_out_is_left_out_too() {
        let playing = [
            app(4, "explorer.exe", &[]),
            app(10, "game.exe", &[DESKTOP]),
            app(20, "discord.exe", &[DESKTOP]),
            app(30, "music.exe", &[DESKTOP]),
        ];
        let taps = without(&playing, &out(&["discord.exe", "music.exe"]));
        assert_eq!(taps, [10]);
    }

    /// Else the game's sound had a hole whenever another program that the
    /// launcher started began or ended.
    #[test]
    fn a_launcher_that_is_silent_is_not_heard_for_its_game() {
        let mut playing = [
            app(5, "launcher.exe", &[DESKTOP]),
            app(10, "game.exe", &[(5, "launcher.exe"), DESKTOP]),
            app(20, "discord.exe", &[(5, "launcher.exe"), DESKTOP]),
        ];
        playing[0].now = false;
        assert_eq!(without(&playing, &[]), [10, 20]);
        assert_eq!(silent(&playing, &[], &[10, 20]), [5]);
        let out = out(&["discord.exe"]);
        assert_eq!(without(&playing, &out), [10]);
        // It plays: all of it is heard, and nobody is waited for.
        playing[0].now = true;
        assert_eq!(without(&playing, &[]), [5]);
        assert_eq!(silent(&playing, &[], &[5]), []);
        // Nobody else plays: it is heard from its first sound on.
        playing[0].now = false;
        assert_eq!(without(&playing[..1], &[]), [5]);
    }

    #[test]
    fn a_program_started_by_another_that_is_heard_is_not_heard_twice() {
        let playing = [
            app(5, "launcher.exe", &[DESKTOP]),
            app(10, "game.exe", &[(5, "launcher.exe"), DESKTOP]),
            app(20, "discord.exe", &[DESKTOP]),
            app(30, "music.exe", &[DESKTOP]),
        ];
        let taps = without(&playing, &out(&["discord.exe", "music.exe"]));
        assert_eq!(taps, [5]);
    }
}
