//! Strict, fail-closed Kobo device profiles.

use std::fmt;

pub mod calibration;
pub mod observation;
pub mod provisional;

/// Which panel-controller interface the device's framebuffer speaks.
///
/// Declared on the profile rather than inferred from `framebuffer_id`, so
/// that adding a device is an explicit statement of which update ABI its
/// kernel implements.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FramebufferController {
    /// The `MediaTek` HWTCON interface (36-byte update struct).
    Hwtcon,
    /// The i.MX6 EPDC v2 interface (72-byte update struct).
    MxcfbV2,
}

/// How a reader's front light controls are wired, and so which one sets the
/// brightness and whether the warmth may be touched.
///
/// Declared on the profile for the same reason as the touch transform: the
/// same control names mean different things on different boards, and the
/// only safe source for which is which is somebody holding the reader.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LightLayout {
    /// The `lm3630a_led` aggregate sets the brightness, and its balance may be
    /// moved to light both banks at the top of the range. Measured on the
    /// `MediaTek` readers, and what every measured profile used before this
    /// field existed.
    #[default]
    Aggregate,
    /// The i.MX6 arrangement reported for the Clara HD, Libra H2O and Libra 2:
    /// brightness on `mxc_msp430.0` where it exists, and `lm3630a_led/color`
    /// is the warmth on a reversed scale, never written. Provisional profiles
    /// on i.MX use it. A measured profile opts in only once somebody has
    /// watched it work on that reader.
    Imx,
}

impl LightLayout {
    /// The layout a reader with no profile is given, from its device tree.
    #[must_use]
    pub fn from_compatible(compatible: &[String]) -> Self {
        if compatible.iter().any(|name| name.starts_with("fsl,imx")) {
            Self::Imx
        } else {
            Self::Aggregate
        }
    }
}

/// Whether the warmth of a reader's front light can be set, and through
/// which control.
///
/// Warmth is a second setting beside the brightness: how much of the light
/// comes from the amber lamps and how much from the white ones. Every reader
/// that has it publishes it as one file named `color`, holding a whole number
/// from 0 to the number in the file `max_color` beside it, which is 10 on
/// every reader known. What differs from board to board is where that file
/// lives and which end of it is the warm one, and neither can be read off the
/// reader: the file looks the same whichever way it runs. So this is a
/// profile fact, like the touch transform, and a reader without one is
/// answered that its warmth cannot be set rather than driven on a guess that
/// would turn the light the wrong way.
///
/// # Readers that have no mapping yet
///
/// Each of these needs one check with the reader in hand, both ends of the
/// scale looked at, before it gets a variant here:
///
/// - The Elipsa 2E (389) and one hardware revision of the Libra 2 (388) carry
///   a different light driver. Their file is
///   `/sys/class/leds/aw99703-bl_FL1/color`, outside the backlight class
///   this runtime opens its light from.
/// - The Clara HD (376), the Libra H2O (384) and the other revision of the
///   Libra 2 are i.MX boards. Their file is
///   `/sys/class/backlight/lm3630a_led/color`, the same name the
///   [`Warmth::Balance`] readers use, with 0 as the warmest. Their brightness
///   is reported to be on another control, see [`LightLayout::Imx`], and how
///   the two behave together on those boards is part of what the check has
///   to establish.
/// - The Nia (382) and the Tolino Shine 5 have no confirmed warmth control.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Warmth {
    /// No mapping. The runtime answers that this reader's warmth cannot be
    /// set in this version, and never writes a warmth control. What every
    /// provisional profile carries.
    #[default]
    Unmapped,
    /// The `color` file of the `lm3630a_led` aggregate, the same control whose
    /// `brightness` sets the level under [`LightLayout::Aggregate`].
    ///
    /// Writing it is enough on its own: the driver works the level it already
    /// holds out again across the two lamp banks, so the brightness does not
    /// need writing a second time. The driver stores whatever number it is
    /// given without checking it against `max_color`, and once it holds one
    /// past the end every later brightness write is accepted and does
    /// nothing, so a value is always clamped before it is written.
    Balance {
        /// Whether 0 is the warmest setting and `max_color` the coolest. The
        /// one fact about direction, kept in one place so that a reader found
        /// to run the other way is corrected by changing this and nothing
        /// else.
        warmest_at_zero: bool,
    },
}

/// The warmth of the `MediaTek` readers whose light is the `lm3630a_led`
/// aggregate: the Clara BW in both hardware revisions, the Clara Colour and
/// the Libra Colour. Their file is `/sys/class/backlight/lm3630a_led/color`,
/// and 0 is the warmest setting, 10 the coolest.
///
/// One constant for all of them because they share the board design and the
/// driver, so a correction to the direction is a correction to every one.
pub const MEDIATEK_BALANCE: Warmth = Warmth::Balance {
    warmest_at_zero: true,
};

/// How Cobalt learns that a submitted update has reached the panel.
///
/// A profile fact rather than a controller fact, because the same MXCFB v2
/// interface behaves differently from board to board. On most of them the
/// completion ioctl returns once the controller has finished. On the Nia it
/// can stall for seconds: `KOReader` marks `KoboLuna`'s wait as unreliable and
/// `FBInk` carries the same quirk for device code 382. Every refresh Cobalt
/// makes passes through a completion fence before the next one, so a stalled
/// wait there is a stalled interface, not one late frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompletionWait {
    /// Ask the controller, through its completion ioctl, for each marker.
    ReliableIoctl,
    /// Never enter the completion ioctl; pause briefly instead.
    ///
    /// The kernel's update queue still orders and merges the submissions, so
    /// what is given up is only the knowledge that a region is on the glass.
    /// The pause is `KOReader`'s stub wait for the same quirk, 2.5 ms, which is
    /// long enough to keep a burst of updates from arriving all at once and
    /// short enough that the interface never waits on the panel.
    BypassUnreliableMxcfb,
}

/// How a device's touch controller reports position relative to the display.
///
/// This used to be inferred from the framebuffer's `rotation`. It cannot be:
/// the framebuffer says how the panel is scanned, and says nothing about which
/// way round the digitiser underneath it was soldered. Two devices reporting
/// `rotation: 1` were found to need different transforms, so the mapping is
/// declared per profile and has to be measured with `kobo touch-probe` rather
/// than derived.
///
/// # Why this is only safe at rotations in the verified set
///
/// A value here is a composition of two separate facts, and only one of them
/// belongs in a profile. How the digitiser sits under the panel is fixed in
/// the hardware and never changes. How display coordinates map onto physical
/// space is decided by the framebuffer's `rotation`, which is live state: a
/// Libra 2 held upside down reports `rotation: 3` where the same device
/// upright reports 1, with every geometry field unchanged, and it flips as the
/// reader is handled.
///
/// So a variant here is correct as written only at the rotation it was
/// measured at, named by `reference_rotation`. At any other rotation in the
/// profile's `verified_rotations` it is composed with the half-turn delta by
/// [`PanelPose`], which is what keeps this field honest now that `validate`
/// accepts more than one pose. Both halves were confirmed on the Libra 2
/// panel on 2026-08-22: the digitiser measured panel-fixed by corner at both
/// poses, and rendered marks at rotation 3 appearing diametrically opposite
/// their rotation 1 positions.
///
/// Anyone widening a profile's `verified_rotations` has to measure the pose
/// first, on the panel and on the digitiser both. Touch would not fail
/// loudly. It would land in the wrong place. As evidence that the
/// composition really is what is encoded here: the 180-degree case would need
/// a transpose with both axes mirrored, and there is deliberately no such
/// variant, because a profile has no business describing which way up someone
/// is holding the reader.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TouchTransform {
    /// Controller axes already agree with the display. No device here uses
    /// this, and it is the historical fallback for any rotation other than 1
    /// or 3.
    Direct,
    /// Axes exchanged, neither mirrored.
    ///
    /// Measured on the Kobo Libra 2 with three taps in an L, one leg per
    /// physical axis: moving down the left edge drives `raw_x` upward, moving
    /// right along the bottom drives `raw_y` upward, and neither runs
    /// backwards. Confirmed afterwards against the fixed transform, where a
    /// tap in each of three corners reported that corner.
    ///
    /// The reader was held with its page-turn buttons on the right throughout,
    /// which is the pose this device reports as `rotation: 1`. Buttons on the
    /// left is `rotation: 3`, a half turn away, which the profile accepts by
    /// composing this mapping with the delta — see [`PanelPose`]. Anyone
    /// repeating the measurement has to say which side the buttons are on:
    /// "portrait" alone names two orientations 180 degrees apart, and the
    /// digitiser tells them apart even when the screen does not.
    Transpose,
    /// Axes exchanged and Y mirrored.
    ///
    /// This is what every `rotation: 1` device did before the transform became
    /// explicit. It is preserved for the Elipsa 2E, where it is backed by a
    /// touch captured on the real device: see
    /// `elipsa_touch_transform_matches_a_physically_measured_touch`. The Libra
    /// 2 is also `rotation: 1`, also an Elan controller, and measured as a
    /// plain `Transpose`, so the two `rotation: 1` devices genuinely differ
    /// and neither can be inferred from the other.
    TransposeMirrorY,
    /// Axes exchanged and X mirrored.
    ///
    /// Confirmed on the Clara BW and the Clara HD, each by a physically
    /// captured touch.
    TransposeMirrorX,
    /// Whatever the owner's two taps showed, on a reader with no profile.
    ///
    /// Only a provisional profile ever carries this. It can hold any of the
    /// eight ways a digitiser can sit under a panel, including the ones the
    /// variants above deliberately leave out, because on unmeasured hardware
    /// nobody knows in advance which of them it will be. It is measured at
    /// the pose the reader was in when the dots were tapped, which is also
    /// the provisional profile's only verified pose, so the warning above
    /// about composing with a half turn never comes into play. See
    /// [`calibration`].
    Calibrated(TouchMapping),
}

impl TouchTransform {
    /// Lowers a declared transform into the composable form.
    ///
    /// Lossless in both directions for the four measured variants. The composed value
    /// this feeds is a superset: a transpose with both axes mirrored is
    /// reachable here and deliberately has no variant above, because it is a
    /// runtime fact about which way up the reader is being held rather than a
    /// hardware fact about the digitiser.
    #[must_use]
    pub const fn lower(self) -> TouchMapping {
        match self {
            Self::Direct => TouchMapping {
                swap_axes: false,
                mirror_x: false,
                mirror_y: false,
            },
            Self::Transpose => TouchMapping {
                swap_axes: true,
                mirror_x: false,
                mirror_y: false,
            },
            Self::TransposeMirrorY => TouchMapping {
                swap_axes: true,
                mirror_x: false,
                mirror_y: true,
            },
            Self::TransposeMirrorX => TouchMapping {
                swap_axes: true,
                mirror_x: true,
                mirror_y: false,
            },
            Self::Calibrated(mapping) => mapping,
        }
    }
}

/// How a profile's pose geometry follows from its panel dimensions.
///
/// The pose fields a framebuffer reports — virtual width, virtual height and
/// stride — are not independent hardware facts. They are computed by the
/// display driver from the visible geometry, and a profile that stores them as
/// constants is storing a photograph of one pose. This names the computation
/// instead, per profile, so that validation can derive the expectation for any
/// rotation in the verified set rather than matching one snapshot.
///
/// For every rotation a profile currently verifies the derived values are
/// numerically identical to the constants the profile also carries, and the
/// tests pin that. What changes is the kind of check: consistency with the
/// driver's rule rather than identity with one photograph. A firmware that
/// changed the driver's alignment would pass here where a constant would fail
/// loudly; the conformance harness in `tools/abi/check-mxcfb.sh` is where that
/// belongs instead.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GeometryRule {
    /// Pose fields are exact-matched constants.
    ///
    /// The `MediaTek` devices keep this, for the same reason the touch transform
    /// is per-profile: do not silently change a device nobody here can test.
    Fixed,
    /// The i.MX6 EPDC v2 derivation, read out of the vendor driver source
    /// (`mxc_epdc_v2_fb.c`) rather than fitted to observations:
    ///
    /// - `xres_virtual = ALIGN(xres, 32)` — the alignment is in pixels, not
    ///   bytes, per `:3567`; the driver's own comment says bytes and is wrong.
    /// - `yres_virtual = ALIGN(yres, 128) * num_screens / page_scale` per
    ///   `:3568`, where `page_scale` is `bits_per_pixel / 16` with 16 the
    ///   driver's `default_bpp`. The two factors cancel at 32 bpp and nowhere
    ///   else.
    /// - `line_length = xres_virtual * bits_per_pixel / 8` per `:3215`.
    ///
    /// `memory_length` is deliberately not derived. The driver fixes it at
    /// probe time from the panel's native mode, taking the larger product
    /// across orientations, and never recomputes it, so it stays an
    /// exact-matched constant on the profile.
    MxcEpdcV2 {
        /// The driver's `num_screens`, computed on the device from a
        /// device-tree memory size. A named assumption rather than a constant
        /// of the rule: two hardware revisions ship under the Libra 2's device
        /// code, and a revision with a different value would move the virtual
        /// height. Observation matches 2.
        num_screens: u32,
    },
}

/// `ALIGN(value, to)` as the kernel macro does it: round up to a multiple.
const fn align_up(value: u32, to: u32) -> u32 {
    value.div_ceil(to) * to
}

/// A touch mapping that can be composed with a live rotation.
///
/// # The frame these mirrors are written in
///
/// `mirror_x` and `mirror_y` are applied in **display pixel space**, after the
/// axis swap and after scaling. This has to be stated, because the raw-space
/// and display-space spellings of a single mirror are crossed: mirroring
/// display x is the same operation as mirroring raw y once the axes are
/// swapped. A reader who assumes the raw frame will map
/// [`TouchTransform::TransposeMirrorX`] onto `TransposeMirrorY`'s behaviour and
/// vice versa, which is a silent inversion on a device nobody here can test.
/// The Clara BW's measured-touch test is what would catch it.
///
/// Mirroring after scaling also matters: `width - 1 - scaled` and
/// `scale(maximum - raw)` round differently at the extremes, and the exact edge
/// assertions are what fail if the order is swapped.
///
/// Unlike [`TouchTransform`], this can express a transpose with both axes
/// mirrored, which is exactly what a 180 degree pose change produces and the
/// only reason this type exists.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TouchMapping {
    /// Controller axes are exchanged relative to the display.
    pub swap_axes: bool,
    /// Display x runs backwards.
    pub mirror_x: bool,
    /// Display y runs backwards.
    pub mirror_y: bool,
}

impl TouchMapping {
    /// The same mapping with the image turned through 180 degrees.
    ///
    /// The digitiser is glued to the glass and does not move when the reader is
    /// turned over. The image does: the driver hands `rotate` to the PXP, which
    /// rotates pixels on the way to the panel, and the `FB_ROTATE_UD` arm of
    /// `adjust_coordinates` maps a rectangle to `xres - (left + width)` and
    /// `yres - (top + height)`. So the same finger position lands at the
    /// diametrically opposite display point, which is both mirrors flipped with
    /// the swap unchanged.
    ///
    /// The 180 degree rotation is in the centre of the dihedral group, so it
    /// commutes with the swap and with either mirror. That is why this is
    /// correct regardless of which frame the mirrors are read in, and it is the
    /// one part of this composition that does not depend on the convention
    /// question below.
    #[must_use]
    pub const fn rotated_180(self) -> Self {
        Self {
            swap_axes: self.swap_axes,
            mirror_x: !self.mirror_x,
            mirror_y: !self.mirror_y,
        }
    }
}

pub const CLARA_BW_391: DeviceProfile = DeviceProfile {
    id: "clara-bw-391",
    model: "Kobo Clara BW",
    device_code: 391,
    device_tree_model: "MediaTek MT8110 board",
    compatible_fragments: &["mediatek,mt8110", "mediatek,mt8512"],
    framebuffer_id: "hwtcon",
    framebuffer_controller: FramebufferController::Hwtcon,
    completion_wait: CompletionWait::ReliableIoctl,
    width: 1072,
    height: 1448,
    pixels_per_inch: 300,
    virtual_width: 1072,
    virtual_height: 1448,
    x_offset: 0,
    y_offset: 0,
    bits_per_pixel: 32,
    grayscale: 0,
    stride: 4288,
    memory_length: 6_243_328,
    framebuffer_kind: 0,
    framebuffer_visual: 2,
    rotation: 3,
    red: Bitfield {
        offset: 0,
        length: 8,
        msb_right: 0,
    },
    green: Bitfield {
        offset: 8,
        length: 8,
        msb_right: 0,
    },
    blue: Bitfield {
        offset: 16,
        length: 8,
        msb_right: 0,
    },
    alpha: Bitfield {
        offset: 24,
        length: 8,
        msb_right: 0,
    },
    touch_transform: TouchTransform::TransposeMirrorX,
    reference_rotation: 3,
    verified_rotations: &[3],
    geometry_rule: GeometryRule::Fixed,
    touch_name: "cyttsp5_mt",
    touch_x_min: 0,
    touch_x_max: 1447,
    touch_y_min: 0,
    touch_y_max: 1071,
    serial_prefix: "N365",
    firmware_versions: &["4.45.23697"],
    kernel_release: "4.9.77",
    write_ready: true,
    leftover_radio_daemons: &["/usr/bin/wmt_launcher"],
    // Measured on 2026-12-06 on firmware 4.46.23852: Nickel started a second
    // time in one boot resets this device about five seconds later.
    hand_back: HandBack::Reboot,
    // Measured on the device on 2026-09-02: preserving Nickel's detached
    // supplicant kept SSH alive throughout Cobalt's panel session, but the
    // restarted reader launched a replacement. Reaping the exact captured
    // process prevents the two-owner handoff; the runtime then reproduces the
    // stock network screen's scan/reassociate sequence and waits for the
    // replacement to complete association because a stale route can linger.
    reap_nickel_supplicant: true,
    colour_panel: false,
    front_light: LightLayout::Aggregate,
    warmth: MEDIATEK_BALANCE,
};

/// Tolino Shine 5 T302 running the Kobo Clara BW 391 software stack.
/// Owner-attended evidence is captured; maintainer review is pending.
pub const TOLINO_SHINE_5_T302: DeviceProfile = DeviceProfile {
    id: "tolino-shine-5-t302",
    model: "Tolino Shine 5",
    serial_prefix: "T302",
    write_ready: false,
    // Not taken from the Clara BW with the rest: nobody has confirmed a
    // warmth control on this reader.
    warmth: Warmth::Unmapped,
    ..CLARA_BW_391
};

/// The 2025 P365 hardware refresh of the Clara BW. Kobo lists N365 and P365
/// under the same product; this profile records the distinct device code and
/// `TPV board` identity reported by the refreshed hardware.
///
/// The framebuffer and touch facts were captured by `kobo doctor` on the
/// owner's P365 running firmware 4.45.23697. They exactly match the N365 panel,
/// controller, ranges, firmware, and kernel, so the N365 attended display,
/// touch-direction, exit, and recovery evidence also covers this refresh.
pub const CLARA_BW_395: DeviceProfile = DeviceProfile {
    id: "clara-bw-395",
    model: "Kobo Clara BW",
    device_code: 395,
    device_tree_model: "MediaTek MT8110 TPV board",
    compatible_fragments: &["mediatek,mt8110", "mediatek,mt8512"],
    framebuffer_id: "hwtcon",
    framebuffer_controller: FramebufferController::Hwtcon,
    completion_wait: CompletionWait::ReliableIoctl,
    width: 1072,
    height: 1448,
    pixels_per_inch: 300,
    virtual_width: 1072,
    virtual_height: 1448,
    x_offset: 0,
    y_offset: 0,
    bits_per_pixel: 32,
    grayscale: 0,
    stride: 4288,
    memory_length: 6_243_328,
    framebuffer_kind: 0,
    framebuffer_visual: 2,
    rotation: 3,
    red: Bitfield {
        offset: 0,
        length: 8,
        msb_right: 0,
    },
    green: Bitfield {
        offset: 8,
        length: 8,
        msb_right: 0,
    },
    blue: Bitfield {
        offset: 16,
        length: 8,
        msb_right: 0,
    },
    alpha: Bitfield {
        offset: 24,
        length: 8,
        msb_right: 0,
    },
    touch_transform: TouchTransform::TransposeMirrorX,
    reference_rotation: 3,
    verified_rotations: &[3],
    geometry_rule: GeometryRule::Fixed,
    touch_name: "cyttsp5_mt",
    touch_x_min: 0,
    touch_x_max: 1447,
    touch_y_min: 0,
    touch_y_max: 1071,
    serial_prefix: "P365",
    firmware_versions: &["4.45.23697"],
    kernel_release: "4.9.77",
    write_ready: true,
    leftover_radio_daemons: &[],
    // The refresh carries the same MediaTek radio, firmware, and kernel as the
    // N365, so the two-supplicant collision measured there applies unchanged:
    // hand back without reaping and Nickel's restarted reader races the
    // leftover process for `wlan0`, leaving Wi-Fi down until a reboot. This
    // profile was left at `false` when the reap landed for the N365, so the
    // fix never ran on the refreshed hardware that needed it just as much.
    hand_back: HandBack::Reboot,
    reap_nickel_supplicant: true,
    colour_panel: false,
    front_light: LightLayout::Aggregate,
    warmth: MEDIATEK_BALANCE,
};

