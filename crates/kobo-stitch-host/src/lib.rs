//! Pictures turned into cross stitch charts on the computer.
//!
//! [`chart`] reads a PNG or JPEG, brings it down to one pixel a stitch, picks
//! as few colours as asked and writes an OXS file, the open chart format most
//! chart programs read. The reader is sent that file like any other chart, so
//! the same result can be opened and corrected in a chart program first.
//!
//! Three things are done for the person who has to sew it. Colours are
//! compared as the eye compares them, single stray stitches are given the
//! colour around them, since each one costs a new length of thread, and there
//! is no dithering, which is nothing but stray stitches. Transparent parts of
//! a PNG are left as bare cloth. White is stitched, because only the owner
//! knows whether a white wall or a white cloth was meant.

mod colour;

use colour::Lab;
use image::imageops::{resize, FilterType};
use image::{DynamicImage, ImageDecoder, ImageReader, RgbaImage};
use std::fmt::Write as _;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

/// Narrower than this a picture is not recognisable, and wider than the upper
/// end is a year of evenings and more squares than the reader's chart takes.
pub const NARROWEST: u16 = 10;
pub const WIDEST: u16 = 300;
pub const FEWEST_COLOURS: u8 = 2;
pub const MOST_COLOURS: u8 = 60;
const MAX_SOURCE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SOURCE_PIXELS: u64 = 60_000_000;
/// How often the colours are settled. They stop moving well before this.
const ROUNDS: usize = 16;
/// Two threads closer than this look the same on cloth.
const SAME_THREAD: f32 = 4.0;
/// How far a stray stitch may be from the colour around it and still be given
/// it. An eye is one stitch too, and black on skin is far past this.
const STRAY: f32 = 28.0;

/// A chart that was written.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Produced {
    pub file: PathBuf,
    /// The picture's file name without its extension.
    pub title: String,
    /// In stitches.
    pub width: u16,
    pub height: u16,
    /// The colours used, which may be fewer than were asked for.
    pub colours: u8,
}

/// One stitch, or bare cloth.
type Square = Option<u8>;

struct Design {
    width: usize,
    height: usize,
    squares: Vec<Square>,
    threads: Vec<Lab>,
}

/// Turns the picture at `input` into a chart `stitches_wide` across in at
/// most `colours` colours, and writes it as an OXS file.
///
/// `out` is the file to write, or a folder to write it in under the
/// picture's own name.
///
/// # Errors
///
/// Says in plain words what is wrong when the picture cannot be read, the
/// size or the number of colours is outside what can be charted, or the file
/// cannot be written.
pub fn chart(
    input: &Path,
    out: &Path,
    stitches_wide: u16,
    colours: u8,
) -> Result<Produced, String> {
    if !(NARROWEST..=WIDEST).contains(&stitches_wide) {
        return Err(format!(
            "A chart can be {NARROWEST} to {WIDEST} stitches wide, not {stitches_wide}."
        ));
    }
    if !(FEWEST_COLOURS..=MOST_COLOURS).contains(&colours) {
        return Err(format!(
            "A chart can have {FEWEST_COLOURS} to {MOST_COLOURS} colours, not {colours}."
        ));
    }
    let title = input
        .file_stem()
        .map(|stem| stem.to_string_lossy().trim().to_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "Chart".to_owned());
    let picture = read(input)?;
    let (width, height) = stitches(picture.width(), picture.height(), stitches_wide)?;
    let design = design(&picture, width, height, colours);
    if design.threads.is_empty() {
        return Err(format!(
            "{} is transparent all over, so there is nothing to stitch.",
            input.display()
        ));
    }
    let file = if out.is_dir() {
        out.join(format!("{title}.oxs"))
    } else {
        out.to_path_buf()
    };
    fs::write(&file, oxs(&title, &design))
        .map_err(|error| format!("Could not write {}: {error}.", file.display()))?;
    Ok(Produced {
        file,
        title,
        width,
        height,
        colours: u8::try_from(design.threads.len()).unwrap_or(u8::MAX),
    })
}

