use crate::extract::{paragraphs, Reading};

/// The names each person has, in a story that says these lines over and over
/// in three chapters.
fn cast(lines: &[&str]) -> Vec<Vec<String>> {
    cast_of(20, lines)
}

/// The same with so many times to a chapter.
fn cast_of(times: usize, lines: &[&str]) -> Vec<Vec<String>> {
    let mut text = String::new();
    for chapter in 1..=3 {
        text += &format!("CHAPTER {chapter}\n\n");
        for _ in 0..times {
            for line in lines {
                text += line;
                text += "\n\nIt rained all day, and the road was wet.\n\n";
            }
        }
    }
    let mut reading = Reading::new(paragraphs(&text));
    while reading.step().is_some() {}
    reading
        .take()
        .people
        .into_iter()
        .map(|person| person.names.into_iter().map(|(_, name)| name).collect())
        .collect()
}

#[test]
fn two_names_always_near_and_never_in_one_sentence_are_one_person() {
    let found = cast(&[
        "Hugh Sutherland took his hat and went out. Hugh smiled at Margaret Elginbrod.",
        "\u{201c}Come in,\u{201d} said Mr. Sutherland. He shut the door and sat down.",
        "\u{201c}Never,\u{201d} cried Hugh. He turned his face away.",
        "Margaret Elginbrod looked up at Mr. Sutherland, and she laughed.",
    ]);
    assert_eq!(found.len(), 2, "{found:?}");
}

#[test]
fn a_child_nobody_calls_son_or_daughter_is_not_joined_to_the_father() {
    let found = cast(&[
        "\u{201c}Come in,\u{201d} said Mr. Dedalus. He shut the door and sat down.",
        "Dilly Dedalus stood in the street. \u{201c}Never,\u{201d} said Dilly.",
        "Stephen Dedalus sat with Mr. Dedalus. \u{201c}Always,\u{201d} said Stephen Dedalus.",
        "Stephen Dedalus smiled at Dilly Dedalus.",
    ]);
    assert_eq!(found.len(), 3, "{found:?}");
}

#[test]
fn a_husband_and_a_wife_who_meet_in_the_same_sentences_stay_two() {
    let found = cast(&[
        "Mr. Clonbrony smiled at Lady Clonbrony, and she took his arm.",
        "\u{201c}Never,\u{201d} said Lady Clonbrony. She turned her face away.",
        "\u{201c}Always,\u{201d} said Mr. Clonbrony. He shut the door.",
    ]);
    assert_eq!(found.len(), 2, "{found:?}");
}

#[test]
fn a_title_that_goes_with_a_first_name_joins_the_long_name_to_the_short() {
    let found = cast(&[
        "\u{201c}Come in,\u{201d} said Sir Terence. He shut the door.",
        "Sir Terence O'Fay took his hat and smiled.",
        "\u{201c}Never,\u{201d} said Sir Terence. He turned his face away.",
    ]);
    assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn a_famous_writer_is_in_the_story_only_when_seen_to_act_in_it() {
    let reader = "\u{201c}Come in,\u{201d} said Harold Lee. He shut the door.";
    let read = cast(&[reader, "He had a volume of Mr. Addison open on the table."]);
    assert_eq!(read.len(), 1, "{read:?}");
    let met = cast(&[
        reader,
        "\u{201c}Good day,\u{201d} said Mr. Addison. He took his hat and smiled.",
    ]);
    assert_eq!(met.len(), 2, "{met:?}");
}

#[test]
fn a_master_as_a_servant_says_it_is_a_title_and_not_somebody() {
    let found = cast(&[
        "\u{201c}Mas'r is out,\u{201d} said Harold Lee. He shut the door.",
        "Mas\u{2019}r George took his hat and smiled. \u{201c}Never,\u{201d} said Mas\u{2019}r.",
    ]);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        !found.concat().iter().any(|name| name.len() < 6),
        "{found:?}"
    );
}

#[test]
fn a_sentence_with_an_insult_in_it_introduces_nobody() {
    let mut reading = Reading::new(paragraphs(
        &"CHAPTER 1\n\nMr. Lee was a man who called people darkies. He sat down.\n\n\
          \u{201c}Come in,\u{201d} said Mr. Lee. He shut the door.\n\n"
            .repeat(20),
    ));
    while reading.step().is_some() {}
    let novel = reading.take();
    assert_eq!(novel.people.len(), 1);
    assert!(novel.people[0]
        .quotes
        .iter()
        .all(|(_, text)| !text.contains("darkies")));
}

