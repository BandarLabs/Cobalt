//! One play set in each of the ways the files of Project Gutenberg have, and
//! what is read out of it.

use super::writer::marks;
use super::{read, Edition};

/// Enough of a play for the rules to see who speaks: two people, over and
/// over, each time in the form that `set` gives a name and words.
fn conversation(set: impl Fn(&str, &str) -> String) -> String {
    let lines = [
        ("ANNA", "The boat is late again tonight."),
        ("PETER", "It was late the night he left."),
        ("ANNA", "You counted the hours, then."),
        ("PETER", "I count them every night."),
        ("ANNA", "And what do they come to?"),
        ("PETER", "To this same window, Anna."),
        ("ANNA", "Shut it. The lamp is going out."),
        ("PETER", "Let it go out."),
    ];
    let mut file = String::from("ACT I\n\nSCENE I. A room over the harbour.\n\n");
    for (name, words) in lines {
        file.push_str(&set(name, words));
        file.push_str("\n\n");
    }
    file
}

fn text(file: &str) -> String {
    text_with(&Edition::default(), file)
}

fn text_with(edition: &Edition<'_>, file: &str) -> String {
    read(edition, file).expect("the play is read").text
}

/// The words after a name, for every time it speaks.
fn said_by<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let mark = format!("@{name}");
    let lines: Vec<&str> = text.lines().collect();
    lines
        .windows(2)
        .filter(|pair| pair[0] == mark)
        .map(|pair| pair[1])
        .collect()
}

fn assert_both_speak(text: &str) {
    assert_eq!(said_by(text, "Anna").len(), 4, "{text}");
    assert_eq!(said_by(text, "Peter").len(), 4, "{text}");
    assert_eq!(
        said_by(text, "Anna")[0],
        "The boat is late again tonight.",
        "{text}"
    );
    assert!(text.contains("= Act I\n"), "{text}");
    assert!(text.contains("A room over the harbour"), "{text}");
}

#[test]
fn a_name_in_capitals_alone_on_a_line_speaks_the_lines_under_it() {
    assert_both_speak(&text(&conversation(|name, words| {
        format!("{name}.\n{words}")
    })));
}

#[test]
fn a_name_in_capitals_before_the_words_is_the_speaker() {
    assert_both_speak(&text(&conversation(|name, words| {
        format!("{name}. {words}")
    })));
}

#[test]
fn a_name_in_italic_before_the_words_is_the_speaker() {
    assert_both_speak(&text(&conversation(|name, words| {
        let small = name.to_lowercase();
        format!("_{}{}._ {words}", &name[..1], &small[1..])
    })));
}

#[test]
fn a_name_in_small_letters_with_a_colon_is_the_speaker() {
    assert_both_speak(&text(&conversation(|name, words| {
        let small = name.to_lowercase();
        format!("{}{}: {words}", &name[..1], &small[1..])
    })));
}

#[test]
fn a_name_joined_to_the_words_by_two_dashes_is_the_speaker() {
    assert_both_speak(&text(&conversation(|name, words| {
        format!("{name}--{words}")
    })));
}

#[test]
fn a_direction_after_a_name_is_kept_apart_from_what_is_said() {
    let file = conversation(|name, words| format!("{name}. {words}"))
        + "ANNA (_closing the window_). There.\n\nPETER [aside]: She is afraid.\n";
    let text = text(&file);
    assert!(
        said_by(&text, "Anna").contains(&"[closing the window] There."),
        "{text}"
    );
    assert!(
        said_by(&text, "Peter").contains(&"[aside] She is afraid."),
        "{text}"
    );
}

#[test]
fn a_direction_after_a_name_may_run_over_the_end_of_the_line() {
    let file = conversation(|name, words| format!("{name}. {words}"))
        + "ANNA (going to the lamp and turning it\nlower and lower until the room is dark). Now.\n";
    let text = text(&file);
    let last = said_by(&text, "Anna").pop().expect("Anna speaks");
    assert!(last.ends_with("until the room is dark] Now."), "{text}");
}

#[test]
fn a_paragraph_in_brackets_is_a_direction_and_nobody_says_it() {
    let file = conversation(|name, words| format!("{name}. {words}"))
        + "[_The lamp goes out._]\n\nANNA. Peter?\n";
    let text = text(&file);
    assert!(text.contains("\n> The lamp goes out."), "{text}");
}

#[test]
fn a_paragraph_that_tells_what_people_do_is_a_direction_without_brackets() {
    let file = conversation(|name, words| format!("{name}. {words}"))
        + "She goes to the window and looks out over the harbour for some time.\n\nANNA. Peter?\n";
    let text = text(&file);
    assert!(text.contains("\n> She goes to the window"), "{text}");
}

#[test]
fn a_name_that_is_set_another_way_once_is_still_the_speaker() {
    let file = conversation(|name, words| format!("{name}. {words}"))
        + "Peter. That is the boat now.\n\nANNA. Yes.\n";
    let text = text(&file);
    assert!(
        said_by(&text, "Peter").contains(&"That is the boat now."),
        "{text}"
    );
}

