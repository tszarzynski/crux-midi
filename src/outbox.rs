//! A link's messages waiting to be sent, for a device that drops messages
//! sent too fast: sent one at a time, a newer message for the same thing
//! replacing one still waiting.

use alloc::{collections::BTreeMap, collections::VecDeque, vec::Vec};

use crate::effects::MidiMessage;

/// A link's messages still to send, in order.
///
/// One with a key a newer one shares is replaced: where it waits, so a fast
/// run of changes to several settings keeps each its turn; or, with a
/// message without a key (a new sound, say) queued since, last, so it
/// still lands after that. Pushing and popping don't copy or shift the
/// queue.
#[derive(Clone, Debug, Default)]
pub struct Outbox {
    /// The messages, a gap where one was moved last.
    items: VecDeque<Option<MidiMessage>>,
    /// The sequence number of the first item.
    first: u64,
    /// Where each key's message waits, by sequence number.
    positions: BTreeMap<Vec<u8>, u64>,
    /// Where the last message without a key waits, if one does.
    last_unkeyed: Option<u64>,
}

impl Outbox {
    /// Nothing waits.
    #[cfg(test)]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.iter().all(Option::is_none)
    }

    /// Queues `message`, replacing a waiting one with its key.
    pub fn push(&mut self, message: MidiMessage) {
        let next = self.first + self.items.len() as u64;
        if let Some(key) = &message.key {
            if let Some(&at) = self.positions.get(key) {
                let slot = usize::try_from(at - self.first).unwrap_or(usize::MAX);
                if self.last_unkeyed.is_none_or(|unkeyed| unkeyed < at) {
                    // Nothing without a key queued since: in its place.
                    if let Some(item) = self.items.get_mut(slot) {
                        *item = Some(message);
                    }
                    return;
                }
                if let Some(item) = self.items.get_mut(slot) {
                    *item = None;
                }
            }
            self.positions.insert(key.clone(), next);
        } else {
            self.last_unkeyed = Some(next);
        }
        self.items.push_back(Some(message));
    }

    /// The next message to send, if any.
    pub fn pop(&mut self) -> Option<MidiMessage> {
        while let Some(item) = self.items.pop_front() {
            let at = self.first;
            self.first += 1;
            let Some(message) = item else { continue };
            if let Some(key) = &message.key
                && self.positions.get(key) == Some(&at)
            {
                self.positions.remove(key);
            }
            if self.last_unkeyed == Some(at) {
                self.last_unkeyed = None;
            }
            return Some(message);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    fn keyed(key: u8, value: u8) -> MidiMessage {
        MidiMessage {
            bytes: vec![value],
            key: Some(vec![key]),
        }
    }

    fn drained(outbox: &mut Outbox) -> Vec<Vec<u8>> {
        core::iter::from_fn(|| outbox.pop())
            .map(|message| message.bytes)
            .collect()
    }

    #[test]
    fn a_newer_value_replaces_a_waiting_one_in_its_place() {
        // Four layers' writes, then newer values for each: each keeps its
        // turn, so none falls behind the others.
        let mut outbox = Outbox::default();
        for layer in 1..=4 {
            outbox.push(keyed(layer, 10));
        }
        for layer in 1..=4 {
            outbox.push(keyed(layer, 20 + layer));
        }
        assert_eq!(drained(&mut outbox), [[21], [22], [23], [24]]);
        assert!(outbox.is_empty());
    }

    #[test]
    fn a_newer_value_after_a_message_without_a_key_goes_last() {
        // A setting, a new sound (which may reset it), the setting again:
        // the setting lands after the sound.
        let mut outbox = Outbox::default();
        outbox.push(keyed(1, 10));
        outbox.push(MidiMessage::from(vec![0xC0]));
        outbox.push(keyed(1, 11));
        assert_eq!(drained(&mut outbox), [vec![0xC0], vec![11]]);
    }

    #[test]
    fn a_value_sent_isn_t_replaced() {
        let mut outbox = Outbox::default();
        outbox.push(keyed(1, 10));
        assert_eq!(outbox.pop().map(|message| message.bytes), Some(vec![10]));
        outbox.push(keyed(1, 11));
        assert_eq!(drained(&mut outbox), [[11]]);
    }
}
