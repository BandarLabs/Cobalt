# Stash

Read your Obsidian Web Clipper saves on the reader, mark them read, and tag
them. Sync read status and new tags back to your notes from your computer.
For a searchable, read-only copy of a whole vault, use [Vault](../vault/README.md).

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/home.png" alt="Unread clippings, newest published first"><br>Unread clippings, newest published first</td>
<td width="50%" valign="top"><img width="300" src="screenshots/note.png" alt="A clipped article, with its tags under the text"><br>A clipped article, with its tags under the text</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/filter.png" alt="Read state and tag filters"><br>Read state and tag filters</td>
<td width="50%" valign="top"></td>
</tr>
</table>

## Features

- A queue of the articles you clipped, unread first. Narrow it to Read or All,
  filter by tag, and sort by published or created date.
- A note has the whole panel and is set for reading. Long notes load a page
  ahead of you as you turn them.
- Mark a note read or add a tag from the note. Changes queue on the reader
  while you are offline. If the queue fills, sync before trying the new change again.
- Open Stash again after pushing and the queue refreshes, with the note you
  were reading kept where it was.

## Setup

Use Stash 0.1.1 or later and Cobalt 0.3.83 or later on both the reader and
computer. Set up your reader once over USB with `kobo setup`. Use the same
Web Clipper folder each time. Replace `~/Vault/Clippings` with its path.

```sh
kobo stash sync ~/Vault/Clippings --dry-run
kobo stash sync ~/Vault/Clippings
```

The first sync sends your folder. After reading, leave Stash, preview the
changes and run sync again. It updates only `read` and added `tags` in the
front matter of unchanged Markdown notes. It then mirrors the folder to the
reader. Only changed note bodies are transferred. Removing a note from this
folder removes its reader copy on the next push or sync. Reopen Stash to
refresh the list and clear changes your notes now reflect.

Sync skips changed, missing or older notes without a matching snapshot. It
also skips edits it cannot safely apply, such as tags in a complex YAML
structure. Other notes still sync. Review the reported files and use
`kobo export --app stash --out ~/Downloads` to collect the changes as a
JSON text file. Apply any changes you want to keep by hand and push again.
Use this approach for changes made before upgrading, too.

To send a folder without writing to your notes, run
`kobo stash push ~/Vault/Clippings`. Notes with bodies larger than 1 MiB
are skipped with a warning. Commands use the reader saved by `kobo setup`.
Add `--reader NAME`, `--device IP` or `--sim` to choose another target.

## Permissions

None. Stash runs offline.

## Development

```sh
cargo test -p kobo-stash -p kobo-cli
python3 scripts/check-apps-sim.py stash
```

## Credits

[Teon L Brooks](https://github.com/teonbrooks) contributed
[Stash and its original push and export workflow](https://github.com/BandarLabs/Cobalt/pull/196).
He also created [Cobalt Clippings Sync](https://github.com/teonbrooks/cobalt-clippings-sync)
for scheduled sync in Obsidian. Version 0.1.0 uses the earlier Clippings
commands. The built-in command runs on demand without a plugin.

Markdown is parsed with `pulldown-cmark` (MIT). Stash is unofficial and not
affiliated with Obsidian or Dynalist Inc.
