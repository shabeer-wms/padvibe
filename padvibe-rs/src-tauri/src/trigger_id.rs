//! Pad trigger IDs: a MIDI message (kind, channel, number) packed into one i64.
//! Layout matches the Dart app: base(kind) + channel * 200 + number.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MidiKind {
    Note,
    ControlChange,
    ProgramChange,
}

const STRIDE: i64 = 200;

fn base(kind: MidiKind) -> i64 {
    match kind {
        MidiKind::Note => 10_000,
        MidiKind::ControlChange => 30_000,
        MidiKind::ProgramChange => 50_000,
    }
}

pub fn encode(kind: MidiKind, channel: u8, number: u8) -> i64 {
    base(kind) + channel as i64 * STRIDE + number as i64
}

/// `None` for ids below 10000 (not a MIDI trigger).
pub fn decode(id: i64) -> Option<(MidiKind, u8, u8)> {
    let kind = if id >= 50_000 {
        MidiKind::ProgramChange
    } else if id >= 30_000 {
        MidiKind::ControlChange
    } else if id >= 10_000 {
        MidiKind::Note
    } else {
        return None;
    };
    let rem = id - base(kind);
    Some((kind, (rem / STRIDE) as u8, (rem % STRIDE) as u8))
}

pub fn display_name(id: i64) -> String {
    match decode(id) {
        Some((kind, ch, n)) => {
            let label = match kind {
                MidiKind::Note => "Note",
                MidiKind::ControlChange => "CC",
                MidiKind::ProgramChange => "PC",
            };
            format!("{label} {n} (Ch {})", ch as u16 + 1)
        }
        None => format!("ID {id}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [MidiKind; 3] = [MidiKind::Note, MidiKind::ControlChange, MidiKind::ProgramChange];

    #[test]
    fn encodes_known_values() {
        assert_eq!(encode(MidiKind::Note, 0, 60), 10060);
        assert_eq!(encode(MidiKind::Note, 9, 36), 11836);
        assert_eq!(encode(MidiKind::ControlChange, 0, 7), 30007);
        assert_eq!(encode(MidiKind::ControlChange, 15, 127), 33127);
        assert_eq!(encode(MidiKind::ProgramChange, 2, 5), 50405);
    }

    #[test]
    fn decode_roundtrips_all_channels_and_numbers() {
        for kind in KINDS {
            for ch in 0..16u8 {
                for n in 0..128u8 {
                    assert_eq!(decode(encode(kind, ch, n)), Some((kind, ch, n)));
                }
            }
        }
        assert_eq!(decode(9999), None);
        assert_eq!(decode(42), None);
    }

    #[test]
    fn display_names() {
        assert_eq!(display_name(10060), "Note 60 (Ch 1)");
        assert_eq!(display_name(30007), "CC 7 (Ch 1)");
        assert_eq!(display_name(50405), "PC 5 (Ch 3)");
        assert_eq!(display_name(42), "ID 42");
        assert_eq!(display_name(9999), "ID 9999");
    }

    #[test]
    fn ranges_never_collide() {
        for kind in KINDS {
            for ch in 0..16u8 {
                for n in 0..128u8 {
                    assert_eq!(decode(encode(kind, ch, n)).map(|d| d.0), Some(kind));
                }
            }
        }
    }
}