/// The Kobo Clara HD, added upstream without i.MX6 hardware to test on.
///
/// Its constants satisfy the [`GeometryRule::MxcEpdcV2`] derivation exactly
/// (`ALIGN(1072, 32) = 1088`, `ALIGN(1448, 128) * 2 / 2 = 1536`, stride
/// `1088 * 4 = 4352`), but the rule stays [`GeometryRule::Fixed`] and the
/// verified set stays one pose: do not silently widen a device nobody here
/// can test. Its rotation-3 touch mapping is the same measured transform as
/// the Clara BW's, on the same `cyttsp5_mt` controller with the same panel
/// dimensions.
pub const CLARA_HD_376: DeviceProfile = DeviceProfile {
    id: "clara-hd-376",
    model: "Kobo Clara HD",
    device_code: 376,
    device_tree_model: "Freescale i.MX6SLL NTX Board",
    compatible_fragments: &["fsl,imx6sll-lpddr3-arm2", "fsl,imx6sll"],
    framebuffer_id: "mxc_epdc_fb",
    framebuffer_controller: FramebufferController::MxcfbV2,
    completion_wait: CompletionWait::ReliableIoctl,
    width: 1072,
    height: 1448,
    pixels_per_inch: 300,
    virtual_width: 1088,
    virtual_height: 1536,
    x_offset: 0,
    y_offset: 0,
    bits_per_pixel: 32,
    grayscale: 0,
    stride: 4352,
    memory_length: 6_782_976,
    framebuffer_kind: 0,
    framebuffer_visual: 2,
    rotation: 3,
    red: Bitfield {
        offset: 16,
        length: 8,
        msb_right: 0,
    },
    green: Bitfield {
        offset: 8,
        length: 8,
        msb_right: 0,
    },
    blue: Bitfield {
        offset: 0,
        length: 8,
        msb_right: 0,
    },
    alpha: Bitfield {
        offset: 24,
        length: 8,
        msb_right: 0,
    },
    touch_transform: TouchTransform::TransposeMirrorX,
    reference_rotation: 3,
    verified_rotations: &[3],
    geometry_rule: GeometryRule::Fixed,
    touch_name: "cyttsp5_mt",
    touch_x_min: 0,
    touch_x_max: 1447,
    touch_y_min: 0,
    touch_y_max: 1071,
    serial_prefix: "N249",
    firmware_versions: &["4.38.23684", "4.38.23697"],
    kernel_release: "4.1.15-00136-g12655eaaef89",
    write_ready: true,
    leftover_radio_daemons: &[],
    hand_back: HandBack::Reboot,
    reap_nickel_supplicant: false,
    colour_panel: false,
    front_light: LightLayout::Aggregate,
    warmth: Warmth::Unmapped,
};

/// Kobo Clara Colour, whose measured framebuffer geometry, HWTCON interface,
/// and `cyttsp5_mt` touch controller match the Clara BW.
///
/// The display itself is a Kaleido 3 colour panel rather than the Clara BW's
/// Carta 1300 panel, and the retail hardware uses a dual-core MT8113T rather
/// than the Clara BW's single-core MT8113L. Neither difference changes a field
/// in this profile: the device reports the same `MediaTek MT8110 board` tree
/// identity and the same framebuffer and touch values to `kobo doctor`.
/// Owner testing and screenshots are recorded on issue #30 and PR #38.
pub const CLARA_COLOUR_393: DeviceProfile = DeviceProfile {
    id: "clara-colour-393",
    model: "Kobo Clara Colour",
    device_code: 393,
    serial_prefix: "N367",
    write_ready: true,
    leftover_radio_daemons: &[],
    hand_back: HandBack::Reboot,
    reap_nickel_supplicant: false,
    colour_panel: true,
    front_light: LightLayout::Aggregate,
    warmth: MEDIATEK_BALANCE,
    ..CLARA_BW_391
};

/// Kobo Clara 2E, codename `goldfinch`, an i.MX6SLL board whose device tree,
/// framebuffer geometry and pixel layout `kobo doctor` reads back exactly as
/// it reads the Clara HD's. Everything but its identity and its digitiser is
/// therefore taken from [`CLARA_HD_376`], the way [`CLARA_COLOUR_393`] builds
/// on the Clara BW.
///
/// Measured on the owner's N506 on firmware 4.38.23828, whose kernel reports a
/// bare `4.1.15` with no build suffix. The digitiser is a `FocalTech` `fts_ts`
/// on `/dev/input/event1` rather than the Clara HD's Cypress `cyttsp5_mt`, and
/// its maximums equal the panel's dimensions, 1448 by 1072, where the Cypress
/// controller's stop one short. X runs along the long edge, so the axes are
/// exchanged.
///
/// The reader has no orientation sensor and Nickel draws it in portrait only,
/// so the Clara HD's single verified pose, rotation 3, is the whole set here
/// too.
///
/// `touch_transform` was measured on the device with `kobo touch-probe`,
/// read-only and ungrabbed: four taps with the screen upright, going
/// anticlockwise from the top-left corner. Moving down the left edge drove
/// `raw_x` upward, 60 to 1402, and moving right along the bottom drove `raw_y`
/// downward, 1019 to 35, so the axes are exchanged and display X is mirrored.
/// Every tap landed in the corner it was made in. That is the Clara HD's
/// transform too, but on a different digitiser, so it was measured rather
/// than inherited.
///
/// `write_ready` is `true` per maintainer sign-off in BandarLabs/Cobalt#312,
/// backed by three attended display stages on the owner's N506:
/// `DISPLAY_ONLY_GC16` (refresh writing no pixel byte),
/// `REVERSIBLE_PIXELS_GC16` (4096 bytes restored and verified), and
/// `SCREEN_SNAPSHOT_RESTORE` (the full 6,209,024-byte visible screen
/// captured, 262,144 bytes changed and verified restored). Cobalt then
/// launched, ran, and exited cleanly on the device. The radio fields are
/// unmeasured: this board is said to be a close sibling of the Libra 2's,
/// whose leftover `wpa_supplicant` had to be reaped, but that is evidence
/// about another device.
pub const CLARA_2E_386: DeviceProfile = DeviceProfile {
    id: "clara-2e-386",
    model: "Kobo Clara 2E",
    device_code: 386,
    touch_transform: TouchTransform::TransposeMirrorX,
    touch_name: "fts_ts",
    touch_x_min: 0,
    touch_x_max: 1448,
    touch_y_min: 0,
    touch_y_max: 1072,
    serial_prefix: "N506",
    firmware_versions: &["4.38.23828"],
    kernel_release: "4.1.15",
    write_ready: true,
    leftover_radio_daemons: &[],
    hand_back: HandBack::Reboot,
    reap_nickel_supplicant: false,
    colour_panel: false,
    ..CLARA_HD_376
};

pub const ELIPSA_2E_389: DeviceProfile = DeviceProfile {
    id: "elipsa-2e-389",
    model: "Kobo Elipsa 2E",
    device_code: 389,
    device_tree_model: "MediaTek MT8110 board",
    compatible_fragments: &["mediatek,mt8110", "mediatek,mt8512"],
    framebuffer_id: "hwtcon",
    framebuffer_controller: FramebufferController::Hwtcon,
    completion_wait: CompletionWait::ReliableIoctl,
    width: 1404,
    height: 1872,
    pixels_per_inch: 227,
    virtual_width: 1404,
    virtual_height: 1872,
    x_offset: 0,
    y_offset: 0,
    bits_per_pixel: 32,
    grayscale: 0,
    stride: 5616,
    memory_length: 10_543_104,
    framebuffer_kind: 0,
    framebuffer_visual: 2,
    rotation: 1,
    red: Bitfield {
        offset: 0,
        length: 0,
        msb_right: 0,
    },
    green: Bitfield {
        offset: 0,
        length: 0,
        msb_right: 0,
    },
    blue: Bitfield {
        offset: 0,
        length: 0,
        msb_right: 0,
    },
    alpha: Bitfield {
        offset: 0,
        length: 0,
        msb_right: 0,
    },
    touch_transform: TouchTransform::TransposeMirrorY,
    reference_rotation: 1,
    verified_rotations: &[1, 3],
    geometry_rule: GeometryRule::Fixed,
    touch_name: "Elan Touchscreen",
    touch_x_min: 0,
    touch_x_max: 1872,
    touch_y_min: 0,
    touch_y_max: 1404,
    serial_prefix: "N605",
    firmware_versions: &["4.38.23697"],
    kernel_release: "4.9.77",
    write_ready: true,
    leftover_radio_daemons: &[],
    // N605 / 4.38.23697: issue #91 traces the detached owner colliding with
    // Nickel's replacement. The measured reap restores scanning/association.
    // This does not initialize the MediaTek driver or touch Bluetooth.
    hand_back: HandBack::Reboot,
    reap_nickel_supplicant: true,
    colour_panel: false,
    front_light: LightLayout::Aggregate,
    warmth: Warmth::Unmapped,
};

/// Kobo Libra 2, codename `io`, an i.MX6SLL Mark 7 device driven by
/// `mxc_epdc_fb` rather than by `hwtcon`.
///
/// Measured with `kobo doctor` against a device on firmware 4.38.23697, from a
/// cold boot into Nickel with nothing else launched.
///
/// The geometry below is the portrait state. Six of these fields move when the
/// reader is rotated: `width` and `height` exchange, `virtual_width` becomes
/// 1696 and `virtual_height` 1280, `stride` becomes 6784, and `rotation`
/// becomes 2. One rule covers both: the stride is the visible row rounded up
/// to 128 bytes, and the virtual width is that stride divided by four. So 1264
/// pixels is 5056 bytes, rounded to 5120, giving 1280; and 1680 pixels is 6720
/// bytes, rounded to 6784, giving 1696. The virtual height is the visible
/// height rounded up to 128 pixels. `memory_length` does not move, being
/// allocated once at the larger of the two products, and neither do the
/// bitfields or the touch ranges, since the controller reports in panel
/// coordinates whatever the screen is doing.
///
/// So this profile matches the device in portrait and rejects it in landscape.
/// Nothing about that is specific to the Libra 2, since every Kobo rotates and
/// nothing here sets the mode it wants: `FBIOGET_VSCREENINFO` is read and
/// `FBIOPUT_VSCREENINFO` is never sent, so whatever the previous application
/// left is what gets validated. Relaxing the comparison would not be a fix on
/// its own, because `rotation` also selects the touch transform in
/// `touch_to_display`, so a device accepted at the wrong rotation would have
/// its touch input placed wrongly.
pub const LIBRA_2_388: DeviceProfile = DeviceProfile {
    id: "libra-2-388",
    model: "Kobo Libra 2",
    device_code: 388,
    device_tree_model: "Freescale i.MX6SLL NTX Board",
    compatible_fragments: &["fsl,imx6sll"],
    framebuffer_id: "mxc_epdc_fb",
    framebuffer_controller: FramebufferController::MxcfbV2,
    completion_wait: CompletionWait::ReliableIoctl,
    width: 1264,
    height: 1680,
    pixels_per_inch: 300,
    virtual_width: 1280,
    virtual_height: 1792,
    x_offset: 0,
    y_offset: 0,
    bits_per_pixel: 32,
    grayscale: 0,
    stride: 5120,
    memory_length: 9_175_040,
    framebuffer_kind: 0,
    framebuffer_visual: 2,
    rotation: 1,
    red: Bitfield {
        offset: 16,
        length: 8,
        msb_right: 0,
    },
    green: Bitfield {
        offset: 8,
        length: 8,
        msb_right: 0,
    },
    blue: Bitfield {
        offset: 0,
        length: 8,
        msb_right: 0,
    },
    alpha: Bitfield {
        offset: 24,
        length: 8,
        msb_right: 0,
    },
    touch_transform: TouchTransform::Transpose,
    reference_rotation: 1,
    // Rotation 3 was verified on the device on 2026-08-22: the digitiser
    // measured panel-fixed by corner at both poses, and rendered marks at
    // rotation 3 appeared diametrically opposite their rotation 1 positions,
    // both exactly as the half-turn composition predicts.
    verified_rotations: &[1, 3],
    geometry_rule: GeometryRule::MxcEpdcV2 { num_screens: 2 },
    touch_name: "Elan Touchscreen",
    touch_x_min: 0,
    touch_x_max: 1680,
    touch_y_min: 0,
    touch_y_max: 1264,
    serial_prefix: "N418",
    firmware_versions: &["4.38.23697"],
    kernel_release: "4.1.15-00868-g58a2758be07",
    // Owner-attended display, touch, exit and recovery evidence was filmed on
    // the device and reviewed upstream before this was set.
    write_ready: true,
    // Both halves measured on the device: the two-supplicant collision after
    // a normal hand-back, and the clean recovery after the leftover one was
    // killed during a live session.
    leftover_radio_daemons: &["/bin/wpa_supplicant"],
    hand_back: HandBack::Reboot,
    reap_nickel_supplicant: true,
    colour_panel: false,
    front_light: LightLayout::Aggregate,
    warmth: Warmth::Unmapped,
};

/// Kobo Libra Colour, a `MediaTek` HWTCON device like the Clara BW, and the
/// first colour panel to reach this table.
///
/// Measured with `kobo doctor` against a device on firmware 4.45.23697, from a
/// cold boot into Nickel with nothing else launched; the report is posted on
/// the porting issue,
/// <https://github.com/BandarLabs/Cobalt/issues/28>. The geometry is the
/// portrait state, buttons on the right, which this device reports as
/// `rotation: 1`. `memory_length` is exactly `stride * virtual_height`
/// (5056 * 1680), and the bitfields are the Clara BW's RGBA order rather than
/// the i.MX6 devices' BGRA.
///
/// The panel is a Kaleido 3: greyscale at 300 ppi with a colour filter array
/// over it. The framebuffer reports the same 32-bit interface as every other
/// device here, and `pixels_per_inch` is the greyscale figure, which is the
/// one the layout engine should reason in. Nothing in this profile claims the
/// colour path works; that is waveform behaviour, which no field here
/// describes and only attended panel runs can show.
///
/// The touch transform was measured on the physical device with `kobo
/// doctor`'s read-only observation on 2026-08-23: three taps in an L, one leg
/// per physical axis, reader upright with the buttons on the right. Moving
/// down the left edge drove `raw_x` *downward* from 1538 to 174, and moving
/// right along the bottom drove `raw_y` upward from 106 to 1170, so the axes
/// are exchanged and X is mirrored into display Y. That is the Elipsa 2E's
/// `TransposeMirrorY`, not the Libra 2's plain `Transpose`, despite the Libra
/// 2 being the physically closer device — same panel dimensions, same Elan
/// controller, buttons on the right at the same rotation — which is one more
/// reason this field is measured rather than inferred. `write_ready` was set
/// after the attended evidence in the device support matrix — the four
/// bounded display stages, wait timing, guardian restoration, an end-to-end
/// tap, page-button presses, and a clean stock-reader restart — was reviewed
/// upstream on PR #49.
pub const LIBRA_COLOUR_390: DeviceProfile = DeviceProfile {
    id: "libra-colour-390",
    model: "Kobo Libra Colour",
    device_code: 390,
    device_tree_model: "MediaTek MT8110 board",
    compatible_fragments: &["mediatek,mt8110", "mediatek,mt8512"],
    framebuffer_id: "hwtcon",
    framebuffer_controller: FramebufferController::Hwtcon,
    completion_wait: CompletionWait::ReliableIoctl,
    width: 1264,
    height: 1680,
    pixels_per_inch: 300,
    virtual_width: 1264,
    virtual_height: 1680,
    x_offset: 0,
    y_offset: 0,
    bits_per_pixel: 32,
    grayscale: 0,
    stride: 5056,
    memory_length: 8_494_080,
    framebuffer_kind: 0,
    framebuffer_visual: 2,
    rotation: 1,
    red: Bitfield {
        offset: 0,
        length: 8,
        msb_right: 0,
    },
    green: Bitfield {
        offset: 8,
        length: 8,
        msb_right: 0,
    },
    blue: Bitfield {
        offset: 16,
        length: 8,
        msb_right: 0,
    },
    alpha: Bitfield {
        offset: 24,
        length: 8,
        msb_right: 0,
    },
    touch_transform: TouchTransform::TransposeMirrorY,
    reference_rotation: 1,
    verified_rotations: &[1],
    geometry_rule: GeometryRule::Fixed,
    touch_name: "Elan Touchscreen",
    touch_x_min: 0,
    touch_x_max: 1680,
    touch_y_min: 0,
    touch_y_max: 1264,
    serial_prefix: "N428",
    firmware_versions: &["4.45.23697"],
    kernel_release: "4.9.77",
    write_ready: true,
    // Off until measured here. The evidence behind the reap is from a Realtek
    // radio on i.MX6SLL; this is a MediaTek device whose Wi-Fi stack is shared
    // with Bluetooth and known to behave differently.
    leftover_radio_daemons: &[],
    hand_back: HandBack::Reboot,
    reap_nickel_supplicant: false,
    colour_panel: true,
    front_light: LightLayout::Aggregate,
    warmth: MEDIATEK_BALANCE,
};

/// Kobo Libra Colour on firmware 4.46.23836. The doctor report and attended
/// display, touch, exit, and recovery evidence match the hardware profile
/// above. The firmware is kept as a separate exact identity.
pub const LIBRA_COLOUR_390_446: DeviceProfile = DeviceProfile {
    id: "libra-colour-390-4.46.23836",
    firmware_versions: &["4.46.23836"],
    write_ready: true,
    leftover_radio_daemons: &["/bin/wpa_supplicant"],
    hand_back: HandBack::Reboot,
    reap_nickel_supplicant: true,
    ..LIBRA_COLOUR_390
};

/// Kobo Libra H2O, an older i.MX6SLL Libra sibling to the Libra 2, on the same
/// firmware branch (4.38.23697) but a different kernel build
/// (4.1.15-00417-g0c800cffe1f9 against the Libra 2's -00868-).
///
/// Measured with `kobo doctor`: geometry, pixel layout and `memory_length` are
/// byte-identical to the Libra 2's, which the shared `MxcEpdcV2` derivation
/// (`num_screens: 2`) reproduces exactly. The touch controller reports
/// `cyttsp5_mt` rather than the Libra 2's Elan, with axis maximums one short
/// of the Libra 2's (1679/1263 against 1680/1264) -- a different digitiser.
///
/// Unlike the Elipsa and Libra profiles above, whose framebuffers report
/// `rotation: 1` for this same pose, the Libra H2O's own `rotation` reads
/// back as `0`; kept as read rather than mapped onto their convention that
/// `rotation: 1` means "buttons on the right".
///
/// `touch_transform` was measured with `kobo touch-probe` against the
/// physical device across both verified rotations (0, normal reading
/// orientation, and 2, the framebuffer's own reported half-turn pairing with
/// 0). Touch maximums are exactly one less than the display dimensions in
/// both axes, making `scale_touch_axis` the identity, so the taps could be
/// checked by hand. Result: `TransposeMirrorX` -- the Clara BW/Clara HD
/// transform, not the Libra 2's plain `Transpose`, despite sharing its exact
/// panel geometry.
///
/// Rotation 2 (buttons-left) was re-measured directly against the physical
/// device to settle a discrepancy between the touch-probe pass originally
/// recorded in BandarLabs/Cobalt#184 and the one first committed here --
/// free-hand taps land tens of pixels apart run to run, so the two were
/// never going to match exactly, but they needed to be resolved to one
/// traceable source rather than left disagreeing. The re-measurement (three
/// passes, four corners each, all landing within the tolerance
/// `libra_h2o_composed_touch_at_the_buttons_left_pose` checks) replaces both
/// earlier readings; its cleanest pass, tapped in order top-left/top-right/
/// bottom-right/bottom-left, is the one that test asserts against: raw
/// `(1576,45)` -> display `(45,103)`, raw `(1576,1201)` -> `(1201,103)`, raw
/// `(64,1204)` -> `(1204,1615)`, raw `(66,58)` -> `(58,1613)`.
///
/// `write_ready` is `true` per maintainer sign-off in BandarLabs/Cobalt#184,
/// backed by the full attended `--features device-write` pass, all five
/// stages confirmed: `DISPLAY_ONLY_GC16` (refresh writing no pixel byte),
/// `REVERSIBLE_PIXELS_GC16` (4096 bytes inverted, restored, verified),
/// `SCREEN_SNAPSHOT_RESTORE` (the full 8,494,080-byte visible screen
/// snapshotted, changed, and restored -- the guarantee everything else rests
/// on), `REVERSIBLE_PIXELS_DU` (same, partial-refresh waveform), and
/// `WAIT_TIMING_GC16_DU` (GC16/GL16/DU waveforms timed, a further region
/// restored and verified). `kobo guard-test` then restored the full screen
/// after a deliberately-failed child, and Nickel was alive and healthy after
/// six stop/hand-back cycles with no kernel reset.
pub const LIBRA_H2O_384: DeviceProfile = DeviceProfile {
    id: "libra-h2o-384",
    model: "Kobo Libra H2O",
    device_code: 384,
    device_tree_model: "Freescale i.MX6SLL NTX Board",
    compatible_fragments: &["fsl,imx6sll"],
    framebuffer_id: "mxc_epdc_fb",
    framebuffer_controller: FramebufferController::MxcfbV2,
    completion_wait: CompletionWait::ReliableIoctl,
    width: 1264,
    height: 1680,
    pixels_per_inch: 300,
    virtual_width: 1280,
    virtual_height: 1792,
    x_offset: 0,
    y_offset: 0,
    bits_per_pixel: 32,
    grayscale: 0,
    stride: 5120,
    memory_length: 9_175_040,
    framebuffer_kind: 0,
    framebuffer_visual: 2,
    rotation: 0,
    red: Bitfield {
        offset: 16,
        length: 8,
        msb_right: 0,
    },
    green: Bitfield {
        offset: 8,
        length: 8,
        msb_right: 0,
    },
    blue: Bitfield {
        offset: 0,
        length: 8,
        msb_right: 0,
    },
    alpha: Bitfield {
        offset: 24,
        length: 8,
        msb_right: 0,
    },
    touch_transform: TouchTransform::TransposeMirrorX,
    reference_rotation: 0,
    // Rotation 2 (buttons-left) is the framebuffer's own reported half-turn
    // pairing with rotation 0, confirmed by `kobo doctor`. The composed
    // transform at that pose (`swap_axes: true, mirror_x: false,
    // mirror_y: true` -- the mechanical `rotated_180` of the base transform)
    // was itself confirmed with a four-corner `kobo touch-probe` pass: all
    // four taps landed in their correct quadrant. See the doc comment above
    // this constant for the raw values.
    verified_rotations: &[0, 2],
    geometry_rule: GeometryRule::MxcEpdcV2 { num_screens: 2 },
    touch_name: "cyttsp5_mt",
    touch_x_min: 0,
    touch_x_max: 1679,
    touch_y_min: 0,
    touch_y_max: 1263,
    serial_prefix: "N873",
    firmware_versions: &["4.38.23697"],
    kernel_release: "4.1.15-00417-g0c800cffe1f9",
    // True per maintainer sign-off in BandarLabs/Cobalt#184; see the doc
    // comment above.
    write_ready: true,
    // Unmeasured on this device. Not copied from the Libra 2: that evidence
    // is specific to its wpa_supplicant behaviour and this is older, different
    // firmware on the same SoC family.
    leftover_radio_daemons: &[],
    hand_back: HandBack::Reboot,
    reap_nickel_supplicant: false,
    colour_panel: false,
    front_light: LightLayout::Aggregate,
    warmth: Warmth::Unmapped,
};

