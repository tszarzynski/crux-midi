//! MIDI as it travels: whole messages from MIDI 1.0 bytes, and Universal
//! MIDI Packets (UMP) for shells whose OS speaks them (Apple's `CoreMIDI`).
//!
//! Apps deal in MIDI 1.0 bytes. [`crate::Connections`] turns them into the
//! shell's [`Wire`] when sending, and the shell's packets back into bytes
//! when receiving, so a shell only moves packets.

use alloc::vec::Vec;

use facet::Facet;
use serde::{Deserialize, Serialize};

/// What a shell's OS sends and receives MIDI as.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wire {
    /// MIDI 1.0 bytes.
    #[default]
    Midi1,
    /// Universal MIDI Packets, group 0: MIDI 1.0 channel voice messages
    /// (type 2) and 7-bit `SysEx` (type 3).
    Ump,
}

/// One message as a shell sends it, in its [`Wire`].
#[derive(Facet, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[repr(C)]
pub enum WireData {
    /// MIDI 1.0 bytes.
    Midi1(Vec<u8>),
    /// UMP words.
    Ump(Vec<u32>),
}

impl Wire {
    /// One whole message (see [`split`]) as this wire carries it.
    #[must_use]
    pub fn encode(self, message: &[u8]) -> WireData {
        match self {
            Self::Midi1 => WireData::Midi1(message.to_vec()),
            Self::Ump => WireData::Ump(to_ump(message)),
        }
    }
}

/// MIDI 1.0 bytes as whole messages: a `SysEx` from `F0` to `F7`, a channel
/// message with its data. Anything else (system real-time and common,
/// stray data) is skipped; a message cut short at the end is dropped.
#[must_use]
pub fn split(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut messages = Vec::new();
    let mut rest = bytes;
    while let Some(&status) = rest.first() {
        let length = match status {
            0xF0 => rest
                .iter()
                .position(|&byte| byte == 0xF7)
                .map(|end| end + 1),
            0xC0..=0xDF => Some(2),
            0x80..=0xEF => Some(3),
            _ => Some(1),
        };
        let Some(length) = length.filter(|&length| length <= rest.len()) else {
            break;
        };
        let (message, after) = rest.split_at(length);
        rest = after;
        if (0x80..=0xF0).contains(&status) {
            messages.push(message.to_vec());
        }
    }
    messages
}

/// One whole MIDI 1.0 message as UMP words, group 0.
///
/// A channel message is one type-2 word; a `SysEx` as type-3 packets of two words, up to six
/// data bytes each (complete, or start, continue … end). Anything else,
/// nothing.
#[must_use]
pub fn to_ump(message: &[u8]) -> Vec<u32> {
    match message {
        [0xF0, data @ .., 0xF7] => sysex7(data),
        &[status @ 0x80..=0xEF, data1, ref rest @ ..] => {
            let data2 = rest.first().copied().unwrap_or_default();
            Vec::from([0x2000_0000
                | u32::from(status) << 16
                | u32::from(data1 & 0x7F) << 8
                | u32::from(data2 & 0x7F)])
        }
        _ => Vec::new(),
    }
}

/// A `SysEx`'s data (without `F0` and `F7`) as 7-bit `SysEx` packets.
fn sysex7(data: &[u8]) -> Vec<u32> {
    let chunks: Vec<&[u8]> = if data.is_empty() {
        Vec::from([&[][..]])
    } else {
        data.chunks(6).collect()
    };
    let last = chunks.len() - 1;
    chunks
        .iter()
        .enumerate()
        .flat_map(|(number, chunk)| {
            let status: u32 = match (number == 0, number == last) {
                (true, true) => 0,   // complete in one packet
                (true, false) => 1,  // start
                (false, false) => 2, // continue
                (false, true) => 3,  // end
            };
            let mut payload = [0u8; 6];
            for (slot, &byte) in payload.iter_mut().zip(chunk.iter()) {
                *slot = byte & 0x7F;
            }
            let count = u32::try_from(chunk.len()).unwrap_or_default();
            let [b0, b1, b2, b3, b4, b5] = payload.map(u32::from);
            [
                0x3000_0000 | status << 20 | count << 16 | b0 << 8 | b1,
                b2 << 24 | b3 << 16 | b4 << 8 | b5,
            ]
        })
        .collect()
}

/// A UMP message's length in words, by its type (the first word's top four
/// bits).
const fn length(first: u32) -> usize {
    match first >> 28 {
        0x0..=0x2 | 0x6 | 0x7 => 1,
        0x3 | 0x4 | 0x8..=0xA => 2,
        0xB | 0xC => 3,
        _ => 4,
    }
}

