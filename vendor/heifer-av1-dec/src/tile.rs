//! Tile groups (AV1 §5.11.1) and the frames of an AVIF item.
//!
//! [`frames`] walks the OBUs of an item, keeps the sequence header, reads each frame header and
//! cuts the tile groups into tiles. Each tile is coded with its own symbol decoder.

use crate::Error;
use crate::bits::BitReader;
use crate::frame::{FrameHeader, RefHeaders};
use crate::obu::{ObuType, obus};
use crate::sequence::SequenceHeader;

/// The coded data of one tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Tile<'a> {
    /// Tile row.
    pub row: u32,
    /// Tile column.
    pub col: u32,
    /// The tile's symbol-coded data.
    pub data: &'a [u8],
}

/// A frame: its headers and its tiles, in raster order.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CodedFrame<'a> {
    /// The sequence header in force.
    pub sequence: SequenceHeader,
    /// The frame header.
    pub header: FrameHeader,
    /// `temporal_id` of the frame's OBUs.
    pub temporal_id: u8,
    /// `spatial_id` of the frame's OBUs.
    pub spatial_id: u8,
    /// Every tile of the frame.
    pub tiles: Vec<Tile<'a>>,
}

/// Incremental AV1 frame parser that retains the active [`SequenceHeader`] and reference frame
/// headers across separate chunks (for example samples of an `.avis` sequence).
#[derive(Debug, Default, Clone)]
pub struct FrameParser {
    sequence: Option<SequenceHeader>,
    refs: RefHeaders,
    operating_point: usize,
}

impl FrameParser {
    /// Initializes a parser from `config_obus` (such as an `av1C` box payload).
    pub fn from_config(config_obus: &[u8]) -> Result<Self, Error> {
        let mut sequence = None;
        for obu in obus(config_obus) {
            let obu = obu?;
            if obu.obu_type == ObuType::SequenceHeader {
                sequence = Some(SequenceHeader::parse(obu.payload)?);
            }
        }
        Ok(Self {
            sequence,
            ..Self::default()
        })
    }

    /// Keeps the layers of operating point `index` only, instead of the first one. The `a1op`
    /// property of an AVIF item gives it. Every layer is kept when the stream has no such point.
    #[must_use]
    pub fn with_operating_point(mut self, index: usize) -> Self {
        self.operating_point = index;
        self
    }

    /// Parses the frames of one temporal chunk (`data`), updating sequence and reference headers.
    pub fn parse<'a>(&mut self, data: &'a [u8]) -> Result<Vec<CodedFrame<'a>>, Error> {
        let mut done = Vec::new();
        let mut current: Option<CodedFrame<'a>> = None;
        for obu in obus(data) {
            let obu = obu?;
            if obu.obu_type == ObuType::SequenceHeader {
                if current.is_some() {
                    return Err(Error::Invalid("sequence header inside a frame"));
                }
                self.sequence = Some(SequenceHeader::parse(obu.payload)?);
                continue;
            }
            let is_frame_obu = matches!(
                obu.obu_type,
                ObuType::FrameHeader | ObuType::Frame | ObuType::TileGroup
            );
            if !is_frame_obu {
                continue; // temporal delimiters, metadata, padding, redundant frame headers
            }
            let seq = self
                .sequence
                .as_ref()
                .ok_or(Error::Invalid("frame before any sequence header"))?;
            // Drop the OBUs of layers outside the operating point (§7.1).
            let idc = seq.operating_point_idc.get(self.operating_point);
            let idc = idc.copied().unwrap_or(0);
            if obu.has_extension
                && idc != 0
                && (idc >> obu.temporal_id & 1 == 0 || idc >> (obu.spatial_id + 8) & 1 == 0)
            {
                continue;
            }
            let tile_data = match (&current, obu.obu_type) {
                // A copy of the header of the frame in progress.
                (Some(_), ObuType::FrameHeader) => continue,
                (Some(_), ObuType::Frame) => {
                    return Err(Error::Invalid(
                        "frame OBU before the previous frame's tiles",
                    ));
                }
                (None, ObuType::TileGroup) => {
                    return Err(Error::Invalid("tile group without a frame header"));
                }
                (Some(_), _) => obu.payload,
                (None, obu_type) => {
                    let (header, size) = FrameHeader::parse_with_refs(&obu, seq, &self.refs)?;
                    let frame = CodedFrame {
                        sequence: seq.clone(),
                        header,
                        temporal_id: obu.temporal_id,
                        spatial_id: obu.spatial_id,
                        tiles: Vec::new(),
                    };
                    if frame.header.show_existing_frame.is_some() {
                        update_refs(&mut self.refs, &frame.header);
                        done.push(frame);
                        continue;
                    }
                    current = Some(frame);
                    if obu_type == ObuType::FrameHeader {
                        continue;
                    }
                    &obu.payload[size..]
                }
            };
            let frame = current.as_mut().expect("a frame is in progress");
            if read_tile_group(tile_data, &frame.header, &mut frame.tiles)? {
                update_refs(&mut self.refs, &frame.header);
                done.extend(current.take());
            }
        }
        if current.is_some() {
            return Err(Error::UnexpectedEof);
        }
        if done.is_empty() {
            return Err(Error::Invalid("no frame"));
        }
        Ok(done)
    }
}