/// Kobo Nia, the i.MX6ULL board, ported and measured by its owner in
/// BandarLabs/Cobalt#45.
///
/// Measured with `kobo doctor` on firmware 4.38.23684. The geometry satisfies
/// the [`GeometryRule::MxcEpdcV2`] derivation with one screen
/// (`ALIGN(758, 32) = 768`, `ALIGN(1024, 128) * 1 = 1024`, stride
/// `768 * 4 = 3072`), but the rule stays [`GeometryRule::Fixed`] and the
/// verified set stays one pose, as for the Clara HD: the pose at rotation 1
/// has not been seen on this panel.
///
/// The touch controller names itself `elan-touch`, not the `Elan Touchscreen`
/// of the Libra 2, and reports landscape ranges 0..1024 by 0..758. Its mapping
/// was confirmed by a touch about a centimetre in from the top left: raw
/// `(109, 654)` landed at display `(104, 109)`, which is
/// [`TouchTransform::TransposeMirrorX`].
///
/// Completion waits are bypassed; see [`CompletionWait::BypassUnreliableMxcfb`].
///
/// `write_ready` is true on maintainer sign-off, backed by the owner's
/// footage of the launcher and apps running on the device, not by the
/// attended evidence block in `docs/PORTING.md`. Still unmeasured:
///
/// - Sandbox results on this 4.1.15 kernel, and refresh timing over a few
///   hundred updates with the completion wait bypassed.
/// - The other hardware revision. The measured unit is `PCB='E60U20'`,
///   `PCB_REV=0x10`, `PCB_LVL='A'`, `PMIC='RC5T619'`, `FL_PWM='LM3630x1a'`.
///   A later Nia ships a BD71828 PMIC under the same device code, with its
///   power button on a separate `bd71828-pwrkey` input. The exact kernel
///   match probably excludes it, since Kobo's published Nia kernel carries
///   only the RC5T619 driver, but that has not been observed.
pub const NIA_382: DeviceProfile = DeviceProfile {
    id: "nia-382",
    model: "Kobo Nia",
    device_code: 382,
    device_tree_model: "Freescale i.MX6 ULL DDR3 NTX Board",
    compatible_fragments: &["fsl,imx6ull-ddr3-arm2", "fsl,imx6ull"],
    framebuffer_id: "mxc_epdc_fb",
    framebuffer_controller: FramebufferController::MxcfbV2,
    completion_wait: CompletionWait::BypassUnreliableMxcfb,
    width: 758,
    height: 1024,
    pixels_per_inch: 212,
    virtual_width: 768,
    virtual_height: 1024,
    x_offset: 0,
    y_offset: 0,
    bits_per_pixel: 32,
    grayscale: 0,
    stride: 3072,
    memory_length: 3_145_728,
    framebuffer_kind: 0,
    framebuffer_visual: 2,
    rotation: 3,
    red: Bitfield {
        offset: 16,
        length: 8,
        msb_right: 0,
    },
    green: Bitfield {
        offset: 8,
        length: 8,
        msb_right: 0,
    },
    blue: Bitfield {
        offset: 0,
        length: 8,
        msb_right: 0,
    },
    alpha: Bitfield {
        offset: 24,
        length: 8,
        msb_right: 0,
    },
    touch_transform: TouchTransform::TransposeMirrorX,
    reference_rotation: 3,
    verified_rotations: &[3],
    geometry_rule: GeometryRule::Fixed,
    touch_name: "elan-touch",
    touch_x_min: 0,
    touch_x_max: 1024,
    touch_y_min: 0,
    touch_y_max: 758,
    serial_prefix: "N306",
    firmware_versions: &["4.38.23684"],
    kernel_release: "4.1.15-00463-g38afd5cea756",
    // True per maintainer sign-off on owner footage; see the doc comment.
    write_ready: true,
    // Unmeasured on this device.
    leftover_radio_daemons: &[],
    hand_back: HandBack::Reboot,
    reap_nickel_supplicant: false,
    colour_panel: false,
    front_light: LightLayout::Aggregate,
    warmth: Warmth::Unmapped,
};

/// How a session gives the device back to the stock reader when it ends.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HandBack {
    /// Start Nickel again, which is the quickest way back.
    RestartReader,
    /// Sync and reboot, for a model whose reader cannot be started twice in
    /// one boot.
    Reboot,
}

/// Kobo Forma N782, product 377. The owner reported the geometry, identity
/// and physical taps in BandarLabs/Cobalt#305 on firmware 4.38.23828.
/// With the buttons on the right (rotation 3), raw X increases down the
/// left edge and raw Y decreases along the bottom edge toward the right.
/// The other portrait pose and the 32 GB model (380) remain unverified.
///
/// Two snapshot restores timed out before a reboot. Keep the normal update
/// wait and provisional i.MX light controls pending recovery and exit tests.
pub const FORMA_377: DeviceProfile = DeviceProfile {
    id: "forma-377",
    model: "Kobo Forma",
    device_code: 377,
    device_tree_model: "Freescale i.MX6SLL NTX Board",
    compatible_fragments: &["fsl,imx6sll"],
    framebuffer_id: "mxc_epdc_fb",
    framebuffer_controller: FramebufferController::MxcfbV2,
    completion_wait: CompletionWait::ReliableIoctl,
    width: 1440,
    height: 1920,
    pixels_per_inch: 300,
    virtual_width: 1440,
    virtual_height: 1920,
    x_offset: 0,
    y_offset: 0,
    bits_per_pixel: 32,
    grayscale: 0,
    stride: 5760,
    memory_length: 11_796_480,
    framebuffer_kind: 0,
    framebuffer_visual: 2,
    rotation: 3,
    red: Bitfield {
        offset: 16,
        length: 8,
        msb_right: 0,
    },
    green: Bitfield {
        offset: 8,
        length: 8,
        msb_right: 0,
    },
    blue: Bitfield {
        offset: 0,
        length: 8,
        msb_right: 0,
    },
    alpha: Bitfield {
        offset: 24,
        length: 8,
        msb_right: 0,
    },
    touch_transform: TouchTransform::TransposeMirrorX,
    reference_rotation: 3,
    verified_rotations: &[3],
    geometry_rule: GeometryRule::Fixed,
    touch_name: "cyttsp5_mt",
    touch_x_min: 0,
    touch_x_max: 1919,
    touch_y_min: 0,
    touch_y_max: 1439,
    serial_prefix: "N782",
    firmware_versions: &["4.38.23828"],
    kernel_release: "4.1.15-00287-gc98fdced63d6",
    write_ready: false,
    leftover_radio_daemons: &[],
    hand_back: HandBack::Reboot,
    reap_nickel_supplicant: false,
    colour_panel: false,
    front_light: LightLayout::Imx,
    warmth: Warmth::Unmapped,
};

pub const SUPPORTED_PROFILES: &[&DeviceProfile] = &[
    &CLARA_BW_391,
    &TOLINO_SHINE_5_T302,
    &CLARA_BW_395,
    &CLARA_HD_376,
    &CLARA_COLOUR_393,
    &CLARA_2E_386,
    &ELIPSA_2E_389,
    &LIBRA_2_388,
    &LIBRA_COLOUR_390,
    &LIBRA_COLOUR_390_446,
    &LIBRA_H2O_384,
    &NIA_382,
    &FORMA_377,
];

pub const WRITE_EVIDENCE_PENDING: &str =
    "owner-attended display, touch, exit, and recovery evidence is incomplete";

/// How well known the hardware a session resolved is.
///
/// The distinction lives here rather than beside the framebuffer because it is
/// a statement about the profile table: whether this reader is in it, and
/// whether the firmware it is running was measured. What is done about that is
/// somebody else's decision, and the two callers who make it disagree, so this
/// deliberately carries no policy of its own.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Standing {
    /// A measured profile claims this model, on a firmware branch it covers.
    Measured,
    /// A profile claims this model on a firmware branch it covers, but its
    /// owner-attended evidence is still awaiting review, so it is not
    /// write-ready. The firmware is not the reason for any notice.
    AwaitingReview,
    /// A measured profile claims this model, but not this firmware branch.
    UntestedFirmware,
    /// No profile claims this reader, so one was derived from its own probe.
    Unmeasured,
}

/// The firmware generation Cobalt can be started on.
///
/// NickelMenu is the only way into Cobalt from the reader's own menus, and it
/// hooks Nickel by resolving mangled C++ symbols out of `libnickel` and
/// rewriting a GOT entry behind one of them. That is a 4.x arrangement. It does
/// not hold on the 5.x firmware, so a 5.x reader could be installed onto and
/// then have no way to start what was installed.
///
/// This is why the generation is checked apart from the branch. An untested
/// branch is a risk an owner can weigh, and [`Standing::UntestedFirmware`]
/// lets them. A reader that cannot launch Cobalt at all is not a risk, it is a
/// dead end, and consenting to it would only mean agreeing to a device that
/// does nothing.
pub const SUPPORTED_FIRMWARE_GENERATION: u32 = 4;

/// How the blocker for an unlaunchable firmware generation begins.
///
/// Deliberately not [`FIRMWARE_BLOCKER`]. That prefix marks the blockers an
/// informed owner may waive, and this one must outlive any consent.
pub const FIRMWARE_GENERATION_BLOCKER: &str = "firmware generation";

/// How every firmware-version blocker begins.
///
/// Shared so that the message and the rule deciding whether an owner may waive
/// it are written once. Two copies of this string would let a reworded refusal
/// silently become unwaivable, and the symptom would be a device that stops
/// offering the choice rather than anything that looks like a bug.
pub const FIRMWARE_BLOCKER: &str = "firmware version";

/// Returns the exact supported profile authorized for ordinary device writes.
///
/// A hardware match alone deliberately is not enough. The profile must have
/// completed its attended evidence and every identity field must match the
/// reviewed device and firmware exactly.
///
/// # Errors
///
/// Returns every write blocker when no supported profile matches, the profile
/// is still awaiting attended evidence, or exact device identity is missing or
/// different.
pub fn write_ready_profile(
    snapshot: &DeviceSnapshot,
) -> Result<&'static DeviceProfile, Vec<String>> {
    let profile = identify_profile(snapshot)
        .ok_or_else(|| vec!["no supported hardware profile matched this device".to_owned()])?;
    let report = profile.validate(snapshot);
    if report.readiness == Readiness::WriteReady {
        Ok(profile)
    } else {
        Err(report.write_blockers)
    }
}

/// Whether a blocker says only that the firmware is on a branch nobody
/// measured.
///
/// Narrower than [`FIRMWARE_BLOCKER`] on purpose. A version that could not be
/// read shares that prefix, and waiving it would let a reader whose firmware
/// is unknown through without anyone having seen that it is 4.x.
fn is_branch_mismatch(blocker: &str) -> bool {
    blocker.starts_with(&format!("{FIRMWARE_BLOCKER}: expected a "))
}

/// Returns the profile an owner-run tool may write through, which is
/// [`write_ready_profile`] without its firmware branch.
///
/// The synthetic tap, the touch probe, the guardian and the bounded smoke run
/// are started by someone holding the reader. They used to refuse it the
/// moment Kobo moved it to a firmware branch no profile was measured on, while
/// the Cobalt session on the same reader carried on after the owner accepted
/// the untested-firmware notice. The tools were stricter than the product they
/// exist to test, and the strictness bought nothing: a tap goes into the
/// kernel's touch node beneath the stock reader, and a smoke frame into the
/// framebuffer, so where either lands is decided by the panel, the digitiser
/// and the driver. Those are what the device code, serial prefix and kernel
/// release pin, and those stay exact.
///
/// A generation the reader cannot launch Cobalt on is not a branch and stays
/// refused, as does a profile still waiting for its attended evidence.
///
/// # Errors
///
/// Returns every remaining blocker when no profile claims the device or the
/// claiming profile disagrees with it on anything but the firmware branch.
pub fn attended_write_profile(
    snapshot: &DeviceSnapshot,
) -> Result<&'static DeviceProfile, Vec<String>> {
    let profile = identify_profile(snapshot)
        .ok_or_else(|| vec!["no supported hardware profile matched this device".to_owned()])?;
    let blockers = profile.attended_write_blockers(snapshot);
    if blockers.is_empty() {
        Ok(profile)
    } else {
        Err(blockers)
    }
}

/// Picks the profile this device is, preferring identity over geometry.
///
/// Two readers can expose the same framebuffer geometry. Clara Colour reports
/// the same geometry and controller interfaces as Clara BW.
///
/// The fallback to a geometry-only match is deliberate and read-only-safe.
/// Before it, a profile whose device code and serial prefix agree is
/// preferred, so a reader on firmware nobody measured is still recognised as
/// itself rather than as the first profile that shares its panel.
#[must_use]
pub fn identify_profile(snapshot: &DeviceSnapshot) -> Option<&'static DeviceProfile> {
    let geometry_matched = |profile: &&'static DeviceProfile| {
        profile.validate(snapshot).readiness != Readiness::Rejected
    };
    SUPPORTED_PROFILES
        .iter()
        .copied()
        .find(|profile| {
            geometry_matched(profile) && profile.write_identity_blockers(snapshot).is_empty()
        })
        .or_else(|| claimed_profile(snapshot))
        .or_else(|| SUPPORTED_PROFILES.iter().copied().find(geometry_matched))
}

/// The profile that claims this reader by identity: the geometry matches and
/// the device code and serial prefix agree. The firmware may differ, and the
/// profile need not be write-ready.
///
/// This is what recognises a reader as itself, as opposed to a profile that
/// merely shares its panel. Recovery uses it too: it has to undo what a
/// session changed, and an owner can run a session on a profile that is not
/// yet write-ready.
#[must_use]
pub fn claimed_profile(snapshot: &DeviceSnapshot) -> Option<&'static DeviceProfile> {
    let identity = &snapshot.identity;
    SUPPORTED_PROFILES.iter().copied().find(|profile| {
        identity.device_code == Some(profile.device_code)
            && identity.serial_prefix.as_deref() == Some(profile.serial_prefix)
            && profile.validate(snapshot).readiness != Readiness::Rejected
    })
}