/// Turns one link's UMP words back into MIDI 1.0 bytes, keeping a `SysEx`
/// that comes in several packets (or several deliveries) until its end.
#[derive(Clone, Debug, Default)]
pub struct Reassembler {
    /// A `SysEx` started, its data so far.
    sysex: Option<Vec<u8>>,
}

impl Reassembler {
    /// These words as MIDI 1.0 bytes: channel messages (type 2) and whole
    /// `SysEx` (type 3). Anything else is skipped.
    pub fn push(&mut self, words: &[u32]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut rest = words;
        while let Some(&first) = rest.first() {
            let length = length(first).min(rest.len());
            let (message, after) = rest.split_at(length);
            rest = after;
            match (first >> 28, message) {
                (0x2, _) => {
                    let [_, status, data1, data2] = first.to_be_bytes();
                    bytes.push(status);
                    bytes.push(data1);
                    if !(0xC0..=0xDF).contains(&status) {
                        bytes.push(data2);
                    }
                }
                (0x3, &[_, second]) => self.sysex7(first, second, &mut bytes),
                _ => {}
            }
        }
        bytes
    }

    /// One 7-bit `SysEx` packet.
    fn sysex7(&mut self, first: u32, second: u32, bytes: &mut Vec<u8>) {
        let count = usize::try_from(first >> 16 & 0xF)
            .unwrap_or_default()
            .min(6);
        let [_, _, d0, d1] = first.to_be_bytes();
        let [d2, d3, d4, d5] = second.to_be_bytes();
        let data = &[d0, d1, d2, d3, d4, d5][..count];
        match first >> 20 & 0xF {
            0 => {
                bytes.push(0xF0);
                bytes.extend(data);
                bytes.push(0xF7);
            }
            1 => self.sysex = Some(data.to_vec()),
            2 => {
                if let Some(sysex) = &mut self.sysex {
                    sysex.extend(data);
                }
            }
            3 => {
                if let Some(mut sysex) = self.sysex.take() {
                    sysex.extend(data);
                    bytes.push(0xF0);
                    bytes.extend(sysex);
                    bytes.push(0xF7);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    #[test]
    fn bytes_split_into_whole_messages() {
        let bytes = [
            0xC0, 4, // program change
            0xF0, 0x41, 0x10, 0xF7, // SysEx
            0xF8, // clock: skipped
            0xB0, 7, 100, // control change
            0x90, 60, // cut short
        ];
        assert_eq!(
            split(&bytes),
            [
                vec![0xC0, 4],
                vec![0xF0, 0x41, 0x10, 0xF7],
                vec![0xB0, 7, 100]
            ]
        );
    }

    #[test]
    fn a_channel_message_is_one_word() {
        assert_eq!(to_ump(&[0xB0, 7, 100]), [0x20B0_0764]);
        assert_eq!(to_ump(&[0xC1, 4]), [0x20C1_0400]);
        let mut reassembler = Reassembler::default();
        assert_eq!(
            reassembler.push(&[0x20B0_0764, 0x20C1_0400]),
            [0xB0, 7, 100, 0xC1, 4]
        );
    }

    #[test]
    fn a_sysex_round_trips_in_packets_of_six() {
        // A data set of 15 bytes: 13 data bytes, three packets.
        let message: Vec<u8> = core::iter::once(0xF0)
            .chain(0x41..0x4E)
            .chain([0xF7])
            .collect();
        let words = to_ump(&message);
        assert_eq!(words.len(), 6, "three packets of two words");
        assert_eq!(words[0] >> 20, 0x301, "start, six bytes");
        assert_eq!(words[4] >> 16, 0x3031, "end, one byte");
        // Delivered in two parts: the SysEx waits for its end.
        let mut reassembler = Reassembler::default();
        assert_eq!(reassembler.push(&words[..2]), Vec::<u8>::new());
        assert_eq!(reassembler.push(&words[2..]), message);
    }

    #[test]
    fn a_short_sysex_is_one_packet() {
        let message = [0xF0, 0x7E, 0x7F, 0x09, 0x01, 0xF7];
        let words = to_ump(&message);
        assert_eq!(words.len(), 2);
        assert_eq!(words[0] >> 20, 0x300, "complete");
        assert_eq!(Reassembler::default().push(&words), message);
        assert_eq!(
            Wire::Midi1.encode(&message),
            WireData::Midi1(message.to_vec())
        );
    }
}
