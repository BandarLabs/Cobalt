# Habits

An offline habit tracker with daily and weekday schedules and streaks.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/done.png" alt="Track, with the last seven days and today's habits"><br>Track, with the last seven days and today's habits</td>
<td width="50%" valign="top"><img width="300" src="screenshots/month.png" alt="One habit's month, a square to a day"><br>One habit's month, a square to a day</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/streaks.png" alt="Current and best streaks"><br>Current and best streaks</td>
<td width="50%" valign="top"><img width="300" src="screenshots/edit.png" alt="How often a habit is due"><br>How often a habit is due</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/stats.png" alt="This week's completions on Stats"><br>This week's completions on Stats</td>
<td width="50%" valign="top"><img width="300" src="screenshots/export.png" alt="A backup ready for a paired computer"><br>A backup ready for a paired computer</td>
</tr>
</table>

## Features

- Daily and weekday habits, with streaks and weekly statistics.
- Days turn over at the reader's own midnight. The strip on the Track tab
  holds the last seven days. Tap one to mark or skip its habits, so one done
  late at night or forgotten until morning still counts.
- Tap a habit on the Streaks tab to see it month by month, and to put a day
  right.
- A habit's menu on Track skips it for the day. A missed day breaks a streak;
  a skipped day keeps it.
- Habits and completions stay on the reader. There is no account and nothing
  is uploaded.
- **Settings**, at the foot of the Stats tab, holds the backup. **Export a
  backup** exports a verified text copy for a paired computer.
- **Import a backup** reads a backup from the shelf. **Replace habits on this
  reader** removes the habits here first. **Merge with habits on this reader**
  keeps them and adds days from the backup when a habit's name matches.
  Nothing changes until you confirm.

## Permissions

None. Habits runs offline.

## Development

```sh
cargo test -p kobo-habits
python3 scripts/check-apps-sim.py habits
```

The simulator check builds the app, opens it in a fresh simulator and plays
`drive.kobo`. `scripts/quality/check-habits-sim.py` walks
the whole app, backup and restart included.
