//! Written by tools/store-art/make.py.
use crate::Shown;

pub const SHOWN: &[Shown] = &[
    Shown {
        id: "arxiv",
        tint: Some([207, 224, 240]),
        square: include_bytes!("../art/arxiv.png"),
        screens: &[
            include_bytes!("../art/arxiv-1.png"),
            include_bytes!("../art/arxiv-2.png"),
            include_bytes!("../art/arxiv-3.png"),
        ],
    },
    Shown {
        id: "audiobook",
        tint: None,
        square: include_bytes!("../art/audiobook.png"),
        screens: &[
            include_bytes!("../art/audiobook-1.png"),
            include_bytes!("../art/audiobook-2.png"),
            include_bytes!("../art/audiobook-3.png"),
        ],
    },
    Shown {
        id: "backgammon",
        tint: Some([201, 226, 207]),
        square: include_bytes!("../art/backgammon.png"),
        screens: &[
            include_bytes!("../art/backgammon-1.png"),
            include_bytes!("../art/backgammon-2.png"),
            include_bytes!("../art/backgammon-3.png"),
        ],
    },
    Shown {
        id: "birds",
        tint: None,
        square: include_bytes!("../art/birds.png"),
        screens: &[include_bytes!("../art/birds-1.png")],
    },
    Shown {
        id: "brief",
        tint: Some([242, 226, 184]),
        square: include_bytes!("../art/brief.png"),
        screens: &[
            include_bytes!("../art/brief-1.png"),
            include_bytes!("../art/brief-2.png"),
        ],
    },
    Shown {
        id: "browser",
        tint: Some([243, 210, 189]),
        square: include_bytes!("../art/browser.png"),
        screens: &[
            include_bytes!("../art/browser-1.png"),
            include_bytes!("../art/browser-2.png"),
            include_bytes!("../art/browser-3.png"),
        ],
    },
    Shown {
        id: "calibre-web",
        tint: Some([216, 230, 200]),
        square: include_bytes!("../art/calibre-web.png"),
        screens: &[
            include_bytes!("../art/calibre-web-1.png"),
            include_bytes!("../art/calibre-web-2.png"),
        ],
    },
    Shown {
        id: "chat",
        tint: Some([207, 232, 228]),
        square: include_bytes!("../art/chat.png"),
        screens: &[
            include_bytes!("../art/chat-1.png"),
            include_bytes!("../art/chat-2.png"),
            include_bytes!("../art/chat-3.png"),
        ],
    },
    Shown {
        id: "crossword",
        tint: Some([246, 211, 196]),
        square: include_bytes!("../art/crossword.png"),
        screens: &[
            include_bytes!("../art/crossword-1.png"),
            include_bytes!("../art/crossword-2.png"),
            include_bytes!("../art/crossword-3.png"),
        ],
    },
    Shown {
        id: "deck",
        tint: Some([220, 214, 240]),
        square: include_bytes!("../art/deck.png"),
        screens: &[
            include_bytes!("../art/deck-1.png"),
            include_bytes!("../art/deck-2.png"),
        ],
    },
    Shown {
        id: "draft",
        tint: Some([169, 211, 214]),
        square: include_bytes!("../art/draft.png"),
        screens: &[
            include_bytes!("../art/draft-1.png"),
            include_bytes!("../art/draft-2.png"),
            include_bytes!("../art/draft-3.png"),
        ],
    },
    Shown {
        id: "fanshelf",
        tint: Some([243, 207, 214]),
        square: include_bytes!("../art/fanshelf.png"),
        screens: &[
            include_bytes!("../art/fanshelf-1.png"),
            include_bytes!("../art/fanshelf-2.png"),
            include_bytes!("../art/fanshelf-3.png"),
        ],
    },
    Shown {
        id: "fieldbook",
        tint: Some([207, 227, 196]),
        square: include_bytes!("../art/fieldbook.png"),
        screens: &[
            include_bytes!("../art/fieldbook-1.png"),
            include_bytes!("../art/fieldbook-2.png"),
            include_bytes!("../art/fieldbook-3.png"),
        ],
    },
    Shown {
        id: "flashcards",
        tint: Some([246, 226, 168]),
        square: include_bytes!("../art/flashcards.png"),
        screens: &[
            include_bytes!("../art/flashcards-1.png"),
            include_bytes!("../art/flashcards-2.png"),
            include_bytes!("../art/flashcards-3.png"),
        ],
    },
    Shown {
        id: "frame",
        tint: None,
        square: include_bytes!("../art/frame.png"),
        screens: &[
            include_bytes!("../art/frame-1.png"),
            include_bytes!("../art/frame-2.png"),
        ],
    },
    Shown {
        id: "gallery",
        tint: Some([217, 223, 232]),
        square: include_bytes!("../art/gallery.png"),
        screens: &[
            include_bytes!("../art/gallery-1.png"),
            include_bytes!("../art/gallery-2.png"),
            include_bytes!("../art/gallery-3.png"),
        ],
    },
    Shown {
        id: "grimoire",
        tint: Some([236, 211, 180]),
        square: include_bytes!("../art/grimoire.png"),
        screens: &[
            include_bytes!("../art/grimoire-1.png"),
            include_bytes!("../art/grimoire-2.png"),
            include_bytes!("../art/grimoire-3.png"),
        ],
    },
    Shown {
        id: "gutenbird",
        tint: None,
        square: include_bytes!("../art/gutenbird.png"),
        screens: &[
            include_bytes!("../art/gutenbird-1.png"),
            include_bytes!("../art/gutenbird-2.png"),
            include_bytes!("../art/gutenbird-3.png"),
        ],
    },
    Shown {
        id: "habits",
        tint: Some([214, 235, 198]),
        square: include_bytes!("../art/habits.png"),
        screens: &[
            include_bytes!("../art/habits-1.png"),
            include_bytes!("../art/habits-2.png"),
            include_bytes!("../art/habits-3.png"),
        ],
    },
    Shown {
        id: "hn",
        tint: Some([246, 207, 168]),
        square: include_bytes!("../art/hn.png"),
        screens: &[
            include_bytes!("../art/hn-1.png"),
            include_bytes!("../art/hn-2.png"),
        ],
    },
    Shown {
        id: "homepanel",
        tint: Some([207, 224, 246]),
        square: include_bytes!("../art/homepanel.png"),
        screens: &[
            include_bytes!("../art/homepanel-1.png"),
            include_bytes!("../art/homepanel-2.png"),
            include_bytes!("../art/homepanel-3.png"),
        ],
    },
    Shown {
        id: "inkling",
        tint: Some([207, 232, 210]),
        square: include_bytes!("../art/inkling.png"),
        screens: &[
            include_bytes!("../art/inkling-1.png"),
            include_bytes!("../art/inkling-2.png"),
            include_bytes!("../art/inkling-3.png"),
        ],
    },
    Shown {
        id: "kitchencard",
        tint: Some([244, 220, 180]),
        square: include_bytes!("../art/kitchencard.png"),
        screens: &[
            include_bytes!("../art/kitchencard-1.png"),
            include_bytes!("../art/kitchencard-2.png"),
            include_bytes!("../art/kitchencard-3.png"),
        ],
    },
    Shown {
        id: "lichess",
        tint: Some([240, 217, 168]),
        square: include_bytes!("../art/lichess.png"),
        screens: &[
            include_bytes!("../art/lichess-1.png"),
            include_bytes!("../art/lichess-2.png"),
            include_bytes!("../art/lichess-3.png"),
        ],
    },
    Shown {
        id: "linkwarden",
        tint: Some([205, 226, 238]),
        square: include_bytes!("../art/linkwarden.png"),
        screens: &[
            include_bytes!("../art/linkwarden-1.png"),
            include_bytes!("../art/linkwarden-2.png"),
        ],
    },
    Shown {
        id: "logicpack",
        tint: Some([227, 211, 243]),
        square: include_bytes!("../art/logicpack.png"),
        screens: &[
            include_bytes!("../art/logicpack-1.png"),
            include_bytes!("../art/logicpack-2.png"),
            include_bytes!("../art/logicpack-3.png"),
        ],
    },
    Shown {
        id: "magnet",
        tint: Some([213, 219, 230]),
        square: include_bytes!("../art/magnet.png"),
        screens: &[
            include_bytes!("../art/magnet-1.png"),
            include_bytes!("../art/magnet-2.png"),
        ],
    },
    Shown {
        id: "mirror",
        tint: Some([196, 210, 255]),
        square: include_bytes!("../art/mirror.png"),
        screens: &[
            include_bytes!("../art/mirror-1.png"),
            include_bytes!("../art/mirror-2.png"),
        ],
    },
    Shown {
        id: "morse",
        tint: Some([247, 224, 140]),
        square: include_bytes!("../art/morse.png"),
        screens: &[include_bytes!("../art/morse-1.png")],
    },
    Shown {
        id: "musicstand",
        tint: Some([239, 227, 200]),
        square: include_bytes!("../art/musicstand.png"),
        screens: &[
            include_bytes!("../art/musicstand-1.png"),
            include_bytes!("../art/musicstand-2.png"),
            include_bytes!("../art/musicstand-3.png"),
        ],
    },
    Shown {
        id: "needles",
        tint: Some([240, 201, 212]),
        square: include_bytes!("../art/needles.png"),
        screens: &[
            include_bytes!("../art/needles-1.png"),
            include_bytes!("../art/needles-2.png"),
            include_bytes!("../art/needles-3.png"),
        ],
    },
    Shown {
        id: "nonograms",
        tint: Some([227, 211, 243]),
        square: include_bytes!("../art/nonograms.png"),
        screens: &[
            include_bytes!("../art/nonograms-1.png"),
            include_bytes!("../art/nonograms-2.png"),
            include_bytes!("../art/nonograms-3.png"),
        ],
    },
    Shown {
        id: "panels",
        tint: Some([207, 230, 218]),
        square: include_bytes!("../art/panels.png"),
        screens: &[
            include_bytes!("../art/panels-1.png"),
            include_bytes!("../art/panels-2.png"),
        ],
    },
    Shown {
        id: "paperterm",
        tint: Some([205, 216, 207]),
        square: include_bytes!("../art/paperterm.png"),
        screens: &[
            include_bytes!("../art/paperterm-1.png"),
            include_bytes!("../art/paperterm-2.png"),
        ],
    },
    Shown {
        id: "parlor",
        tint: Some([191, 224, 196]),
        square: include_bytes!("../art/parlor.png"),
        screens: &[
            include_bytes!("../art/parlor-1.png"),
            include_bytes!("../art/parlor-2.png"),
            include_bytes!("../art/parlor-3.png"),
        ],
    },
    Shown {
        id: "parser",
        tint: Some([217, 208, 232]),
        square: include_bytes!("../art/parser.png"),
        screens: &[include_bytes!("../art/parser-1.png")],
    },
    Shown {
        id: "post",
        tint: Some([243, 220, 196]),
        square: include_bytes!("../art/post.png"),
        screens: &[
            include_bytes!("../art/post-1.png"),
            include_bytes!("../art/post-2.png"),
            include_bytes!("../art/post-3.png"),
        ],
    },
    Shown {
        id: "pubquiz",
        tint: Some([246, 217, 160]),
        square: include_bytes!("../art/pubquiz.png"),
        screens: &[
            include_bytes!("../art/pubquiz-1.png"),
            include_bytes!("../art/pubquiz-2.png"),
            include_bytes!("../art/pubquiz-3.png"),
        ],
    },
    Shown {
        id: "readeck",
        tint: Some([210, 228, 212]),
        square: include_bytes!("../art/readeck.png"),
        screens: &[
            include_bytes!("../art/readeck-1.png"),
            include_bytes!("../art/readeck-2.png"),
        ],
    },
    Shown {
        id: "readlater",
        tint: Some([220, 220, 242]),
        square: include_bytes!("../art/readlater.png"),
        screens: &[
            include_bytes!("../art/readlater-1.png"),
            include_bytes!("../art/readlater-2.png"),
        ],
    },
    Shown {
        id: "rss",
        tint: Some([247, 213, 174]),
        square: include_bytes!("../art/rss.png"),
        screens: &[
            include_bytes!("../art/rss-1.png"),
            include_bytes!("../art/rss-2.png"),
        ],
    },
    Shown {
        id: "rss-miniflux",
        tint: Some([230, 221, 196]),
        square: include_bytes!("../art/rss-miniflux.png"),
        screens: &[
            include_bytes!("../art/rss-miniflux-1.png"),
            include_bytes!("../art/rss-miniflux-2.png"),
        ],
    },
    Shown {
        id: "sidekick",
        tint: Some([211, 220, 234]),
        square: include_bytes!("../art/sidekick.png"),
        screens: &[
            include_bytes!("../art/sidekick-1.png"),
            include_bytes!("../art/sidekick-2.png"),
            include_bytes!("../art/sidekick-3.png"),
        ],
    },
    Shown {
        id: "stash",
        tint: Some([226, 220, 234]),
        square: include_bytes!("../art/stash.png"),
        screens: &[
            include_bytes!("../art/stash-1.png"),
            include_bytes!("../art/stash-2.png"),
            include_bytes!("../art/stash-3.png"),
        ],
    },
    Shown {
        id: "sudoku",
        tint: Some([201, 220, 245]),
        square: include_bytes!("../art/sudoku.png"),
        screens: &[
            include_bytes!("../art/sudoku-1.png"),
            include_bytes!("../art/sudoku-2.png"),
        ],
    },
    Shown {
        id: "syncthing",
        tint: Some([203, 228, 234]),
        square: include_bytes!("../art/syncthing.png"),
        screens: &[
            include_bytes!("../art/syncthing-1.png"),
            include_bytes!("../art/syncthing-2.png"),
        ],
    },
    Shown {
        id: "tailscale",
        tint: Some([218, 218, 218]),
        square: include_bytes!("../art/tailscale.png"),
        screens: &[
            include_bytes!("../art/tailscale-1.png"),
            include_bytes!("../art/tailscale-2.png"),
        ],
    },
    Shown {
        id: "tictactoe",
        tint: Some([245, 208, 204]),
        square: include_bytes!("../art/tictactoe.png"),
        screens: &[
            include_bytes!("../art/tictactoe-1.png"),
            include_bytes!("../art/tictactoe-2.png"),
        ],
    },
    Shown {
        id: "todo",
        tint: Some([245, 230, 174]),
        square: include_bytes!("../art/todo.png"),
        screens: &[
            include_bytes!("../art/todo-1.png"),
            include_bytes!("../art/todo-2.png"),
        ],
    },
    Shown {
        id: "vault",
        tint: Some([223, 228, 196]),
        square: include_bytes!("../art/vault.png"),
        screens: &[
            include_bytes!("../art/vault-1.png"),
            include_bytes!("../art/vault-2.png"),
            include_bytes!("../art/vault-3.png"),
        ],
    },
    Shown {
        id: "verses",
        tint: Some([234, 215, 230]),
        square: include_bytes!("../art/verses.png"),
        screens: &[
            include_bytes!("../art/verses-1.png"),
            include_bytes!("../art/verses-2.png"),
            include_bytes!("../art/verses-3.png"),
        ],
    },
    Shown {
        id: "zotero-reader",
        tint: Some([207, 220, 230]),
        square: include_bytes!("../art/zotero-reader.png"),
        screens: &[include_bytes!("../art/zotero-reader-1.png")],
    },
];
