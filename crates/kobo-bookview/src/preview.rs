//! The first scan of a large progressive 4:4:4 JPEG already contains an
//! image at 1/8 scale. At print resolution this is very nearly a full panel.
//! Read just the three block averages per pixel. Holding coefficients for
//! the remaining scans of a 48 MP photo would cost the reader 275 MiB.
//! Other layouts, restart markers and non-interleaved scans are declined.
use kobo_image::Picture;
use std::time::{Duration, Instant};

#[derive(Debug, Default, Clone)]
struct Table {
    counts: [u8; 16],
    symbols: Vec<u8>,
}

#[derive(Debug)]
struct Bits {
    bytes: Vec<u8>,
    index: usize,
    current: u8,
    left: u8,
}

impl Bits {
    fn bit(&mut self) -> Option<i32> {
        if self.left == 0 {
            self.current = *self.bytes.get(self.index)?;
            self.index += 1;
            if self.current == 255 {
                if self.bytes.get(self.index) != Some(&0) {
                    return None;
                }
                self.index += 1;
            }
            self.left = 8;
        }
        self.left -= 1;
        Some(i32::from((self.current >> self.left) & 1))
    }
    fn difference(&mut self, table: &Table) -> Option<i32> {
        let (mut index, mut code) = (0, 0);
        for &count in &table.counts {
            code = code * 2 + self.bit()?;
            if code < i32::from(count) {
                let n = *table.symbols.get(index + usize::try_from(code).ok()?)?;
                if n == 0 {
                    return Some(0);
                }
                if n > 11 {
                    return None;
                }
                let mut value = 0;
                for _ in 0..n {
                    value = (value << 1) | self.bit()?;
                }
                if value < 1 << (n - 1) {
                    value -= (1 << n) - 1;
                }
                return Some(value);
            }
            index += usize::from(count);
            code -= i32::from(count);
        }
        None
    }
}

#[derive(Debug)]
pub(super) struct Preview {
    width: u32,
    height: u32,
    tables: [Table; 3],
    factor: [i32; 3],
    previous: [i32; 3],
    bits: Bits,
    pixels: Vec<u8>,
}

fn word(bytes: &[u8]) -> Option<u32> {
    Some(u32::from(u16::from_be_bytes(
        bytes.get(..2)?.try_into().ok()?,
    )))
}

impl Preview {
    pub(super) fn parse(data: &[u8]) -> Option<Self> {
        if data.len() > super::figures::MAX_FILE || !data.starts_with(&[255, 216]) {
            return None;
        }
        let mut source = &data[2..];
        let mut scales = [0; 4];
        let mut tables: [Table; 4] = Default::default();
        let mut frame = None;
        for _ in 0..128 {
            let [255, marker, rest @ ..] = source else {
                return None;
            };
            let length = usize::try_from(word(rest)?).ok()?;
            let mut body = rest.get(2..length)?;
            source = rest.get(length..)?;
            match marker {
                0xe0..=0xef | 0xfe => {}
                0xdb => {
                    while !body.is_empty() {
                        let (&id, values) = body.split_first()?;
                        *scales.get_mut(usize::from(id))? = i32::from(*values.first()?);
                        body = values.get(64..)?;
                    }
                }
                0xc4 => {
                    while !body.is_empty() {
                        let (&id, values) = body.split_first()?;
                        let counts: [u8; 16] = values.get(..16)?.try_into().ok()?;
                        let end = 16 + counts.iter().map(|c| usize::from(*c)).sum::<usize>();
                        if id < 4 {
                            tables[usize::from(id)] = Table {
                                counts,
                                symbols: values.get(16..end)?.to_vec(),
                            };
                        }
                        body = values.get(end..)?;
                    }
                }
                0xc2 => {
                    let [8, _, _, _, _, 3, 1, 17, y, 2, 17, u, 3, 17, v] = body else {
                        return None;
                    };
                    let (width, height) = (word(&body[3..])?, word(&body[1..])?);
                    if width == 0
                        || height == 0
                        || u64::from(width) * u64::from(height) > 80_000_000
                    {
                        return None;
                    }
                    frame = Some((width.div_ceil(8), height.div_ceil(8), [*y, *u, *v]));
                }
                0xda => {
                    let [3, 1, y, 2, u, 3, v, 0, 0, shift] = body else {
                        return None;
                    };
                    if *shift > 4 {
                        return None;
                    }
                    let (width, height, ids) = frame?;
                    let mut factor = [0; 3];
                    let mut selected: [Table; 3] = Default::default();
                    for (i, t) in [*y, *u, *v].into_iter().enumerate() {
                        factor[i] = *scales.get(usize::from(ids[i]))? << shift;
                        selected[i] = tables.get(usize::from(t >> 4))?.clone();
                        if factor[i] == 0 || selected[i].symbols.is_empty() {
                            return None;
                        }
                    }
                    return Some(Self {
                        width,
                        height,
                        tables: selected,
                        factor,
                        previous: [0; 3],
                        bits: Bits {
                            bytes: Vec::new(),
                            index: data.len() - source.len(),
                            current: 0,
                            left: 0,
                        },
                        pixels: Vec::new(),
                    });
                }
                _ => return None,
            }
        }
        None
    }