/// True when a serial is shaped like an identity Cobalt can match.
///
/// Kobo serials begin with `N` or `P` and three digits. Any such prefix
/// passes, including model codes with no profile, because profile support is
/// checked once the device is matched. The only other shapes accepted are the
/// exact serial prefixes of supported profiles that are not Kobo-shaped,
/// which today is the converted Tolino Shine 5's `T302`.
#[must_use]
pub fn is_matchable_serial(serial: &str) -> bool {
    fn kobo_shaped(bytes: &[u8]) -> bool {
        bytes.len() >= 4
            && (bytes[0] == b'N' || bytes[0] == b'P')
            && bytes[1..4].iter().all(u8::is_ascii_digit)
    }
    kobo_shaped(serial.as_bytes())
        || SUPPORTED_PROFILES.iter().any(|profile| {
            !kobo_shaped(profile.serial_prefix.as_bytes())
                && serial.starts_with(profile.serial_prefix)
        })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Bitfield {
    pub offset: u32,
    pub length: u32,
    pub msb_right: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FramebufferSnapshot {
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub virtual_width: u32,
    pub virtual_height: u32,
    pub x_offset: u32,
    pub y_offset: u32,
    pub bits_per_pixel: u32,
    pub grayscale: u32,
    pub stride: u32,
    pub memory_length: u32,
    pub kind: u32,
    pub visual: u32,
    pub rotation: u32,
    pub red: Bitfield,
    pub green: Bitfield,
    pub blue: Bitfield,
    pub alpha: Bitfield,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TouchSnapshot {
    pub path: String,
    pub name: String,
    pub x_min: i32,
    pub x_max: i32,
    pub y_min: i32,
    pub y_max: i32,
}

/// Non-identifying device identity fields.
///
/// The device serial number is deliberately never captured. Only its model
/// prefix is retained, because the full serial is personal hardware data that
/// nothing in this project needs.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct IdentitySnapshot {
    pub serial_prefix: Option<String>,
    pub firmware_version: Option<String>,
    pub kernel_release: Option<String>,
    pub device_code: Option<u16>,
}

impl IdentitySnapshot {
    /// Parses `/mnt/onboard/.kobo/version` and `/proc/sys/kernel/osrelease`.
    ///
    /// The version file is a comma separated list whose first field is the
    /// serial number, third field is the firmware version, and last field is a
    /// UUID whose trailing digits are the device code.
    #[must_use]
    pub fn parse(version_file: Option<&str>, kernel_release: Option<&str>) -> Self {
        let fields: Vec<&str> = version_file
            .map(|line| line.trim().split(',').collect())
            .unwrap_or_default();
        Self {
            serial_prefix: fields
                .first()
                .map(|serial| serial.chars().take(4).collect::<String>())
                .filter(|prefix| prefix.len() == 4),
            firmware_version: fields
                .get(2)
                .map(|value| (*value).trim().to_owned())
                .filter(|value| !value.is_empty()),
            kernel_release: kernel_release
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty()),
            device_code: fields.last().and_then(|uuid| {
                let digits: String = uuid
                    .rsplit('-')
                    .next()?
                    .trim_start_matches('0')
                    .chars()
                    .collect();
                digits.parse().ok()
            }),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DeviceSnapshot {
    pub compatible: Vec<String>,
    pub model: Option<String>,
    pub framebuffer: Option<FramebufferSnapshot>,
    pub touch: Option<TouchSnapshot>,
    pub identity: IdentitySnapshot,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeviceProfile {
    pub id: &'static str,
    pub model: &'static str,
    pub device_code: u16,
    pub device_tree_model: &'static str,
    pub compatible_fragments: &'static [&'static str],
    pub framebuffer_id: &'static str,
    /// Which update ABI this device's framebuffer driver implements.
    pub framebuffer_controller: FramebufferController,
    /// Whether the controller's completion ioctl can be trusted on this board.
    pub completion_wait: CompletionWait,
    pub width: u32,
    pub height: u32,
    pub pixels_per_inch: u16,
    pub virtual_width: u32,
    pub virtual_height: u32,
    pub x_offset: u32,
    pub y_offset: u32,
    pub bits_per_pixel: u32,
    pub grayscale: u32,
    pub stride: u32,
    pub memory_length: u32,
    pub framebuffer_kind: u32,
    pub framebuffer_visual: u32,
    pub rotation: u32,
    pub red: Bitfield,
    pub green: Bitfield,
    pub blue: Bitfield,
    pub alpha: Bitfield,
    /// How the touch controller's axes relate to the visible display.
    ///
    /// Kept separate from `rotation` because the two answer different
    /// questions. `rotation` is read back from the framebuffer and is compared
    /// during validation, so it has to stay whatever the kernel reports. How
    /// the digitiser is mounted underneath the panel is a fact about the
    /// hardware that no framebuffer field records, and it has to be measured.
    pub touch_transform: TouchTransform,
    /// The orientation `touch_transform` is written in.
    ///
    /// `Transpose` on its own means nothing without "relative to what". The
    /// anchor is physical rather than numeric: the Libra 2's mapping was
    /// measured with the page-turn buttons on the right and the USB-C port on
    /// the top edge, which this device reports as `rotate: 1`.
    ///
    /// This constrains nothing at validation time. It names the frame the
    /// digitiser fact is expressed in, so that a live rotation can be composed
    /// against it. Recorded explicitly because a later reader will otherwise
    /// delete it as redundant with `rotation`, which it currently equals on
    /// every profile and which answers a different question: `rotation` is a
    /// pose snapshot that moves as the reader is handled, and this does not.
    pub reference_rotation: u32,
    /// The rotations this profile has been verified at, on the digitiser and
    /// on the panel both.
    ///
    /// Validation accepts a device only at a rotation in this set, and
    /// [`PanelPose::resolve`] refuses any other. Every entry must differ from
    /// `reference_rotation` by zero or a half turn, because that is all
    /// [`PanelPose`] can compose; a quarter turn entry would be refused at
    /// resolve time anyway, loudly. Widening this set is a measurement, not an
    /// edit: both the digitiser mapping and the image placement have to be
    /// confirmed on the physical device at the new pose first.
    pub verified_rotations: &'static [u32],
    /// How the pose geometry fields follow from the panel dimensions.
    pub geometry_rule: GeometryRule,
    pub touch_name: &'static str,
    pub touch_x_min: i32,
    pub touch_x_max: i32,
    pub touch_y_min: i32,
    pub touch_y_max: i32,
    pub serial_prefix: &'static str,
    /// Exact firmware releases covered by owner-attended evidence.
    pub firmware_versions: &'static [&'static str],
    pub kernel_release: &'static str,
    /// True only after owner-attended hardware evidence has been reviewed.
    pub write_ready: bool,
    /// Radio daemons of Nickel's that the hand-back must stop before the
    /// reader is restarted, named by their exact executable path.
    ///
    /// Nickel launches these detached and parented to init, so stopping the
    /// reader never takes one down and it survives the whole Cobalt session.
    /// A restarted Nickel then launches its own, and the two fight over one
    /// piece of hardware.
    ///
    /// Two have been observed, at different layers:
    ///
    /// * `/bin/wpa_supplicant` on the Libra 2. Two of them fight over `wlan0`
    ///   and Wi-Fi stays down until a reboot. Measured on the device: killing
    ///   the leftover before the hand-back gives a clean recovery every time,
    ///   and leaving it gives the retry loop every time.
    /// * `/usr/bin/wmt_launcher` on the Clara BW, which owns the `MediaTek`
    ///   combo chip through `/dev/stpwmt`. The second one cannot open that
    ///   node and wedges in `WMT_open` uninterruptibly, so it cannot even be
    ///   killed afterwards. One is left behind per session, and Wi-Fi holds up
    ///   only while the one from boot still owns the chip, which is why the
    ///   symptom looks intermittent and worsens the longer a reader is up.
    ///
    /// A list rather than a flag because these are different daemons on
    /// different devices, and a device can want more than one.
    ///
    /// Per profile rather than unconditional for the usual reason: a radio is
    /// evidence about one device, and the `MediaTek` parts share their Wi-Fi
    /// stack with Bluetooth. Do not silently change a device nobody here can
    /// test; name a daemon for a device once the symptom and the fix are
    /// observed on it.
    pub leftover_radio_daemons: &'static [&'static str],
    /// How a session gives the device back to the stock reader.
    ///
    /// On the Clara BW running firmware 4.46.23852, Nickel cannot be started a
    /// second time in one boot. Measured on 2026-12-06: five hand-backs in a
    /// row, one of them a plain restart of Nickel with no Cobalt code running
    /// at all, and each reset the device about five seconds after Nickel
    /// started, silently, with no kernel panic and the hardware watchdog in
    /// either state. The reset lands inside NickelMenu's start window, so the
    /// reader came back each time with its menu switched off and no way into
    /// Cobalt. A synced reboot reaches the stock reader in about the same
    /// time, keeps the menu, and cuts nothing off mid-write.
    ///
    /// Every model reboots, not only the one measured. Readers on other
    /// models reported Cobalt vanishing from the menu with nothing else gone,
    /// which is what this reset leaves behind, and the firmware that brought
    /// it ships across the range. A reboot costs a few seconds against a
    /// restart; a menu switched off costs the owner a reinstall. Kept per
    /// profile so a model shown to restart cleanly on every firmware it runs
    /// can have the restart back.
    pub hand_back: HandBack,
    /// Whether Nickel's leftover `wpa_supplicant` is stopped before hand-back.
    ///
    /// Independent of [`Self::leftover_radio_daemons`]: that list names every
    /// leftover radio process to reap, while this flag is the measured
    /// two-supplicant collision on `wlan0`.
    pub reap_nickel_supplicant: bool,
    /// Whether the panel has a colour filter array over its greyscale layer.
    ///
    /// A Kaleido panel reports exactly the same framebuffer as its greyscale
    /// sibling: 32 bits per pixel, the same bitfields, the same geometry. The
    /// difference is downstream of the framebuffer, in the controller, which
    /// on these panels reads the red, green and blue bytes separately and
    /// drives each sub-pixel behind its own filter. Nothing readable from
    /// `/sys` or the framebuffer says so, which is why it is a profile fact.
    ///
    /// When false, the runtime writes every pixel with equal red, green and
    /// blue and never asks for colour processing; a colour picture is drawn
    /// as its luminance. When true, a picture that arrived in colour is
    /// written in colour and the update asks the controller to use the
    /// filter. The greyscale path is identical either way, so a wrong `true`
    /// costs colour content and nothing else.
    pub colour_panel: bool,
    /// Which front light control sets the brightness, and whether the warmth
    /// may be moved. See [`LightLayout`].
    pub front_light: LightLayout,
    /// Whether the warmth of the light can be set, and through which control
    /// and in which direction. See [`Warmth`].
    pub warmth: Warmth,
}

/// Pose geometry derived by a profile's [`GeometryRule`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExpectedGeometry {
    pub virtual_width: u32,
    pub virtual_height: u32,
    pub stride: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Readiness {
    Rejected,
    ReadOnlyMatched,
    WriteReady,
}

impl fmt::Display for Readiness {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected => formatter.write_str("rejected"),
            Self::ReadOnlyMatched => formatter.write_str("read-only matched"),
            Self::WriteReady => formatter.write_str("write ready"),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ValidationReport {
    pub readiness: Readiness,
    pub mismatches: Vec<String>,
    pub write_blockers: Vec<String>,
}

impl DeviceProfile {
    #[must_use]
    pub fn validate(&self, snapshot: &DeviceSnapshot) -> ValidationReport {
        let mut mismatches = Vec::new();
        let mut blockers = Vec::new();

        for fragment in self.compatible_fragments {
            if !snapshot
                .compatible
                .iter()
                .any(|value| value.contains(fragment))
            {
                mismatches.push(format!("device tree does not contain {fragment}"));
            }
        }
        if snapshot.model.as_deref() != Some(self.device_tree_model) {
            mismatches.push(format!(
                "device tree model: expected {}, found {}",
                self.device_tree_model,
                snapshot.model.as_deref().unwrap_or("<missing>")
            ));
        }

        match &snapshot.framebuffer {
            Some(framebuffer) => {
                validate_framebuffer(self, framebuffer, &mut mismatches, &mut blockers);
            }
            None => mismatches.push("framebuffer probe unavailable".to_owned()),
        }

        match &snapshot.touch {
            Some(touch) => validate_touch(self, touch, &mut mismatches),
            None => mismatches.push("touch probe unavailable".to_owned()),
        }

        // The write gate and the verdict used to be strangers: an
        // unconditional "intentionally incomplete" blocker made WriteReady
        // unreachable for every profile, while the write path consulted
        // write_identity_blockers() separately and wrote anyway. The verdict
        // now reports the condition the write path actually enforces.
        blockers.extend(self.write_identity_blockers(snapshot));
        if !self.write_ready {
            blockers.push(WRITE_EVIDENCE_PENDING.to_owned());
        }

        let readiness = if !mismatches.is_empty() {
            Readiness::Rejected
        } else if blockers.is_empty() {
            Readiness::WriteReady
        } else {
            Readiness::ReadOnlyMatched
        };

        ValidationReport {
            readiness,
            mismatches,
            write_blockers: blockers,
        }
    }

    /// The pose geometry this profile expects a framebuffer to report.
    ///
    /// Derived from the panel dimensions by the profile's [`GeometryRule`],
    /// or the stored constants under [`GeometryRule::Fixed`]. Every rotation
    /// in the verified set is a half turn from the reference, which preserves
    /// width and height, so the visible dimensions are the profile's own at
    /// every rotation validation can accept.
    #[must_use]
    pub const fn expected_geometry(&self) -> ExpectedGeometry {
        match self.geometry_rule {
            GeometryRule::Fixed => ExpectedGeometry {
                virtual_width: self.virtual_width,
                virtual_height: self.virtual_height,
                stride: self.stride,
            },
            GeometryRule::MxcEpdcV2 { num_screens } => {
                let virtual_width = align_up(self.width, 32);
                let page_scale = self.bits_per_pixel / 16;
                ExpectedGeometry {
                    virtual_width,
                    virtual_height: align_up(self.height, 128) * num_screens / page_scale,
                    stride: virtual_width * self.bits_per_pixel / 8,
                }
            }
        }
    }

    /// Whether this profile covers `observed`, which it does for any build on a
    /// release branch the profile has actually been measured on.
    ///
    /// The exact builds in [`DeviceProfile::firmware_versions`] remain the
    /// record of what was put on a physical device, and the branch is derived
    /// from them rather than stored beside them. Two lists cannot drift apart
    /// that way, and nobody can widen the gate without also claiming a device
    /// was tested.
    #[must_use]
    pub fn accepts_firmware(&self, observed: &str) -> bool {
        let Some(observed) = firmware_branch(observed) else {
            return false;
        };
        self.firmware_branches().contains(&observed)
    }

    /// The release branches this profile has been measured on.
    ///
    /// Only used to say what would have been accepted, so a refusal names a
    /// branch an owner can compare against rather than a build number that
    /// tells them nothing.
    #[must_use]
    pub fn firmware_branches(&self) -> Vec<&'static str> {
        let mut branches = self
            .firmware_versions
            .iter()
            .copied()
            .filter_map(firmware_branch)
            .collect::<Vec<_>>();
        branches.sort_unstable();
        branches.dedup();
        branches
    }

    /// The reasons a write must be refused even after an informed owner has
    /// accepted the risk.
    ///
    /// Two blockers describe something an owner is in a position to decide
    /// about: that nobody has measured this firmware branch, and that nobody
    /// has watched this panel take a write. Saying so plainly and letting them
    /// answer is the whole of the consent path.
    ///
    /// Nothing else here is theirs to waive. A device code, serial prefix or
    /// kernel release that disagrees with the profile means the profile is
    /// describing different hardware, and an owner accepting that would be
    /// accepting a mistake rather than a risk.
    #[must_use]
    pub fn unwaivable_write_blockers(&self, snapshot: &DeviceSnapshot) -> Vec<String> {
        self.validate(snapshot)
            .write_blockers
            .into_iter()
            .filter(|blocker| {
                blocker.as_str() != WRITE_EVIDENCE_PENDING && !blocker.starts_with(FIRMWARE_BLOCKER)
            })
            .collect()
    }

    /// The write blockers an owner-run tool still has to respect: everything
    /// but an unmeasured firmware branch.
    ///
    /// See [`attended_write_profile`] for why the branch is the one thing
    /// these tools set aside. The evidence-pending blocker is kept, because a
    /// panel nobody has watched take a write is a question about the hardware,
    /// and a tool is no better placed to answer it than the profile is.
    #[must_use]
    pub fn attended_write_blockers(&self, snapshot: &DeviceSnapshot) -> Vec<String> {
        self.validate(snapshot)
            .write_blockers
            .into_iter()
            .filter(|blocker| !is_branch_mismatch(blocker))
            .collect()
    }

    /// Returns the reasons this device may not be written to.
    ///
    /// Hardware geometry alone is not proof of identity, because another device
    /// could report a compatible framebuffer. Any write path additionally
    /// requires the exact device code, kernel release, and serial model prefix
    /// this profile was measured against, and a firmware version on a branch it
    /// was measured on.
    ///
    /// Firmware is the one field here that moves under an owner who changed
    /// nothing about their device. Kobo updates readers on its own schedule, so
    /// pinning the build number took the platform away from everybody on a
    /// model each time a wave shipped, until somebody holding that hardware
    /// re-tested it. The kernel release is the field that actually tracks the
    /// driver stack a profile was measured against, and it stays exact.
    #[must_use]
    pub fn write_identity_blockers(&self, snapshot: &DeviceSnapshot) -> Vec<String> {
        let mut blockers = Vec::new();
        let identity = &snapshot.identity;

        match identity.device_code {
            Some(code) if code == self.device_code => {}
            Some(code) => blockers.push(format!(
                "device code: expected {}, found {code}",
                self.device_code
            )),
            None => blockers.push("device code could not be read".to_owned()),
        }
        compare_identity(
            &mut blockers,
            "serial model prefix",
            self.serial_prefix,
            identity.serial_prefix.as_deref(),
        );
        match identity.firmware_version.as_deref() {
            // Checked before the branch, and separately from it, because a
            // reader NickelMenu cannot hook has nothing to weigh: it would be
            // installed onto and then never able to start.
            Some(version) if !launchable_generation(version) => blockers.push(format!(
                "{FIRMWARE_GENERATION_BLOCKER}: expected {SUPPORTED_FIRMWARE_GENERATION}.x, \
                 found {version}, which NickelMenu cannot hook"
            )),
            Some(version) if self.accepts_firmware(version) => {}
            Some(version) => blockers.push(format!(
                "{FIRMWARE_BLOCKER}: expected a {} build, found {version}",
                self.firmware_branches().join(" or ")
            )),
            None => blockers.push("firmware version could not be read".to_owned()),
        }
        compare_identity(
            &mut blockers,
            "kernel release",
            self.kernel_release,
            identity.kernel_release.as_deref(),
        );
        blockers
    }
}

/// Why a profile could not be resolved against the orientation a device is in.
///
/// A refusal here has to be as loud as a rejected profile. It cannot be
/// swallowed by a caller and it must never reach the touch decoder, where an
/// unresolvable pose would look like taps quietly going nowhere rather than
/// like a device Cobalt declines to drive.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PoseError {
    /// The device is in an orientation this profile has not been measured in.
    UnverifiedRotation {
        observed: u32,
        verified: &'static [u32],
    },
    /// The visible geometry disagrees with the profile at an orientation the
    /// profile does claim to describe.
    GeometryMismatch {
        field: &'static str,
        observed: u32,
        expected: u32,
    },
    /// The probe returned no framebuffer at all.
    FramebufferMissing,
    /// The orientation differs from the profile's reference frame by a quarter
    /// turn, which nobody has measured on this device.
    UnsupportedRotationDelta { observed: u32, reference: u32 },
}

impl fmt::Display for PoseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnverifiedRotation { observed, verified } => write!(
                formatter,
                "device is at rotation {observed}, and this profile is only verified at {verified:?}"
            ),
            Self::GeometryMismatch {
                field,
                observed,
                expected,
            } => write!(
                formatter,
                "{field}: expected {expected}, found {observed}"
            ),
            Self::FramebufferMissing => formatter.write_str("no framebuffer to resolve against"),
            Self::UnsupportedRotationDelta {
                observed,
                reference,
            } => write!(
                formatter,
                "rotation {observed} is a quarter turn from the reference rotation {reference}, \
                 and no quarter turn has been measured on this device"
            ),
        }
    }
}

/// A profile resolved against the orientation the device is actually in.
///
/// A [`DeviceProfile`] describes hardware. Which way up the reader is being
/// held is not hardware: the framebuffer's `rotation` flips between 1 and 3 as
/// a Libra 2 is handled, with every geometry field unchanged. A pose is the
/// pairing of the two, resolved once, at the point where a live framebuffer is
/// available.
///
/// # What this does
///
/// `resolve` accepts any rotation in the profile's verified set and composes
/// the digitiser mapping with the half-turn delta from the reference frame.
/// Composition landed before validation relaxed, in that order deliberately:
/// composing early buys nothing but is safe, where relaxing early would have
/// put taps in the wrong place without failing. Both poses were confirmed on
/// the Libra 2 panel before validation was widened.
///
/// This type is also the shape
/// live re-resolution would need, if the reader is ever to be turned over
/// mid-session, which is out of scope here.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PanelPose<'a> {
    profile: &'a DeviceProfile,
    rotation: u32,
    width: u32,
    height: u32,
    mapping: TouchMapping,
}

impl<'a> PanelPose<'a> {
    /// The pose the profile was measured in.
    ///
    /// For callers with no device in front of them. It asserts an orientation
    /// rather than observing one, so it is right for the simulator and for
    /// tests, and wrong for anything holding a framebuffer.
    #[must_use]
    pub const fn reference(profile: &'a DeviceProfile) -> Self {
        Self {
            profile,
            rotation: profile.rotation,
            width: profile.width,
            height: profile.height,
            mapping: profile.touch_transform.lower(),
        }
    }

    /// Composes the digitiser mapping against an orientation.
    ///
    /// The digitiser is fixed to the glass, so the profile's mapping is a
    /// constant expressed in the frame named by `reference_rotation`. What
    /// moves is the image. Composition is therefore by the difference between
    /// the live orientation and that frame.
    ///
    /// Only a difference of zero or a half turn is supported. A quarter turn is
    /// refused, and that refusal is load-bearing rather than cautious. The
    /// driver swaps the clockwise and anticlockwise numbering under a hardware
    /// configuration flag, `bDisplayBusWidth == 3`, which this board has not
    /// been read for. That swap is an involution on the two portrait values and
    /// fixes the other two, so it preserves a half turn exactly and inverts a
    /// quarter turn. The differences accepted here are precisely the ones the
    /// ambiguity cannot corrupt, and the ones refused are precisely the ones
    /// where it decides the answer.
    ///
    /// Anyone adding quarter turn support has to read `bDisplayBusWidth` off
    /// the device first. Without it this stops being fail-closed and becomes a
    /// coin flip.
    fn compose(profile: &DeviceProfile, rotation: u32) -> Result<TouchMapping, PoseError> {
        let mapping = profile.touch_transform.lower();
        match (rotation % 4 + 4 - profile.reference_rotation % 4) % 4 {
            0 => Ok(mapping),
            2 => Ok(mapping.rotated_180()),
            _ => Err(PoseError::UnsupportedRotationDelta {
                observed: rotation,
                reference: profile.reference_rotation,
            }),
        }
    }

    /// A pose at an arbitrary orientation, for tests that have no device.
    ///
    /// Deliberately private to this crate's tests. `resolve` stays the only way
    /// to build a pose from a device, and a public constructor taking any
    /// rotation would read as landscape support that nobody has measured.
    #[cfg(test)]
    fn for_test(profile: &'a DeviceProfile, rotation: u32) -> Result<Self, PoseError> {
        Ok(Self {
            profile,
            rotation,
            width: profile.width,
            height: profile.height,
            mapping: Self::compose(profile, rotation)?,
        })
    }

    /// Resolves a pose against a live framebuffer.
    ///
    /// Refuses any orientation outside the profile's verified set. The refusal
    /// is the point: an unresolvable pose has to stay a refusal rather than
    /// fall back on the reference, since the fallback would be a transform
    /// wrong by the height of the panel, and wrong silently.
    ///
    /// The geometry is compared rather than copied. Nothing stops a caller
    /// resolving against a snapshot that was never validated, and a pose built
    /// from dimensions the profile does not recognise would scale every tap
    /// against the wrong panel.
    ///
    /// # Errors
    ///
    /// Returns [`PoseError`] when the device is in an unverified orientation or
    /// when its visible geometry disagrees with the profile.
    pub fn resolve(
        profile: &'a DeviceProfile,
        framebuffer: &FramebufferSnapshot,
    ) -> Result<Self, PoseError> {
        if !profile.verified_rotations.contains(&framebuffer.rotation) {
            return Err(PoseError::UnverifiedRotation {
                observed: framebuffer.rotation,
                verified: profile.verified_rotations,
            });
        }
        for (field, observed, expected) in [
            ("width", framebuffer.width, profile.width),
            ("height", framebuffer.height, profile.height),
        ] {
            if observed != expected {
                return Err(PoseError::GeometryMismatch {
                    field,
                    observed,
                    expected,
                });
            }
        }
        Ok(Self {
            profile,
            rotation: framebuffer.rotation,
            width: framebuffer.width,
            height: framebuffer.height,
            mapping: Self::compose(profile, framebuffer.rotation)?,
        })
    }

    #[must_use]
    pub const fn profile(&self) -> &'a DeviceProfile {
        self.profile
    }

    #[must_use]
    pub const fn rotation(&self) -> u32 {
        self.rotation
    }

    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// The mapping that will actually run at this pose.
    ///
    /// Not the profile's declared [`TouchTransform`]. Reporting that instead
    /// would print a mapping the code does not use as soon as the reader is
    /// held the other way up, which is the shape of a defect this port has
    /// already fixed once in `doctor`.
    #[must_use]
    pub const fn touch_mapping(&self) -> TouchMapping {
        self.mapping
    }

    /// Maps a raw touch coordinate into display space at this pose.
    #[must_use]
    pub fn touch_to_display(&self, raw_x: i32, raw_y: i32) -> Option<(u32, u32)> {
        let profile = self.profile;
        if !(profile.touch_x_min..=profile.touch_x_max).contains(&raw_x)
            || !(profile.touch_y_min..=profile.touch_y_max).contains(&raw_y)
        {
            return None;
        }
        // The swap decides which raw axis feeds which display axis; the
        // mirrors are then applied in display space, after scaling. Doing the
        // mirrors before the scale rounds differently at the extremes.
        let (mut x, mut y) = if self.mapping.swap_axes {
            (
                scale_touch_axis(raw_y, profile.touch_y_min, profile.touch_y_max, self.width)?,
                scale_touch_axis(raw_x, profile.touch_x_min, profile.touch_x_max, self.height)?,
            )
        } else {
            (
                scale_touch_axis(raw_x, profile.touch_x_min, profile.touch_x_max, self.width)?,
                scale_touch_axis(raw_y, profile.touch_y_min, profile.touch_y_max, self.height)?,
            )
        };
        if self.mapping.mirror_x {
            x = self.width.checked_sub(1 + x)?;
        }
        if self.mapping.mirror_y {
            y = self.height.checked_sub(1 + y)?;
        }
        Some((x, y))
    }

    /// Converts a visible display coordinate back into raw touch space at this
    /// pose.
    #[must_use]
    pub fn display_to_touch(&self, x: u32, y: u32) -> Option<(i32, i32)> {
        let profile = self.profile;
        if x >= self.width || y >= self.height {
            return None;
        }
        // The exact inverse: undo the display-space mirrors first, then undo
        // the swap. Any other order is a different transform.
        let x = if self.mapping.mirror_x {
            self.width.checked_sub(1 + x)?
        } else {
            x
        };
        let y = if self.mapping.mirror_y {
            self.height.checked_sub(1 + y)?
        } else {
            y
        };
        let (raw_x, raw_y) = if self.mapping.swap_axes {
            (
                scale_display_axis(y, self.height, profile.touch_x_min, profile.touch_x_max)?,
                scale_display_axis(x, self.width, profile.touch_y_min, profile.touch_y_max)?,
            )
        } else {
            (
                scale_display_axis(x, self.width, profile.touch_x_min, profile.touch_x_max)?,
                scale_display_axis(y, self.height, profile.touch_y_min, profile.touch_y_max)?,
            )
        };
        if !(profile.touch_x_min..=profile.touch_x_max).contains(&raw_x)
            || !(profile.touch_y_min..=profile.touch_y_max).contains(&raw_y)
        {
            return None;
        }
        Some((raw_x, raw_y))
    }
}

