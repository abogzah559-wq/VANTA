//! The games VANTA never enters: those that are played against others and
//! watched over by an anti-cheat. Nothing here tries to go unseen by one; a
//! game that has one is left alone, and the choice is not offered for it.
//!
//! Three signs, any of which is enough: the game is on the list; an
//! anti-cheat lies in its folder; one is loaded in its process.

use std::path::Path;

/// Programs of games watched over, by their file's name without ".exe",
/// lower case.
#[rustfmt::skip]
const GAMES: &[&str] = &[
    // Vanguard.
    "valorant", "valorant-win64-shipping", "league of legends", "leagueclient",
    "leagueclientux", "riotclientservices", "2xko", "lion-win64-shipping",
    // VAC, FACEIT and ESEA.
    "cs2", "csgo", "hl2", "tf_win64", "tf", "dota2", "deadlock", "project8", "left4dead2",
    "left4dead", "rust", "rustclient", "gmod",
    // Easy Anti-Cheat.
    "fortniteclient-win64-shipping", "fortnitelauncher", "r5apex", "r5apex_dx12",
    "eldenring", "nightreign", "armoredcore6", "starwarsbattlefrontii", "deadbydaylight-win64-shipping",
    "deadbydaylight-egs-shipping", "huntgame", "squadgame", "insurgencyclient-win64-shipping",
    "paladins", "smite", "smite2", "halo infinite", "haloinfinite", "mcc-win64-shipping",
    "seaofthieves", "sotgame", "warthunder", "aces", "enlisted", "crossout", "throneandliberty",
    "tl", "lostark", "newworld", "thefinals", "discovery", "arcraiders", "pioneergame",
    "xdefiant", "brawlhalla", "fallguys_client_game", "fallguys_client", "multiversus-win64-shipping",
    "spacemarine2", "warhammer 40000 space marine 2", "chivalry2-win64-shipping", "vrchat",
    "ironsight", "blackdesert64", "ffxiv_dx11",
    // BattlEye.
    "rainbowsix", "rainbowsix_vulkan", "rainbowsix_dx11", "rainbowsixgame", "tslgame", "dayz_x64",
    "arma3_x64", "arma3", "armareforger", "armareforgersteam", "escapefromtarkov",
    "escapefromtarkovarena", "destiny2", "shootergame", "arkascended", "unturned", "gta5", "gta5_enhanced",
    "conansandbox-win64-shipping", "mir4", "dcgame-win64-shipping", "deltaforceclient-win64-shipping",
    "planetside2_x64", "pubg",
    // Others of their own: Ricochet, EA, Hyperion, ACE, nProtect, XIGNCODE.
    "cod", "codhq", "cod24-cod", "modernwarfare", "blackops6", "blackops7", "bf2042", "bf6", "battlefield6",
    "fc24", "fc25", "fc26", "fc27", "fifa23", "madden26", "robloxplayerbeta", "roblox", "overwatch",
    "marvelrivals-win64-shipping", "marvel-win64-shipping", "helldivers2", "genshinimpact",
    "yuanshen", "zenlesszonezero", "wutheringwaves", "client-win64-shipping", "naraka", "narakabladepoint",
    "streetfighter6", "polaris-win64-shipping", "ggst-win64-shipping", "rocketleague", "worldoftanks",
    "worldofwarships64", "wot", "naruto", "pubgm", "crossfire",
];

/// Files and folders an anti-cheat puts beside a game, lower case.
const BESIDE: &[&str] = &[
    "easyanticheat",
    "easyanticheat_eos",
    "start_protected_game.exe",
    "battleye",
    "beclient_x64.dll",
    "beservice_x64.exe",
    "anticheatexpert",
    "anticheat",
    "gameguard",
    "xigncode",
    "eaanticheat.installer.exe",
    "eaanticheat.gameservicelauncher.exe",
    "faceit",
    "punkbuster",
    "equ8_conf.json",
    "denuvo anti-cheat",
    "uncheater",
];

/// Parts of the names of what an anti-cheat loads in a game, lower case.
const LOADED: &[&str] = &[
    "easyanticheat",
    "beclient",
    "battleye",
    "vgk",
    "vgc",
    "anticheat",
    "ace-base",
    "ace-",
    "gameguard",
    "npggnt",
    "xigncode",
    "x3.xem",
    "equ8",
    "faceit",
    "hyperion",
    "robloxplayerbeta.dll",
    "steamservice_vac",
];

/// How far up from the program its game's folder may begin: Unreal's games
/// have theirs in `Game\Binaries\Win64`.
const UP: usize = 4;

fn small(name: &std::ffi::OsStr) -> String {
    name.to_string_lossy().to_lowercase()
}

