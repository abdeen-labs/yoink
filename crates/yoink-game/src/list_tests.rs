// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Unit tests of the game-library paths, the built-in list, the classifier's cost and the
//! privacy of `WindowInfo`.

use crate::classify::*;
use crate::classify_tests::{MON, fullscreen, game, not, rules, window};

#[test]
fn windowed_game_in_steam_library() {
    let w = WindowInfo {
        exe_path: r"D:\SteamLibrary\steamapps\common\Hades II\Ship\Hades2.exe".into(),
        exe: "hades2.exe".into(),
        ..window()
    };
    assert_eq!(classify(&w, &rules()), game(Reason::GameLibraryPath));
}

#[test]
fn library_path_case_and_slashes() {
    for p in [
        r"c:/program files (x86)/steam/STEAMAPPS/Common/cs2/game/bin/win64/cs2.exe",
        r"C:\Program Files\epic games\Fortnite\x.exe",
        r"C:/Riot Games/VALORANT/live/VALORANT.exe",
        r"D:\GOG Galaxy\Games\Witcher 3\bin\x64\witcher3.exe",
        r"C:\XboxGames\Halo\Content\halo.exe",
        r"C:\Program Files (x86)\Ubisoft\Ubisoft Game Launchers\games\x\x.exe",
        r"C:\Program Files (x86)\Battle.net\x.exe",
        r"C:\Program Files\EA Games\Apex\r5apex.exe",
        r"D:\GOG Games\Cyberpunk 2077\bin\x64\Cyberpunk2077.exe",
        r"C:\Program Files\Rockstar Games\Grand Theft Auto V\GTA5.exe",
        r"C:\Amazon Games\Library\Lost Ark\Binaries\Win64\lostark.exe",
        r"C:\Users\u\AppData\Local\Roblox\Versions\version-abc\RobloxPlayerBeta.exe",
        r"E:\Games\Hollow Knight\hollow_knight.exe",
        r"e:/games/x.exe",
    ] {
        let w = WindowInfo {
            exe_path: p.into(),
            ..window()
        };
        assert_eq!(classify(&w, &rules()), game(Reason::GameLibraryPath), "{p}");
    }
    for p in [
        r"C:\steamapps\commonx\x.exe",
        r"C:\Program Files\Epic Gamesx\x.exe",
        r"C:\Riot Games",
        r"C:\Xbox Games\x.exe",
        r"C:\Program Files\NotGames\app.exe",
        r"C:\GamesStuff\app.exe",
        r"C:\My Games\app.exe",
        r"C:\Amazon Games\app.exe",
        r"C:\Rockstar Gamesx\app.exe",
        r"C:\Roblox\app.exe",
        r"C:\GOG Gamesx\app.exe",
        "",
    ] {
        let w = WindowInfo {
            exe_path: p.into(),
            ..window()
        };
        assert_eq!(classify(&w, &rules()), not(Rejection::NotGameLike), "{p}");
    }
}

#[test]
fn launchers_inside_library_folders_are_not_games() {
    for (exe, p) in [
        (
            "launcher.exe",
            r"C:\Program Files\Rockstar Games\Launcher\Launcher.exe",
        ),
        (
            "amazon games.exe",
            r"C:\Amazon Games\Library\x\..\..\Amazon Games.exe",
        ),
        (
            "amazon games ui.exe",
            r"C:\Amazon Games\Library\App\Amazon Games UI.exe",
        ),
    ] {
        let w = WindowInfo {
            exe: exe.into(),
            exe_path: p.into(),
            ..window()
        };
        assert_eq!(
            classify(&w, &rules()),
            not(Rejection::BuiltInNonGame),
            "{exe}"
        );
    }
}