fn scale_touch_axis(value: i32, minimum: i32, maximum: i32, pixels: u32) -> Option<u32> {
    if pixels == 0 || value < minimum || value > maximum || maximum <= minimum {
        return None;
    }
    if pixels == 1 {
        return Some(0);
    }
    let source = i64::from(maximum) - i64::from(minimum);
    let offset = i64::from(value) - i64::from(minimum);
    let target = i64::from(pixels - 1);
    u32::try_from((offset * target + source / 2) / source).ok()
}

fn scale_display_axis(value: u32, pixels: u32, minimum: i32, maximum: i32) -> Option<i32> {
    if pixels == 0 || value >= pixels || maximum <= minimum {
        return None;
    }
    if pixels == 1 {
        return Some(minimum);
    }
    let source = i64::from(pixels - 1);
    let target = i64::from(maximum) - i64::from(minimum);
    let scaled = (i64::from(value) * target + source / 2) / source;
    i32::try_from(i64::from(minimum) + scaled).ok()
}

fn validate_framebuffer(
    profile: &DeviceProfile,
    framebuffer: &FramebufferSnapshot,
    mismatches: &mut Vec<String>,
    blockers: &mut Vec<String>,
) {
    compare_str(
        mismatches,
        "framebuffer driver",
        &framebuffer.id,
        profile.framebuffer_id,
    );
    compare(mismatches, "width", framebuffer.width, profile.width);
    compare(mismatches, "height", framebuffer.height, profile.height);
    let expected = profile.expected_geometry();
    compare(
        mismatches,
        "virtual width",
        framebuffer.virtual_width,
        expected.virtual_width,
    );
    compare(
        mismatches,
        "virtual height",
        framebuffer.virtual_height,
        expected.virtual_height,
    );
    compare(
        mismatches,
        "X offset",
        framebuffer.x_offset,
        profile.x_offset,
    );
    compare(
        mismatches,
        "Y offset",
        framebuffer.y_offset,
        profile.y_offset,
    );
    validate_pixel_format(profile, framebuffer, mismatches, blockers);
    compare(mismatches, "stride", framebuffer.stride, expected.stride);
    compare(
        mismatches,
        "memory length",
        framebuffer.memory_length,
        profile.memory_length,
    );
    compare(
        mismatches,
        "framebuffer type",
        framebuffer.kind,
        profile.framebuffer_kind,
    );
    compare(
        mismatches,
        "framebuffer visual",
        framebuffer.visual,
        profile.framebuffer_visual,
    );
    if !profile.verified_rotations.contains(&framebuffer.rotation) {
        mismatches.push(format!(
            "rotation: {} is not in this profile's verified set {:?}",
            framebuffer.rotation, profile.verified_rotations
        ));
    }

    if framebuffer.virtual_width < framebuffer.width
        || framebuffer.virtual_height < framebuffer.height
    {
        mismatches.push("virtual framebuffer is smaller than visible geometry".to_owned());
    }
    let minimum = u64::from(framebuffer.stride) * u64::from(framebuffer.virtual_height);
    if u64::from(framebuffer.memory_length) < minimum {
        mismatches.push(format!(
            "framebuffer memory {} is smaller than required {}",
            framebuffer.memory_length, minimum
        ));
    }
}

fn validate_pixel_format(
    profile: &DeviceProfile,
    framebuffer: &FramebufferSnapshot,
    mismatches: &mut Vec<String>,
    blockers: &mut Vec<String>,
) {
    compare(
        mismatches,
        "bits_per_pixel",
        framebuffer.bits_per_pixel,
        profile.bits_per_pixel,
    );
    compare(
        mismatches,
        "grayscale",
        framebuffer.grayscale,
        profile.grayscale,
    );
    compare_debug(mismatches, "red bitfield", framebuffer.red, profile.red);
    compare_debug(
        mismatches,
        "green bitfield",
        framebuffer.green,
        profile.green,
    );
    compare_debug(mismatches, "blue bitfield", framebuffer.blue, profile.blue);
    compare_debug(
        mismatches,
        "alpha bitfield",
        framebuffer.alpha,
        profile.alpha,
    );
    let valid_length = |len| len == 8 || len == 0;
    if !valid_length(framebuffer.red.length)
        || !valid_length(framebuffer.green.length)
        || !valid_length(framebuffer.blue.length)
        || !valid_length(framebuffer.alpha.length)
    {
        blockers.push(format!(
            "unconfirmed framebuffer bitfields R{:?} G{:?} B{:?} A{:?}",
            framebuffer.red, framebuffer.green, framebuffer.blue, framebuffer.alpha
        ));
    }
}

fn validate_touch(profile: &DeviceProfile, touch: &TouchSnapshot, mismatches: &mut Vec<String>) {
    compare_str(mismatches, "touch name", &touch.name, profile.touch_name);
    compare(
        mismatches,
        "touch X minimum",
        touch.x_min,
        profile.touch_x_min,
    );
    compare(
        mismatches,
        "touch X maximum",
        touch.x_max,
        profile.touch_x_max,
    );
    compare(
        mismatches,
        "touch Y minimum",
        touch.y_min,
        profile.touch_y_min,
    );
    compare(
        mismatches,
        "touch Y maximum",
        touch.y_max,
        profile.touch_y_max,
    );
}

fn compare<T>(mismatches: &mut Vec<String>, name: &str, actual: T, expected: T)
where
    T: Copy + fmt::Display + PartialEq,
{
    if actual != expected {
        mismatches.push(format!("{name}: expected {expected}, found {actual}"));
    }
}

fn compare_str(mismatches: &mut Vec<String>, name: &str, actual: &str, expected: &str) {
    if actual != expected {
        mismatches.push(format!("{name}: expected {expected}, found {actual}"));
    }
}

fn compare_debug<T>(mismatches: &mut Vec<String>, name: &str, actual: T, expected: T)
where
    T: Copy + fmt::Debug + PartialEq,
{
    if actual != expected {
        mismatches.push(format!("{name}: expected {expected:?}, found {actual:?}"));
    }
}

/// Whether a firmware version is one NickelMenu can start Cobalt from.
///
/// A version that names no branch is refused here too. Nothing can be said
/// about a generation that could not be read, and guessing that an unreadable
/// version is a launchable one is the guess that ends with a reader carrying
/// an installation it cannot run.
#[must_use]
pub fn launchable_generation(version: &str) -> bool {
    firmware_branch(version)
        .and_then(|branch| branch.split('.').next())
        .and_then(|major| major.parse::<u32>().ok())
        .is_some_and(|major| major == SUPPORTED_FIRMWARE_GENERATION)
}

/// The release branch a firmware version belongs to, as `major.minor`.
///
/// Kobo's third component is a build number shared across a whole release
/// wave rather than anything about one model: 23697 shipped as 4.38.23697 on
/// the Clara HD, Elipsa 2E and Libra 2, and as 4.45.23697 on the Clara BW and
/// Clara Colour. The first two components are what follow a model's own driver
/// stack, so they are the largest unit a single measurement can honestly be
/// carried across.
///
/// A string that is not two components followed by a build belongs to no
/// branch and is matched by nothing, which is the direction that fails safe.
#[must_use]
pub fn firmware_branch(version: &str) -> Option<&str> {
    let (major, rest) = version.split_once('.')?;
    let (minor, build) = rest.split_once('.')?;
    if major.is_empty() || minor.is_empty() || build.is_empty() {
        return None;
    }
    Some(&version[..major.len() + 1 + minor.len()])
}

fn compare_identity(blockers: &mut Vec<String>, name: &str, expected: &str, actual: Option<&str>) {
    match actual {
        Some(value) if value == expected => {}
        Some(value) => blockers.push(format!("{name}: expected {expected}, found {value}")),
        None => blockers.push(format!("{name} could not be read")),
    }
}

#[cfg(test)]
mod tests {
    /// A second Nickel start in one boot can reset the reader and switch
    /// its menu off, so no supported model is handed back that way.
    #[test]
    fn every_supported_model_reboots_to_hand_back() {
        use super::{HandBack, SUPPORTED_PROFILES};
        for profile in SUPPORTED_PROFILES {
            assert_eq!(profile.hand_back, HandBack::Reboot, "{}", profile.id);
        }
    }

    use super::{
        FramebufferController, LightLayout, PanelPose, PoseError, TouchMapping, TouchTransform,
        Warmth, MEDIATEK_BALANCE, SUPPORTED_PROFILES,
    };

    /// The Libra 2 at the pose it was measured in: page-turn buttons on the
    /// right, which this device reports as rotation 1. Every display
    /// coordinate below is only meaningful at that pose.
    const LIBRA_2_POSE: PanelPose<'static> = PanelPose::reference(&LIBRA_2_388);
    const CLARA_BW_POSE: PanelPose<'static> = PanelPose::reference(&CLARA_BW_391);
    const ELIPSA_2E_POSE: PanelPose<'static> = PanelPose::reference(&ELIPSA_2E_389);
    const CLARA_HD_POSE: PanelPose<'static> = PanelPose::reference(&CLARA_HD_376);
    const CLARA_2E_POSE: PanelPose<'static> = PanelPose::reference(&CLARA_2E_386);
    /// The Libra H2O at its reference pose: `rotation: 0` as the framebuffer
    /// reports it. The other verified pose, `rotation: 2` (buttons-left), has
    /// its own composed-pose test below rather than a second reference here.
    const LIBRA_H2O_POSE: PanelPose<'static> = PanelPose::reference(&LIBRA_H2O_384);
    const NIA_POSE: PanelPose<'static> = PanelPose::reference(&NIA_382);

    use super::{
        identify_profile, write_ready_profile, Bitfield, DeviceProfile, DeviceSnapshot,
        FramebufferSnapshot, IdentitySnapshot, Readiness, TouchSnapshot, CLARA_2E_386,
        CLARA_BW_391, CLARA_BW_395, CLARA_COLOUR_393, CLARA_HD_376, ELIPSA_2E_389, LIBRA_2_388,
        LIBRA_COLOUR_390, LIBRA_COLOUR_390_446, LIBRA_H2O_384, NIA_382, WRITE_EVIDENCE_PENDING,
    };

    /// The Libra 2 as `kobo doctor` read it from a cold boot into Nickel, in
    /// portrait. `rotation` picks the orientation: 1 as measured in portrait,
    /// 2 as measured with the reader turned.
    fn measured_libra_2(rotation: u32) -> DeviceSnapshot {
        let red = Bitfield {
            offset: 16,
            length: 8,
            msb_right: 0,
        };
        let landscape = rotation == 2;
        DeviceSnapshot {
            compatible: vec!["fsl,imx6sll-lpddr3-arm2".into(), "fsl,imx6sll".into()],
            model: Some("Freescale i.MX6SLL NTX Board".into()),
            framebuffer: Some(FramebufferSnapshot {
                id: "mxc_epdc_fb".into(),
                width: if landscape { 1680 } else { 1264 },
                height: if landscape { 1264 } else { 1680 },
                virtual_width: if landscape { 1696 } else { 1280 },
                virtual_height: if landscape { 1280 } else { 1792 },
                x_offset: 0,
                y_offset: 0,
                bits_per_pixel: 32,
                grayscale: 0,
                stride: if landscape { 6784 } else { 5120 },
                memory_length: 9_175_040,
                kind: 0,
                visual: 2,
                rotation,
                red,
                green: Bitfield { offset: 8, ..red },
                blue: Bitfield { offset: 0, ..red },
                alpha: Bitfield { offset: 24, ..red },
            }),
            touch: Some(TouchSnapshot {
                path: "/dev/input/event1".into(),
                name: "Elan Touchscreen".into(),
                x_min: 0,
                x_max: 1680,
                y_min: 0,
                y_max: 1264,
            }),
            identity: IdentitySnapshot {
                serial_prefix: Some("N418".into()),
                firmware_version: Some("4.38.23697".into()),
                kernel_release: Some("4.1.15-00868-g58a2758be07".into()),
                device_code: Some(388),
            },
        }
    }

    #[test]
    fn libra_2_matches_the_measured_portrait_device() {
        let snapshot = measured_libra_2(1);
        let report = LIBRA_2_388.validate(&snapshot);
        assert!(report.mismatches.is_empty(), "{:?}", report.mismatches);
        // Identity is exact and the attended evidence has been reviewed.
        assert_eq!(report.readiness, Readiness::WriteReady);
        assert!(
            report.write_blockers.is_empty(),
            "{:?}",
            report.write_blockers
        );
        assert!(LIBRA_2_388.write_identity_blockers(&snapshot).is_empty());
        assert_eq!(
            super::identify_profile(&snapshot).map(|profile| profile.id),
            Some("libra-2-388")
        );
    }

    /// The Libra H2O as `kobo doctor` read it from a cold boot into Nickel.
    /// Unlike the Libra 2's snapshot builder, `rotation` never changes the
    /// geometry fields here: both this device's verified poses (0 and 2) are
    /// portrait, buttons-right and buttons-left, with an identical
    /// framebuffer -- there is no measured landscape pose to represent.
    fn measured_libra_h2o(rotation: u32) -> DeviceSnapshot {
        let red = Bitfield {
            offset: 16,
            length: 8,
            msb_right: 0,
        };
        DeviceSnapshot {
            compatible: vec!["fsl,imx6sll-lpddr3-arm2".into(), "fsl,imx6sll".into()],
            model: Some("Freescale i.MX6SLL NTX Board".into()),
            framebuffer: Some(FramebufferSnapshot {
                id: "mxc_epdc_fb".into(),
                width: 1264,
                height: 1680,
                virtual_width: 1280,
                virtual_height: 1792,
                x_offset: 0,
                y_offset: 0,
                bits_per_pixel: 32,
                grayscale: 0,
                stride: 5120,
                memory_length: 9_175_040,
                kind: 0,
                visual: 2,
                rotation,
                red,
                green: Bitfield { offset: 8, ..red },
                blue: Bitfield { offset: 0, ..red },
                alpha: Bitfield { offset: 24, ..red },
            }),
            touch: Some(TouchSnapshot {
                path: "/dev/input/event1".into(),
                name: "cyttsp5_mt".into(),
                x_min: 0,
                x_max: 1679,
                y_min: 0,
                y_max: 1263,
            }),
            identity: IdentitySnapshot {
                serial_prefix: Some("N873".into()),
                firmware_version: Some("4.38.23697".into()),
                kernel_release: Some("4.1.15-00417-g0c800cffe1f9".into()),
                device_code: Some(384),
            },
        }
    }

    #[test]
    fn libra_h2o_matches_the_measured_device() {
        let snapshot = measured_libra_h2o(0);
        let report = LIBRA_H2O_384.validate(&snapshot);
        assert!(report.mismatches.is_empty(), "{:?}", report.mismatches);
        assert!(LIBRA_H2O_384.write_identity_blockers(&snapshot).is_empty());
        assert_eq!(report.readiness, Readiness::WriteReady);
        assert!(
            report.write_blockers.is_empty(),
            "{:?}",
            report.write_blockers
        );
        assert_eq!(
            super::identify_profile(&snapshot).map(|profile| profile.id),
            Some("libra-h2o-384")
        );
    }

    /// The same hardware with the buttons on the left, which it reports as
    /// rotation 2 with every geometry field unchanged. Accepted since the
    /// pose was verified with a physical four-corner `kobo touch-probe` pass.
    #[test]
    fn libra_h2o_matches_the_buttons_left_pose() {
        let snapshot = measured_libra_h2o(2);
        let report = LIBRA_H2O_384.validate(&snapshot);
        assert!(report.mismatches.is_empty(), "{:?}", report.mismatches);
        assert_eq!(report.readiness, Readiness::WriteReady);
        assert!(
            report.write_blockers.is_empty(),
            "{:?}",
            report.write_blockers
        );
        assert_eq!(
            super::identify_profile(&snapshot).map(|profile| profile.id),
            Some("libra-h2o-384")
        );
        let pose = PanelPose::resolve(
            &LIBRA_H2O_384,
            snapshot.framebuffer.as_ref().expect("a framebuffer"),
        )
        .expect("a verified pose resolves");
        assert_eq!(
            pose.touch_mapping(),
            TouchMapping {
                swap_axes: true,
                mirror_x: false,
                mirror_y: true,
            },
            "a half turn from TransposeMirrorX flips both mirrors"
        );
    }

    #[test]
    fn libra_h2o_composed_touch_at_the_buttons_left_pose() {
        const SAME_EDGE_TOLERANCE: u32 = 48;
        let pose = PanelPose::for_test(&LIBRA_H2O_384, 2).expect("a half turn from the reference");
        assert_eq!(
            pose.touch_mapping(),
            TouchMapping {
                swap_axes: true,
                mirror_x: false,
                mirror_y: true,
            },
            "a half turn flips both mirrors and leaves the swap alone"
        );

        // Four corners, tapped in order with the reader physically flipped
        // buttons-left: top-left, top-right, bottom-right, bottom-left. The
        // cleanest of a three-pass re-measurement against the physical
        // device -- see the doc comment on `LIBRA_H2O_384` for why this
        // replaces both the value originally committed here and the pass
        // recorded in BandarLabs/Cobalt#184.
        let top_left = pose
            .touch_to_display(1576, 45)
            .expect("measured tap maps to the display");
        let top_right = pose
            .touch_to_display(1576, 1201)
            .expect("measured tap maps to the display");
        let bottom_right = pose
            .touch_to_display(64, 1204)
            .expect("measured tap maps to the display");
        let bottom_left = pose
            .touch_to_display(66, 58)
            .expect("measured tap maps to the display");

        assert_eq!(top_left, (45, 103));
        assert_eq!(top_right, (1201, 103));
        assert_eq!(bottom_right, (1204, 1615));
        assert_eq!(bottom_left, (58, 1613));

        assert!(top_left.0 < top_right.0, "the top edge runs rightward");
        assert!(
            top_left.1.abs_diff(top_right.1) < SAME_EDGE_TOLERANCE,
            "the top edge stays at one end"
        );
        assert!(top_right.1 < bottom_right.1, "the right edge runs downward");
        assert!(
            top_right.0.abs_diff(bottom_right.0) < SAME_EDGE_TOLERANCE,
            "the right edge stays at one side"
        );
        assert!(
            bottom_left.0 < bottom_right.0,
            "the bottom edge runs rightward"
        );
        assert!(
            bottom_left.1.abs_diff(bottom_right.1) < SAME_EDGE_TOLERANCE,
            "the bottom edge stays at one end"
        );
        assert!(top_left.1 < bottom_left.1, "the left edge runs downward");
        assert!(
            top_left.0.abs_diff(bottom_left.0) < SAME_EDGE_TOLERANCE,
            "the left edge stays at one side"
        );
    }

    #[test]
    fn libra_h2o_touch_matches_four_physically_measured_taps() {
        // The tolerance the shape assertions below check against. Wider than
        // the Libra 2 test's: these four corners were tapped by hand across
        // two live passes rather than measured once in a lab, and the
        // largest same-edge spread observed (39px, bottom edge) is real tap
        // imprecision, not a transform defect -- the exact-value assertions
        // below already pin down the transform itself.
        const SAME_EDGE_TOLERANCE: u32 = 48;
        // Four corners, tapped in order on the physical device with `kobo
        // touch-probe`: top-left, top-right, bottom-right, bottom-left. Every
        // one landed in its correct quadrant; see the evidence recorded on
        // `LIBRA_H2O_384` itself.
        let top_left = LIBRA_H2O_POSE
            .touch_to_display(127, 1138)
            .expect("measured tap maps to the display");
        let top_right = LIBRA_H2O_POSE
            .touch_to_display(126, 100)
            .expect("measured tap maps to the display");
        let bottom_right = LIBRA_H2O_POSE
            .touch_to_display(1620, 125)
            .expect("measured tap maps to the display");
        let bottom_left = LIBRA_H2O_POSE
            .touch_to_display(1659, 1163)
            .expect("measured tap maps to the display");

        assert_eq!(top_left, (125, 127));
        assert_eq!(top_right, (1163, 126));
        assert_eq!(bottom_right, (1138, 1620));
        assert_eq!(bottom_left, (100, 1659));

        // The shape of the square, stated independently of the exact
        // numbers, so a mirrored or unswapped axis fails here even if the
        // constants above are edited.
        assert!(top_left.0 < top_right.0, "the top edge runs rightward");
        assert!(
            top_left.1.abs_diff(top_right.1) < SAME_EDGE_TOLERANCE,
            "the top edge stays at one end"
        );
        assert!(top_right.1 < bottom_right.1, "the right edge runs downward");
        assert!(
            top_right.0.abs_diff(bottom_right.0) < SAME_EDGE_TOLERANCE,
            "the right edge stays at one side"
        );
        assert!(
            bottom_left.0 < bottom_right.0,
            "the bottom edge runs rightward"
        );
        assert!(
            bottom_left.1.abs_diff(bottom_right.1) < SAME_EDGE_TOLERANCE,
            "the bottom edge stays at one end"
        );
        assert!(top_left.1 < bottom_left.1, "the left edge runs downward");
        assert!(
            top_left.0.abs_diff(bottom_left.0) < SAME_EDGE_TOLERANCE,
            "the left edge stays at one side"
        );
    }

    #[test]
    fn libra_h2o_touch_edges_stay_inside_the_panel_and_round_trip() {
        for raw in [(0, 0), (0, 1263), (1679, 0), (1679, 1263)] {
            let display = LIBRA_H2O_POSE
                .touch_to_display(raw.0, raw.1)
                .expect("measured Libra H2O edge maps to the display");
            assert!(display.0 < LIBRA_H2O_384.width, "x escaped: {display:?}");
            assert!(display.1 < LIBRA_H2O_384.height, "y escaped: {display:?}");
        }
        assert_eq!(LIBRA_H2O_POSE.touch_to_display(0, 0), Some((1263, 0)));
        assert_eq!(LIBRA_H2O_POSE.touch_to_display(1679, 1263), Some((0, 1679)));
        for display in [(0, 0), (1263, 0), (0, 1679), (1263, 1679), (632, 840)] {
            let raw = LIBRA_H2O_POSE
                .display_to_touch(display.0, display.1)
                .expect("Libra H2O display point maps to the controller");
            assert_eq!(LIBRA_H2O_POSE.touch_to_display(raw.0, raw.1), Some(display));
        }
        assert_eq!(LIBRA_H2O_POSE.display_to_touch(1264, 0), None);
        assert_eq!(LIBRA_H2O_POSE.display_to_touch(0, 1680), None);
    }