fn read(input: &Path) -> Result<RgbaImage, String> {
    let unreadable = |error: &dyn std::fmt::Display| {
        format!(
            "Could not read {} as a picture: {error}. Use a PNG or JPEG file.",
            input.display()
        )
    };
    let size = fs::metadata(input)
        .map_err(|error| format!("Could not open {}: {error}.", input.display()))?
        .len();
    if size > MAX_SOURCE_BYTES {
        return Err(format!(
            "{} is larger than 32 MB. Save a smaller copy and use that.",
            input.display()
        ));
    }
    let bytes =
        fs::read(input).map_err(|error| format!("Could not open {}: {error}.", input.display()))?;
    let opened = || {
        ImageReader::new(Cursor::new(&bytes))
            .with_guessed_format()
            .map_err(|error| unreadable(&error))
    };
    // Asked before decoding, so a small file that claims to be enormous is
    // refused instead of filling the computer's memory.
    let (width, height) = opened()?
        .into_dimensions()
        .map_err(|error| unreadable(&error))?;
    if u64::from(width) * u64::from(height) > MAX_SOURCE_PIXELS {
        return Err(format!(
            "{} is {width} by {height} pixels. Save a copy under 60 megapixels and use that.",
            input.display()
        ));
    }
    let mut decoder = opened()?
        .into_decoder()
        .map_err(|error| unreadable(&error))?;
    let orientation = decoder.orientation().map_err(|error| unreadable(&error))?;
    let mut picture = DynamicImage::from_decoder(decoder).map_err(|error| unreadable(&error))?;
    picture.apply_orientation(orientation);
    Ok(picture.into_rgba8())
}

/// The chart's size, keeping the picture's shape.
fn stitches(width: u32, height: u32, wide: u16) -> Result<(u16, u16), String> {
    if width == 0 || height == 0 {
        return Err("The picture is empty.".to_owned());
    }
    let tall = (u64::from(height) * u64::from(wide) + u64::from(width) / 2) / u64::from(width);
    let tall = tall.max(1);
    if tall > u64::from(WIDEST) {
        let fits = (u64::from(width) * u64::from(WIDEST) / u64::from(height)).max(1);
        return Err(format!(
            "At {wide} stitches wide this picture is {tall} stitches tall, and a chart can be \
             {WIDEST}. Use {fits} stitches wide or fewer."
        ));
    }
    Ok((wide, u16::try_from(tall).unwrap_or(WIDEST)))
}

fn design(picture: &RgbaImage, width: u16, height: u16, colours: u8) -> Design {
    // Colour is averaged with its transparency taken into account. Averaged
    // alone, the black that most programs keep under clear pixels draws a
    // dark line round everything that was cut out.
    let mut weighted = picture.clone();
    for pixel in weighted.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        for channel in 0..3 {
            pixel[channel] = u8::try_from(u16::from(pixel[channel]) * alpha / 255).unwrap_or(255);
        }
    }
    // Triangle and not a sharper filter: a sharper one rings beside edges,
    // and a ring one stitch wide is a stitch of the wrong thread.
    let small = resize(
        &weighted,
        u32::from(width),
        u32::from(height),
        FilterType::Triangle,
    );
    let seen: Vec<Option<Lab>> = small
        .pixels()
        .map(|pixel| {
            let alpha = u16::from(pixel[3]);
            (alpha >= 128).then(|| {
                Lab::from_rgb([pixel[0], pixel[1], pixel[2]].map(|channel| {
                    u8::try_from((u16::from(channel) * 255 / alpha).min(255)).unwrap_or(255)
                }))
            })
        })
        .collect();
    let threads = settle(&seen, usize::from(colours));
    let squares = seen
        .iter()
        .map(|colour| colour.map(|colour| nearest(&threads, colour)))
        .collect();
    let mut design = Design {
        width: usize::from(width),
        height: usize::from(height),
        squares,
        threads,
    };
    design.absorb_strays();
    design.order_by_use();
    design
}

