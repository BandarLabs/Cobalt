//! What is asked of the archive and what is read out of its answers, which
//! are here as it gave them, but for most of the fields nothing reads.
use super::*;

const FOUND: &[u8] = br#"{"responseHeader":{"status":0,"QTime":55},"response":{"numFound":23,"start":0,"docs":[
{"creator":"Laura Lee Hope","identifier":"story_candy_rabbit_cs_librivox","runtime":"1:32:44","title":"The Story of a Candy Rabbit"},
{"creator":["Margery Williams","Someone Else"],"identifier":"velveteenduet_librivox","runtime":"22:44","title":"The Velveteen Rabbit"},
{"identifier":"1891_collection_bt_librivox","title":["1891  Collection"]},
{"identifier":"../etc","title":"Not an item"},
{"identifier":"untitled_librivox"}]}}"#;

fn files(of: &[(&str, &str, &str)]) -> Vec<u8> {
    let each: Vec<String> = of
        .iter()
        .map(|(name, format, size)| {
            format!(
                r#"{{"name":"{name}","source":"original","format":"{format}","size":"{size}"}}"#
            )
        })
        .collect();
    format!(r#"{{"result":[{}]}}"#, each.join(",")).into_bytes()
}

fn parts(of: &[(&str, u32)]) -> Vec<String> {
    let of: Vec<(&str, &str, String)> = of
        .iter()
        .map(|(name, size)| (*name, "Audiobook", size.to_string()))
        .collect();
    let of: Vec<_> = of.iter().map(|(a, b, c)| (*a, *b, c.as_str())).collect();
    let read = read_files(&files(&of)).expect("a list of files");
    read.parts.into_iter().map(|part| part.name).collect()
}

fn about(words: &str) -> Option<String> {
    let answer = kobo_json::ObjectBuilder::new()
        .set("result", words)
        .build()
        .to_json();
    reader(answer.as_bytes())
}

#[test]
fn a_search_is_for_every_word_in_the_title_or_the_author_of_the_collection_alone() {
    let url = search_url("Austen  Emma", false).expect("an address");
    let asked = "collection%3Alibrivoxaudio%20AND%20mediatype%3Aaudio\
                 %20AND%20%28title%3A%22austen%22%20OR%20creator%3A%22austen%22%29\
                 %20AND%20%28title%3A%22emma%22%20OR%20creator%3A%22emma%22%29";
    assert!(url.contains(asked), "{url}");
    assert!(url.contains("downloads+desc") && url.ends_with("output=json"));
}

#[test]
fn nothing_that_is_typed_is_read_as_a_query_or_as_part_of_the_address() {
    for typed in [
        "x\") OR collection:(movies",
        "a&rows=9999#b",
        "\\\"* OR NOT title:[a TO z]~2^9",
        "war AND peace\nHost: elsewhere",
    ] {
        for near in [false, true] {
            let url = search_url(typed, near).expect("an address");
            let query = url
                .split_once("?q=")
                .and_then(|(_, rest)| rest.split_once("&fl"))
                .map(|(query, _)| query)
                .expect("a query");
            assert!(
                query
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"%-._~".contains(&byte)),
                "{query}"
            );
            assert_eq!(url.matches("rows=").count(), 1, "{url}");
            // Its own two fields for each word, and one collection.
            assert_eq!(query.matches("collection%3A").count(), 1, "{query}");
            let words = query.matches("%28title%3A").count();
            assert_eq!(query.matches("%3A").count(), 2 + words * 2, "{query}");
        }
    }
    assert!(search_url("war AND peace", false).is_some_and(|url| url.contains("%22and%22")));
}

#[test]
fn an_apostrophe_and_letters_of_any_script_are_kept_and_no_words_at_all_is_no_search() {
    let url = search_url("Alice\u{2019}s 'Brontë'", false).expect("an address");
    assert!(url.contains("%22alice%27s%22"), "{url}");
    assert!(url.contains("%22bront%C3%AB%22"), "{url}");
    assert_eq!(search_url(" -- ?! ", false), None);
    assert_eq!(search_url("", true), None);
}