    /// A leftover daemon is named for a device, not guessed at. The Libra 2
    /// has both halves measured: the two-supplicant collision after a normal
    /// hand-back, and the clean recovery once the leftover one was killed. The
    /// Clara BW has the collision measured -- eight orphaned `wmt_launcher`
    /// processes after eight hand-backs, every one of them stuck
    /// uninterruptibly in `WMT_open` holding no `/dev/stpwmt`, with a matching
    /// `-EIO` timeout in the kernel log for each -- and its recovery is what
    /// this reap is for. The two Clara BW profiles are the same board, radio,
    /// firmware, and kernel under two device codes, so the Nickel-supplicant
    /// reap measured on either one covers both. Every other profile keeps its
    /// current behaviour until the same evidence exists, so a change to one of
    /// these values is a claim about a device and needs the measurement to go
    /// with it.
    #[test]
    fn a_leftover_daemon_is_declared_only_where_it_was_measured() {
        let declared = super::SUPPORTED_PROFILES
            .iter()
            .map(|profile| (profile.id, profile.leftover_radio_daemons))
            .collect::<Vec<_>>();
        assert_eq!(
            declared,
            [
                ("clara-bw-391", &["/usr/bin/wmt_launcher"][..]),
                ("tolino-shine-5-t302", &["/usr/bin/wmt_launcher"][..]),
                ("clara-bw-395", &[][..]),
                ("clara-hd-376", &[][..]),
                ("clara-colour-393", &[][..]),
                ("clara-2e-386", &[][..]),
                ("elipsa-2e-389", &[][..]),
                ("libra-2-388", &["/bin/wpa_supplicant"][..]),
                ("libra-colour-390", &[][..]),
                ("libra-colour-390-4.46.23836", &["/bin/wpa_supplicant"][..]),
                ("libra-h2o-384", &[][..]),
                ("nia-382", &[][..]),
                ("forma-377", &[][..]),
            ]
        );
    }

    #[test]
    fn a_supplicant_reap_is_declared_only_where_it_was_measured() {
        let declared = super::SUPPORTED_PROFILES
            .iter()
            .map(|profile| (profile.id, profile.reap_nickel_supplicant))
            .collect::<Vec<_>>();
        assert_eq!(
            declared,
            [
                ("clara-bw-391", true),
                ("tolino-shine-5-t302", true),
                ("clara-bw-395", true),
                ("clara-hd-376", false),
                ("clara-colour-393", false),
                ("clara-2e-386", false),
                ("elipsa-2e-389", true),
                ("libra-2-388", true),
                ("libra-colour-390", false),
                ("libra-colour-390-4.46.23836", true),
                ("libra-h2o-384", false),
                ("nia-382", false),
                ("forma-377", false),
            ]
        );
    }

    /// Rotating the reader moves six of the compared fields, so the same
    /// hardware stops matching. This is recorded rather than desired: the
    /// values come from the device, and the test exists so that the day
    /// somebody fixes it, they have to say so here.
    #[test]
    fn libra_2_rejects_the_same_device_in_landscape() {
        let snapshot = measured_libra_2(2);
        let report = LIBRA_2_388.validate(&snapshot);
        assert_eq!(report.readiness, Readiness::Rejected);
        assert_eq!(report.mismatches.len(), 6);
        assert!(super::identify_profile(&snapshot).is_none());
        assert!(
            LIBRA_2_388.write_identity_blockers(&snapshot).is_empty(),
            "identity is unaffected by orientation"
        );
    }

    /// The same hardware with the buttons on the left, which it reports as
    /// rotation 3 with every geometry field unchanged. Accepted since the pose
    /// was verified on the device on 2026-08-22: digitiser measured
    /// panel-fixed by corner, rendered marks landing diametrically opposite
    /// their rotation 1 positions.
    #[test]
    fn libra_2_matches_the_same_device_buttons_left() {
        let snapshot = measured_libra_2(3);
        let report = LIBRA_2_388.validate(&snapshot);
        assert!(report.mismatches.is_empty(), "{:?}", report.mismatches);
        // Identity is exact and the attended evidence has been reviewed.
        assert_eq!(report.readiness, Readiness::WriteReady);
        assert!(
            report.write_blockers.is_empty(),
            "{:?}",
            report.write_blockers
        );
        assert_eq!(
            super::identify_profile(&snapshot).map(|profile| profile.id),
            Some("libra-2-388")
        );
        let pose = PanelPose::resolve(
            &LIBRA_2_388,
            snapshot.framebuffer.as_ref().expect("a framebuffer"),
        )
        .expect("a verified pose resolves");
        assert_eq!(
            pose.touch_mapping(),
            TouchMapping {
                swap_axes: true,
                mirror_x: true,
                mirror_y: true,
            },
            "the resolved pose carries the composed mapping, not the reference one"
        );
    }

    /// `resolve` at an unverified rotation is a loud refusal, not a fallback
    /// to the reference mapping, which would be wrong by the height of the
    /// panel and wrong silently.
    #[test]
    fn resolve_refuses_an_unverified_rotation() {
        let snapshot = measured_libra_2(2);
        let error = PanelPose::resolve(
            &LIBRA_2_388,
            snapshot.framebuffer.as_ref().expect("a framebuffer"),
        )
        .expect_err("landscape has never been measured");
        assert_eq!(
            error,
            PoseError::UnverifiedRotation {
                observed: 2,
                verified: &[1, 3],
            }
        );
    }

    /// The derived geometry is numerically identical to the constants each
    /// profile also stores, so relaxing validation to the derived expectation
    /// accepted nothing the constants would have rejected.
    #[test]
    fn every_profile_derives_the_geometry_it_stores() {
        for profile in SUPPORTED_PROFILES {
            let expected = profile.expected_geometry();
            assert_eq!(
                (
                    expected.virtual_width,
                    expected.virtual_height,
                    expected.stride
                ),
                (
                    profile.virtual_width,
                    profile.virtual_height,
                    profile.stride
                ),
                "{} derives geometry it was not measured to have",
                profile.id
            );
        }
    }

    /// Every verified rotation must be composable, meaning a half turn or
    /// none from the reference frame. A quarter-turn entry would pass
    /// validation and then fail at resolve, which is loud but later than it
    /// needs to be.
    #[test]
    fn every_verified_rotation_is_composable_on_every_profile() {
        for profile in SUPPORTED_PROFILES {
            assert!(
                profile
                    .verified_rotations
                    .contains(&profile.reference_rotation),
                "{} does not verify its own reference frame",
                profile.id
            );
            for rotation in profile.verified_rotations {
                assert!(
                    (rotation % 4 + 4 - profile.reference_rotation % 4) % 4 % 2 == 0,
                    "{} verifies rotation {rotation}, a quarter turn from its reference",
                    profile.id
                );
            }
        }
    }

    /// Captured from three physical taps on the real Libra 2 with
    /// `kobo touch-probe`, read-only and ungrabbed, in an L so that each leg
    /// moves along exactly one physical axis.
    ///
    /// Corner assertions alone cannot catch a mirrored axis, because the four
    /// corners of a rectangle map onto themselves under any rotation, and a
    /// round trip through `display_to_touch` proves only that the inverse is
    /// an inverse. An earlier version of this test asserted both and passed
    /// while the transform was inverted by the full height of the panel.
    /// Every profile's declared mapping is written in the frame it was
    /// measured at, until `validate` accepts more than one pose. Without this,
    /// `reference_rotation` is a second copy of a fact with nothing checking
    /// the two agree, which is the drift this log keeps recording.
    #[test]
    fn reference_rotation_matches_the_measured_rotation_on_every_profile() {
        for profile in SUPPORTED_PROFILES {
            assert_eq!(
                profile.reference_rotation, profile.rotation,
                "{} declares a reference frame it was not measured in",
                profile.id
            );
        }
    }

    /// The composed mapping at the buttons-left pose, against the raw
    /// coordinates physically measured there.
    ///
    /// The expected values are hand-derived and written as literals: each is
    /// the rotate 1 answer for the same physical corner, turned through 180
    /// degrees. Nothing under test computed them. A fixture whose expectations
    /// come from running the composition asserts only that the code agrees with
    /// itself.
    ///
    /// Each tap is named by both anchors, buttons and port, rather than by its
    /// position in a table. Matching a rotate 3 tap against the wrong rotate 1
    /// tap produces a plausible answer that is wrong by most of the panel, and
    /// that mistake was made once while this fixture was being reviewed.
    ///
    /// Predicted before the panel was ever driven at this pose. The rendered
    /// mark experiment in the port log is what confirms the premise underneath
    /// it: the driver says the controller intends to rotate the image, and only
    /// the panel says it does.
    #[test]
    fn libra_2_composed_touch_at_the_buttons_left_pose() {
        let pose = PanelPose::for_test(&LIBRA_2_388, 3).expect("a half turn from the reference");
        assert_eq!(
            pose.touch_mapping(),
            TouchMapping {
                swap_axes: true,
                mirror_x: true,
                mirror_y: true,
            },
            "a half turn flips both mirrors and leaves the swap alone"
        );

        // Buttons left, port bottom edge. Raw values measured on the device.
        let far_from_buttons_away_from_port = pose
            .touch_to_display(1587, 72)
            .expect("measured tap maps to the display");
        let far_from_buttons_port_edge = pose
            .touch_to_display(96, 75)
            .expect("measured tap maps to the display");
        let near_buttons_port_edge = pose
            .touch_to_display(95, 1168)
            .expect("measured tap maps to the display");

        assert_eq!(far_from_buttons_away_from_port, (1191, 93));
        assert_eq!(far_from_buttons_port_edge, (1188, 1583));
        assert_eq!(near_buttons_port_edge, (96, 1584));

        // The assertion that actually carries this test. The digitiser does not
        // move, so one raw coordinate mapped at both poses must land at
        // diametrically opposite display points. If the composition were the
        // identity, which is the likeliest bug in this step, every corner
        // assertion and every round trip below still passes and this fails.
        let reference = PanelPose::reference(&LIBRA_2_388);
        for raw in [(1587, 72), (96, 75), (95, 1168), (800, 600)] {
            let upright = reference
                .touch_to_display(raw.0, raw.1)
                .expect("maps at the reference pose");
            let turned = pose
                .touch_to_display(raw.0, raw.1)
                .expect("maps at the turned pose");
            assert_eq!(
                upright.0 + turned.0,
                LIBRA_2_388.width - 1,
                "x is not diametrically opposite for raw {raw:?}"
            );
            assert_eq!(
                upright.1 + turned.1,
                LIBRA_2_388.height - 1,
                "y is not diametrically opposite for raw {raw:?}"
            );
        }

        // The L walks the other way round at this pose. Stated as gradients so
        // that a mirrored axis fails here even if the literals above are edited
        // to match a broken implementation.
        assert!(
            far_from_buttons_port_edge.1 > far_from_buttons_away_from_port.1,
            "increasing raw x must run up the display at this pose"
        );
        assert!(
            far_from_buttons_port_edge.0 > near_buttons_port_edge.0,
            "increasing raw y must run left across the display at this pose"
        );
    }

    /// A quarter turn is refused rather than guessed. The clockwise and
    /// anticlockwise numbering is board-dependent in the driver and this board
    /// has not been read for it, so a quarter turn is the case where the
    /// ambiguity decides the answer.
    #[test]
    fn a_quarter_turn_from_the_reference_is_refused() {
        for rotation in [0, 2] {
            assert_eq!(
                PanelPose::for_test(&LIBRA_2_388, rotation),
                Err(PoseError::UnsupportedRotationDelta {
                    observed: rotation,
                    reference: 1,
                })
            );
        }
    }

    /// The Forma keeps the provisional i.MX controls while it awaits review.
    /// Existing profiles retain their tested light layout.
    #[test]
    fn each_profile_keeps_its_light_layout() {
        for profile in SUPPORTED_PROFILES {
            let expected = if profile.id == super::FORMA_377.id {
                LightLayout::Imx
            } else {
                LightLayout::Aggregate
            };
            assert_eq!(profile.front_light, expected, "{}", profile.id);
        }
    }

    /// Warmth is mapped for the readers whose control and direction are
    /// known and for no other. Adding one is a hardware claim, made by
    /// editing that profile after looking at both ends of its scale, and a
    /// profile built from another with `..` must not pick one up unnoticed.
    #[test]
    fn warmth_is_mapped_for_the_five_mediatek_aggregate_profiles_and_no_other() {
        let mapped: Vec<_> = SUPPORTED_PROFILES
            .iter()
            .filter(|profile| profile.warmth != Warmth::Unmapped)
            .map(|profile| profile.id)
            .collect();
        assert_eq!(
            mapped,
            [
                "clara-bw-391",
                "clara-bw-395",
                "clara-colour-393",
                "libra-colour-390",
                "libra-colour-390-4.46.23836",
            ]
        );
        for profile in SUPPORTED_PROFILES {
            if profile.warmth == Warmth::Unmapped {
                continue;
            }
            assert_eq!(profile.warmth, MEDIATEK_BALANCE, "{}", profile.id);
            // The mapping names the aggregate's own file, which is only the
            // light's control under this layout and on this controller.
            assert_eq!(
                profile.front_light,
                LightLayout::Aggregate,
                "{}",
                profile.id
            );
            assert_eq!(
                profile.framebuffer_controller,
                FramebufferController::Hwtcon,
                "{}",
                profile.id
            );
        }
        assert_eq!(Warmth::default(), Warmth::Unmapped);
    }

    /// The direction is one fact in one place. Zero is the warmest setting
    /// on these readers, and a reader found to run the other way is put
    /// right by changing the constant this reads.
    #[test]
    fn the_mediatek_readers_are_warmest_at_zero() {
        assert_eq!(
            MEDIATEK_BALANCE,
            Warmth::Balance {
                warmest_at_zero: true
            }
        );
    }

    /// A calibration belongs to one owner's unmeasured reader. A measured
    /// profile carrying one would mean somebody's two taps had replaced a
    /// transform that was checked against the hardware.
    #[test]
    fn no_measured_profile_carries_a_calibrated_transform() {
        for profile in SUPPORTED_PROFILES {
            assert!(
                !matches!(profile.touch_transform, TouchTransform::Calibrated(_)),
                "{} carries a calibration",
                profile.id
            );
        }
    }

    /// All four declared transforms survive the round trip through the
    /// composable form, and a half turn is its own inverse.
    #[test]
    fn lowering_preserves_every_declared_transform() {
        let lowered = [
            (TouchTransform::Direct, (false, false, false)),
            (TouchTransform::Transpose, (true, false, false)),
            (TouchTransform::TransposeMirrorY, (true, false, true)),
            (TouchTransform::TransposeMirrorX, (true, true, false)),
        ];
        for (transform, (swap_axes, mirror_x, mirror_y)) in lowered {
            let mapping = transform.lower();
            assert_eq!(
                mapping,
                TouchMapping {
                    swap_axes,
                    mirror_x,
                    mirror_y
                },
                "{transform:?} lowered into the wrong frame"
            );
            assert_eq!(
                mapping.rotated_180().rotated_180(),
                mapping,
                "two half turns are not the identity for {transform:?}"
            );
            assert_ne!(
                mapping.rotated_180(),
                mapping,
                "a half turn changed nothing for {transform:?}"
            );
        }
    }

    #[test]
    fn libra_2_touch_matches_three_physically_measured_taps() {
        // Tap 1, top-left corner of the image.
        let top_left = LIBRA_2_POSE
            .touch_to_display(54, 62)
            .expect("measured tap maps to the display");
        // Tap 2, bottom-left: straight down the same edge, so only the
        // physical vertical changed, and only raw_x moved.
        let bottom_left = LIBRA_2_POSE
            .touch_to_display(1600, 66)
            .expect("measured tap maps to the display");
        // Tap 3, bottom-right: straight across the bottom, so only the
        // physical horizontal changed, and only raw_y moved.
        let bottom_right = LIBRA_2_POSE
            .touch_to_display(1596, 1172)
            .expect("measured tap maps to the display");

        assert_eq!(top_left, (62, 54));
        assert_eq!(bottom_left, (66, 1599));
        assert_eq!(bottom_right, (1171, 1595));

        // The shape of the L, stated independently of the exact numbers, so
        // that a mirrored axis fails here even if the values are edited.
        assert!(top_left.1 < bottom_left.1, "the left edge runs downward");
        assert!(
            top_left.0.abs_diff(bottom_left.0) < 32,
            "the left edge stays at one side"
        );
        assert!(
            bottom_left.0 < bottom_right.0,
            "the bottom edge runs rightward"
        );
        assert!(
            bottom_left.1.abs_diff(bottom_right.1) < 32,
            "the bottom edge stays at one end"
        );
    }

    #[test]
    fn libra_2_touch_edges_stay_inside_the_panel_and_round_trip() {
        for raw in [(0, 0), (0, 1264), (1680, 0), (1680, 1264)] {
            let display = LIBRA_2_POSE
                .touch_to_display(raw.0, raw.1)
                .expect("measured Libra 2 edge maps to the display");
            assert!(display.0 < LIBRA_2_388.width, "x escaped: {display:?}");
            assert!(display.1 < LIBRA_2_388.height, "y escaped: {display:?}");
        }
        assert_eq!(LIBRA_2_POSE.touch_to_display(0, 0), Some((0, 0)));
        assert_eq!(
            LIBRA_2_POSE.touch_to_display(1680, 1264),
            Some((1263, 1679))
        );
        for display in [(0, 0), (1263, 0), (0, 1679), (1263, 1679), (632, 840)] {
            let raw = LIBRA_2_POSE
                .display_to_touch(display.0, display.1)
                .expect("Libra 2 display point maps to the controller");
            assert_eq!(LIBRA_2_POSE.touch_to_display(raw.0, raw.1), Some(display));
        }
        assert_eq!(LIBRA_2_POSE.display_to_touch(1264, 0), None);
        assert_eq!(LIBRA_2_POSE.display_to_touch(0, 1680), None);
    }

    fn clara_bw_identity() -> IdentitySnapshot {
        IdentitySnapshot {
            serial_prefix: Some("N365".into()),
            firmware_version: Some("4.45.23697".into()),
            kernel_release: Some("4.9.77".into()),
            device_code: Some(391),
        }
    }

    fn clara_colour_identity() -> IdentitySnapshot {
        IdentitySnapshot {
            serial_prefix: Some("N367".into()),
            firmware_version: Some("4.45.23697".into()),
            kernel_release: Some("4.9.77".into()),
            device_code: Some(393),
        }
    }

    /// The framebuffer and touch values shared by the Clara BW and Colour.
    /// Their panels and processors differ, so identity distinguishes them.
    fn clara_panel_snapshot(identity: IdentitySnapshot) -> DeviceSnapshot {
        let red = Bitfield {
            offset: 0,
            length: 8,
            msb_right: 0,
        };
        DeviceSnapshot {
            compatible: vec!["mediatek,mt8110".into(), "mediatek,mt8512".into()],
            model: Some("MediaTek MT8110 board".into()),
            framebuffer: Some(FramebufferSnapshot {
                id: "hwtcon".into(),
                width: 1072,
                height: 1448,
                virtual_width: 1072,
                virtual_height: 1448,
                x_offset: 0,
                y_offset: 0,
                bits_per_pixel: 32,
                grayscale: 0,
                stride: 4288,
                memory_length: 6_243_328,
                kind: 0,
                visual: 2,
                rotation: 3,
                red,
                green: Bitfield { offset: 8, ..red },
                blue: Bitfield { offset: 16, ..red },
                alpha: Bitfield { offset: 24, ..red },
            }),
            touch: Some(TouchSnapshot {
                path: "/dev/input/event1".into(),
                name: "cyttsp5_mt".into(),
                x_min: 0,
                x_max: 1447,
                y_min: 0,
                y_max: 1071,
            }),
            identity,
        }
    }

    #[test]
    fn touch_transform_matches_measured_corners() {
        assert_eq!(CLARA_BW_POSE.touch_to_display(0, 1071), Some((0, 0)));
        assert_eq!(CLARA_BW_POSE.touch_to_display(0, 0), Some((1071, 0)));
        assert_eq!(CLARA_BW_POSE.touch_to_display(1447, 1071), Some((0, 1447)));
        assert_eq!(CLARA_BW_POSE.touch_to_display(1447, 0), Some((1071, 1447)));
        assert_eq!(CLARA_BW_POSE.touch_to_display(1448, 0), None);
    }

    #[test]
    fn display_and_touch_coordinates_round_trip_at_edges_and_inside() {
        for display in [(0, 0), (1071, 0), (0, 1447), (1071, 1447), (109, 110)] {
            let raw = CLARA_BW_POSE
                .display_to_touch(display.0, display.1)
                .expect("display point maps to controller");
            assert_eq!(CLARA_BW_POSE.touch_to_display(raw.0, raw.1), Some(display));
        }
        assert_eq!(CLARA_BW_POSE.display_to_touch(1072, 0), None);
        assert_eq!(CLARA_BW_POSE.display_to_touch(0, 1448), None);
    }

    /// N605 doctor fields measured on firmware 4.38.23697. Keep the fixture
    /// independent of the profile so changes to its gate cannot change the
    /// evidence the test supplies at the same time.
    fn measured_elipsa(rotation: u32) -> DeviceSnapshot {
        let channel = Bitfield {
            offset: 0,
            length: 0,
            msb_right: 0,
        };
        DeviceSnapshot {
            compatible: vec!["mediatek,mt8110".into(), "mediatek,mt8512".into()],
            model: Some("MediaTek MT8110 board".into()),
            framebuffer: Some(FramebufferSnapshot {
                id: "hwtcon".into(),
                width: 1404,
                height: 1872,
                virtual_width: 1404,
                virtual_height: 1872,
                x_offset: 0,
                y_offset: 0,
                bits_per_pixel: 32,
                grayscale: 0,
                stride: 5616,
                memory_length: 10_543_104,
                kind: 0,
                visual: 2,
                rotation,
                red: channel,
                green: channel,
                blue: channel,
                alpha: channel,
            }),
            touch: Some(TouchSnapshot {
                path: "/dev/input/event2".into(),
                name: "Elan Touchscreen".into(),
                x_min: 0,
                x_max: 1872,
                y_min: 0,
                y_max: 1404,
            }),
            identity: IdentitySnapshot {
                serial_prefix: Some("N605".into()),
                firmware_version: Some("4.38.23697".into()),
                kernel_release: Some("4.9.77".into()),
                device_code: Some(389),
            },
        }
    }