fn nearest(threads: &[Lab], colour: Lab) -> u8 {
    let mut best = (f32::MAX, 0);
    for (index, thread) in threads.iter().enumerate() {
        let distance = thread.distance_squared(colour);
        if distance < best.0 {
            best = (distance, index);
        }
    }
    u8::try_from(best.1).unwrap_or(0)
}

/// Chooses the threads: spread them over the picture's colours, then move
/// each to the middle of the stitches that fall to it until they settle.
///
/// Nothing in it is random, so the same picture always gives the same chart.
fn settle(seen: &[Option<Lab>], colours: usize) -> Vec<Lab> {
    let colours_seen: Vec<Lab> = seen.iter().flatten().copied().collect();
    if colours_seen.is_empty() {
        return Vec::new();
    }
    let mut threads = vec![middle(&colours_seen)];
    // The first is the picture's average only so there is something to be far
    // from. The next takes its place, and each after is the colour worst
    // served by the threads so far.
    let mut served: Vec<f32> = colours_seen
        .iter()
        .map(|colour| colour.distance_squared(threads[0]))
        .collect();
    while threads.len() <= colours {
        let Some((worst, distance)) = served
            .iter()
            .copied()
            .enumerate()
            .max_by(|left, right| left.1.total_cmp(&right.1))
        else {
            break;
        };
        if distance < SAME_THREAD * SAME_THREAD {
            break;
        }
        let thread = colours_seen[worst];
        threads.push(thread);
        for (served, colour) in served.iter_mut().zip(&colours_seen) {
            *served = served.min(colour.distance_squared(thread));
        }
    }
    if threads.len() > colours {
        threads.remove(0);
    }
    for _ in 0..ROUNDS {
        let mut groups = vec![Vec::new(); threads.len()];
        for colour in &colours_seen {
            groups[usize::from(nearest(&threads, *colour))].push(*colour);
        }
        let moved: Vec<Lab> = groups
            .iter()
            .filter(|group| !group.is_empty())
            .map(|group| middle(group))
            .collect();
        let still = moved.len() == threads.len()
            && moved
                .iter()
                .zip(&threads)
                .all(|(after, before)| after.distance_squared(*before) < 0.01);
        threads = moved;
        if still {
            break;
        }
    }
    let mut kept: Vec<Lab> = Vec::new();
    for thread in threads {
        if kept
            .iter()
            .all(|other| other.distance_squared(thread) >= SAME_THREAD * SAME_THREAD)
        {
            kept.push(thread);
        }
    }
    kept
}

fn middle(colours: &[Lab]) -> Lab {
    let mut sum = [0.0_f64; 3];
    for colour in colours {
        sum[0] += f64::from(colour.l);
        sum[1] += f64::from(colour.a);
        sum[2] += f64::from(colour.b);
    }
    // At most ninety thousand stitches, well inside what each type holds.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    let mean = |sum: f64| (sum / colours.len() as f64) as f32;
    Lab {
        l: mean(sum[0]),
        a: mean(sum[1]),
        b: mean(sum[2]),
    }
}

impl Design {
    /// Gives a stitch with no neighbour of its own colour the colour most of
    /// its neighbours have, unless it stands out enough to have been meant.
    fn absorb_strays(&mut self) {
        let before = self.squares.clone();
        for row in 0..self.height {
            for column in 0..self.width {
                let at = row * self.width + column;
                let Some(own) = before[at] else {
                    continue;
                };
                let mut around = vec![0_u8; self.threads.len()];
                for near_row in row.saturating_sub(1)..=(row + 1).min(self.height - 1) {
                    for near_column in column.saturating_sub(1)..=(column + 1).min(self.width - 1) {
                        let near = near_row * self.width + near_column;
                        if near != at {
                            if let Some(thread) = before[near] {
                                around[usize::from(thread)] += 1;
                            }
                        }
                    }
                }
                if around[usize::from(own)] > 0 {
                    continue;
                }
                let Some((most, count)) = around
                    .iter()
                    .copied()
                    .enumerate()
                    .max_by_key(|(index, count)| (*count, std::cmp::Reverse(*index)))
                else {
                    continue;
                };
                let apart = self.threads[most].distance_squared(self.threads[usize::from(own)]);
                if count >= 3 && apart < STRAY * STRAY {
                    self.squares[at] = u8::try_from(most).ok();
                }
            }
        }
    }