#[test]
fn a_name_the_edition_prints_in_two_ways_is_one_person() {
    let file = conversation(|name, words| format!("{name}. {words}"))
        + "PET. That is the boat now.\n\nPET. It is.\n\nPET. Come.\n\nANNA. Yes.\n";
    let same = [("Pet", "Peter")];
    let edition = Edition {
        same: &same,
        ..Edition::default()
    };
    let text = text_with(&edition, &file);
    assert_eq!(said_by(&text, "Peter").len(), 7, "{text}");
    assert!(!text.contains("@Pet\n"), "{text}");
}

#[test]
fn the_contents_and_the_licence_of_the_file_are_not_part_of_the_play() {
    let file = format!(
        "*** START OF THE PROJECT GUTENBERG EBOOK THE WINDOW ***\n\nCONTENTS\n\nACT I\n\nACT II\n\n{}\
         *** END OF THE PROJECT GUTENBERG EBOOK THE WINDOW ***\n\nANNA. Not in the play.\n",
        conversation(|name, words| format!("{name}. {words}"))
    );
    let text = text(&file);
    assert_both_speak(&text);
    assert!(!text.contains("Not in the play"), "{text}");
    assert!(!text.contains("Act II"), "{text}");
}

#[test]
fn verse_keeps_its_lines_and_prose_is_joined() {
    let verse = conversation(|name, words| format!("{name}.\n{words}"))
        + "ANNA.\nThe tide goes out and takes the harbour lights\nAnd leaves the boats to lean \
           upon the sand,\nAnd nobody has come along the wall\nTo ask me what I wait for, or \
           for whom.\n\nPETER.\nI came along the wall an hour ago because the lamp\nwas burning \
           and because I knew that you would still be\nsitting here and would not have had \
           anything to eat.\n";
    let text = text(&verse);
    assert!(
        text.contains("The tide goes out and takes the harbour lights\nAnd leaves the boats"),
        "{text}"
    );
    assert!(text.contains("because the lamp was burning"), "{text}");
}

#[test]
fn a_book_that_begins_its_first_act_under_the_title_still_has_one() {
    let file = conversation(|name, words| format!("{name}. {words}"))
        .replace("ACT I\n\nSCENE I. A room over the harbour.\n\n", "")
        + "ACT II\n\n"
        + &conversation(|name, words| format!("{name}. {words}"))
            .replace("ACT I\n\nSCENE I. A room over the harbour.\n\n", "");
    let text = text(&file);
    assert!(text.contains("= Act I\n"), "{text}");
    assert!(text.contains("= Act II\n"), "{text}");
}

#[test]
fn a_file_in_which_nobody_speaks_is_refused_with_a_reason() {
    let reason = read(
        &Edition::default(),
        "It was a long winter.\n\nNobody came.\n",
    );
    assert!(reason.is_err());
}

#[test]
fn the_marks_of_a_typewriter_are_set_as_print() {
    assert_eq!(
        marks("\"It's late,\" she said--and went."),
        "“It’s late,” she said—and went."
    );
}

#[test]
fn a_list_of_the_persons_between_the_prologue_and_the_play_is_left_out() {
    let file = "PROLOGUE.\n\nThe harbour is an old one, and this is an old story.\n\n\
                DRAMATIS PERSONAE\n\nANNA.\nPETER.\n\n\n\n"
        .to_owned()
        + &conversation(|name, words| format!("{name}. {words}"));
    let text = text(&file);
    assert_both_speak(&text);
    assert!(!text.contains("DRAMATIS"), "{text}");
}

#[test]
fn a_name_in_the_middle_of_a_direction_does_not_speak() {
    let file = conversation(|name, words| format!("{name}. {words}"))
        + "_The door opens. The_ CLERK _comes in followed by_ ANNA _and_\n\
           PETER. _They are both past fifty._\n\nANNA. Good evening.\n\n\
           PETER _is at the window with his back to them._\n";
    let text = text(&file);
    assert_eq!(said_by(&text, "Peter").len(), 4, "{text}");
}

#[test]
fn a_large_first_letter_is_joined_to_its_word() {
    let file = conversation(|name, words| format!("{name}.\n{words}"))
        .replace("The boat is late again", "T he boat is late again");
    assert_both_speak(&text(&file));
}

#[test]
fn a_motto_in_capitals_inside_a_speech_does_not_speak() {
    let file = conversation(|name, words| format!("{}. {words}\n\n", name.to_uppercase()));
    let text = text(&file.replacen(
        "tonight.\n\n",
        "tonight.\nThe first wrote up in his shop IF GOD GAVE THE\nHAND, LET NOT MAN WITHHOLD: ALL HAVE IT.\n\n",
        1,
    ));
    assert!(!text.contains("@Hand"), "{text}");
    assert!(text.contains("LET NOT MAN"), "{text}");
}