/// Reads the frames of an AV1 item, decoding every layer (operating point 0).
///
/// `config_obus` are the OBUs of the `av1C` box. A sequence header in `data` wins over the one
/// in `av1C`, as in dav1d.
pub fn frames<'a>(data: &'a [u8], config_obus: &[u8]) -> Result<Vec<CodedFrame<'a>>, Error> {
    FrameParser::from_config(config_obus)?.parse(data)
}

/// The header part of the reference frame update process (§7.20).
fn update_refs(refs: &mut RefHeaders, header: &FrameHeader) {
    for (i, slot) in refs.iter_mut().enumerate() {
        if header.refresh_frame_flags >> i & 1 == 1 {
            let mut saved = header.clone();
            saved.show_existing_frame = None;
            saved.invalidated_slots = 0;
            *slot = Some(saved);
        } else if header.invalidated_slots >> i & 1 == 1 {
            *slot = None;
        }
    }
}

/// `tile_group_obu()`: appends the group's tiles to `tiles`; returns whether it ends the frame.
fn read_tile_group<'a>(
    data: &'a [u8],
    header: &FrameHeader,
    tiles: &mut Vec<Tile<'a>>,
) -> Result<bool, Error> {
    let info = &header.tile_info;
    let num_tiles = info.cols * info.rows;
    let mut r = BitReader::new(data);
    let (start, end) = if num_tiles > 1 && r.flag()? {
        let bits = info.cols_log2 + info.rows_log2;
        (r.f(bits)?, r.f(bits)?)
    } else {
        (0, num_tiles - 1)
    };
    if start as usize != tiles.len() || end < start || end >= num_tiles {
        return Err(Error::Invalid("tile group out of order"));
    }
    let mut rest = &data[r.byte_align()?..];
    for tile in start..=end {
        let size = if tile == end {
            rest.len()
        } else {
            let n = usize::from(info.tile_size_bytes);
            let field = rest.get(..n).ok_or(Error::UnexpectedEof)?;
            rest = &rest[n..];
            // le(TileSizeBytes): tile_size_minus_1, little endian.
            field
                .iter()
                .rev()
                .fold(0usize, |acc, &b| acc << 8 | usize::from(b))
                + 1
        };
        if size == 0 {
            return Err(Error::Invalid("empty tile"));
        }
        let tile_data = rest.get(..size).ok_or(Error::UnexpectedEof)?;
        rest = &rest[size..];
        tiles.push(Tile {
            row: tile / info.cols,
            col: tile % info.cols,
            data: tile_data,
        });
    }
    Ok(end == num_tiles - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bits::pack;
    use crate::frame::tests::{lossless_fields, still_sequence_fields};

    fn obu(obu_type: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![obu_type << 3 | 0b10, payload.len() as u8];
        out.extend_from_slice(payload);
        out
    }

    /// A sequence header OBU and the two-tile lossless frame header of the frame tests.
    fn stream_start() -> (Vec<u8>, Vec<u8>) {
        let mut header = lossless_fields();
        let frame_header = pack(&header);
        header.push((1, 1)); // trailing bits of a frame header OBU
        let mut out = obu(1, &pack(&still_sequence_fields()));
        out.extend(obu(3, &pack(&header)));
        (out, frame_header)
    }

    #[test]
    fn frame_obu_with_two_tiles() {
        let (start, frame_header) = stream_start();
        let sequence_obu = &start[..start.len() - 6];
        let mut payload = frame_header.clone();
        // tile_start_and_end_present_flag = 0, aligned; tile 0 is 3 bytes (le(2)), tile 1 the rest.
        payload.extend([0x00, 2, 0, 0xA, 0xB, 0xC, 0xD]);
        let mut data = sequence_obu.to_vec();
        data.extend(obu(6, &payload));
        let frames = frames(&data, &[]).unwrap();
        assert_eq!(frames.len(), 1);
        let tiles = &frames[0].tiles;
        assert_eq!(tiles.len(), 2);
        assert_eq!(
            (tiles[0].row, tiles[0].col, tiles[0].data),
            (0, 0, &[0xA, 0xB, 0xC][..])
        );
        assert_eq!(
            (tiles[1].row, tiles[1].col, tiles[1].data),
            (0, 1, &[0xD][..])
        );
        // The sequence header may come from av1C instead.
        let frame_only = obu(6, &payload);
        assert_eq!(
            super::frames(&frame_only, sequence_obu).unwrap()[0].tiles,
            *tiles
        );
        assert_eq!(
            super::frames(&frame_only, &[]),
            Err(Error::Invalid("frame before any sequence header"))
        );

        // A tile size past the end, an empty last tile, a frame without its tiles.
        let mut bad = sequence_obu.to_vec();
        let mut p = frame_header.clone();
        p.extend([0x00, 9, 0, 0xA]);
        bad.extend(obu(6, &p));
        assert_eq!(super::frames(&bad, &[]), Err(Error::UnexpectedEof));
        let mut bad = sequence_obu.to_vec();
        let mut p = frame_header.clone();
        p.extend([0x00, 0, 0, 0xA]);
        bad.extend(obu(6, &p));
        assert_eq!(super::frames(&bad, &[]), Err(Error::Invalid("empty tile")));
        assert_eq!(super::frames(&start, &[]), Err(Error::UnexpectedEof));
    }

    #[test]
    fn tile_groups_in_separate_obus() {
        let (start, _) = stream_start();
        // tile_start_and_end_present_flag = 1, tg_start and tg_end on one bit each.
        let group = |first: u32, last: u32, byte: u8| {
            let mut p = pack(&[(1, 1), (first, 1), (last, 1)]);
            p.push(byte);
            obu(4, &p)
        };
        let mut data = start.clone();
        data.extend(obu(3, &[0xFF])); // a frame header copy is skipped
        data.extend(group(0, 0, 0x11));
        data.extend(group(1, 1, 0x22));
        let frames = frames(&data, &[]).unwrap();
        let tiles = &frames[0].tiles;
        assert_eq!((tiles[0].data, tiles[1].data), (&[0x11][..], &[0x22][..]));

        let mut data = start.clone();
        data.extend(group(1, 1, 0x22));
        assert_eq!(
            super::frames(&data, &[]),
            Err(Error::Invalid("tile group out of order"))
        );
        let mut data = start[..start.len() - 6].to_vec();
        data.extend(group(0, 1, 0x22));
        assert_eq!(
            super::frames(&data, &[]),
            Err(Error::Invalid("tile group without a frame header"))
        );
    }

    #[test]
    fn operating_points_choose_the_layers() {
        // The still sequence of the frame tests with a full header and two operating points:
        // spatial layers 0 and 1, then layer 0 alone.
        let mut fields = vec![
            (0, 3),      // seq_profile
            (1, 1),      // still_picture
            (0, 3),      // reduced header, timing info, initial display delay
            (1, 5),      // operating_points_cnt_minus_1
            (0x301, 12), // operating_point_idc[0]
            (0, 5),      // seq_level_idx[0]
            (0x101, 12), // operating_point_idc[1]
            (0, 5),      // seq_level_idx[1]
            (15, 4),     // frame_width_bits_minus_1
            (15, 4),     // frame_height_bits_minus_1
            (99, 16),    // max_frame_width_minus_1
            (49, 16),    // max_frame_height_minus_1
            (0, 1),      // frame_id_numbers_present_flag
            (0, 7),      // use_128x128_superblock to enable_dual_filter
            (0, 1),      // enable_order_hint
            (0, 2),      // seq_choose_screen_content_tools, seq_force_screen_content_tools
        ];
        fields.extend([(0, 3), (0, 4), (0, 2), (0, 2)]); // no tool, 8-bit 4:2:0
        let mut data = obu(1, &pack(&fields));
        for spatial_id in 0..2u8 {
            // show_existing_frame, frame_type and show_frame of a key frame, then the fields that
            // the frame needs before its tiles: one tile, lossless.
            let header = pack(&[
                (0, 1), // show_existing_frame
                (0, 2), // frame_type
                (1, 1), // show_frame
                (1, 1), // disable_cdf_update
                (0, 1), // frame_size_override_flag
                (0, 1), // render_and_frame_size_different
                (1, 1), // uniform_tile_spacing_flag
                (0, 1), // increment_tile_cols_log2
                (0, 8), // base_q_idx
                (0, 5), // no delta, matrix or segmentation
                (0, 1), // reduced_tx_set
            ]);
            data.extend([6 << 3 | 0b110, spatial_id << 3, header.len() as u8 + 1]);
            data.extend(header);
            data.push(0xA0 + spatial_id);
        }
        let layers = |point| {
            let mut parser = FrameParser::default().with_operating_point(point);
            let frames = parser.parse(&data).unwrap();
            frames.iter().map(|f| f.spatial_id).collect::<Vec<_>>()
        };
        assert_eq!(layers(0), [0, 1]);
        assert_eq!(layers(1), [0]);
        assert_eq!(layers(2), [0, 1], "no such operating point");
    }
}