    /// Puts the most used thread first and drops any no stitch uses, so the
    /// key reads in the order somebody would buy it.
    fn order_by_use(&mut self) {
        let mut used = vec![0_usize; self.threads.len()];
        for square in self.squares.iter().flatten() {
            used[usize::from(*square)] += 1;
        }
        let mut order: Vec<usize> = (0..self.threads.len())
            .filter(|index| used[*index] > 0)
            .collect();
        order.sort_by_key(|index| (std::cmp::Reverse(used[*index]), *index));
        let mut place = vec![0_u8; self.threads.len()];
        for (new, old) in order.iter().enumerate() {
            place[*old] = u8::try_from(new).unwrap_or(u8::MAX);
        }
        for square in self.squares.iter_mut().flatten() {
            *square = place[usize::from(*square)];
        }
        self.threads = order.iter().map(|index| self.threads[*index]).collect();
    }

    /// Plain names, numbered where two threads would share one.
    fn names(&self) -> Vec<String> {
        let plain: Vec<String> = self.threads.iter().map(|thread| thread.name()).collect();
        plain
            .iter()
            .enumerate()
            .map(|(index, name)| {
                if plain.iter().filter(|other| *other == name).count() == 1 {
                    return name.clone();
                }
                let earlier = plain[..index].iter().filter(|other| *other == name).count();
                format!("{name} {}", earlier + 1)
            })
            .collect()
    }
}

/// The design as an OXS file: a palette whose entry 0 is the cloth, then one
/// element a stitch, counted from 0 at the top left.
fn oxs(title: &str, design: &Design) -> String {
    let mut out = String::with_capacity(design.squares.len() * 42 + 4096);
    let title = escaped(title);
    let _ = writeln!(
        out,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<chart>\n\
         <properties oxsversion=\"1.0\" software=\"Cobalt\" chartheight=\"{}\" chartwidth=\"{}\" \
         charttitle=\"{title}\" author=\"\" copyright=\"\" instructions=\"\" stitchesperinch=\"14\" \
         palettecount=\"{}\"/>\n<palette>\n\
         <palette_item index=\"0\" number=\"cloth\" name=\"cloth\" color=\"FFFFFF\"/>",
        design.height,
        design.width,
        design.threads.len()
    );
    for (index, (thread, name)) in design.threads.iter().zip(design.names()).enumerate() {
        let [red, green, blue] = thread.to_rgb();
        let _ = writeln!(
            out,
            "<palette_item index=\"{}\" number=\"\" name=\"{}\" color=\"{red:02X}{green:02X}{blue:02X}\"/>",
            index + 1,
            escaped(&name)
        );
    }
    out.push_str("</palette>\n<fullstitches>\n");
    for (at, square) in design.squares.iter().enumerate() {
        if let Some(thread) = square {
            let _ = writeln!(
                out,
                "<stitch x=\"{}\" y=\"{}\" palindex=\"{}\"/>",
                at % design.width,
                at / design.width,
                u16::from(*thread) + 1
            );
        }
    }
    out.push_str("</fullstitches>\n<backstitches/>\n</chart>\n");
    out
}

fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            character if character.is_control() => out.push(' '),
            character => out.push(character),
        }
    }
    out
}

#[cfg(test)]
mod tests;
