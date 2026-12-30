//! Extra layout hints on book paragraphs and plates since protocol 22.
use super::{
    add_encoded_len, encoded_string_len, push_string, push_u16, push_u32, Node, ProtocolError,
    Reader, Screen,
};
use kobo_ui::book::{Axis, Format, Ruby};

// Ruby bases may overlap across two rows, but starts stay in text order.
// The high bits of the bounded byte offset and line height carry the side
// and the second lane without changing the size of a protocol 22 record.
fn check(text: &str, previous: usize, r: &Ruby) -> Result<(), ProtocolError> {
    if r.start < previous
        || r.end <= r.start
        || text.get(r.start..r.end).is_none()
        || r.reading.is_empty()
        || r.reading.len() > 256
    {
        return Err(ProtocolError::InvalidValue("ruby range"));
    }
    Ok(())
}

pub(super) fn length(node: &Node, screen: &Screen) -> Result<usize, ProtocolError> {
    if !matches!(
        node,
        Node::RichText { .. } | Node::Picture { .. } | Node::Heading { .. }
    ) {
        return Ok(0);
    }
    let Some(format) = screen.book.get(&node.id()) else {
        return Ok(1);
    };
    if format.axis.plate() && format.ruby.is_empty() {
        return Ok(1);
    }
    if let Node::RichText { text, .. } = node {
        if format.axis.plate() || format.ruby.len() > 512 || format.leading > 0x7fff {
            return Err(ProtocolError::InvalidValue("book text"));
        }
        let mut n = 5;
        let mut previous = 0;
        for r in &format.ruby {
            check(text, previous, r)?;
            previous = r.start;
            add_encoded_len(&mut n, 8 + encoded_string_len(&r.reading)?)?;
        }
        Ok(n)
    } else {
        Err(ProtocolError::InvalidValue("book plate"))
    }
}

pub(super) fn encode(out: &mut Vec<u8>, node: &Node, screen: &Screen) -> Result<(), ProtocolError> {
    if !matches!(
        node,
        Node::RichText { .. } | Node::Picture { .. } | Node::Heading { .. }
    ) {
        return Ok(());
    }
    let Some(format) = screen.book.get(&node.id()) else {
        out.push(0);
        return Ok(());
    };
    match format.axis {
        Axis::Left => out.push(64),
        Axis::Right => out.push(65),
        axis => {
            let tag = match axis {
                Axis::Rl => 2,
                Axis::Lr => 3,
                _ => 1,
            };
            out.push(
                tag | (u8::from(format.upright) << 2)
                    | (u8::from(format.under) << 3)
                    | (u8::from(format.lane) << 4)
                    | (u8::from(format.heading) << 5),
            );
            push_u16(out, format.leading | (u16::from(format.duplex) << 15));
            push_u16(
                out,
                u16::try_from(format.ruby.len()).map_err(|_| ProtocolError::TooManyNodes)?,
            );
            for r in &format.ruby {
                push_u32(
                    out,
                    u32::try_from(r.start).map_err(|_| ProtocolError::InvalidValue("ruby"))?
                        | (u32::from(r.under) << 31),
                );
                push_u32(
                    out,
                    u32::try_from(r.end).map_err(|_| ProtocolError::InvalidValue("ruby"))?,
                );
                push_string(out, &r.reading)?;
            }
        }
    }
    Ok(())
}

pub(super) fn decode(
    reader: &mut Reader<'_>,
    node: &Node,
) -> Result<Option<Format>, ProtocolError> {
    if !matches!(
        node,
        Node::RichText { .. } | Node::Picture { .. } | Node::Heading { .. }
    ) {
        return Ok(None);
    }
    let flags = reader.u8()?;
    if flags == 0 {
        return Ok(None);
    }
    if flags >= 64 {
        let axis = match flags {
            64 => Axis::Left,
            65 => Axis::Right,
            _ => return Err(ProtocolError::InvalidValue("plate side")),
        };
        return Ok(Some(Format {
            axis,
            ..Format::default()
        }));
    };
    let Node::RichText { text, .. } = node else {
        return Err(ProtocolError::InvalidValue("book paragraph"));
    };
    let axis = match flags & 0xc3 {
        1 => Axis::Horizontal,
        2 => Axis::Rl,
        3 => Axis::Lr,
        _ => return Err(ProtocolError::InvalidValue("writing mode")),
    };
    let leading = reader.u16()?;
    let count = reader.u16()?;
    if count > 512 {
        return Err(ProtocolError::InvalidValue("ruby count"));
    }
    let mut ruby = Vec::new();
    let mut previous = 0;
    for _ in 0..count {
        let start = reader.u32()?;
        let r = Ruby {
            start: (start & 0x7fff_ffff) as usize,
            under: start >> 31 != 0,
            end: reader.u32()? as usize,
            reading: reader.string()?,
        };
        check(text, previous, &r)?;
        previous = r.start;
        ruby.push(r);
    }
    Ok(Some(Format {
        axis,
        upright: flags & 4 != 0,
        under: flags & 8 != 0,
        lane: flags & 16 != 0,
        heading: flags & 32 != 0,
        duplex: leading >> 15 != 0,
        leading: leading & 0x7fff,
        ruby,
    }))
}
