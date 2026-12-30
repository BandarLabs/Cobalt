Vendored dom_smoothie 0.20.0 from the locked registry release. Original MIT licence retained in LICENSE.

Cobalt changes:

- `is_video_url` in src/matching.rs reads the bytes before a found video domain with `str::get` instead of slicing. Slicing panicked when a letter of two or more bytes stood within six bytes before the domain, for example an embed titled "Видео youtube.com". Browse runs this extractor on any page for Export to Reader, and release builds abort on panic, so one such page closed Browse. The result for every input that did not panic is unchanged.
- `should_clean_conditionally` in src/prep_article.rs keeps any box with a paragraph of prose directly in it, or with prose further in for at least half of its text (120 characters or more, less than half of them links, or less than four fifths when it ends as a sentence does; from 60 characters for a sentence with less than three fifths), and counts the commas of Arabic, Chinese and Japanese beside the Latin one. It dropped a box with more than a fifth of its text in links unless it had ten Latin commas, so an encyclopedia's opening paragraph, which links a good part of its words, went missing, and more often in scripts with a comma of their own. The tests are in crates/kobo-article (extract.rs, `a_paragraph_full_of_links_is_still_part_of_the_story`).
- The published crate's tests and their [[test]] entries are left out: they read fixture pages the published crate does not include. The regression test lives in crates/kobo-article (extract.rs, `a_video_site_named_just_after_a_non_latin_letter_does_not_stop_extraction`).
- Cargo.toml gains an empty `[workspace]` so the crate builds as its own package; it is patched in, not a workspace member.

No other source is changed.