    pub(super) const fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    pub(super) fn load(&mut self, bytes: &[u8]) {
        self.bits.bytes = bytes.to_vec();
    }

    pub(super) fn advance(&mut self, colour: bool) -> Result<Option<Picture>, ()> {
        let start = Instant::now();
        let length = self.width as usize * self.height as usize * 3;
        while self.pixels.len() < length {
            let mut sample = [0; 3];
            for (i, c) in sample.iter_mut().enumerate() {
                let delta = self.bits.difference(&self.tables[i]).ok_or(())?;
                self.previous[i] = self.previous[i].checked_add(delta).ok_or(())?;
                if self.previous[i].unsigned_abs() > 2048 {
                    return Err(());
                }
                *c = (self.previous[i] * self.factor[i] + 4) >> 3;
            }
            let [y, cb, cr] = sample;
            for value in [
                y + ((359 * cr) >> 8),
                y - ((88 * cb + 183 * cr) >> 8),
                y + ((454 * cb) >> 8),
            ] {
                self.pixels
                    .push(u8::try_from((value + 128).clamp(0, 255)).map_err(|_| ())?);
            }
            if self.pixels.len() % 3072 == 0 && start.elapsed() >= Duration::from_millis(35) {
                return Ok(None);
            }
        }
        let picture = Picture::from_rgb(self.width, self.height, std::mem::take(&mut self.pixels))
            .map_err(|_| ())?;
        Ok(Some(if colour {
            picture
        } else {
            picture.into_grey_picture()
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::Preview;
    #[test]
    fn progressive_dc_is_bounded_and_requires_a_complete_first_scan() {
        // Three components, one 8x8 block each. The only Huffman code
        // (zero) denotes a DC difference of zero, so the block is grey.
        let mut data = vec![255, 216, 255, 219, 0, 67, 0];
        data.extend([1; 64]);
        data.extend([
            255, 194, 0, 17, 8, 0, 8, 0, 8, 3, 1, 17, 0, 2, 17, 0, 3, 17, 0,
        ]);
        data.extend([255, 196, 0, 20, 0, 1]);
        data.extend([0; 16]);
        data.extend([255, 218, 0, 12, 3, 1, 0, 2, 0, 3, 0, 0, 0, 0]);
        let mut truncated = Preview::parse(&data).unwrap();
        truncated.load(&data);
        assert!(truncated.advance(false).is_err());
        data.extend([31, 255, 217]);
        let mut photo = Preview::parse(&data).unwrap();
        photo.load(&data);
        assert_eq!(photo.size(), (1, 1));
        let picture = photo.advance(true).unwrap().unwrap();
        assert_eq!(picture.colour().unwrap(), [128, 128, 128]);
        for i in 0..data.len() {
            let _ = Preview::parse(&data[..i]);
        }
    }
}
