//! Single-glyph vertical alternates from an embedded OpenType face.
//! Bound the expanded coverage as well as the number of lookups.
use rustybuzz::ttf_parser::{
    gsub::{SingleSubstitution, SubstitutionSubtable},
    opentype_layout::Coverage,
    Face, GlyphId, Tag,
};
use std::collections::BTreeMap;

pub(super) struct Alternate {
    pub(super) id: u16,
    pub(super) origin: Option<i16>,
}

pub(super) fn alternates(bytes: &[u8]) -> BTreeMap<u16, Alternate> {
    let mut map = BTreeMap::new();
    let Ok(face) = Face::parse(bytes, 0) else {
        return map;
    };
    let Some(gsub) = face.tables().gsub else {
        return map;
    };
    let mut remaining = 4096usize;
    for tag in [b"vrt2", b"vert"] {
        let Some(feature) = gsub.features.find(Tag::from_bytes(tag)) else {
            continue;
        };
        for index in feature.lookup_indices.into_iter().take(32) {
            let Some(lookup) = gsub.lookups.get(index) else {
                continue;
            };
            for sub in lookup
                .subtables
                .into_iter::<SubstitutionSubtable>()
                .take(32)
            {
                let SubstitutionSubtable::Single(single) = sub else {
                    continue;
                };
                let coverage = match single {
                    SingleSubstitution::Format1 { coverage, .. }
                    | SingleSubstitution::Format2 { coverage, .. } => coverage,
                };
                let mut add = |glyph: GlyphId| {
                    let result = match single {
                        SingleSubstitution::Format1 { delta, .. } => {
                            GlyphId(glyph.0.wrapping_add_signed(delta))
                        }
                        SingleSubstitution::Format2 { substitutes, .. } => {
                            let Some(to) = coverage.get(glyph).and_then(|i| substitutes.get(i))
                            else {
                                return;
                            };
                            to
                        }
                    };
                    if result.0 != 0 && result != glyph && result.0 < face.number_of_glyphs() {
                        map.entry(glyph.0).or_insert_with(|| Alternate {
                            id: result.0,
                            origin: face.glyph_y_origin(result).or_else(|| {
                                face.glyph_bounding_box(result)?
                                    .y_max
                                    .checked_add(face.glyph_ver_side_bearing(result)?)
                            }),
                        });
                    }
                };
                match coverage {
                    Coverage::Format1 { glyphs } => {
                        for glyph in glyphs.into_iter().take(remaining) {
                            add(glyph);
                            remaining -= 1;
                        }
                    }
                    Coverage::Format2 { records } => {
                        for record in records.into_iter().take(remaining) {
                            for id in (record.start.0..=record.end.0).take(remaining) {
                                add(GlyphId(id));
                                remaining -= 1;
                            }
                            if remaining == 0 {
                                break;
                            }
                        }
                    }
                }
                if remaining == 0 {
                    return map;
                }
            }
        }
    }
    map
}