#[test]
fn a_surname_two_of_a_family_might_be_called_by_goes_to_neither() {
    let found = cast(&[
        "Martin Chuzzlewit took his hat. Martin smiled at Jonas Chuzzlewit.",
        "\u{201c}Come in,\u{201d} said Mr. Chuzzlewit. He shut the door and sat down.",
        "Jonas Chuzzlewit asked for the letter, and Jonas laughed at Martin.",
    ]);
    let titled = found
        .iter()
        .find(|names| names.iter().any(|name| name == "Mr. Chuzzlewit"))
        .expect("Mr. Chuzzlewit");
    assert_eq!(titled.len(), 1, "{found:?}");
}

#[test]
fn two_of_one_surname_with_first_names_of_their_own_stay_two() {
    let found = cast(&[
        "John Clayton took his hat. \u{201c}Never,\u{201d} said Clayton, and he sat down.",
        "\u{201c}Come in,\u{201d} said William Clayton. He shut the door and sat down.",
    ]);
    assert_eq!(found.len(), 2, "{found:?}");
}

#[test]
fn a_king_whose_reign_tells_the_year_is_not_in_the_story() {
    let found = cast_of(
        2,
        &[
            "\u{201c}Come in,\u{201d} said Harold Lee. He shut the door.",
            "The house was older than King George.",
        ],
    );
    assert_eq!(found.len(), 1, "{found:?}");
    let found = cast_of(
        2,
        &[
            "\u{201c}Come in,\u{201d} said Harold Lee. He shut the door.",
            "\u{201c}Rise,\u{201d} said King George. He took his hat and smiled.",
        ],
    );
    assert_eq!(found.len(), 2, "{found:?}");
}

#[test]
fn a_first_name_one_person_has_is_theirs_whatever_is_put_before_it() {
    let found = cast(&[
        "\u{201c}Come in,\u{201d} said Aunt Jessie. She shut the door and sat down.",
        "Miss Jessie smiled at Uncle Mac. \u{201c}Never,\u{201d} said Jessie Campbell.",
        "\u{201c}Always,\u{201d} said Uncle Mac. He took his hat.",
    ]);
    assert_eq!(found.len(), 2, "{found:?}");
}

#[test]
fn a_name_sentences_go_on_from_with_he_is_a_person_and_one_they_do_not_is_not() {
    let found = cast(&[
        "\u{201c}Come in,\u{201d} said Harold Lee. He shut the door.",
        "\u{201c}Go on,\u{201d} said Spitz. The others were afraid.",
        "It was all one to Spitz, and he took his time over it.",
        "There was a coat for Spitz, which he did not want.",
        "The Spitz way was the old way, and the road was long.",
        "The poor of Marlby were cold. In Marlby the shops shut at six.",
    ]);
    let names = found.concat();
    assert!(names.contains(&"Spitz".to_owned()), "{found:?}");
    assert!(!names.contains(&"Marlby".to_owned()), "{found:?}");
}

#[test]
fn a_month_is_somebody_once_the_book_gives_it_a_surname() {
    let month =
        ["\u{201c}Come in,\u{201d} said Harold Lee. He came back in May, and May was cold."];
    let found = cast(&month);
    assert_eq!(found.len(), 1, "{found:?}");
    let found = cast(&[
        month[0],
        "\u{201c}Come in,\u{201d} said May Welland. She shut the door.",
        "\u{201c}Never,\u{201d} said May. She smiled at Harold.",
    ]);
    let names = found.concat();
    assert!(names.contains(&"May Welland".to_owned()), "{found:?}");
    assert!(names.contains(&"May".to_owned()), "{found:?}");
}

#[test]
fn bart_is_a_surname_after_miss_and_a_baronet_after_a_comma() {
    let found = cast(&[
        "\u{201c}Come in,\u{201d} said Miss Bart. She shut the door.",
        "\u{201c}Never,\u{201d} said Lily Bart. She took her gloves.",
        "\u{201c}Always,\u{201d} said Sir Harold Lee, Bart. He smiled.",
    ]);
    let names = found.concat();
    assert!(names.contains(&"Lily Bart".to_owned()), "{found:?}");
    assert!(!names.contains(&"Bart".to_owned()), "{found:?}");
}

#[test]
fn somebody_named_after_an_inn_is_not_lost_when_the_inn_takes_the_name() {
    let mut lines = vec![
        "\u{201c}Come in,\u{201d} said Hugh. He shut the door.",
        "\u{201c}Never,\u{201d} said Hugh. He laughed and took his hat.",
        "\u{201c}Always,\u{201d} said Hugh. He smiled at the fire.",
        "Hugh had come from the Maypole, and Hugh would go to the Maypole again.",
        "They called him Maypole Hugh.",
    ];
    lines.extend(["\u{201c}Go on,\u{201d} said Hugh. He sat down."; 6]);
    let found = cast(&lines);
    assert!(found.concat().contains(&"Hugh".to_owned()), "{found:?}");
    let bare = found.iter().any(|names| names[0] == "Hugh");
    assert!(bare, "{found:?}");
}