    #[test]
    fn elipsa_both_portrait_poses_pass_the_write_gate_and_map_touch() {
        for (rotation, mapping, sample) in [
            (
                1,
                TouchMapping {
                    swap_axes: true,
                    mirror_x: false,
                    mirror_y: true,
                },
                (30, 34),
            ),
            // The measured rotation-1 sample (30, 34), reflected through
            // the panel centre: (1403 - 30, 1871 - 34).
            (
                3,
                TouchMapping {
                    swap_axes: true,
                    mirror_x: true,
                    mirror_y: false,
                },
                (1373, 1837),
            ),
        ] {
            let snapshot = measured_elipsa(rotation);
            let profile = write_ready_profile(&snapshot).expect("portrait is write-ready");
            assert_eq!(profile.id, "elipsa-2e-389");
            let pose = PanelPose::resolve(profile, snapshot.framebuffer.as_ref().unwrap())
                .expect("verified portrait resolves");
            assert_eq!(pose.touch_mapping(), mapping);
            assert_eq!(pose.touch_to_display(1838, 30), Some(sample));
            for display in [(0, 0), (1403, 0), (0, 1871), (1403, 1871), (702, 936)] {
                let raw = pose.display_to_touch(display.0, display.1).unwrap();
                assert_eq!(pose.touch_to_display(raw.0, raw.1), Some(display));
            }
        }
    }

    #[test]
    fn elipsa_portrait_support_does_not_relax_landscape_or_identity() {
        for rotation in [0, 2] {
            let snapshot = measured_elipsa(rotation);
            assert!(write_ready_profile(&snapshot).is_err());
            assert!(
                PanelPose::resolve(&ELIPSA_2E_389, snapshot.framebuffer.as_ref().unwrap()).is_err()
            );
        }
        let mut snapshot = measured_elipsa(3);
        snapshot.identity.firmware_version = Some("unverified".into());
        assert!(write_ready_profile(&snapshot).is_err());
    }

    #[test]
    fn elipsa_touch_edges_stay_inside_the_panel_and_display_points_round_trip() {
        for raw in [(0, 0), (0, 1404), (1872, 0), (1872, 1404)] {
            let display = ELIPSA_2E_POSE
                .touch_to_display(raw.0, raw.1)
                .expect("measured Elipsa edge maps to the display");
            assert!(display.0 < ELIPSA_2E_389.width, "x escaped: {display:?}");
            assert!(display.1 < ELIPSA_2E_389.height, "y escaped: {display:?}");
        }
        assert_eq!(ELIPSA_2E_POSE.touch_to_display(0, 0), Some((0, 1871)));
        assert_eq!(ELIPSA_2E_POSE.touch_to_display(1872, 1404), Some((1403, 0)));
        for display in [(0, 0), (1403, 0), (0, 1871), (1403, 1871), (702, 936)] {
            let raw = ELIPSA_2E_POSE
                .display_to_touch(display.0, display.1)
                .expect("Elipsa display point maps to the controller");
            assert_eq!(ELIPSA_2E_POSE.touch_to_display(raw.0, raw.1), Some(display));
        }
        assert_eq!(ELIPSA_2E_POSE.display_to_touch(1404, 0), None);
        assert_eq!(ELIPSA_2E_POSE.display_to_touch(0, 1872), None);
    }

    /// All seven recorded taps from the buttons-right pose in #305.
    #[test]
    fn forma_touch_transform_matches_physically_measured_corners() {
        let forma = PanelPose::reference(&super::FORMA_377);
        for (raw, expected) in [
            ((108, 1322), (117, 108)),
            ((45, 1367), (72, 45)),
            ((70, 1336), (103, 70)),
            ((1856, 1330), (109, 1856)),
            ((1862, 1331), (108, 1862)),
            ((1915, 130), (1309, 1915)),
            ((1878, 160), (1279, 1878)),
        ] {
            assert_eq!(forma.touch_to_display(raw.0, raw.1), Some(expected));
        }
    }

    /// Captured from a physical touch on the real Clara BW with
    /// `kobo touch-probe`, read-only and ungrabbed.
    ///
    /// The corner ranges alone only prove the axes are swapped; they cannot
    /// prove which way each axis runs, because a flipped transform maps the
    /// corner set onto itself. This sample is the evidence for the direction:
    /// the owner touched roughly a centimetre in from the top-left edges, which
    /// is about 118 pixels at this panel's 300 pixels per inch, and the
    /// transform placed it at (109, 110).
    #[test]
    fn touch_transform_matches_a_physically_measured_touch() {
        let mapped = CLARA_BW_POSE
            .touch_to_display(110, 962)
            .expect("the measured raw sample is in range");
        assert_eq!(mapped, (109, 110));

        // A flip of either axis still lands inside the screen, so only distance
        // from the touched corner distinguishes them. Both are far away.
        let flipped_x = CLARA_BW_POSE
            .touch_to_display(110, 1071 - 962)
            .expect("in range");
        let flipped_y = CLARA_BW_POSE
            .touch_to_display(1447 - 110, 962)
            .expect("in range");
        assert_eq!(flipped_x, (962, 110));
        assert_eq!(flipped_y, (109, 1337));
    }

    /// Captured from a physical top-left touch on the real Elipsa 2E with
    /// `kobo touch-probe`, read-only and ungrabbed. The raw controller sample
    /// `(1838, 30)` mapped to display `(30, 34)`, matching where the owner
    /// touched rather than merely mapping the controller's corner set onto the
    /// panel's corner set.
    ///
    /// Carried over from the pre-`PanelPose` API unchanged: the expected
    /// values are the ones measured on that hardware, not values re-derived
    /// from the transform they are meant to pin.
    #[test]
    fn elipsa_touch_transform_matches_a_physically_measured_touch() {
        let mapped = ELIPSA_2E_POSE
            .touch_to_display(1838, 30)
            .expect("the measured raw Elipsa sample is in range");
        assert_eq!(mapped, (30, 34));

        // Either plausible reversed axis still produces an in-range point,
        // but places it far from the top-left location that was touched.
        let flipped_x = ELIPSA_2E_POSE
            .touch_to_display(1838, 1404 - 30)
            .expect("in range");
        let flipped_y = ELIPSA_2E_POSE
            .touch_to_display(1872 - 1838, 30)
            .expect("in range");
        assert_eq!(flipped_x, (1373, 34));
        assert_eq!(flipped_y, (30, 1837));
    }

    /// A doctor snapshot taken from a real Clara HD, matched against the
    /// strict profile across every reviewed firmware. This is the only pin on
    /// hardware none of us can re-measure.
    #[test]
    fn clara_hd_doctor_snapshot_matches_its_strict_profile() {
        let channel = Bitfield {
            offset: 16,
            length: 8,
            msb_right: 0,
        };
        let mut snapshot = DeviceSnapshot {
            compatible: vec!["fsl,imx6sll-lpddr3-arm2".into(), "fsl,imx6sll".into()],
            model: Some("Freescale i.MX6SLL NTX Board".into()),
            framebuffer: Some(FramebufferSnapshot {
                id: "mxc_epdc_fb".into(),
                width: 1072,
                height: 1448,
                virtual_width: 1088,
                virtual_height: 1536,
                x_offset: 0,
                y_offset: 0,
                bits_per_pixel: 32,
                grayscale: 0,
                stride: 4352,
                memory_length: 6_782_976,
                kind: 0,
                visual: 2,
                rotation: 3,
                red: channel,
                green: Bitfield {
                    offset: 8,
                    ..channel
                },
                blue: Bitfield {
                    offset: 0,
                    ..channel
                },
                alpha: Bitfield {
                    offset: 24,
                    ..channel
                },
            }),
            touch: Some(TouchSnapshot {
                path: "/dev/input/event1".into(),
                name: "cyttsp5_mt".into(),
                x_min: 0,
                x_max: 1447,
                y_min: 0,
                y_max: 1071,
            }),
            identity: IdentitySnapshot {
                serial_prefix: Some("N249".into()),
                firmware_version: Some("4.38.23684".into()),
                kernel_release: Some("4.1.15-00136-g12655eaaef89".into()),
                device_code: Some(376),
            },
        };
        for firmware in CLARA_HD_376.firmware_versions {
            snapshot.identity.firmware_version = Some((*firmware).into());
            let report = CLARA_HD_376.validate(&snapshot);
            assert_eq!(report.readiness, Readiness::WriteReady);
            assert!(report.mismatches.is_empty());
            assert!(report.write_blockers.is_empty());
            assert!(CLARA_HD_376.write_identity_blockers(&snapshot).is_empty());
        }
        assert_eq!(super::identify_profile(&snapshot), Some(&CLARA_HD_376));
    }

    #[test]
    fn clara_hd_touch_edges_map_inside_the_panel_and_round_trip() {
        for raw in [(0, 0), (0, 1071), (1447, 0), (1447, 1071)] {
            let display = CLARA_HD_POSE
                .touch_to_display(raw.0, raw.1)
                .expect("measured Clara HD edge maps to the display");
            assert!(display.0 < CLARA_HD_376.width, "x escaped: {display:?}");
            assert!(display.1 < CLARA_HD_376.height, "y escaped: {display:?}");
        }
        for display in [(0, 0), (1071, 0), (0, 1447), (1071, 1447), (536, 724)] {
            let raw = CLARA_HD_POSE
                .display_to_touch(display.0, display.1)
                .expect("Clara HD display point maps to the controller");
            assert_eq!(CLARA_HD_POSE.touch_to_display(raw.0, raw.1), Some(display));
        }
    }

    /// Captured from a physical touch about a centimetre in from the top-left
    /// of the Clara HD. The axis ranges prove that the controller is rotated;
    /// this sample proves the direction of both axes.
    #[test]
    fn clara_hd_touch_transform_matches_a_physically_measured_touch() {
        assert_eq!(CLARA_HD_POSE.touch_to_display(160, 909), Some((162, 160)));

        let flipped_x = CLARA_HD_POSE
            .touch_to_display(160, 1071 - 909)
            .expect("flipped sample remains in range");
        let flipped_y = CLARA_HD_POSE
            .touch_to_display(1447 - 160, 909)
            .expect("flipped sample remains in range");
        assert_eq!(flipped_x, (909, 160));
        assert_eq!(flipped_y, (162, 1287));
    }

    /// The Clara 2E exactly as `kobo doctor` read it from the owner's N506.
    /// The values are the ones the doctor printed, not values re-derived from
    /// the profile they pin.
    fn measured_clara_2e() -> DeviceSnapshot {
        let channel = Bitfield {
            offset: 16,
            length: 8,
            msb_right: 0,
        };
        DeviceSnapshot {
            compatible: vec!["fsl,imx6sll-lpddr3-arm2".into(), "fsl,imx6sll".into()],
            model: Some("Freescale i.MX6SLL NTX Board".into()),
            framebuffer: Some(FramebufferSnapshot {
                id: "mxc_epdc_fb".into(),
                width: 1072,
                height: 1448,
                virtual_width: 1088,
                virtual_height: 1536,
                x_offset: 0,
                y_offset: 0,
                bits_per_pixel: 32,
                grayscale: 0,
                stride: 4352,
                memory_length: 6_782_976,
                kind: 0,
                visual: 2,
                rotation: 3,
                red: channel,
                green: Bitfield {
                    offset: 8,
                    ..channel
                },
                blue: Bitfield {
                    offset: 0,
                    ..channel
                },
                alpha: Bitfield {
                    offset: 24,
                    ..channel
                },
            }),
            touch: Some(TouchSnapshot {
                path: "/dev/input/event1".into(),
                name: "fts_ts".into(),
                x_min: 0,
                x_max: 1448,
                y_min: 0,
                y_max: 1072,
            }),
            identity: IdentitySnapshot {
                serial_prefix: Some("N506".into()),
                firmware_version: Some("4.38.23828".into()),
                kernel_release: Some("4.1.15".into()),
                device_code: Some(386),
            },
        }
    }

    /// Matched, identified, and write-ready: the attended display stages and
    /// the launch, run, and exit on the owner's N506 were reviewed on
    /// PR #312 before `write_ready` was set.
    #[test]
    fn clara_2e_doctor_snapshot_matches_its_strict_profile() {
        let snapshot = measured_clara_2e();
        let report = CLARA_2E_386.validate(&snapshot);
        assert_eq!(report.readiness, Readiness::WriteReady);
        assert!(report.mismatches.is_empty(), "{:?}", report.mismatches);
        assert!(
            report.write_blockers.is_empty(),
            "{:?}",
            report.write_blockers
        );
        assert!(CLARA_2E_386.write_identity_blockers(&snapshot).is_empty());
        assert_eq!(identify_profile(&snapshot), Some(&CLARA_2E_386));
        assert_eq!(
            write_ready_profile(&snapshot).map(|profile| profile.id),
            Ok("clara-2e-386")
        );
    }

    /// The two readers agree on every framebuffer and device tree field, so
    /// the digitiser is all that keeps either profile off the other's
    /// hardware. Identity alone would not: `identify_profile` falls back to
    /// geometry when no profile claims the identity.
    #[test]
    fn the_clara_2e_and_the_clara_hd_cannot_claim_each_other() {
        assert_eq!(
            CLARA_HD_376.validate(&measured_clara_2e()).readiness,
            Readiness::Rejected
        );

        let mut clara_hd = measured_clara_2e();
        clara_hd.touch = Some(TouchSnapshot {
            path: "/dev/input/event1".into(),
            name: "cyttsp5_mt".into(),
            x_min: 0,
            x_max: 1447,
            y_min: 0,
            y_max: 1071,
        });
        clara_hd.identity = IdentitySnapshot {
            serial_prefix: Some("N249".into()),
            firmware_version: Some("4.38.23697".into()),
            kernel_release: Some("4.1.15-00136-g12655eaaef89".into()),
            device_code: Some(376),
        };
        assert_eq!(
            CLARA_2E_386.validate(&clara_hd).readiness,
            Readiness::Rejected
        );
        assert_eq!(identify_profile(&clara_hd), Some(&CLARA_HD_376));
    }

    #[test]
    fn clara_2e_touch_edges_stay_inside_the_panel_and_display_points_round_trip() {
        for raw in [(0, 0), (0, 1072), (1448, 0), (1448, 1072)] {
            let display = CLARA_2E_POSE
                .touch_to_display(raw.0, raw.1)
                .expect("measured Clara 2E edge maps to the display");
            assert!(display.0 < CLARA_2E_386.width, "x escaped: {display:?}");
            assert!(display.1 < CLARA_2E_386.height, "y escaped: {display:?}");
        }
        for display in [(0, 0), (1071, 0), (0, 1447), (1071, 1447), (536, 724)] {
            let raw = CLARA_2E_POSE
                .display_to_touch(display.0, display.1)
                .expect("Clara 2E display point maps to the controller");
            assert_eq!(CLARA_2E_POSE.touch_to_display(raw.0, raw.1), Some(display));
        }
        assert_eq!(CLARA_2E_POSE.display_to_touch(1072, 0), None);
        assert_eq!(CLARA_2E_POSE.display_to_touch(0, 1448), None);
    }

    /// Four taps on the owner's Clara 2E with `kobo touch-probe`, read-only and
    /// ungrabbed, made with the screen upright and going anticlockwise from
    /// the top-left corner. The display points are the ones the device
    /// printed, and each is in the corner that was tapped.
    #[test]
    fn clara_2e_touch_transform_matches_four_physically_measured_taps() {
        let taps = [
            ("top-left", (60, 1021), (51, 60)),
            ("bottom-left", (1402, 1019), (53, 1401)),
            ("bottom-right", (1416, 35), (1036, 1415)),
            ("top-right", (63, 34), (1037, 63)),
        ];
        for (corner, raw, display) in taps {
            assert_eq!(
                CLARA_2E_POSE.touch_to_display(raw.0, raw.1),
                Some(display),
                "the {corner} tap"
            );
        }
    }

    /// The Nia as `kobo doctor` read it on the owner's unit, in BandarLabs/Cobalt#45.
    fn measured_nia() -> DeviceSnapshot {
        let channel = Bitfield {
            offset: 16,
            length: 8,
            msb_right: 0,
        };
        DeviceSnapshot {
            compatible: vec!["fsl,imx6ull-ddr3-arm2".into(), "fsl,imx6ull".into()],
            model: Some("Freescale i.MX6 ULL DDR3 NTX Board".into()),
            framebuffer: Some(FramebufferSnapshot {
                id: "mxc_epdc_fb".into(),
                width: 758,
                height: 1024,
                virtual_width: 768,
                virtual_height: 1024,
                x_offset: 0,
                y_offset: 0,
                bits_per_pixel: 32,
                grayscale: 0,
                stride: 3072,
                memory_length: 3_145_728,
                kind: 0,
                visual: 2,
                rotation: 3,
                red: channel,
                green: Bitfield {
                    offset: 8,
                    ..channel
                },
                blue: Bitfield {
                    offset: 0,
                    ..channel
                },
                alpha: Bitfield {
                    offset: 24,
                    ..channel
                },
            }),
            touch: Some(TouchSnapshot {
                path: "/dev/input/event1".into(),
                name: "elan-touch".into(),
                x_min: 0,
                x_max: 1024,
                y_min: 0,
                y_max: 758,
            }),
            identity: IdentitySnapshot {
                serial_prefix: Some("N306".into()),
                firmware_version: Some("4.38.23684".into()),
                kernel_release: Some("4.1.15-00463-g38afd5cea756".into()),
                device_code: Some(382),
            },
        }
    }

    #[test]
    fn nia_doctor_snapshot_matches_its_write_ready_profile() {
        let snapshot = measured_nia();
        let report = NIA_382.validate(&snapshot);
        assert_eq!(report.readiness, Readiness::WriteReady);
        assert!(report.mismatches.is_empty(), "{:?}", report.mismatches);
        assert!(
            report.write_blockers.is_empty(),
            "{:?}",
            report.write_blockers
        );
        assert!(NIA_382.write_identity_blockers(&snapshot).is_empty());
        assert_eq!(identify_profile(&snapshot), Some(&NIA_382));
        assert_eq!(write_ready_profile(&snapshot), Ok(&NIA_382));
    }

    /// A Nia on a kernel build nobody has run Cobalt on, which is what the
    /// BD71828 revision is expected to report, matches read-only and is
    /// refused writes.
    #[test]
    fn a_nia_on_another_kernel_build_is_refused_writes() {
        let mut snapshot = measured_nia();
        snapshot.identity.kernel_release = Some("4.1.15-00000-gunmeasured".into());
        assert_eq!(identify_profile(&snapshot), Some(&NIA_382));
        assert!(write_ready_profile(&snapshot).is_err());
    }

    #[test]
    fn nia_is_the_only_profile_that_bypasses_the_completion_wait() {
        for profile in super::SUPPORTED_PROFILES {
            let bypassed = profile.completion_wait == super::CompletionWait::BypassUnreliableMxcfb;
            assert_eq!(bypassed, profile.id == NIA_382.id, "{}", profile.id);
        }
    }

    #[test]
    fn nia_touch_edges_map_inside_the_panel_and_round_trip() {
        for raw in [(0, 0), (0, 758), (1024, 0), (1024, 758)] {
            let display = NIA_POSE
                .touch_to_display(raw.0, raw.1)
                .expect("measured Nia edge maps to the display");
            assert!(display.0 < NIA_382.width, "x escaped: {display:?}");
            assert!(display.1 < NIA_382.height, "y escaped: {display:?}");
        }
        for display in [(0, 0), (757, 0), (0, 1023), (757, 1023), (379, 512)] {
            let raw = NIA_POSE
                .display_to_touch(display.0, display.1)
                .expect("Nia display point maps to the controller");
            assert_eq!(NIA_POSE.touch_to_display(raw.0, raw.1), Some(display));
        }
    }

    /// Captured from a physical touch about a centimetre in from the top-left
    /// of the Nia: raw `(109, 654)` landed at display `(104, 109)`, which
    /// fixes the direction of both axes.
    #[test]
    fn nia_touch_transform_matches_a_physically_measured_touch() {
        assert_eq!(NIA_POSE.touch_to_display(109, 654), Some((104, 109)));

        let flipped_x = NIA_POSE
            .touch_to_display(109, 758 - 654)
            .expect("flipped sample remains in range");
        let flipped_y = NIA_POSE
            .touch_to_display(1024 - 109, 654)
            .expect("flipped sample remains in range");
        assert_eq!(flipped_x, (653, 109));
        assert_eq!(flipped_y, (104, 914));
    }

    /// The Libra Colour exactly as `kobo doctor` read it from a cold boot
    /// into Nickel, in portrait with the buttons on the right. The values are
    /// the ones posted on the porting issue, not values re-derived from the
    /// profile they pin.
    fn measured_libra_colour() -> DeviceSnapshot {
        let red = Bitfield {
            offset: 0,
            length: 8,
            msb_right: 0,
        };
        DeviceSnapshot {
            compatible: vec!["mediatek,mt8110".into(), "mediatek,mt8512".into()],
            model: Some("MediaTek MT8110 board".into()),
            framebuffer: Some(FramebufferSnapshot {
                id: "hwtcon".into(),
                width: 1264,
                height: 1680,
                virtual_width: 1264,
                virtual_height: 1680,
                x_offset: 0,
                y_offset: 0,
                bits_per_pixel: 32,
                grayscale: 0,
                stride: 5056,
                memory_length: 8_494_080,
                kind: 0,
                visual: 2,
                rotation: 1,
                red,
                green: Bitfield { offset: 8, ..red },
                blue: Bitfield { offset: 16, ..red },
                alpha: Bitfield { offset: 24, ..red },
            }),
            touch: Some(TouchSnapshot {
                path: "/dev/input/event1".into(),
                name: "Elan Touchscreen".into(),
                x_min: 0,
                x_max: 1680,
                y_min: 0,
                y_max: 1264,
            }),
            identity: IdentitySnapshot {
                serial_prefix: Some("N428".into()),
                firmware_version: Some("4.45.23697".into()),
                kernel_release: Some("4.9.77".into()),
                device_code: Some(390),
            },
        }
    }