#[test]
fn a_second_search_takes_words_a_letter_away_but_not_near_short_ones() {
    let url = search_url("poe sherlok alice's", true).expect("an address");
    assert!(url.contains("title%3A%22poe%22"), "{url}");
    assert!(url.contains("title%3Asherlok~1"), "{url}");
    assert!(url.contains("title%3Aalices~1"), "{url}");
}

#[test]
fn what_was_found_is_read_with_what_is_known_of_each_and_no_more() {
    let found = read_found(FOUND).expect("a list");
    assert_eq!(found.all, 23);
    let said: Vec<_> = found
        .hits
        .iter()
        .map(|hit| (hit.title.as_str(), hit.author.as_str(), hit.minutes))
        .collect();
    assert_eq!(
        said,
        [
            ("The Story of a Candy Rabbit", "Laura Lee Hope", 92),
            ("The Velveteen Rabbit", "Margery Williams", 22),
            ("1891 Collection", "", 0),
        ]
    );
}

#[test]
fn an_answer_that_is_not_a_list_is_told_from_an_empty_one() {
    let none = br#"{"response":{"numFound":0,"start":0,"docs":[]}}"#;
    assert_eq!(read_found(none), Some(Found::default()));
    assert_eq!(read_found(b"<html>Busy</html>"), None);
    assert_eq!(read_found(br#"{"error":"[QUERY] bad"}"#), None);
    assert_eq!(read_found(&[0xff, 0xfe]), None);
    assert_eq!(read_files(br#"{"error":"Couldn't locate item 'x'"}"#), None);
}

#[test]
fn a_length_is_read_however_it_was_written() {
    assert_eq!(minutes("10:17:59"), 617);
    assert_eq!(minutes("0:19:38"), 19);
    assert_eq!(minutes("16:31.09"), 991);
    assert_eq!(minutes("22:44"), 22);
    assert_eq!(minutes("0:45"), 1);
    assert_eq!(minutes("about an hour"), 0);
    assert_eq!(minutes("99999999999:00:00"), 0);
    assert_eq!(minutes(""), 0);
}

#[test]
fn a_whole_book_in_one_file_is_taken_with_its_cover() {
    let read = read_files(&files(&[
        ("Velveteen_Rabbit_1104.jpg", "JPEG", "119414"),
        ("Velveteen_Rabbit_1104_thumb.jpg", "JPEG Thumb", "53607"),
        ("__ia_thumb.jpg", "Item Tile", "19837"),
        ("velveteen_rabbit_librivox.m4b", "Audiobook", "13905422"),
        (
            "velveteenrabbit_01_williams_64kb.mp3",
            "64Kbps MP3",
            "13841244",
        ),
    ]))
    .expect("a list of files");
    assert_eq!(read.cover.as_deref(), Some("Velveteen_Rabbit_1104.jpg"));
    assert_eq!(
        read.parts,
        [Part {
            name: "velveteen_rabbit_librivox.m4b".into(),
            bytes: 13_905_422
        }]
    );
}

#[test]
fn a_cover_too_large_to_take_gives_way_to_the_small_one() {
    let read = read_files(&files(&[
        ("poster.jpg", "JPEG", "9000000"),
        ("__ia_thumb.jpg", "Item Tile", "19837"),
    ]))
    .expect("a list of files");
    assert_eq!(read.cover.as_deref(), Some("__ia_thumb.jpg"));
    assert!(read.parts.is_empty(), "a book in chapters alone has none");
}

#[test]
fn the_same_book_at_two_rates_is_offered_once() {
    assert_eq!(
        parts(&[
            ("AdventuresOfTomSawyer-32kb-Part1_librivox.m4b", 26_961_533),
            ("AdventuresOfTomSawyer-32kb-Part2_librivox.m4b", 23_771_096),
            ("AdventuresOfTomSawyer-64kb-Part1_librivox.m4b", 105_240_609),
            ("AdventuresOfTomSawyer-64kb-Part2_librivox.m4b", 92_759_966),
        ]),
        [
            "AdventuresOfTomSawyer-64kb-Part1_librivox.m4b",
            "AdventuresOfTomSawyer-64kb-Part2_librivox.m4b"
        ]
    );
    // The number of the part runs into the rate in these.
    assert_eq!(
        parts(&[
            ("CountOfMonteCristoPart1-32kb_librivox.m4b", 1),
            ("CountOfMonteCristoPart148kb_librivox.m4b", 1),
            ("CountOfMonteCristoPart2-32kb_librivox.m4b", 1),
            ("CountOfMonteCristoPart248kb_librivox.m4b", 1),
        ]),
        [
            "CountOfMonteCristoPart148kb_librivox.m4b",
            "CountOfMonteCristoPart248kb_librivox.m4b"
        ]
    );
    // And this is one file under two names.
    assert_eq!(
        parts(&[
            ("1601Conversation.m4b", 9),
            ("1601Conversation_librivox.m4b", 9)
        ]),
        ["1601Conversation.m4b"]
    );
}

#[test]
fn the_tenth_part_comes_after_the_second() {
    assert_eq!(
        parts(&[
            ("WarPart10.m4b", 1),
            ("WarPart1.m4b", 1),
            ("WarPart2.m4b", 1)
        ]),
        ["WarPart1.m4b", "WarPart2.m4b", "WarPart10.m4b"]
    );
}

#[test]
fn a_file_with_no_size_or_a_name_that_leads_elsewhere_is_left_out() {
    let read = read_files(&files(&[
        ("a.m4b", "Audiobook", ""),
        ("b.m4b", "Audiobook", "99999999999"),
        ("../c.m4b", "Audiobook", "9"),
        ("d.M4B", "Audiobook", "9"),
    ]))
    .expect("a list of files");
    let names: Vec<_> = read.parts.iter().map(|part| part.name.as_str()).collect();
    assert_eq!(names, ["d.M4B"]);
}

#[test]
fn who_reads_a_book_is_found_in_what_is_said_of_it() {
    let rabbit = "<a href=\"http://www.librivox.org\">Librivox</a> recording of <em>The \
                  Velveteen Rabbit</em> by Margery Williams.\n\nRead by Marlo Dianne\n\n\"What is \
                  REAL?\" asked the Rabbit";
    assert_eq!(about(rabbit).as_deref(), Some("Marlo Dianne"));
    assert_eq!(
        about("Penguin Island. Read by Michael Sirois. This novel is a satire.").as_deref(),
        Some("Michael Sirois")
    );
    assert_eq!(
        about("Read in English by Mark F. Smith. A dog").as_deref(),
        Some("Mark F. Smith")
    );
    assert_eq!(
        about("<div>Read by J. Hall</div>More").as_deref(),
        Some("J. Hall")
    );
    assert_eq!(
        about("Read by:\nChris Vee, Steve Andersen, Dandyrandy").as_deref(),
        None
    );
    assert_eq!(
        about("Read by Chris Vee, Steve Andersen and Sam Lipten.\n").as_deref(),
        Some("several readers")
    );
    assert_eq!(
        about("Read by LibriVox Volunteers.").as_deref(),
        Some("several readers")
    );
    assert_eq!(about("LibriVox recording of Emma."), None);
    assert_eq!(about(&format!("Read by {}", "a ".repeat(80))), None);
}

#[test]
fn an_address_holds_whatever_a_file_is_called() {
    assert_eq!(
        file_url("a_book_librivox/Part 1 & more?.m4b"),
        "https://archive.org/download/a_book_librivox/Part%201%20%26%20more%3F.m4b"
    );
}
