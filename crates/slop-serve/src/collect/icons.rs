use super::native::small;
use base64::prelude::*;
use flate2::{Compression, Crc, read::ZlibDecoder, write::ZlibEncoder};
use std::{
    io::{Read, Write},
    path::Path,
};

/// Orca names the folder of a bot after the bot, or after the bot and its id.
pub(super) fn load(home: &Path, name: &str, id: &str) -> Option<String> {
    let name = name.to_ascii_lowercase();
    let mut folders = vec![name.clone()];
    if super::receive::handle(id) {
        folders.push(format!("{name}-{id}"))
    }
    let bytes = folders.iter().find_map(|folder| {
        let file = home.join(".orca/bots").join(folder).join("avatar.png");
        small(&file, 4 * 1024 * 1024, false).ok()
    })?;
    let image = resize(&bytes)?;
    (image.len() <= 32768).then(|| BASE64_STANDARD.encode(image))
}

fn chunk(out: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    out.extend(name);
    out.extend(data);
    let mut crc = Crc::new();
    crc.update(name);
    crc.update(data);
    out.extend(crc.sum().to_be_bytes());
}
fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i32 + b as i32 - c as i32;
    [a, b, c]
        .into_iter()
        .min_by_key(|x| (p - *x as i32).abs())
        .unwrap_or(0)
}

// Orca avatars are non-interlaced RGB or RGBA. Bound the inflated size before decoding.
fn resize(data: &[u8]) -> Option<Vec<u8>> {
    if !data.starts_with(b"\x89PNG\r\n\x1a\n") || data.get(12..16)? != b"IHDR" {
        return None;
    }
    let mut head = data.get(16..29)?.to_vec();
    let w = u32::from_be_bytes(head[..4].try_into().ok()?) as usize;
    let h = u32::from_be_bytes(head[4..8].try_into().ok()?) as usize;
    if w == 0 || h == 0 || w.max(h) > 1024 {
        return None;
    }
    if w.max(h) <= 96 && data.len() <= 32768 {
        return Some(data.to_vec());
    }
    let channels = match head[8..] {
        [8, 2, 0, 0, 0] => 3,
        [8, 6, 0, 0, 0] => 4,
        _ => return None,
    };
    let mut compressed = Vec::new();
    let mut remaining = &data[8..];
    while remaining.len() >= 12 {
        let len = u32::from_be_bytes(remaining[..4].try_into().ok()?) as usize;
        if &remaining[4..8] == b"IDAT" {
            compressed.extend_from_slice(remaining.get(8..8 + len)?)
        }
        remaining = remaining.get(12 + len..)?;
    }
    let stride = w * channels;
    let limit = (stride + 1) * h;
    let mut rows = Vec::new();
    ZlibDecoder::new(&compressed[..])
        .take(limit as u64 + 1)
        .read_to_end(&mut rows)
        .ok()?;
    if rows.len() != limit {
        return None;
    }
    let mut prev = vec![0; stride];
    let side = 88usize;
    let mut y = 0;
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    for (i, line) in rows.chunks_exact_mut(stride + 1).enumerate() {
        let (filter, row) = line.split_first_mut()?;
        for x in 0..stride {
            let (left, corner) = if x >= channels {
                (row[x - channels], prev[x - channels])
            } else {
                (0, 0)
            };
            let up = prev[x];
            row[x] = row[x].wrapping_add(match *filter {
                0 => 0,
                1 => left,
                2 => up,
                3 => ((left as u16 + up as u16) / 2) as u8,
                4 => paeth(left, up, corner),
                _ => return None,
            });
        }
        while y < side && y * h / side == i {
            encoder.write_all(&[0]).ok()?;
            for x in 0..side {
                let p = x * w / side * channels;
                encoder.write_all(&row[p..p + channels]).ok()?;
            }
            y += 1;
        }
        prev.copy_from_slice(row);
    }
    let mut out = data[..8].to_vec();
    for dim in head[..8].as_chunks_mut::<4>().0 {
        dim.copy_from_slice(&(side as u32).to_be_bytes())
    }
    chunk(&mut out, b"IHDR", &head);
    chunk(&mut out, b"IDAT", &encoder.finish().ok()?);
    chunk(&mut out, b"IEND", &[]);
    Some(out)
}
