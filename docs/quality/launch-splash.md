# Launch screen

As soon as the stock reader releases the display, Cobalt shows the same
wordmark as Home. It uses the shared pixel shapes, so the first frame can
appear before the fonts load. The visible letters are centred without the
SVG’s trailing margin. Their size follows the panel density.

| Clara BW · first frame | Clara Colour · 400 ms | Libra Colour · 1.4 s |
| --- | --- | --- |
| ![Black wordmark](../../examples/launcher/screenshots/launch-clara-bw.png) | ![Blue wordmark and dots](../../examples/launcher/screenshots/launch-clara-colour.png) | ![Dots with the installed version below](../../examples/launcher/screenshots/launch-libra-colour.png) |

The device renderer produced these frames. The colour previews use the
simulator’s Kaleido model. The cobalt strokes align to two-pixel boundaries
so the filter can keep the white lettering clear. Panel appearance still
depends on lighting and hardware.

If startup takes more than 400 ms, [three dots appear under the mark](../../examples/launcher/screenshots/launch-clara-colour.gif). One
turns black every 500 ms. Only the strip around them refreshes. After a
further second the installed version appears once at the foot. The session
uses the original frame for both updates and stops them when another screen
takes over. A fast launch goes straight to Home.

To export the full-size frames, follow the [handoff preview instructions](../reviews/colour-accents/current.md#simulator-checks).
The launch tests check the visible bounds, colour alignment, dot progression
and the area each update sends to the panel.

## Measuring startup

The September 2026 report described a blank interval of seven to eight seconds
after choosing Cobalt in NickelMenu. Before painting, Cobalt must validate the
hardware, capture the old display, prepare recovery and stop the stock reader.
The launch trace records the times of panel takeover, the first paint and
network recovery. Use a hardware timing capture to measure the interval before
takeover. The previews above only illustrate the sequence after that point.
