# Cobalt colour review

The launch mark, Apps grid and opening screen now use the same deep blue.
Labels stay in ink. A book without artwork gets its own paper colour, which
follows it from the shelf into a stack.

![Clara Colour simulations. Launch, Apps and restart above App Store, Books and a library stack.](colour-review.png)

These reduced previews use the Clara Colour panel model. The launch and
restart frames came from the device drawing functions with the interface
fonts installed. The other four came from the simulator. The App Store
warning uses the offline fixture. The stack shows type at 130%.

## What changed

| Surface | Finding and decision |
| --- | --- |
| Launch | The logo's pale blue was meant to carry black ink. With white letters it measured 2.93:1. The existing strong cobalt, `#1144AA`, gives 8.64:1. The geometry, load timing and white surround stay the same. |
| Apps and Starting | Accented screens carry the same colour from a large tile icon to the opening symbol. Labels, small controls and the status text stay neutral. Screens with no accent keep ink icons. |
| Restart | The two fans of page edges use the launch blue at twice the monochrome stroke width. Dark mode lightens the blue and reverses the type. The page stays static. |
| App Store and forms | The yellow warning field overwhelmed the page. A dark amber triangle now sits beside the message on paper. A short rule takes its place where the symbol would cost a line. Error and success messages use lighter washes. |
| Preprints, Feeds and Zotero | The red and orange rules changed as the reader moved between apps. All three now use cobalt for navigation and controls. |
| Books | Use eight paper colours for books without artwork. The library ID keeps the colour stable as titles and positions change. On narrow covers, adjust the type and margins before breaking a word. Only the paper shows behind the front book in a stack. Keep supplied art and the monochrome design. |
| Frame | A full Libra Colour RGB image exceeded the transfer limit. Scale the canvas before fitting the photo so it stays in colour and the border remains proportional. |
| Games | Keep the strong Sudoku cell, lighter crossword word, neutral peers and brown board squares. A lighter active cell would be harder to distinguish from its neighbours. |

Ratios compare solid sRGB values in the renderer. Actual contrast depends on
lighting and the display. The [Clara Colour](https://ereader.kobo.com/en-us/products/kobo-clara-colour)
and [Libra Colour](https://ereader.kobo.com/en-us/products/kobo-libra-colour)
specify 300 ppi for monochrome detail and 150 ppi for colour. This is why the
interface keeps lettering in neutral tones.

## Simulator checks

The [Carta](https://www.eink.com/brand/detail/Carta1000) preview rounds to
16 greys at capture time. The [Kaleido](https://www.eink.com/brand/detail/Kaleido)
preview shares colour over 2×2 pixels and preserves pure black and white
strokes. The model uses 16 steps per RGB channel and 60% saturation. These
are approximations. Fast DU and GL16 updates retain some of the previous
image. GC16 and colour updates clear the refreshed area. **Show ideal pixels**
still shows the original renderer output.

Reviewed 51 Clara Colour states on 0.3.77, starting from revision
`c7bab6241` with the local changes. The sweep opened each of the 39
applications in `apps/` plus Launcher, Settings, Books, Store, Terminal,
Gallery, Hacker News and Feeds. It also opened an app from the grid, visited
Battery & sleep and selected a square in Sudoku and a word in Crossword.
Libra Colour and Clara BW each covered nine states from Launcher, Settings,
Store, Sudoku and Crossword. Six Clara Colour states covered dark mode.
No layout diagnostics were reported in these captures. The offline runs
include setup and loading states and do not exercise every route.

A second pass on `f294dd511` with these changes checked Books, App Store,
Preprints, Feeds, Zotero and Frame on Clara Colour, Libra Colour and Clara BW.
The lower row above comes from that pass. The upper row comes from the
initial review on `c7bab6241`. For Frame, send
`crates/kobo-ui/src/wallpaper/plates/earth.jpg` with `kobo frame push`.
The sample photo bundled with Frame is greyscale. The Earth photo showed
distinct RGB channels in both colour captures and greyscale on Clara BW.

To reproduce the handoff renders from the repository root, run

```sh
mkdir -p target/handoff
COBALT_HANDOFF_PREVIEW="$PWD/target/handoff" cargo test --locked -p kobod \
  --features device-write --bin kobod export_handoff_previews -- --ignored
```

The PPM files contain renderer pixels. Check a real reader in daylight and
under the frontlight before tuning saturation. Look first at the smallest
launcher strokes, the white lettering in the logo and the corners of the
restart page. Watch the Apps to Starting transition for colour refresh
latency and residue. The coloured icons change the grid region's planned
update from GL16 to colour. No reader was connected for this review.
