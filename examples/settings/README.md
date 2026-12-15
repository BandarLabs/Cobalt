# Settings

Wi-Fi, Bluetooth, the front light, power and battery, the time zone and
Cobalt updates, on one page.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/connections.png" alt="Every setting on one page, each with its current state"><br>Every setting on one page, each with its current state</td>
<td width="50%" valign="top"><img width="300" src="screenshots/battery.png" alt="Power and Battery: the charge and every choice about sleep"><br>Power & Battery: the charge and every choice about sleep</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/wifi.png" alt="Wi-Fi networks in range, with the one joined"><br>Wi-Fi networks in range, with the one joined</td>
</tr>
</table>

## Features

- Each row shows its state, such as **Wi-Fi: Connected** or **Power & Battery:
  95%, discharging**, so you can check at a glance.
- **Wi-Fi**: turn the radio on or off with its switch, scan, join and
  disconnect. Disconnecting ends any session that reaches the reader over
  Wi-Fi. **Print to Kobo**, off until turned on, shows the reader as a printer on
  the Wi-Fi it has joined: pages printed to it from a phone or a computer
  arrive in Books, after the reader has asked once whether to allow that
  sender. The paper is the reader's screen, so a document made for A4 or
  Letter needs fitting to it: from a Mac's command line, print with
  `lp -o fit-to-page`, or the page arrives cropped.
- **Bluetooth**: turn it on or off with its switch, scan for devices and
  connect to them by name. When Bluetooth is off, the screen says so rather
  than showing an empty list.
- **Power & Battery**: charge, status and time remaining, plus capacity,
  chemistry, temperature, voltage, current and charge figures from the fuel
  gauge. **Read again** refreshes them. The sleep choices are here too:
  **Stay in Cobalt when asleep**, and with it on, **Sleep after** and **Sleep
  wallpaper**.
- **Light**: brightness from off to 100%, in steps of 5% and of 1% at 10% and
  below, and warmth from coolest to warmest, one setting of the lamp at a
  time. Both last until Cobalt closes. The Kobo reader keeps its own. Warmth
  is offered on the Clara BW, Clara Colour and Libra Colour. On other readers
  the page says that this version of Cobalt cannot set it.
- **Time zone**: pick a region, then your city. Cobalt's clock, and every
  app's, follows it, daylight saving included. With none picked yet, a city
  is suggested from the network the reader is on.
- **Software update**: checks for and installs Cobalt updates. A check with
  no network offers **Join Wi-Fi**. **Channel and automatic updates** picks
  the Stable or Beta channel and has switches for updating Cobalt and apps on
  their own.
- **About**: the model and versions, the reader's Wi-Fi address when the
  runtime provides it, and how `kobo` on a computer finds the reader.

Accounts and firmware stay in the Kobo's own settings.

## Development

```sh
cargo test -p kobo-settings
kobo dev --runtime --apps settings   # the launcher and this app in the browser simulator
kobo deploy --device <ip>   # install Cobalt, with this app, over Wi-Fi
```

Network names in the screenshots are hidden with `scripts/redact-ssids.py`.

---

Part of [Cobalt](../../README.md). See [all apps](../../README.md#apps).