/// Whether the game with this program is on the list.
pub fn listed(program: &Path) -> bool {
    let stem = program.file_stem().map(small).unwrap_or_default();
    // "Game-Win64-Shipping" and "Game" are one; so are a name with spaces
    // or lines and one without.
    let plain = |s: &str| -> String {
        let s = s.trim_end_matches("-win64-shipping");
        s.chars().filter(char::is_ascii_alphanumeric).collect()
    };
    let name = plain(&stem);
    GAMES.iter().any(|g| *g == stem || plain(g) == name)
}

/// Whether an anti-cheat lies beside the program or in a folder above it,
/// as far as the game's folder may go.
pub fn has_one_beside(program: &Path) -> bool {
    let is_one = |name: std::ffi::OsString| {
        let name = small(&name);
        BESIDE.iter().any(|b| *b == name)
    };
    // The folder all games are in is no game's: "common" (Steam), and a
    // drive's top.
    let of_a_game = |dir: &&Path| {
        let name = dir.file_name().map(small);
        name.is_some_and(|n| {
            !matches!(
                n.as_str(),
                "common"
                    | "steamapps"
                    | "program files"
                    | "program files (x86)"
                    | "games"
                    | "epic games"
            )
        })
    };
    let above = program.ancestors().skip(1).take(UP).take_while(of_a_game);
    above
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flat_map(|files| files.flatten())
        .any(|f| is_one(f.file_name()))
}

/// Whether what is loaded in the game (paths) has an anti-cheat in it.
pub fn is_loaded(modules: impl IntoIterator<Item = String>) -> bool {
    modules.into_iter().any(|m| {
        let name = Path::new(&m).file_name().map(small).unwrap_or_default();
        LOADED
            .iter()
            .any(|l| name.starts_with(l) || l.len() > 4 && name.contains(l))
    })
}

/// Whether the choice may be offered for this program: it is not on the
/// list, and nothing beside it says otherwise.
pub fn may_enter(program: &Path) -> bool {
    !listed(program) && !has_one_beside(program)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn games_watched_over_are_left_alone() {
        for name in [
            r"D:\Riot\VALORANT\live\ShooterGame\Binaries\Win64\VALORANT-Win64-Shipping.exe",
            r"D:\Steam\steamapps\common\ELDEN RING NIGHTREIGN\Game\nightreign.exe",
            r"C:\x\cs2.exe",
            r"C:\x\r5apex_dx12.exe",
            r"C:\x\EscapeFromTarkov.exe",
            r"C:\x\RainbowSix_DX11.exe",
            r"C:\x\DeadByDaylight.exe",
            r"C:\x\Halo Infinite.exe",
            r"C:\x\LeagueClient.exe",
        ] {
            assert!(listed(Path::new(name)), "{name}");
            assert!(!may_enter(Path::new(name)), "{name}");
        }
        for name in [r"C:\x\Heaven.exe", r"C:\x\witcher3.exe", r"C:\x\.exe", ""] {
            assert!(!listed(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn the_list_has_each_once_and_in_small_letters() {
        let mut all: Vec<&str> = GAMES.to_vec();
        all.sort_unstable();
        for two in all.windows(2) {
            assert_ne!(two[0], two[1], "twice");
        }
        for word in GAMES.iter().chain(BESIDE).chain(LOADED) {
            assert_eq!(*word, word.to_lowercase());
            assert!(!word.ends_with(".exe") || BESIDE.contains(word));
        }
    }

    #[test]
    fn an_anti_cheat_in_the_games_folder_is_enough() {
        let games = std::env::temp_dir().join(format!("inside-{}", std::process::id()));
        let common = games.join("common");
        let game = common.join("Quest");
        let bin = game.join(r"Quest\Binaries\Win64");
        std::fs::create_dir_all(&bin).unwrap();
        let program = bin.join("Quest-Win64-Shipping.exe");
        assert!(may_enter(&program));
        // Another game's, beside this one's folder, is not its own.
        std::fs::create_dir_all(common.join("EasyAntiCheat")).unwrap();
        assert!(may_enter(&program));
        std::fs::create_dir_all(game.join("EasyAntiCheat")).unwrap();
        assert!(!may_enter(&program));
        std::fs::remove_dir_all(game.join("EasyAntiCheat")).unwrap();
        std::fs::write(bin.join("BEClient_x64.dll"), "").unwrap();
        assert!(!may_enter(&program));
        std::fs::remove_dir_all(&games).unwrap();
    }

    #[test]
    fn an_anti_cheat_in_the_process_is_enough() {
        let of = |names: &[&str]| is_loaded(names.iter().map(|n| (*n).to_owned()));
        assert!(of(&[
            r"C:\Windows\System32\dxgi.dll",
            r"D:\G\EasyAntiCheat_x64.dll"
        ]));
        assert!(of(&[r"D:\G\BattlEye\BEClient_x64.dll"]));
        assert!(of(&[r"D:\G\ACE-Base64.dll"]));
        assert!(!of(&[
            r"C:\Windows\System32\d3d11.dll",
            r"C:\Windows\System32\apphelp.dll",
            r"D:\Games\Place-Maker\surface-api.dll",
        ]));
    }
}
