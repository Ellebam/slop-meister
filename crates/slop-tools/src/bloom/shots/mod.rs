use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["hologram", "shots"],
    flags: &[("title", 1)],
}];

use base64::prelude::*;
use std::fmt::Write;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
const LIMIT: usize = 64 * 1024 * 1024;
const LARGE: &str = "the page exceeds Holodeck's 64 MiB bound";
const INVALID: &str = "each image must be a complete PNG or JPEG file";
const STYLE: &str = "body{margin:0;font:16px system-ui,sans-serif;background:#111;color:#eee}h1{font-size:1.2rem;margin:1rem}figure{margin:0 0 1.5rem}figure img{display:block;max-width:100%;height:auto}figcaption{padding:.4rem 1rem;font-size:.9rem;overflow-wrap:anywhere}figure>.close{display:none}figure:target{position:fixed;inset:0;margin:0;overflow:auto;background:#000;z-index:1}figure:target img{max-width:none}figure:target>.close{display:block;position:sticky;top:0;left:0;padding:.8rem 1rem;background:#000;color:#fff}";

pub(super) fn kind(data: &[u8]) -> Result<&'static str, &'static str> {
    if let Some(mut chunks) = data.strip_prefix(b"\x89PNG\r\n\x1a\n") {
        let mut pixels = false;
        if chunks.get(4..8) != Some(b"IHDR") {
            return Err(INVALID);
        }
        while chunks.len() >= 12 {
            let size = u32::from_be_bytes(chunks[..4].try_into().unwrap()) as usize;
            let (chunk, rest) = chunks.split_at_checked(size + 12).ok_or(INVALID)?;
            let mut crc = flate2::Crc::new();
            crc.update(&chunk[4..size + 8]);
            if crc.sum().to_be_bytes() != chunk[size + 8..] {
                return Err(INVALID);
            }
            pixels |= &chunk[4..8] == b"IDAT";
            if pixels && rest.is_empty() && &chunk[4..8] == b"IEND" {
                return Ok("image/png");
            }
            chunks = rest;
        }
    }
    if let Some(mut bytes) = data.strip_prefix(b"\xff\xd8") {
        let mut frame = false;
        while let [255, marker, hi, lo, rest @ ..] = bytes {
            let len = u16::from_be_bytes([*hi, *lo]) as usize;
            if *marker == 0xda {
                if frame && rest.len() > len && rest.ends_with(b"\xff\xd9") {
                    return Ok("image/jpeg");
                }
                break;
            }
            frame |= matches!(*marker, 0xc0..=0xc2);
            bytes = bytes.get(2 + len..).ok_or(INVALID)?;
        }
    }
    Err(INVALID)
}

pub(super) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

pub fn run(args: &clap::ArgMatches) -> Result<(), &'static str> {
    let title = escape(args.get_one::<String>("title").ok_or("missing --title")?);
    let mut page = format!(
        r#"<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>{title}</title><style>{STYLE}</style><h1>{title}</h1>"#
    );
    for (i, name) in args
        .get_many::<std::ffi::OsString>("operands")
        .ok_or("missing images")?
        .enumerate()
    {
        let path = Path::new(name);
        let label = escape(path.file_name().and_then(|s| s.to_str()).ok_or(INVALID)?);
        let file = std::fs::File::options()
            .read(true)
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
            .open(path)
            .map_err(|_| INVALID)?;
        if !file.metadata().is_ok_and(|m| m.is_file()) {
            return Err(INVALID);
        }
        let budget = LIMIT.saturating_sub(page.len()) / 4 * 3;
        let mut data = Vec::new();
        file.take(budget as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|_| INVALID)?;
        if data.len() > budget {
            return Err(LARGE);
        }
        let mime = kind(&data)?;
        let n = i + 1;
        write!(page,r##"<figure id="shot-{n}"><a class="close" href="#">Close</a><a href="#shot-{n}"><img src="data:{mime};base64,"##).unwrap();
        BASE64_STANDARD.encode_string(data, &mut page);
        write!(
            page,
            r#"" alt="{label}"></a><figcaption>{label}</figcaption></figure>"#
        )
        .unwrap();
        if page.len() > LIMIT {
            return Err(LARGE);
        }
    }
    print!("{page}");
    Ok(())
}