#[test]
fn built_in_list_lookup() {
    assert!(is_built_in_non_game("discord.exe"));
    assert!(is_built_in_non_game("Discord.EXE"));
    assert!(is_built_in_non_game("discord"));
    assert!(is_built_in_non_game("streamlabs obs.exe"));
    assert!(is_built_in_non_game("yoinkd.exe"));
    assert!(!is_built_in_non_game("discordx.exe"));
    assert!(!is_built_in_non_game("cs2.exe"));
    assert!(!is_built_in_non_game(""));
    for e in BUILT_IN_NON_GAMES {
        assert!(is_built_in_non_game(e), "{e}");
        assert!(is_built_in_non_game(&e.to_uppercase()), "{e}");
        assert!(is_built_in_non_game(&e[..e.len() - 4]), "{e}");
    }
}

#[test]
fn built_in_list_is_well_formed() {
    for e in BUILT_IN_NON_GAMES {
        assert_eq!(*e, e.to_lowercase(), "{e} is not lower-case");
        assert!(e.ends_with(".exe"), "{e} lacks .exe");
        assert!(e.len() > 4, "{e}");
        assert_eq!(e.trim(), *e, "{e} has outer spaces");
    }
    for pair in BUILT_IN_NON_GAMES.windows(2) {
        assert!(
            pair[0] < pair[1],
            "not sorted or duplicate: {} {}",
            pair[0],
            pair[1]
        );
    }
    // The groups the brief requires.
    for e in [
        "chrome",
        "msedge",
        "firefox",
        "brave",
        "opera",
        "vivaldi",
        "arc",
        "steam",
        "steamwebhelper",
        "epicgameslauncher",
        "galaxyclient",
        "battle.net",
        "riotclientux",
        "riotclientservices",
        "upc",
        "ubisoftconnect",
        "eadesktop",
        "origin",
        "playnite.desktopapp",
        "discord",
        "discordptb",
        "discordcanary",
        "slack",
        "teams",
        "ms-teams",
        "zoom",
        "telegram",
        "signal",
        "whatsapp",
        "ts3client_win64",
        "teamspeak",
        "explorer",
        "searchhost",
        "startmenuexperiencehost",
        "shellexperiencehost",
        "lockapp",
        "taskmgr",
        "mstsc",
        "windowsterminal",
        "conhost",
        "cmd",
        "powershell",
        "pwsh",
        "vlc",
        "mpv",
        "mpc-hc64",
        "mpc-be64",
        "wmplayer",
        "spotify",
        "mediaplayer",
        "obs64",
        "obs32",
        "streamlabs obs",
        "yoink",
        "yoinkd",
        "parsec",
        "moonlight",
        "sunshine",
        "powerpnt",
        "code",
        "devenv",
        "launcher",
        "amazon games",
        "amazon games ui",
    ] {
        let full = format!("{e}.exe");
        assert!(
            BUILT_IN_NON_GAMES.contains(&full.as_str()),
            "{full} missing"
        );
    }
}

#[test]
fn classify_does_not_allocate() {
    let r = GameRules {
        always: vec!["other.exe".into()],
        never: vec!["x.exe".into()],
        own_pids: vec![1],
    };
    let ws = [
        window(),
        fullscreen(),
        WindowInfo {
            exe: "discord.exe".into(),
            ..window()
        },
    ];
    let before = crate::alloc_count::allocations();
    for _ in 0..100 {
        for w in &ws {
            std::hint::black_box(classify(w, &r));
        }
    }
    assert_eq!(crate::alloc_count::allocations(), before);
}

#[test]
fn window_info_debug_hides_title() {
    let w = WindowInfo {
        title: "secret document.docx".into(),
        ..window()
    };
    let s = format!("{w:?}");
    assert!(!s.contains("secret"), "{s}");
    assert!(s.contains("title_chars: 20"), "{s}");
    assert!(s.contains("game.exe"));
}

#[test]
fn rect_helpers() {
    assert!(Rect::default().is_empty());
    assert!(!MON.is_empty());
    assert!(MON.covers(&MON, 0));
    assert!(!Rect::default().covers(&Rect::default(), 1));
}
