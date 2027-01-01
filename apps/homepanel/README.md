# Home Panel

Home Assistant controls on a Kobo, for a desk or a wall.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/grid.png" alt="The tile grid"><br>The tile grid</td>
<td width="50%" valign="top"><img width="300" src="screenshots/climate.png" alt="Climate controls"><br>Climate controls</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/edit.png" alt="The grid after removing a tile"><br>The grid after removing a tile</td>
<td width="50%" valign="top"><img width="300" src="screenshots/wall.png" alt="The one-column wall layout"><br>The one-column wall layout</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/on-now.png" alt="Everything that is on, with a control to turn it all off"><br>Everything that is on</td>
<td width="50%" valign="top"><img width="300" src="screenshots/ask.png" alt="The question before a garage door opens"><br>Asking before a garage door opens</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/light.png" alt="A light's brightness"><br>Dimming a light</td>
<td width="50%" valign="top"><img width="300" src="screenshots/speaker.png" alt="What a speaker is playing, its buttons and its volume"><br>Controlling a speaker</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/needs-attention.png" alt="A leak, an open door and a low battery"><br>What needs attention</td>
<td width="50%" valign="top"><img width="300" src="screenshots/setup.png" alt="Connecting to Home Assistant"><br>Connecting to Home Assistant</td>
</tr>
</table>

## Features

- Up to twelve tiles, refreshed every ten seconds while the app is open.
- Add tiles by browsing or searching devices by name, or by typing an entity
  ID.
- A tile is black while its light, switch, fan or speaker is on, and grey
  while it is off.
- Lights, switches, groups, scenes, scripts, automations and buttons act on a
  tap. Sensors and other entities open a detail screen.
- Locks, garage doors, gates and blinds open and close on a tap. Unlocking, or
  opening a door or a gate, asks first.
- A light that is on shows its brightness at the end of its tile, and a speaker
  its volume. Tap the number to dim the light, or to change the volume, pause or
  skip.
- Water leaks, smoke, gas, doors and windows open for ten minutes, and batteries
  under 15% are listed in a box over the tiles. **Hide** leaves one out until it
  clears and happens again. The list is only as new as the last refresh, so it
  does not replace an alarm or an alert on your phone.
- **On now** lists every light, fan and speaker that is on in the house. Turn
  them off one at a time or all at once. Switches are left out, because one
  may be running a freezer.
- Climate tiles show room and target temperature, adjust the target in
  half-degree steps and switch the unit on or off.
- Each action shows a confirmation until the next one. Failures name the cause
  and the fix.
- If Home Assistant stops responding, the last readings stay on screen with
  the time of the last successful refresh.
- In **Settings**, **Edit tiles** removes and reorders tiles, and **Wall
  panel** switches to one large tile per row for a wall-mounted reader.
  **Stay awake** keeps the reader from sleeping while the panel is open. Keep
  it on a charger.

## Setup

Home Assistant must be reachable over **HTTPS**: Nabu Casa, a reverse proxy
with a real certificate, or a private certificate authority whose root you
install with `kobo trust set homeassistant --from ROOT.pem`. Plain `http://`
addresses do not work.

1. Set up the reader once over USB, if you have not already: `kobo setup`.
2. In Home Assistant, signed in as an administrator, create a long-lived
   access token on your profile page. Home Assistant answers the panel's
   questions only for an administrator's token.
3. Connect from your computer:

   ```sh
   kobo connect homepanel
   ```

   It asks for the address and the token, checks them, and sets the panel up.
   Open Home Panel, or tap **Check again** on its setup screen, which shows
   this command from the start.

The token never appears in a URL, request body, log or the app's storage.

## Permissions

- `network`: talks to your Home Assistant server.
- `keep-awake`: holds off sleep while the panel is open, when you turn **Stay
  awake** on.

## Development

```sh
cargo test -p kobo-homepanel
python3 scripts/check-apps-sim.py homepanel
```

The simulator check builds the app, opens it in a fresh simulator and plays
`drive.kobo`.

## Credits

Home Panel is an unofficial client, not affiliated with Home Assistant or
Nabu Casa.
