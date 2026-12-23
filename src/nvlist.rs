// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! The XDR form of an nvlist, the name and value lists a label is written in. Only the types a
//! label's description needs are kept; every other pair is skipped by its recorded size.

/// Lists nested deeper than this are not a label.
const MAX_DEPTH: u8 = 8;
/// The most pairs read out of one label, all lists together.
const MAX_PAIRS: u32 = 8192;

/// A name alone: a flag that is set.
const FLAG: u32 = 1;
const UINT64: u32 = 8;
const STRING: u32 = 9;
const UINT64_ARRAY: u32 = 16;
const NVLIST: u32 = 19;
const NVLIST_ARRAY: u32 = 20;

/// One value of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Value {
    Number(u64),
    Text(String),
    Numbers(Vec<u64>),
    List(List),
    Lists(Vec<List>),
}

/// A list of named values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct List(Vec<(String, Value)>);

impl List {
    pub(crate) fn get(&self, name: &str) -> Option<&Value> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    pub(crate) fn number(&self, name: &str) -> Option<u64> {
        match self.get(name)? {
            Value::Number(n) => Some(*n),
            _ => None,
        }
    }

    pub(crate) fn text(&self, name: &str) -> Option<&str> {
        match self.get(name)? {
            Value::Text(t) => Some(t),
            _ => None,
        }
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let out = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(out)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_be_bytes(self.take(8)?.try_into().ok()?))
    }

    fn text(&mut self) -> Option<String> {
        let len = usize::try_from(self.u32()?).ok()?;
        let text = self.take(len)?;
        self.take(len.wrapping_neg() & 3)?;
        Some(String::from_utf8_lossy(text).into_owned())
    }
}

/// The list a label's description block holds: a four-byte header (XDR encoding), then the list.
/// `None` when it is not one.
pub(crate) fn parse(bytes: &[u8]) -> Option<List> {
    if bytes.first() != Some(&1) {
        return None;
    }
    let mut budget = MAX_PAIRS;
    list(&mut Reader { bytes, at: 4 }, 0, &mut budget)
}

/// A list from its version word to the two zero words that end it.
fn list(r: &mut Reader<'_>, depth: u8, budget: &mut u32) -> Option<List> {
    if depth > MAX_DEPTH {
        return None;
    }
    let _version = r.u32()?;
    let _flags = r.u32()?;
    let mut pairs = Vec::new();
    loop {
        let start = r.at;
        let size = usize::try_from(r.u32()?).ok()?;
        let decoded = r.u32()?;
        if size == 0 && decoded == 0 {
            return Some(List(pairs));
        }
        *budget = budget.checked_sub(1)?;
        // The size counts the two words just read.
        let end = start.checked_add(size.max(8))?;
        let mut pair = Reader {
            bytes: r.bytes.get(..end)?,
            at: r.at,
        };
        let name = pair.text()?;
        let kind = pair.u32()?;
        let count = usize::try_from(pair.u32()?).ok()?;
        let value = match kind {
            FLAG => Some(Value::Number(1)),
            UINT64 => Some(Value::Number(pair.u64()?)),
            STRING => Some(Value::Text(pair.text()?)),
            UINT64_ARRAY => {
                // The array form repeats its length before the elements.
                let n = usize::try_from(pair.u32()?).ok()?;
                if n != count || n > MAX_PAIRS as usize {
                    return None;
                }
                Some(Value::Numbers(
                    (0..n).map(|_| pair.u64()).collect::<Option<_>>()?,
                ))
            }
            NVLIST => Some(Value::List(list(&mut pair, depth.checked_add(1)?, budget)?)),
            NVLIST_ARRAY => {
                let mut lists = Vec::new();
                for _ in 0..count {
                    lists.push(list(&mut pair, depth.checked_add(1)?, budget)?);
                }
                Some(Value::Lists(lists))
            }
            _ => None,
        };
        if let Some(value) = value {
            pairs.push((name, value));
        }
        r.at = end;
    }
}
