# Settings

Connections, display, sleep, time zone, software updates and storage.
Open **About** in the top bar for details about this reader.
With Developer mode on, **Preview onboarding** lets you try the welcome
screens from About. It uses sample choices, saves nothing and never
installs apps. Finish or skip the preview to return to About.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/connections.png" alt="Settings grouped by Connections, Reader and System"><br>Settings</td>
<td width="50%" valign="top"><img width="300" src="screenshots/battery.png" alt="Battery charge, status and sleep settings"><br>Battery &amp; sleep</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/display.png" alt="Brightness and warmth controls"><br>Display &amp; light</td>
<td width="50%" valign="top"><img width="300" src="screenshots/storage.png" alt="Free space and apps ranked by size"><br>Storage</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/app-storage.png" alt="Space used by Audiobooks, its data and a previous version"><br>App storage</td>
<td width="50%" valign="top"><img width="300" src="screenshots/update.png" alt="Installed version and update options"><br>Software update</td>
</tr>
</table>

## Features

- Rows show current values, including the connected network and battery level.
- **Wi-Fi**: turn the radio on or off with its switch, scan, join and
  disconnect. Disconnecting ends any session that reaches the reader over
  Wi-Fi. [**Send & print**](screenshots/send-guide.png) explains both ways to send a document.
  **Print to Kobo** is off by default. Turn it on to use your reader as a
  virtual printer on a trusted Wi-Fi network. Keep it awake. On a phone or laptop
  on the same network, choose **Print** and select your Kobo. Approve the first
  request if you recognise the sender, then open **Library → Printed**. The paper is the reader's screen, so a document made for A4 or
  Letter needs fitting to it: from a Mac's command line, print with
  `lp -o fit-to-page`, or the page arrives cropped.
- **Bluetooth**: turn it on or off with its switch, scan for devices and
  connect to them by name. When Bluetooth is off, the screen says so rather
  than showing an empty list.
- **Battery & sleep** shows charge, status and estimated time remaining when
  available. Open **Details** for battery health and measurements. Choose
  **Stay in Cobalt when asleep** to set the sleep delay and wallpaper.
  **Apps that stay awake** lists the apps you allowed to turn auto-sleep off
  while they are in use. Switch one off and it asks again the next time.
- In **Display & light**, use **Front light** to adjust brightness and, on
  supported readers, warmth. These last until Cobalt closes. **Appearance**
  lets you choose Light, Dark or Auto for the page colours.
- **Storage** shows space used and available on the reader. Tap an app to
  see its program, documents and data, and any previous version kept for
  recovery. **Other files** includes the shared library and everything else
  outside the app totals. Refresh repeats the measurement without changing
  any files.
- **Time zone**: pick a region, then your city. Cobalt's clock, and every
  app's, follows it, daylight saving included. With none picked yet, a city
  is suggested from the network the reader is on.
- **Software update**: checks for and installs Cobalt updates. A check with
  no network offers **Join Wi-Fi**. **Update options** picks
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

The Clara BW simulator shows sample storage data with Wi-Fi disconnected.

---

Part of [Cobalt](../../README.md). See [all apps](../../README.md#apps).
