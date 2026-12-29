//! Tests of what commands and keys make of an editable text. `[` and `]` stand
//! for the two ends of what is marked.

use crate::frame_tests::shown_with;
use crate::typing::{key_down, key_up, Key};
use crate::{LivePage, Options};

const MARK: &str = "function put(s) {
    host.innerHTML = s; host.focus();
    const w = document.createTreeWalker(host, NodeFilter.SHOW_TEXT);
    let a, b;
    for (let n; (n = w.nextNode());) {
      for (let i; (i = n.data.search(/[\\[\\]]/)) >= 0;) {
        if (n.data[i] == '[') a = [n, i]; else b = [n, i];
        n.deleteData(i, 1);
      }
    }
    getSelection().setBaseAndExtent(...a, ...b);
  }
  function now() { return host.innerHTML.replaceAll('\\u{A0}', '_').replaceAll('&nbsp;', '_'); }";

fn text(attributes: &str, body: &str) -> LivePage {
    let html =
        format!("<style>.pre {{ white-space: pre }}</style><div id=host {attributes}></div>");
    let mut p = shown_with(Options::default(), &html, "").0;
    p.eval(MARK).expect("the marks are put");
    p.eval(&format!("put({body:?})")).expect("the text is put");
    p
}
fn say(p: &mut LivePage, script: &str) -> String {
    p.eval(script).unwrap_or_else(|e| format!("{e:?}"))
}
/// What is left of a text after a command.
fn after(body: &str, command: &str) -> String {
    let mut p = text("contenteditable", body);
    let (name, value) = command.split_once(' ').unwrap_or((command, ""));
    say(
        &mut p,
        &format!("document.execCommand({name:?}, false, {value:?}); now()"),
    )
}
/// The same after a key, such as `Backspace` or `Alt+Backspace`.
fn pressed(body: &str, keys: &str) -> String {
    let mut p = text("contenteditable", body);
    let keys: Vec<Key> = keys
        .split('+')
        .map(|k| match k.len() {
            1 => Key::letter(k.chars().next().unwrap_or(' ')),
            _ => Key::named(k),
        })
        .collect();
    p.act(|vm| {
        for k in &keys {
            key_down(vm, k, false)?;
        }
        keys.iter().rev().try_for_each(|k| key_up(vm, k))
    });
    say(&mut p, "now()")
}

#[test]
fn a_word_goes_and_the_space_before_it_still_shows() {
    assert_eq!(
        pressed("abc <span>def</span> ghi[]", "Alt+Backspace"),
        "abc <span>def</span>_"
    );
}
#[test]
fn a_space_at_the_end_of_a_line_shows_when_it_is_typed() {
    assert_eq!(pressed("abc[]<br>", " "), "abc_");
    assert_eq!(pressed("abc<b>[]<br></b>", " "), "abc<b>_</b>");
    assert_eq!(pressed("[]", " "), "_");
    assert_eq!(pressed("a[] b", " "), "a_ b");
}

#[test]
fn a_mark_that_ends_inside_a_line_takes_only_what_it_holds() {
    assert_eq!(after("a[b]c", "delete"), "ac");
    assert_eq!(after("<p>a[b</p><p>c]d</p>", "delete"), "<p>ad</p>");
    assert_eq!(
        after("a <b>[b]</b> c", "delete"),
        "a&nbsp; c".replace("&nbsp;", "_")
    );
}
#[test]
fn two_paragraphs_become_one_from_either_side() {
    assert_eq!(after("<p>ab</p><p>[]cd</p>", "delete"), "<p>abcd</p>");
    assert_eq!(
        after("<p>ab[]</p><p>cd</p>", "forwardDelete"),
        "<p>abcd</p>"
    );
    assert_eq!(after("ab<br>[]cd", "delete"), "abcd");
}
#[test]
fn writing_takes_the_place_of_what_is_marked() {
    assert_eq!(after("a[b]c", "insertText xy"), "axyc");
    assert_eq!(after("<b>[ab]</b>", "insertText x"), "<b>x</b>");
}
#[test]
fn a_new_paragraph_and_a_new_line_part_the_text() {
    assert_eq!(after("<p>a[]b</p>", "insertParagraph"), "<p>a</p><p>b</p>");
    assert_eq!(after("<p>a[]b</p>", "insertLineBreak"), "<p>a<br>b</p>");
    assert_eq!(
        after("<ul><li>a[]b</li></ul>", "insertParagraph"),
        "<ul><li>a</li><li>b</li></ul>"
    );
}
#[test]
fn a_look_is_given_and_taken_back() {
    assert_eq!(after("a[b]c", "bold"), "a<b>b</b>c");
    assert_eq!(after("a<b>[b]</b>c", "bold"), "abc");
    assert_eq!(after("<b>a[b]c</b>", "bold"), "<b>a</b>b<b>c</b>");
    assert_eq!(after("a[b]c", "italic"), "a<i>b</i>c");
    assert_eq!(after("a<b><i>[b]</i></b>c", "removeFormat"), "abc");
}
#[test]
fn a_link_is_put_on_a_word_and_taken_off() {
    assert_eq!(after("a[b]c", "createLink /x"), "a<a href=\"/x\">b</a>c");
    assert_eq!(after("a<a href=\"/x\">[b]</a>c", "unlink"), "abc");
}
#[test]
fn blocks_become_headings_lists_and_quotes() {
    assert_eq!(after("<p>a[]b</p>", "formatBlock h2"), "<h2>ab</h2>");
    assert_eq!(
        after("<p>[a</p><p>b]</p>", "insertUnorderedList"),
        "<ul><li>a</li><li>b</li></ul>"
    );
    assert_eq!(
        after("<ol><li>[]a</li></ol>", "insertUnorderedList"),
        "<ul><li>a</li></ul>"
    );
}
#[test]
fn a_host_for_plain_text_takes_no_look() {
    let mut p = text("contenteditable=plaintext-only", "a[b]c");
    say(&mut p, "document.execCommand('bold')");
    assert_eq!(say(&mut p, "now()"), "abc");
    say(
        &mut p,
        "document.execCommand('insertHTML', false, '<i>x</i>')",
    );
    assert!(!say(&mut p, "now()").contains("<i>"));
}
#[test]
fn whole_lines_in_front_of_a_block_go_without_what_is_in_it() {
    let mut p = text("contenteditable class=pre", "abc\n[\n<div>]def</div>");
    say(&mut p, "document.execCommand('delete')");
    assert_eq!(
        say(&mut p, "now()").replace('\n', "|"),
        "abc|<div>def</div>"
    );
}
#[test]
fn nothing_outside_an_editable_text_is_changed() {
    let mut p = text("", "a[b]c");
    let did = "document.execCommand('delete') + ' ' + now()";
    assert_eq!(say(&mut p, did), "false abc");
}
#[test]
fn a_whole_document_can_be_written_in() {
    let mut p = text("", "a[b]c");
    say(&mut p, "document.designMode = 'on'; put('a[b]c')");
    let did = "document.execCommand('delete') + ' ' + now()";
    assert_eq!(say(&mut p, did), "true ac");
}
