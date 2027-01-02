# Kitchen Card

A read-only [Mealie](https://mealie.io/) companion for cooking one step at a
time.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/tonight.png" alt="Tonight's recipe card"><br>Tonight's recipe card</td>
<td width="50%" valign="top"><img width="300" src="screenshots/cooking.png" alt="Cooking, one step at a time"><br>Cooking, one step at a time</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/ingredients.png" alt="Ingredients, ticked off as you go"><br>Ingredients, ticked off as you go</td>
<td width="50%" valign="top"><img width="300" src="screenshots/browse.png" alt="Every synced recipe, available offline"><br>Every synced recipe, available offline</td>
</tr>
</table>

The recipes shown are from *The Boston Cooking-School Cook Book* by Fannie
Merritt Farmer (1896), which is in the public domain.

## Features

- Pick tonight's recipe and cook one large instruction at a time.
- Tap the left or right side of the screen to move between steps. The
  Ingredients tab is always one tap away, and its lines tick off as you go.
- Set the servings from 1 to 12 before you cook, and ingredient amounts
  scale to match.
- The chosen recipe and servings stay available offline.
- Read-only. Kitchen Card does not edit recipes, meal plans or shopping lists.

## Setup

1. Set up the reader once over USB, if you have not already: `kobo setup`.
2. In Mealie, create an API token.
3. Connect from your computer:

   ```sh
   kobo connect kitchencard
   ```

   It asks for the Mealie address and the token, checks them, and sets the
   app up. Open Kitchen Card, or tap **Check again**.

The runtime attaches the token to requests itself, so the app never sees it.
A refused token is reported as a token problem, never as a wrong address, and
saved recipes keep cooking.

## Permissions

- `network`: reads recipes from your Mealie server.
- `keep-awake`: keeps the screen on while you cook.

## Development

```sh
cargo test -p kobo-kitchencard
python3 scripts/check-apps-sim.py kitchencard
```

The simulator check builds the app, opens it in a fresh simulator and plays
`drive.kobo`.

## Credits

Kitchen Card is an unofficial client and is not affiliated with Mealie.
Mealie is licensed under AGPL-3.0. See [THIRD-PARTY.md](THIRD-PARTY.md).
