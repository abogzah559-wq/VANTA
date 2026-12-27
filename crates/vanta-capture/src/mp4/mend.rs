//! A recording that nobody finished (a crash, no power, a full drive): its
//! whole fragments are made one MP4 like any other, so that players know how
//! long it is and can go anywhere in it.

use super::index::{boxes, find, read};
use super::{whole, Table, LONE};
use crate::stream::{came, Cut, AAC_FRAME};
use std::io::{self, Read, Seek, SeekFrom, Write};

/// A box: where it is, what it is called and, but for the data itself, what
/// it has.
type One = (u64, [u8; 4], Vec<u8>);

/// No box but the data's own is so long: one that says it is is damaged,
/// and is not read into memory.
const MOST: u64 = 256 << 20;

struct Boxes<'f, F> {
    file: &'f mut F,
    at: u64,
    size: u64,
}

impl<F: Read + Seek> Boxes<'_, F> {
    /// The next box, if all of it is there.
    fn next(&mut self) -> io::Result<Option<One>> {
        if self.at + 8 > self.size {
            return Ok(None);
        }
        let mut head = [0; 8];
        self.file.seek(SeekFrom::Start(self.at))?;
        self.file.read_exact(&mut head)?;
        let [a, b, c, d, name @ ..] = head;
        let long = u64::from(u32::from_be_bytes([a, b, c, d]));
        if long < 8 || self.at + long > self.size {
            return Ok(None);
        }
        let mut own = Vec::new();
        if &name != b"mdat" {
            if long > MOST {
                return Ok(None);
            }
            self.file.by_ref().take(long - 8).read_to_end(&mut own)?;
        }
        let from = self.at;
        self.at += long;
        Ok(Some((from, name, own)))
    }
}

/// Finishes such a file, up to its last whole fragment. `false`: it is not
/// one, or has no fragment. If the power goes meanwhile, it is one still.
pub fn mend<F: Read + Write + Seek + Cut>(file: &mut F) -> io::Result<bool> {
    let size = file.seek(SeekFrom::End(0))?;
    let mut parts = Boxes { file, at: 0, size };
    let (mut data_at, mut init) = (0, Vec::new());
    for name in [b"ftyp", b"free", b"moov"] {
        match parts.next()? {
            Some((at, n, own)) if &n == name => {
                if name == b"free" {
                    data_at = at;
                }
                init = own;
            }
            _ => return Ok(false),
        }
    }
    let mut pieces = Vec::new();
    while let Some((at, name, moof)) = parts.next()? {
        let data = parts.next()?;
        if &name != b"moof" || data.is_none_or(|(_, name, _)| &name != b"mdat") {
            break;
        }
        pieces.push((at, moof, parts.at));
    }
    // Each was on the drive before the next: only the last may lack its data.
    if let Some((at, moof, _)) = pieces.last() {
        if !has_data(file, *at, moof)? {
            pieces.pop();
        }
    }
    let (mut tables, mut end) = (Vec::new(), None);
    for (at, moof, to) in pieces {
        if add(&mut tables, at, &moof).is_none() {
            break;
        }
        end = Some(to);
    }
    let Some(end) = end else {
        return Ok(false);
    };
    file.cut(end)?;
    let tables: Vec<_> = tables.iter().map(|(id, t)| (*id, t)).collect();
    whole(file, data_at, end, (&init, &[]), &tables)?;
    Ok(true)
}

/// Whether all the data of the fragment at `at` came to the drive.
fn has_data<F: Read + Seek>(file: &mut F, at: u64, moof: &[u8]) -> io::Result<bool> {
    let mut own = Vec::new();
    let _ = add(&mut own, at, moof);
    // Each track's data is after the one's before it.
    let Some((_, t)) = own.last() else {
        return Ok(false);
    };
    let ([(from, _)], Some(last)) = (&t.chunks[..], t.sizes.last()) else {
        return Ok(false);
    };
    let long: u64 = t.sizes.iter().map(|s| u64::from(*s)).sum();
    came(file, from + long, u64::from(*last))
}

/// Whether it is such a file of which nothing is there but its beginning.
pub fn is_empty<F: Read + Seek>(file: &mut F) -> io::Result<bool> {
    let size = file.seek(SeekFrom::End(0))?;
    let mut parts = Boxes { file, at: 0, size };
    let mut is = |name: &[u8; 4], long: usize| -> io::Result<bool> {
        Ok(matches!(parts.next()?, Some((_, n, own)) if &n == name && own.len() == long))
    };
    Ok(is(b"ftyp", 28)? && is(b"free", 8)?)
}

/// Adds the samples of the fragment at `at` to their tracks' tables. `None`:
/// it was not written by us.
fn add(tables: &mut Vec<(u32, Table)>, at: u64, moof: &[u8]) -> Option<()> {
    for (name, traf) in boxes(moof) {
        if name != b"traf" {
            continue;
        }
        let (head, run) = (find(traf, &[b"tfhd"])?, find(traf, &[b"trun"])?);
        let id = read(head, 4)?;
        let each = read(head, 8);
        let mut time = u64::from(read(find(traf, &[b"tfdt"])?, 4)?) << 32
            | u64::from(read(find(traf, &[b"tfdt"])?, 8)?);
        let count = read(run, 4)?;
        let place = at + u64::from(read(run, 8)?);
        let i = tables.iter().position(|(n, _)| *n == id);
        let i = i.unwrap_or_else(|| {
            let one = if id == 1 { LONE } else { AAC_FRAME };
            tables.push((id, Table::new(one)));
            tables.len() - 1
        });
        let t = &mut tables[i].1;
        // Sound says how long each is once, a picture for itself.
        let long = if each.is_some() { 4 } else { 12 };
        for own in run.get(12..)?.chunks_exact(long).take(count as usize) {
            t.times.push(time);
            if let Some(each) = each {
                t.sizes.push(read(own, 0)?);
                time = time.saturating_add(each.into());
            } else {
                t.sizes.push(read(own, 4)?);
                time = time.saturating_add(read(own, 0)?.into());
                if read(own, 8)? == super::KEY {
                    t.keys.push(t.times.len() as u32);
                }
            }
        }
        t.chunks.push((place, count));
    }
    Some(())
}