    /// The measured device matches its profile write-ready: the geometry and
    /// identity are exact, and the attended evidence — display stages, touch,
    /// buttons, exit, and recovery — was reviewed upstream on PR #49 before
    /// `write_ready` was set.
    #[test]
    fn libra_colour_doctor_snapshot_is_write_ready() {
        let snapshot = measured_libra_colour();
        let report = LIBRA_COLOUR_390.validate(&snapshot);
        assert!(report.mismatches.is_empty(), "{:?}", report.mismatches);
        assert_eq!(report.readiness, Readiness::WriteReady);
        assert!(
            report.write_blockers.is_empty(),
            "{:?}",
            report.write_blockers
        );
        assert!(LIBRA_COLOUR_390
            .write_identity_blockers(&snapshot)
            .is_empty());
        assert_eq!(
            super::identify_profile(&snapshot).map(|profile| profile.id),
            Some("libra-colour-390")
        );
    }

    /// The 4.46.23836 doctor report matches the existing Libra Colour hardware
    /// fields, and its exact firmware identity selects the write-ready profile.
    #[test]
    fn libra_colour_446_profile_matches_doctor_and_is_write_ready() {
        let mut snapshot = measured_libra_colour();
        snapshot.identity.firmware_version = Some("4.46.23836".into());
        let report = LIBRA_COLOUR_390_446.validate(&snapshot);
        assert!(report.mismatches.is_empty(), "{:?}", report.mismatches);
        assert_eq!(report.readiness, Readiness::WriteReady);
        assert!(report.write_blockers.is_empty());
        assert!(LIBRA_COLOUR_390.validate(&snapshot).mismatches.is_empty());
        assert!(!LIBRA_COLOUR_390
            .write_identity_blockers(&snapshot)
            .is_empty());
        assert_eq!(
            identify_profile(&snapshot).map(|profile| profile.id),
            Some("libra-colour-390-4.46.23836")
        );
        assert_eq!(
            write_ready_profile(&snapshot).map(|profile| profile.id),
            Ok("libra-colour-390-4.46.23836")
        );
    }

    /// Three physical taps on the 4.46.23836 test device discriminate the
    /// exchanged axes and the mirrored axis. The expected display coordinates
    /// are recorded literals from `kobo touch-probe`, not values generated by
    /// the transform under test.
    #[test]
    fn libra_colour_446_touch_matches_three_physically_measured_taps() {
        let pose = PanelPose::reference(&LIBRA_COLOUR_390_446);
        assert_eq!(pose.touch_to_display(1624, 68), Some((68, 56)));
        assert_eq!(pose.touch_to_display(74, 80), Some((80, 1605)));
        assert_eq!(pose.touch_to_display(79, 1175), Some((1174, 1600)));
    }

    /// The Libra 2 has the same panel dimensions, the same touch controller
    /// and the same rotation, and must still not claim this device: the
    /// framebuffer driver differs, and geometry alone is not identity.
    #[test]
    fn libra_colour_is_not_claimed_by_the_libra_2_profile() {
        let snapshot = measured_libra_colour();
        let report = LIBRA_2_388.validate(&snapshot);
        assert_eq!(report.readiness, Readiness::Rejected);
        assert!(!report.mismatches.is_empty());
    }

    /// Captured from three physical taps on the real Libra Colour with the
    /// doctor's read-only touch observation, in an L so that each leg moves
    /// along exactly one physical axis: top-left, then straight down the left
    /// edge, then straight across the bottom. The reader was upright with the
    /// page-turn buttons on the right, which this device reports as
    /// `rotation: 1`. The expected display values are hand-derived from the
    /// raw samples under `TransposeMirrorY`; nothing under test computed them.
    #[test]
    fn libra_colour_touch_matches_three_physically_measured_taps() {
        let pose = PanelPose::reference(&LIBRA_COLOUR_390);
        // Tap 1, top-left corner.
        let top_left = pose
            .touch_to_display(1538, 122)
            .expect("measured tap maps to the display");
        // Tap 2, bottom-left: down the same edge, so only raw_x moved.
        let bottom_left = pose
            .touch_to_display(174, 106)
            .expect("measured tap maps to the display");
        // Tap 3, bottom-right: across the bottom, so only raw_y moved.
        let bottom_right = pose
            .touch_to_display(202, 1170)
            .expect("measured tap maps to the display");

        assert_eq!(top_left, (122, 142));
        assert_eq!(bottom_left, (106, 1505));
        assert_eq!(bottom_right, (1169, 1477));

        // The shape of the L, stated independently of the exact numbers, so
        // that a mirrored axis fails here even if the literals are edited.
        assert!(top_left.1 < bottom_left.1, "the left edge runs downward");
        assert!(
            top_left.0.abs_diff(bottom_left.0) < 40,
            "the left edge stays at one side"
        );
        assert!(
            bottom_left.0 < bottom_right.0,
            "the bottom edge runs rightward"
        );
        assert!(
            bottom_left.1.abs_diff(bottom_right.1) < 40,
            "the bottom edge stays at one end"
        );

        // Either plausible reversed axis still lands inside the panel, so only
        // distance from the touched corner distinguishes them. Both are far
        // from the top-left that was physically touched.
        let flipped_x = pose
            .touch_to_display(1538, 1264 - 122)
            .expect("flipped sample remains in range");
        let flipped_y = pose
            .touch_to_display(1680 - 1538, 122)
            .expect("flipped sample remains in range");
        assert_eq!(flipped_x, (1141, 142));
        assert_eq!(flipped_y, (122, 1537));
    }

    #[test]
    fn libra_colour_touch_edges_stay_inside_the_panel_and_round_trip() {
        let pose = PanelPose::reference(&LIBRA_COLOUR_390);
        assert_eq!(pose.touch_to_display(0, 0), Some((0, 1679)));
        assert_eq!(pose.touch_to_display(1680, 1264), Some((1263, 0)));
        for raw in [(0, 0), (0, 1264), (1680, 0), (1680, 1264)] {
            let display = pose
                .touch_to_display(raw.0, raw.1)
                .expect("edge maps to the display");
            assert!(display.0 < LIBRA_COLOUR_390.width, "x escaped: {display:?}");
            assert!(
                display.1 < LIBRA_COLOUR_390.height,
                "y escaped: {display:?}"
            );
        }
        for display in [(0, 0), (1263, 0), (0, 1679), (1263, 1679), (632, 840)] {
            let raw = pose
                .display_to_touch(display.0, display.1)
                .expect("display point maps to the controller");
            assert_eq!(pose.touch_to_display(raw.0, raw.1), Some(display));
        }
    }

    #[test]
    fn empty_snapshot_is_rejected() {
        let report = CLARA_BW_391.validate(&DeviceSnapshot::default());
        assert_eq!(report.readiness, Readiness::Rejected);
        assert!(!report.mismatches.is_empty());
    }

    /// Exact values reported by `kobo doctor` on the owner's P365 refresh.
    /// Kobo identifies this as the same Clara BW product, and every measured
    /// panel, touch, firmware, and kernel fact matches the attended N365.
    #[test]
    fn clara_bw_395_doctor_snapshot_is_write_ready() {
        let red = Bitfield {
            offset: 0,
            length: 8,
            msb_right: 0,
        };
        let snapshot = DeviceSnapshot {
            compatible: vec!["mediatek,mt8110".into(), "mediatek,mt8512".into()],
            model: Some("MediaTek MT8110 TPV board".into()),
            framebuffer: Some(FramebufferSnapshot {
                id: "hwtcon".into(),
                width: 1072,
                height: 1448,
                virtual_width: 1072,
                virtual_height: 1448,
                x_offset: 0,
                y_offset: 0,
                bits_per_pixel: 32,
                grayscale: 0,
                stride: 4288,
                memory_length: 6_243_328,
                kind: 0,
                visual: 2,
                rotation: 3,
                red,
                green: Bitfield { offset: 8, ..red },
                blue: Bitfield { offset: 16, ..red },
                alpha: Bitfield { offset: 24, ..red },
            }),
            touch: Some(TouchSnapshot {
                path: "/dev/input/event1".into(),
                name: "cyttsp5_mt".into(),
                x_min: 0,
                x_max: 1447,
                y_min: 0,
                y_max: 1071,
            }),
            identity: IdentitySnapshot {
                serial_prefix: Some("P365".into()),
                firmware_version: Some("4.45.23697".into()),
                kernel_release: Some("4.9.77".into()),
                device_code: Some(395),
            },
        };
        let report = CLARA_BW_395.validate(&snapshot);
        assert_eq!(report.readiness, Readiness::WriteReady);
        assert!(report.mismatches.is_empty(), "{:?}", report.mismatches);
        assert!(report.write_blockers.is_empty());
        assert_eq!(
            super::identify_profile(&snapshot).map(|profile| profile.id),
            Some("clara-bw-395")
        );
    }

    #[test]
    fn a_fully_identified_device_is_write_ready_and_a_strange_firmware_is_not() {
        let snapshot = clara_panel_snapshot(clara_bw_identity());
        let report = CLARA_BW_391.validate(&snapshot);
        assert_eq!(report.readiness, Readiness::WriteReady);
        assert!(report.mismatches.is_empty());
        assert!(report.write_blockers.is_empty());
        assert!(CLARA_BW_391.write_identity_blockers(&snapshot).is_empty());

        // The same hardware on unreviewed firmware is still matched, but the
        // verdict drops back to read-only: geometry is not proof of identity.
        let mut updated = snapshot.clone();
        updated.identity.firmware_version = Some("4.99.99999".into());
        let report = CLARA_BW_391.validate(&updated);
        assert_eq!(report.readiness, Readiness::ReadOnlyMatched);
        assert!(report.mismatches.is_empty());
        assert_eq!(report.write_blockers.len(), 1);

        // A profile still awaiting owner-attended evidence is matched but
        // never write ready, however exact the identity.
        let candidate = DeviceProfile {
            write_ready: false,
            ..CLARA_BW_391
        };
        let report = candidate.validate(&snapshot);
        assert_eq!(report.readiness, Readiness::ReadOnlyMatched);
        assert!(report.mismatches.is_empty());
        assert_eq!(report.write_blockers, vec![WRITE_EVIDENCE_PENDING]);
    }

    #[test]
    fn shared_geometry_is_told_apart_by_identity() {
        // Two readers expose the same geometry and controller values.
        // Each accepts the other's snapshot with no geometry mismatch.
        let colour = clara_panel_snapshot(clara_colour_identity());
        assert!(CLARA_BW_391.validate(&colour).mismatches.is_empty());
        assert!(CLARA_COLOUR_393.validate(&colour).mismatches.is_empty());

        // Identity is what separates them, and it is exact both ways.
        assert!(CLARA_COLOUR_393.write_identity_blockers(&colour).is_empty());
        assert!(!CLARA_BW_391.write_identity_blockers(&colour).is_empty());

        let clara_bw = clara_panel_snapshot(clara_bw_identity());
        assert!(CLARA_BW_391.write_identity_blockers(&clara_bw).is_empty());
        assert!(!CLARA_COLOUR_393
            .write_identity_blockers(&clara_bw)
            .is_empty());
    }

    fn clara_bw_on_firmware(version: &str) -> DeviceSnapshot {
        let mut identity = clara_bw_identity();
        identity.firmware_version = Some(version.into());
        clara_panel_snapshot(identity)
    }

    fn t302_on_firmware(version: &str) -> DeviceSnapshot {
        let mut snapshot = clara_bw_on_firmware(version);
        snapshot.identity.serial_prefix = Some("T302".into());
        snapshot
    }

    #[test]
    fn a_t302_is_recognised_as_itself_on_firmware_nobody_measured() {
        // The T302 shares the Clara BW 391 panel and sits after it in the
        // table. On an unmeasured build the geometry fallback used to return
        // the Clara BW, whose serial prefix then disowned the reader and sent
        // it to a provisional profile with a guessed touch mapping.
        for version in ["4.45.23697", "4.46.23836"] {
            assert_eq!(
                super::identify_profile(&t302_on_firmware(version)).map(|profile| profile.id),
                Some(super::TOLINO_SHINE_5_T302.id),
                "{version}"
            );
        }
        assert_eq!(
            super::claimed_profile(&t302_on_firmware("4.46.23836")).map(|profile| profile.id),
            Some(super::TOLINO_SHINE_5_T302.id)
        );
        assert_eq!(
            super::identify_profile(&clara_bw_on_firmware("4.46.23836")).map(|profile| profile.id),
            Some(CLARA_BW_391.id)
        );
    }

    #[test]
    fn matchable_serials_are_kobo_shaped_or_a_supported_prefix() {
        assert!(super::is_matchable_serial("N365410043013"));
        assert!(super::is_matchable_serial("P365000000000"));
        assert!(super::is_matchable_serial("N999000000000"));
        assert!(super::is_matchable_serial("T302593005757"));
        assert!(!super::is_matchable_serial("T303000000000"));
        assert!(!super::is_matchable_serial("X365000000000"));
        assert!(!super::is_matchable_serial("N36"));
    }

    #[test]
    fn a_later_build_on_a_measured_branch_is_accepted() {
        // The case that took Cobalt off owners' devices without warning: Kobo
        // moved the Clara BW from 4.45.23697 to 4.45.23792 on its own
        // schedule, and nothing this profile describes changed underneath it.
        assert!(CLARA_BW_391
            .write_identity_blockers(&clara_bw_on_firmware("4.45.23792"))
            .is_empty());
    }

    #[test]
    fn a_reader_moved_to_a_new_firmware_branch_stays_open_to_attended_tools() {
        // Kobo moved the owner's Clara BW from 4.45 to 4.46 and the synthetic
        // tap refused it, although nothing a tap depends on had changed.
        let snapshot = clara_bw_on_firmware("4.46.23852");
        assert!(super::write_ready_profile(&snapshot).is_err());
        assert_eq!(
            super::attended_write_profile(&snapshot).map(|profile| profile.id),
            Ok(CLARA_BW_391.id)
        );
    }

    #[test]
    fn a_firmware_version_that_could_not_be_read_still_closes_attended_tools() {
        let mut snapshot = clara_bw_on_firmware("4.46.23852");
        snapshot.identity.firmware_version = None;
        let blockers = super::attended_write_profile(&snapshot)
            .expect_err("nobody has seen that an unread firmware is 4.x");
        assert!(
            blockers
                .iter()
                .any(|blocker| blocker.contains("could not be read")),
            "{blockers:?}"
        );
    }

    #[test]
    fn a_different_kernel_still_closes_attended_tools() {
        let mut snapshot = clara_bw_on_firmware("4.46.23852");
        snapshot.identity.kernel_release = Some("5.10.0".into());
        let blockers = super::attended_write_profile(&snapshot)
            .expect_err("the kernel is what tracks the driver a tap goes through");
        assert!(
            blockers.iter().any(|blocker| blocker.contains("kernel")),
            "{blockers:?}"
        );
    }

    #[test]
    fn a_generation_cobalt_cannot_launch_on_still_closes_attended_tools() {
        let blockers = super::attended_write_profile(&clara_bw_on_firmware("5.0.1"))
            .expect_err("an unlaunchable generation is not a branch to set aside");
        assert!(
            blockers
                .iter()
                .any(|blocker| blocker.starts_with(super::FIRMWARE_GENERATION_BLOCKER)),
            "{blockers:?}"
        );
    }

    #[test]
    fn a_branch_the_profile_was_never_measured_on_is_refused() {
        let blockers = CLARA_BW_391.write_identity_blockers(&clara_bw_on_firmware("4.46.23836"));
        assert!(
            blockers.iter().any(|blocker| blocker.contains("4.45")),
            "a refusal has to name the branch that would have been taken: {blockers:?}"
        );
    }

    #[test]
    fn a_shared_build_number_does_not_carry_a_measurement_between_branches() {
        // 23697 shipped as 4.38.23697 on three models and as 4.45.23697 on
        // two others, so the build number alone says nothing about which
        // driver stack is underneath it.
        assert!(!CLARA_BW_391
            .write_identity_blockers(&clara_bw_on_firmware("4.38.23697"))
            .is_empty());
    }

    #[test]
    fn a_firmware_version_that_names_no_branch_is_refused() {
        for version in ["", "4", "4.45", "4.45.", "unknown"] {
            assert!(
                !CLARA_BW_391
                    .write_identity_blockers(&clara_bw_on_firmware(version))
                    .is_empty(),
                "{version:?} names no branch and must not be accepted"
            );
        }
    }

    #[test]
    fn a_firmware_generation_nickelmenu_cannot_hook_is_refused_past_any_consent() {
        // NickelMenu is the only way into Cobalt from the reader's own menus
        // and it does not hook the 5.x firmware. A reader there is not
        // untested hardware an owner can decide about, it is hardware with no
        // way to start what would be installed on it, so this blocker has to
        // survive the consent path that waives the other two.
        let snapshot = clara_bw_on_firmware("5.0.24000");
        let blockers = CLARA_BW_391.unwaivable_write_blockers(&snapshot);
        assert!(
            !blockers.is_empty(),
            "a 5.x reader must not be waivable: {blockers:?}"
        );
    }

    #[test]
    fn a_derived_profile_does_not_excuse_its_own_unsupported_generation() {
        // The provisional profile takes its firmware from the device, so the
        // branch check can never fail on it. Without a separate generation
        // check an unrecognised reader on 5.x would raise nothing at all.
        let mut snapshot = clara_bw_on_firmware("5.0.24000");
        snapshot.identity.serial_prefix = Some("N999".into());
        snapshot.identity.device_code = Some(999);
        let profile = crate::provisional::profile_from_probe(&snapshot, TouchTransform::Direct)
            .expect("derivable");
        assert!(
            !profile.unwaivable_write_blockers(&snapshot).is_empty(),
            "a derived 5.x profile must still refuse"
        );
    }

    #[test]
    fn one_profile_claims_a_model_and_branch_so_installation_never_has_to_guess() {
        // Matching a branch rather than a build widens what each profile
        // answers to, and the installation path refuses outright when two of
        // them claim one device. This is the invariant that keeps that
        // refusal unreachable.
        let mut claimed: Vec<(&str, &str)> = Vec::new();
        for profile in SUPPORTED_PROFILES {
            for branch in profile.firmware_branches() {
                let claim = (profile.serial_prefix, branch);
                assert!(
                    !claimed.contains(&claim),
                    "{} shares {} on branch {branch} with an earlier profile",
                    profile.id,
                    profile.serial_prefix
                );
                claimed.push(claim);
            }
        }
    }

    #[test]
    fn identify_prefers_matching_identity_over_shared_geometry() {
        // Clara Colour must get its profile, not Clara BW's.
        assert_eq!(
            identify_profile(&clara_panel_snapshot(clara_colour_identity())).map(|p| p.id),
            Some(CLARA_COLOUR_393.id)
        );
        assert_eq!(
            identify_profile(&clara_panel_snapshot(clara_bw_identity())).map(|p| p.id),
            Some(CLARA_BW_391.id)
        );
    }

    #[test]
    fn a_known_panel_on_an_unknown_identity_still_identifies_for_a_read() {
        // Geometry is matched but no write because profile's identity is not matched.
        let stranger = clara_panel_snapshot(IdentitySnapshot {
            serial_prefix: Some("N999".into()),
            firmware_version: Some("9.99.99999".into()),
            kernel_release: Some("9.9.99".into()),
            device_code: Some(999),
        });
        let identified = identify_profile(&stranger).expect("a geometry match remains");
        assert!(identified.validate(&stranger).mismatches.is_empty());
        assert!(!identified.write_identity_blockers(&stranger).is_empty());
    }

    #[test]
    fn parses_the_measured_version_file_without_retaining_the_serial() {
        let identity = IdentitySnapshot::parse(
            Some("N365410043013,4.9.77,4.45.23697,4.9.77,4.9.77,00000000-0000-0000-0000-000000000391"),
            Some("4.9.77\n"),
        );
        assert_eq!(identity.serial_prefix.as_deref(), Some("N365"));
        assert_eq!(identity.firmware_version.as_deref(), Some("4.45.23697"));
        assert_eq!(identity.kernel_release.as_deref(), Some("4.9.77"));
        assert_eq!(identity.device_code, Some(391));
    }

    #[test]
    fn missing_identity_blocks_every_write() {
        let blockers = CLARA_BW_391.write_identity_blockers(&DeviceSnapshot::default());
        assert_eq!(blockers.len(), 4);
    }

    #[test]
    fn only_the_kaleido_panels_claim_colour() {
        // The colour readers share every framebuffer field with a greyscale
        // sibling, so this is the one place the difference is recorded, and
        // a spread literal must not lose it.
        for profile in SUPPORTED_PROFILES {
            let expected = matches!(
                profile.id,
                "clara-colour-393" | "libra-colour-390" | "libra-colour-390-4.46.23836"
            );
            assert_eq!(
                profile.colour_panel, expected,
                "{} colour_panel should be {expected}",
                profile.id
            );
        }
        // Applications learn this from the profile name in the identity
        // reply, which is a fixed frame that cannot grow a field. The name
        // therefore has to say what the flag says.
        for profile in SUPPORTED_PROFILES {
            assert_eq!(
                profile.colour_panel,
                profile.id.contains("colour"),
                "{} name and colour flag disagree",
                profile.id
            );
        }
    }
}
